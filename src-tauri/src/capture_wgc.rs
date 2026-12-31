//! Windows Graphics Capture (WGC) backend for fullscreen screenshots.
//!
//! WGC reads the DWM-composited desktop texture instead of the GDI screen
//! bitmap, so GPU-composited windows and hardware-overlay (MPO) video planes
//! (browser video players, some media apps and games) come out right where
//! `BitBlt` can return a black rectangle.
//!
//! Starting a WGC session takes a few hundred milliseconds on many systems, so
//! one session is kept running on a dedicated worker thread (`capture-wgc`).
//! A capture request drains old frames, recreates the frame pool to force a
//! fresh frame, copies that frame through a staging texture and returns an
//! opaque RGBA image. Any failure is reported to the caller, which falls back
//! to GDI.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use image::RgbaImage;
use windows::core::{IInspectable, Interface, HSTRING};
use windows::Foundation::TypedEventHandler;
use windows::Graphics::Capture::{
    Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::SizeInt32;
use windows::Win32::Foundation::{HMODULE, POINT};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_11_0};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11Resource, ID3D11Texture2D, D3D11_CPU_ACCESS_READ,
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ, D3D11_SDK_VERSION,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_B8G8R8A8_UNORM_SRGB, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Graphics::Gdi::{MonitorFromPoint, MONITOR_DEFAULTTOPRIMARY};
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::System::WinRT::{RoGetActivationFactory, RoInitialize, RO_INIT_MULTITHREADED};

/// WinRT activatable class used to create a capture item for a monitor.
const CAPTURE_ITEM_CLASS: &str = "Windows.Graphics.Capture.GraphicsCaptureItem";
/// How long a warm session waits for the frame forced by `Recreate`.
const WARM_FRAME_TIMEOUT: Duration = Duration::from_millis(120);
/// How long a freshly started session waits for its first frame.
const COLD_FRAME_TIMEOUT: Duration = Duration::from_millis(700);
/// Maximum time a caller waits for the worker thread before giving up.
const REPLY_TIMEOUT: Duration = Duration::from_millis(1_500);
/// Number of surfaces kept by the frame pool; two is enough for single frames.
const FRAME_POOL_BUFFERS: i32 = 2;

/// Counts `FrameArrived` notifications so the worker can wait for a new frame.
#[derive(Default)]
struct FrameSignal {
    /// Monotonic notification counter.
    seq: AtomicU64,
    /// Mutex half of the condition variable paired with `condvar`.
    mutex: Mutex<u64>,
    /// Wakes [`Self::wait_after`] whenever `seq` advances.
    condvar: Condvar,
}

impl FrameSignal {
    /// Called from the pool's FrameArrived handler (any thread).
    fn notify(&self) {
        let mut notified = crate::state::lock(&self.mutex);
        *notified = self.seq.fetch_add(1, Ordering::SeqCst) + 1;
        self.condvar.notify_all();
    }

    /// Latest notification number; pass it to [`Self::wait_after`].
    fn current(&self) -> u64 {
        self.seq.load(Ordering::SeqCst)
    }

    /// Waits until at least one notification newer than `after` arrives.
    ///
    /// Returns `false` when `timeout` elapses first.
    fn wait_after(&self, after: u64, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let mut notified = crate::state::lock(&self.mutex);
        loop {
            if *notified > after {
                return true;
            }
            let now = Instant::now();
            if now >= deadline {
                return false;
            }
            let (guard, _) = self
                .condvar
                .wait_timeout(notified, deadline - now)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            notified = guard;
        }
    }
}

/// Persistent D3D11/WinRT objects owned by the capture worker thread.
struct WgcBackend {
    /// D3D11 device used for texture copies and staging.
    device: ID3D11Device,
    /// WinRT wrapper around `device` handed to the capture frame pool.
    winrt_device: IDirect3DDevice,
    /// Factory that creates capture items from an `HMONITOR`.
    item_factory: IGraphicsCaptureItemInterop,
}

impl WgcBackend {
    /// Creates the D3D11 device, its WinRT wrapper and the item factory.
    fn new() -> Result<Self, String> {
        // SAFETY: called on the dedicated worker thread; MTA is what the
        // free-threaded frame pool expects.
        unsafe {
            RoInitialize(RO_INIT_MULTITHREADED)
                .map_err(|error| format!("RoInitialize: {error}"))?;
        }

        let supported = GraphicsCaptureSession::IsSupported()
            .map_err(|error| format!("GraphicsCaptureSession::IsSupported: {error}"))?;
        if !supported {
            return Err("Windows Graphics Capture desteklenmiyor".into());
        }

        // SAFETY: all out-pointers refer to stack locals; the hardware driver
        // falls back internally when no hardware adapter answers.
        let mut device: Option<ID3D11Device> = None;
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&[D3D_FEATURE_LEVEL_11_0]),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                None,
            )
            .map_err(|error| format!("D3D11CreateDevice: {error}"))?;
        }
        let device = device.ok_or("D3D11CreateDevice cihaz döndürmedi")?;

        let dxgi_device: IDXGIDevice = device
            .cast()
            .map_err(|error| format!("IDXGIDevice: {error}"))?;
        // SAFETY: dxgi_device is a valid DXGI device pointer.
        let inspectable = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi_device) }
            .map_err(|error| format!("CreateDirect3D11DeviceFromDXGIDevice: {error}"))?;
        let winrt_device: IDirect3DDevice = inspectable
            .cast()
            .map_err(|error| format!("IDirect3DDevice: {error}"))?;

        // SAFETY: the class id is a static WinRT activatable class name.
        let item_factory: IGraphicsCaptureItemInterop =
            unsafe { RoGetActivationFactory(&HSTRING::from(CAPTURE_ITEM_CLASS)) }
                .map_err(|error| format!("RoGetActivationFactory: {error}"))?;

        Ok(Self {
            device,
            winrt_device,
            item_factory,
        })
    }
}

/// A running WGC session plus the frame pool whose recreation forces frames.
struct WgcSession {
    /// Shared D3D11/WinRT backend.
    backend: WgcBackend,
    /// Frame pool receiving the frames.
    pool: Direct3D11CaptureFramePool,
    /// Capture session feeding `pool`.
    session: GraphicsCaptureSession,
    /// Frame size the pool was created with.
    size: SizeInt32,
    /// Arrival signal shared with the FrameArrived handler.
    signal: Arc<FrameSignal>,
    /// Token returned by `FrameArrived`, removed on drop.
    handler_token: i64,
    /// The OS accepted `SetIsBorderRequired(false)`, so a kept session stays
    /// invisible. On older Windows builds a warm session would leave the
    /// yellow capture border on screen, so the session is closed after use.
    can_hide_border: bool,
}

impl WgcSession {
    /// Creates a session for the primary monitor and starts capturing.
    fn start(backend: WgcBackend) -> Result<Self, String> {
        // Resolve the primary monitor at capture time so display changes are seen.
        // SAFETY: MonitorFromPoint has no pointer arguments.
        let monitor = unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) };
        if monitor.0.is_null() {
            return Err("MonitorFromPoint başarısız".into());
        }
        // SAFETY: the factory is a valid interop pointer and monitor is live.
        let item: GraphicsCaptureItem = unsafe { backend.item_factory.CreateForMonitor(monitor) }
            .map_err(|error| format!("CreateForMonitor: {error}"))?;
        let size = item
            .Size()
            .map_err(|error| format!("GraphicsCaptureItem::Size: {error}"))?;
        if size.Width <= 0 || size.Height <= 0 {
            return Err("yakalama öğesinin boyutu boş".into());
        }

        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            &backend.winrt_device,
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            FRAME_POOL_BUFFERS,
            size,
        )
        .map_err(|error| format!("CreateFreeThreaded: {error}"))?;
        let session = pool
            .CreateCaptureSession(&item)
            .map_err(|error| format!("CreateCaptureSession: {error}"))?;

        // Match a still screenshot: no mouse cursor and no capture border. Both
        // setters are best-effort because they need newer Windows builds.
        let _ = session.SetIsCursorCaptureEnabled(false);
        let can_hide_border = session.SetIsBorderRequired(false).is_ok();

        let signal = Arc::new(FrameSignal::default());
        let handler_signal = Arc::clone(&signal);
        let handler = TypedEventHandler::<Direct3D11CaptureFramePool, IInspectable>::new(
            move |_sender, _args| {
                handler_signal.notify();
                Ok(())
            },
        );
        let handler_token = pool
            .FrameArrived(&handler)
            .map_err(|error| format!("FrameArrived: {error}"))?;

        if let Err(error) = session.StartCapture() {
            let _ = pool.RemoveFrameArrived(handler_token);
            let _ = session.Close();
            let _ = pool.Close();
            return Err(format!("StartCapture: {error}"));
        }

        Ok(Self {
            backend,
            pool,
            session,
            size,
            signal,
            handler_token,
            can_hide_border,
        })
    }

    /// Stops the session and releases its WinRT objects.
    fn close(&self) {
        let _ = self.pool.RemoveFrameArrived(self.handler_token);
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }

    /// Returns the current primary monitor size, or `None` when it changed.
    fn checkout_size(&self) -> Option<SizeInt32> {
        let monitor = unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) };
        if monitor.0.is_null() {
            return None;
        }
        // SAFETY: backend.item_factory is valid and monitor is live.
        let item: GraphicsCaptureItem =
            unsafe { self.backend.item_factory.CreateForMonitor(monitor) }.ok()?;
        let size = item.Size().ok()?;
        (size == self.size).then_some(size)
    }

    /// Discards frames already sitting in the pool.
    fn drain_frames(&self) {
        while let Ok(frame) = self.pool.TryGetNextFrame() {
            let _ = frame.Close();
        }
    }

    /// Forces a new frame by recreating the pool and returns it.
    ///
    /// Returns `None` when no frame arrived within [`WARM_FRAME_TIMEOUT`], in
    /// which case the caller should rebuild the session.
    fn next_fresh_frame(&self) -> Option<Direct3D11CaptureFrame> {
        self.drain_frames();
        let seen = self.signal.current();
        // Recreate discards old surfaces; DWM then fills the fresh pool with a
        // frame of the current desktop even while nothing is changing.
        if self
            .pool
            .Recreate(
                &self.backend.winrt_device,
                DirectXPixelFormat::B8G8R8A8UIntNormalized,
                FRAME_POOL_BUFFERS,
                self.size,
            )
            .is_err()
        {
            return None;
        }
        if !self.signal.wait_after(seen, WARM_FRAME_TIMEOUT) {
            return None;
        }
        // Take the frame after Recreate; one extra drain guarantees it is not
        // an older frame that arrived just before the pool was recreated.
        self.pool.TryGetNextFrame().ok()
    }
}

impl Drop for WgcSession {
    fn drop(&mut self) {
        self.close();
    }
}

/// One capture request queued for the worker thread.
struct CaptureJob {
    /// Channel the worker sends its result back on.
    reply: Sender<Result<RgbaImage, String>>,
}

/// Lazily spawned worker holding the sender side of the job channel.
struct Worker {
    /// Sender to the worker thread; `None` before the first spawn.
    sender: Mutex<Option<Sender<CaptureJob>>>,
}

/// Process-wide worker handle.
static WORKER: OnceLock<Worker> = OnceLock::new();

/// Returns the process-wide worker, creating the (still idle) handle on first use.
fn worker() -> &'static Worker {
    WORKER.get_or_init(|| Worker {
        sender: Mutex::new(None),
    })
}

/// Starts the worker thread (and thereby the warm capture session) ahead of
/// the first capture so the capture hotkey responds without WGC startup delay.
pub fn prewarm() {
    let worker = worker();
    let mut guard = crate::state::lock(&worker.sender);
    if guard.is_none() {
        match spawn_worker_thread() {
            Ok(sender) => *guard = Some(sender),
            Err(error) => eprintln!("WGC ön ısıtma başlatılamadı: {error}"),
        }
    }
}

/// Captures the primary monitor through WGC and returns opaque RGBA pixels.
///
/// The call blocks the caller until the worker has a fresh frame and fails
/// when WGC is unavailable, the session cannot be started or no frame arrives
/// in time (the caller then falls back to GDI).
pub fn capture_primary_monitor() -> Result<RgbaImage, String> {
    let worker = worker();
    // Hold the send lock while choosing/creating the worker channel so two
    // concurrent callers cannot spawn two workers; the capture itself runs on
    // the worker thread after the lock is released.
    let mut guard = crate::state::lock(&worker.sender);
    if guard.is_none() {
        *guard = Some(spawn_worker_thread()?);
    }
    let (reply_tx, reply_rx) = mpsc::channel();
    let job = CaptureJob { reply: reply_tx };
    if guard
        .as_ref()
        .is_some_and(|sender| sender.send(job).is_err())
    {
        // The old worker thread is gone; start a fresh one and retry once.
        *guard = Some(spawn_worker_thread()?);
        let (retry_tx, retry_rx) = mpsc::channel();
        guard
            .as_ref()
            .expect("worker sender just created")
            .send(CaptureJob { reply: retry_tx })
            .map_err(|_| "WGC worker kuyruğu kapalı".to_string())?;
        drop(guard);
        return retry_rx
            .recv_timeout(REPLY_TIMEOUT)
            .map_err(|_| "WGC worker yanıt vermedi".to_string())?;
    }
    drop(guard);

    reply_rx
        .recv_timeout(REPLY_TIMEOUT)
        .map_err(|_| "WGC worker yanıt vermedi".to_string())?
}

/// Spawns the worker thread and returns the job sender connected to it.
fn spawn_worker_thread() -> Result<Sender<CaptureJob>, String> {
    let (tx, rx) = mpsc::channel::<CaptureJob>();
    thread::Builder::new()
        .name("capture-wgc".into())
        .spawn(move || run_worker(rx))
        .map_err(|error| format!("capture-wgc thread başlatılamadı: {error}"))?;
    Ok(tx)
}

/// Worker loop: keeps a WGC session alive and serves capture jobs sequentially.
fn run_worker(rx: Receiver<CaptureJob>) {
    // Warm the session right away so the first job does not pay startup cost.
    let mut session = match WgcBackend::new().and_then(WgcSession::start) {
        Ok(started) => Some(started),
        Err(error) => {
            eprintln!("WGC ön oturum başlatılamadı: {error}");
            None
        }
    };
    for job in rx {
        let mut result = capture_warm(&mut session);
        if let Some(active) = session.as_ref() {
            if !active.can_hide_border {
                // Old Windows builds would keep the capture border visible
                // while the session sits idle, so only hold it during capture.
                if let Some(used) = session.take() {
                    used.close();
                }
            }
        }
        if result.is_err() {
            // The session may be stale (display change, lock screen, device
            // loss): drop it and try one fresh cold session before giving up.
            if let Some(stale) = session.take() {
                stale.close();
            }
            result = capture_cold(&mut session);
        }
        let _ = job.reply.send(result);
    }
    if let Some(session) = session {
        session.close();
    }
}

/// Captures through the running session, recreating the pool to force a frame.
fn capture_warm(session: &mut Option<WgcSession>) -> Result<RgbaImage, String> {
    let Some(active) = session.as_ref() else {
        return Err("WGC oturumu hazır değil".into());
    };
    // A resolution change invalidates the pool size; rebuild via the cold path.
    if active.checkout_size().is_none() {
        return Err("WGC yakalama boyutu değişti".into());
    }
    let Some(frame) = active.next_fresh_frame() else {
        return Err("WGC sıcak kare zaman aşımı".into());
    };
    let image = frame_to_rgba(&active.backend, &frame);
    let _ = frame.Close();
    image
}

/// Starts a fresh session, waits for its first frame and captures it.
fn capture_cold(session: &mut Option<WgcSession>) -> Result<RgbaImage, String> {
    let backend = WgcBackend::new()?;
    let started = WgcSession::start(backend)?;
    let seen = started.signal.current();
    let captured = wait_for_cold_frame(&started, seen).and_then(|frame| {
        let image = frame_to_rgba(&started.backend, &frame);
        let _ = frame.Close();
        image
    });
    if captured.is_ok() && started.can_hide_border {
        // Only keep a session that delivered a frame and can stay invisible;
        // a broken one is rebuilt on the next request instead of timing out.
        *session = Some(started);
    } else {
        started.close();
    }
    captured
}

/// Waits for the first frame of a freshly started session.
fn wait_for_cold_frame(session: &WgcSession, seen: u64) -> Result<Direct3D11CaptureFrame, String> {
    let deadline = Instant::now() + COLD_FRAME_TIMEOUT;
    loop {
        if let Ok(frame) = session.pool.TryGetNextFrame() {
            return Ok(frame);
        }
        let now = Instant::now();
        if now >= deadline {
            return Err("WGC soğuk kare zaman aşımı".into());
        }
        let wait = (deadline - now).min(Duration::from_millis(50));
        let _ = session.signal.wait_after(seen, wait);
    }
}

/// Copies a captured frame through a staging texture and converts BGRA to RGBA.
fn frame_to_rgba(
    backend: &WgcBackend,
    frame: &Direct3D11CaptureFrame,
) -> Result<RgbaImage, String> {
    let surface = frame
        .Surface()
        .map_err(|error| format!("Direct3D11CaptureFrame::Surface: {error}"))?;
    let access: IDirect3DDxgiInterfaceAccess = surface
        .cast()
        .map_err(|error| format!("IDirect3DDxgiInterfaceAccess: {error}"))?;
    // SAFETY: `access` points at the DXGI surface behind the frame.
    let texture: ID3D11Texture2D = unsafe { access.GetInterface() }
        .map_err(|error| format!("GetInterface(ID3D11Texture2D): {error}"))?;
    // SAFETY: texture is a valid ID3D11Texture2D interface and desc is a
    // properly sized out-struct.
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    unsafe { texture.GetDesc(&mut desc) };
    if desc.Width == 0 || desc.Height == 0 {
        return Err("WGC karesi boş".into());
    }
    if desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM && desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM_SRGB {
        return Err(format!("beklenmeyen WGC kare formatı {}", desc.Format.0));
    }

    let staging_desc = D3D11_TEXTURE2D_DESC {
        Width: desc.Width,
        Height: desc.Height,
        MipLevels: 1,
        ArraySize: 1,
        Format: desc.Format,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_STAGING,
        BindFlags: 0,
        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
        MiscFlags: 0,
    };
    let mut staging: Option<ID3D11Texture2D> = None;
    let mut pixels = vec![0u8; desc.Width as usize * desc.Height as usize * 4];

    // SAFETY: the staging texture matches the frame dimensions and format and
    // every mapped resource is unmapped before leaving the block.
    unsafe {
        backend
            .device
            .CreateTexture2D(&staging_desc, None, Some(&mut staging))
            .map_err(|error| format!("CreateTexture2D(staging): {error}"))?;
        let staging = staging.ok_or("staging texture oluşturulamadı")?;
        let context = backend
            .device
            .GetImmediateContext()
            .map_err(|error| format!("GetImmediateContext: {error}"))?;
        let destination: ID3D11Resource = staging
            .cast()
            .map_err(|error| format!("ID3D11Resource(staging): {error}"))?;
        let source: ID3D11Resource = texture
            .cast()
            .map_err(|error| format!("ID3D11Resource(frame): {error}"))?;
        context.CopyResource(&destination, &source);

        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        context
            .Map(&destination, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
            .map_err(|error| format!("Map(staging): {error}"))?;

        // Staging rows are padded to RowPitch; copy only the visible pixels.
        let row_pitch = mapped.RowPitch as usize;
        let row_bytes = desc.Width as usize * 4;
        let source_bytes = mapped.pData as *const u8;
        for row in 0..desc.Height as usize {
            let source_row =
                std::slice::from_raw_parts(source_bytes.add(row * row_pitch), row_bytes);
            pixels[row * row_bytes..(row + 1) * row_bytes].copy_from_slice(source_row);
        }
        context.Unmap(&destination, 0);
    }

    // WGC hands back BGRA like GDI; the overlay expects opaque RGBA.
    bgra_to_rgba(&mut pixels);
    RgbaImage::from_raw(desc.Width, desc.Height, pixels)
        .ok_or_else(|| "WGC piksel tamponu boyutu uyuşmuyor".into())
}

/// Converts tightly packed BGRA pixels to opaque RGBA in place.
///
/// The vectorised path processes 16 pixels (64 bytes) per iteration; it is
/// several times faster than the scalar loop in unoptimised debug builds,
/// where the full-screen swap would otherwise take longer than the capture.
fn bgra_to_rgba(pixels: &mut [u8]) {
    #[cfg(target_arch = "x86_64")]
    {
        if std::arch::is_x86_feature_detected!("ssse3") {
            // SAFETY: the CPU advertises SSSE3 as checked just above.
            unsafe { bgra_to_rgba_ssse3(pixels) };
            return;
        }
    }
    bgra_to_rgba_scalar(pixels);
}

/// Scalar BGRA to opaque RGBA conversion; also handles the SIMD tail.
fn bgra_to_rgba_scalar(pixels: &mut [u8]) {
    for pixel in pixels.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
        pixel[3] = 255;
    }
}

/// SSSE3 BGRA to opaque RGBA conversion using a byte shuffle.
///
/// The shuffle reorders `B G R A` to `R G B 0` for four pixels at a time and
/// the OR fills every alpha byte with `0xFF`.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "ssse3")]
unsafe fn bgra_to_rgba_ssse3(pixels: &mut [u8]) {
    use std::arch::x86_64::{
        __m128i, _mm_loadu_si128, _mm_or_si128, _mm_set1_epi32, _mm_setr_epi8, _mm_shuffle_epi8,
        _mm_storeu_si128,
    };

    // -1 (0x80 as i8) zeroes a byte in `pshufb`.
    let shuffle = _mm_setr_epi8(2, 1, 0, -1, 6, 5, 4, -1, 10, 9, 8, -1, 14, 13, 12, -1);
    let alpha = _mm_set1_epi32(0xFF00_0000u32 as i32);
    let (chunks, rest) = pixels.as_chunks_mut::<64>();
    for chunk in chunks {
        // SAFETY: chunk is exactly 64 bytes, so both 16-byte unaligned loads
        // and stores stay inside it.
        unsafe {
            for offset in [0usize, 16, 32, 48] {
                let pointer = chunk.as_mut_ptr().add(offset);
                let loaded = _mm_loadu_si128(pointer as *const __m128i);
                let swizzled = _mm_shuffle_epi8(loaded, shuffle);
                _mm_storeu_si128(pointer as *mut __m128i, _mm_or_si128(swizzled, alpha));
            }
        }
    }
    bgra_to_rgba_scalar(rest);
}

#[cfg(test)]
mod tests {
    use super::bgra_to_rgba;

    #[test]
    fn bgra_to_rgba_swaps_red_and_blue_and_forces_alpha() {
        // 37 pixels: covers SIMD blocks plus a partial tail of both kinds.
        let mut bytes = Vec::new();
        for i in 0..37u8 {
            bytes.extend_from_slice(&[i, i.wrapping_add(40), i.wrapping_add(80), i]);
        }
        bgra_to_rgba(&mut bytes);
        for (index, pixel) in bytes.as_chunks::<4>().0.iter().enumerate() {
            let i = index as u8;
            assert_eq!(
                *pixel,
                [i.wrapping_add(80), i.wrapping_add(40), i, 255],
                "pixel {index}"
            );
        }
    }
}
