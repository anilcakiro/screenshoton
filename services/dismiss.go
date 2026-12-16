package services

import (
	"strings"
	"syscall"
	"unsafe"

	"github.com/wailsapp/wails/v3/pkg/application"
)

var (
	procGetForegroundWindow        = user32.NewProc("GetForegroundWindow")
	procGetWindowThreadProcessID   = user32.NewProc("GetWindowThreadProcessId")
	procOpenProcess                = kernel32.NewProc("OpenProcess")
	procQueryFullProcessImageNameW = kernel32.NewProc("QueryFullProcessImageNameW")
	procCloseHandle                = kernel32.NewProc("CloseHandle")
	procKeybdEvent                 = user32.NewProc("keybd_event")
	procSetForegroundWindow        = user32.NewProc("SetForegroundWindow")
	procBringWindowToTop           = user32.NewProc("BringWindowToTop")
	procAttachThreadInput          = user32.NewProc("AttachThreadInput")
	procSetWindowPos               = user32.NewProc("SetWindowPos")
)

const (
	processQueryLimitedInformation = 0x1000
	keyEventFKeyUp                 = 0x0002
	vkEscape                       = 0x1B

	hwndTopmost   = ^uintptr(0) // (HWND)-1
	swpNoSize     = 0x0001
	swpNoMove     = 0x0002
	swpNoActivate = 0x0010
)

// shellSurfaceProcesses are the Windows shell hosts that own the Start menu,
// taskbar search and notification/quick-settings flyouts.
var shellSurfaceProcesses = []string{
	"startmenuexperiencehost.exe",
	"searchhost.exe",
	"shellexperiencehost.exe",
}

func foregroundProcessName() string {
	hwnd, _, _ := procGetForegroundWindow.Call()
	if hwnd == 0 {
		return ""
	}
	var pid uint32
	procGetWindowThreadProcessID.Call(hwnd, uintptr(unsafe.Pointer(&pid)))
	if pid == 0 {
		return ""
	}
	h, _, _ := procOpenProcess.Call(processQueryLimitedInformation, 0, uintptr(pid))
	if h == 0 {
		return ""
	}
	defer procCloseHandle.Call(h)

	buf := make([]uint16, 512)
	size := uint32(len(buf))
	ret, _, _ := procQueryFullProcessImageNameW.Call(
		h, 0, uintptr(unsafe.Pointer(&buf[0])), uintptr(unsafe.Pointer(&size)),
	)
	if ret == 0 {
		return ""
	}
	return strings.ToLower(syscall.UTF16ToString(buf[:size]))
}

func isShellSurfaceForeground() bool {
	name := foregroundProcessName()
	for _, p := range shellSurfaceProcesses {
		if strings.HasSuffix(name, "\\"+p) || name == p {
			return true
		}
	}
	return false
}

// dismissShellSurfaces sends ESC only when a shell flyout (Start menu, search,
// quick settings) currently owns the foreground, so the overlay can take over
// the topmost band. Harmless no-op otherwise.
func dismissShellSurfaces() {
	if !isShellSurfaceForeground() {
		return
	}
	procKeybdEvent.Call(vkEscape, 0, 0, 0)
	procKeybdEvent.Call(vkEscape, 0, keyEventFKeyUp, 0)
}

// forceForeground, overlay'in Windows ön plan kilidi yüzünden
// SetForegroundWindow ile öne geçemediği durumlarda pencereyi öne getirir.
// Aksi halde overlay görünür olur ama klavye odağı önceki uygulamada kalır
// (ESC ve diğer tuşlar overlay'e ulaşmaz).
func forceForeground(hwnd unsafe.Pointer) {
	if hwnd == nil {
		return
	}
	w := uintptr(hwnd)
	// Pencereyi oluşturan (ve mesaj döngüsü olan) ana thread üzerinde çalış.
	application.InvokeSync(func() {
		procSetForegroundWindow.Call(w)
		procBringWindowToTop.Call(w)

		fg, _, _ := procGetForegroundWindow.Call()
		if fg == 0 || fg == w {
			return
		}

		fgThread, _, _ := procGetWindowThreadProcessID.Call(fg, 0)
		curThread, _, _ := procGetThreadID.Call()
		if fgThread == 0 || fgThread == curThread {
			return
		}

		procAttachThreadInput.Call(curThread, fgThread, 1)
		procSetForegroundWindow.Call(w)
		procBringWindowToTop.Call(w)
		procAttachThreadInput.Call(curThread, fgThread, 0)
	})
}

// keepOverlayOnTop, overlay'i topmost bandının en üstüne taşır. Windows
// bildirim balonları veya kabuk yüzeyleri öne geçtiğinde overlay'in üstte
// kalmasını sağlar. Pencereyi oluşturan ana thread üzerinde çalışır.
func keepOverlayOnTop(hwnd unsafe.Pointer) {
	if hwnd == nil {
		return
	}
	w := uintptr(hwnd)
	application.InvokeSync(func() {
		procSetWindowPos.Call(w, hwndTopmost, 0, 0, 0, 0, swpNoMove|swpNoSize|swpNoActivate)
	})
}
