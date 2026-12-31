//! Pure image helpers: PNG encoding/decoding, data URLs, cropping and thumbnails.
//!
//! Pixel buffers are `image::RgbaImage` (row-major RGBA8). The operations here are
//! deterministic and covered by unit tests at the bottom of the file.

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use image::codecs::png::PngEncoder;
use image::{ExtendedColorType, ImageEncoder, ImageFormat, RgbaImage};

use crate::error::AppError;

/// Width of history thumbnails in pixels.
pub const THUMB_WIDTH: u32 = 320;

/// Encodes an RGBA image as lossless PNG bytes.
pub fn encode_png(img: &RgbaImage) -> Result<Vec<u8>, AppError> {
    let mut out = Vec::new();
    PngEncoder::new(&mut out)
        .write_image(
            img.as_raw(),
            img.width(),
            img.height(),
            ExtendedColorType::Rgba8,
        )
        .map_err(|error| AppError::msg(format!("PNG kodlanamadı: {error}")))?;
    Ok(out)
}

/// Decodes PNG bytes into an RGBA image.
pub fn decode_png(bytes: &[u8]) -> Result<RgbaImage, AppError> {
    image::load_from_memory_with_format(bytes, ImageFormat::Png)
        .map(|decoded| decoded.to_rgba8())
        .map_err(|error| AppError::msg(format!("png decode: {error}")))
}

/// Packs an RGBA image into the binary frame sent to the overlay canvas.
///
/// Layout: width and height as little-endian `u32` (8 bytes), followed by
/// row-major RGBA bytes. The overlay paints this straight into an `ImageData`,
/// so no PNG encode or base64 round-trip sits on the capture-to-show path.
pub fn encode_raw_frame(img: &RgbaImage) -> Vec<u8> {
    let raw = img.as_raw();
    let mut out = Vec::with_capacity(8 + raw.len());
    out.extend_from_slice(&img.width().to_le_bytes());
    out.extend_from_slice(&img.height().to_le_bytes());
    out.extend_from_slice(raw);
    out
}

/// Builds an `<img src>`-ready PNG data URL.
pub fn encode_png_data_url(img: &RgbaImage) -> Result<String, AppError> {
    Ok(format!(
        "data:image/png;base64,{}",
        STANDARD.encode(encode_png(img)?)
    ))
}

/// Decodes a base64 PNG string, accepting an optional `data:image/png;base64,` prefix.
pub fn decode_png_data_url(data: &str) -> Result<RgbaImage, AppError> {
    // The overlay sends `canvas.toDataURL()` output; tolerate both prefixed and raw base64.
    let payload = if data.starts_with("data:") {
        match data.find(',') {
            Some(comma) => &data[comma + 1..],
            None => data,
        }
    } else {
        data
    };
    let raw = STANDARD
        .decode(payload)
        .map_err(|error| AppError::msg(format!("base64 decode: {error}")))?;
    decode_png(&raw)
}

/// Crops `[x, x+w) × [y, y+h)` out of `img`, clamping the rectangle to the image.
///
/// Matches the Go implementation: negative offsets clamp to 0, overshooting sizes
/// shrink to the image edge and a fully outside or negative size yields
/// [`AppError::EmptyRegion`].
pub fn crop_rgba(img: &RgbaImage, x: i64, y: i64, w: i64, h: i64) -> Result<RgbaImage, AppError> {
    let image_w = img.width() as i64;
    let image_h = img.height() as i64;
    let x = x.clamp(0, image_w);
    let y = y.clamp(0, image_h);
    let w = w.min(image_w - x);
    let h = h.min(image_h - y);
    if w <= 0 || h <= 0 {
        return Err(AppError::EmptyRegion);
    }

    let (w, h) = (w as u32, h as u32);
    let row_bytes = w as usize * 4;
    let src = img.as_raw();
    let mut out = Vec::with_capacity(row_bytes * h as usize);
    for row in 0..h {
        let start = (((y as u32 + row) * img.width() + x as u32) * 4) as usize;
        out.extend_from_slice(&src[start..start + row_bytes]);
    }
    RgbaImage::from_raw(w, h, out)
        .ok_or_else(|| AppError::msg("görüntü arabelleği boyutu uyuşmuyor"))
}

/// Computes thumbnail dimensions: width 320, proportional height rounded to nearest (min 1).
pub fn thumbnail_size(width: u32, height: u32) -> (u32, u32) {
    let target_h = (height as f64 * THUMB_WIDTH as f64 / width.max(1) as f64 + 0.5) as u32;
    (THUMB_WIDTH, target_h.max(1))
}

/// Downscales `src` to `dw × dh` with nearest-neighbour sampling.
///
/// The sampler mirrors the Go `scaleRGBAFast`: `sx = x * sw / dw`, `sy = y * sh / dh`
/// using integer arithmetic, which keeps the tiny thumbnails crisp and cheap.
pub fn scale_nearest(src: &RgbaImage, dw: u32, dh: u32) -> RgbaImage {
    let sw = src.width().max(1);
    let sh = src.height().max(1);
    let src_pixels = src.as_raw();
    let mut out = vec![0u8; dw as usize * dh as usize * 4];
    for y in 0..dh {
        let sy = (y as u64 * sh as u64 / dh as u64) as u32;
        for x in 0..dw {
            let sx = (x as u64 * sw as u64 / dw as u64) as u32;
            let si = ((sy * sw + sx) * 4) as usize;
            let di = ((y * dw + x) * 4) as usize;
            out[di..di + 4].copy_from_slice(&src_pixels[si..si + 4]);
        }
    }
    RgbaImage::from_raw(dw, dh, out).expect("thumbnail buffer matches its dimensions")
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    /// Builds a small RGBA image whose pixel at `(x, y)` encodes its coordinates.
    fn sample_image(w: u32, h: u32) -> RgbaImage {
        let mut img = RgbaImage::new(w, h);
        for y in 0..h {
            for x in 0..w {
                img.put_pixel(x, y, Rgba([x as u8, y as u8, 200, 255]));
            }
        }
        img
    }

    #[test]
    fn png_roundtrip_keeps_pixels() {
        let img = sample_image(7, 5);
        let decoded = decode_png(&encode_png(&img).unwrap()).unwrap();
        assert_eq!(decoded, img);
    }

    #[test]
    fn raw_frame_starts_with_dimensions_then_rgba_bytes() {
        let img = sample_image(3, 2);
        let frame = encode_raw_frame(&img);
        assert_eq!(&frame[..4], &3u32.to_le_bytes());
        assert_eq!(&frame[4..8], &2u32.to_le_bytes());
        assert_eq!(&frame[8..], img.as_raw().as_slice());
    }

    #[test]
    fn data_url_roundtrip_accepts_prefix_and_raw_base64() {
        let img = sample_image(3, 2);
        let url = encode_png_data_url(&img).unwrap();
        assert!(url.starts_with("data:image/png;base64,"));
        assert_eq!(decode_png_data_url(&url).unwrap(), img);

        let raw = STANDARD.encode(encode_png(&img).unwrap());
        assert_eq!(&decode_png_data_url(&raw).unwrap(), &img);
    }

    #[test]
    fn crop_clamps_and_copies_the_requested_region() {
        let img = sample_image(10, 8);
        let crop = crop_rgba(&img, 2, 3, 4, 5).unwrap();
        assert_eq!((crop.width(), crop.height()), (4, 5));
        for y in 0..5 {
            for x in 0..4 {
                assert_eq!(crop.get_pixel(x, y), img.get_pixel(2 + x, 3 + y));
            }
        }

        // Oversized rectangles shrink to the image edge.
        let edge = crop_rgba(&img, 8, 6, 100, 100).unwrap();
        assert_eq!((edge.width(), edge.height()), (2, 2));
        // Negative origin clamps to zero.
        let shifted = crop_rgba(&img, -5, -5, 3, 3).unwrap();
        assert_eq!((shifted.width(), shifted.height()), (3, 3));
        assert_eq!(shifted.get_pixel(0, 0), img.get_pixel(0, 0));
    }

    #[test]
    fn crop_outside_image_is_empty_region() {
        let img = sample_image(4, 4);
        assert!(matches!(
            crop_rgba(&img, 4, 0, 2, 2),
            Err(AppError::EmptyRegion)
        ));
        assert!(matches!(
            crop_rgba(&img, 0, 4, 2, 2),
            Err(AppError::EmptyRegion)
        ));
        assert!(matches!(
            crop_rgba(&img, 0, 0, 0, 2),
            Err(AppError::EmptyRegion)
        ));
        assert!(matches!(
            crop_rgba(&img, 0, 0, 2, -3),
            Err(AppError::EmptyRegion)
        ));
    }

    #[test]
    fn thumbnail_size_rounds_height() {
        assert_eq!(thumbnail_size(1280, 720), (320, 180));
        assert_eq!(thumbnail_size(1920, 1080), (320, 180));
        assert_eq!(thumbnail_size(1000, 1), (320, 1));
        assert_eq!(thumbnail_size(2000, 3), (320, 1));
    }

    #[test]
    fn nearest_scaling_picks_matching_source_pixels() {
        let src = sample_image(6, 4);
        let thumb = scale_nearest(&src, 3, 2);
        assert_eq!(thumb.get_pixel(0, 0), src.get_pixel(0, 0));
        assert_eq!(thumb.get_pixel(1, 0), src.get_pixel(2, 0));
        assert_eq!(thumb.get_pixel(2, 0), src.get_pixel(4, 0));
        assert_eq!(thumb.get_pixel(1, 1), src.get_pixel(2, 2));
    }
}
