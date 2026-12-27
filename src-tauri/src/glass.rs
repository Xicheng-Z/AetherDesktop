//! Optional static frost. GDI scales straight into a tiny DIB, never a full
//! screen image. Only the low-pass filtered colour field enters the WebView.
use crate::model::Rect;
use base64::{Engine, engine::general_purpose::STANDARD};
use windows::Win32::Graphics::Gdi::*;

fn blur(src: &[[u8; 4]], w: usize, h: usize) -> Vec<u8> {
    let mut out = vec![0; w * h * 3];
    for y in 0..h {
        for x in 0..w {
            let mut channels = [0u32; 3];
            for (i, wi) in [1, 4, 6, 4, 1].iter().enumerate() {
                let sy = (y + i).saturating_sub(2).min(h - 1);
                for (j, wj) in [1, 4, 6, 4, 1].iter().enumerate() {
                    let sx = (x + j).saturating_sub(2).min(w - 1);
                    for k in 0..3 {
                        channels[k] += src[sy * w + sx][2 - k] as u32 * wi * wj;
                    }
                }
            }
            for k in 0..3 {
                out[(y * w + x) * 3 + k] = (channels[k] / 256) as u8
            }
        }
    }
    out
}
pub fn frost(r: &Rect) -> Option<String> {
    if r.w < 80 || r.h < 25 {
        return None;
    }
    let (w, h) = ((r.w / 48).clamp(4, 36), (r.h / 48).clamp(3, 24));
    let filtered = unsafe {
        let screen = GetDC(None);
        if screen.is_invalid() {
            return None;
        }
        let dc = CreateCompatibleDC(Some(screen));
        let mut pixels = std::ptr::null_mut();
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as _,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut result = None;
        if let Ok(bmp) = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut pixels, None, 0) {
            let old = SelectObject(dc, bmp.into());
            SetStretchBltMode(dc, HALFTONE);
            let _ = SetBrushOrgEx(dc, 0, 0, None);
            if !pixels.is_null()
                && !old.is_invalid()
                && StretchBlt(dc, 0, 0, w, h, Some(screen), r.x, r.y, r.w, r.h, SRCCOPY).as_bool()
                && GdiFlush().as_bool()
            {
                let src = std::slice::from_raw_parts(pixels as *const [u8; 4], (w * h) as _);
                result = Some(blur(src, w as _, h as _));
            }
            SelectObject(dc, old);
            let _ = DeleteObject(bmp.into());
        }
        let _ = DeleteDC(dc);
        ReleaseDC(None, screen);
        result?
    };
    let mut data = vec![];
    {
        let mut enc = png::Encoder::new(&mut data, w as u32, h as u32);
        enc.set_color(png::ColorType::Rgb);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header().ok()?.write_image_data(&filtered).ok()?;
    }
    Some(format!("data:image/png;base64,{}", STANDARD.encode(data)))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn spread_edge() {
        let mut image = vec![[0, 0, 0, 0]; 16];
        image[8..].fill([255, 255, 255, 0]);
        let blurred = blur(&image, 16, 1);
        assert_eq!(blurred[0], 0);
        assert!(blurred[21] > 0 && blurred[21] < 128);
        assert_eq!(blurred[45], 255)
    }
}
