//! Per-pixel alpha for the native menu. The source is an in-memory glyph
//! mask. No screen DC, wallpaper sample, background fill or animation timer.
use super::{MENU, View, header_height};
use std::mem::size_of;
use windows::{
    Win32::{
        Foundation::*, Graphics::Gdi::*, System::SystemInformation::GetLocalTime,
        UI::WindowsAndMessaging::*,
    },
    core::w,
};

struct Buffer {
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u32,
}
impl Drop for Buffer {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            let _ = DeleteObject(self.bmp.into());
            let _ = DeleteDC(self.dc);
        }
    }
}
impl Buffer {
    fn new(size: SIZE) -> Option<Self> {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size.cx,
                biHeight: -size.cy,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        unsafe {
            let dc = CreateCompatibleDC(None);
            if dc.0.is_null() {
                return None;
            }
            let mut data = std::ptr::null_mut();
            let Ok(bmp) = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut data, None, 0)
            else {
                let _ = DeleteDC(dc);
                return None;
            };
            let old = SelectObject(dc, bmp.into());
            let buffer = Self {
                dc,
                bmp,
                old,
                bits: data.cast(),
            };
            if data.is_null() || old.0.is_null() {
                return None;
            }
            buffer
                .bits
                .write_bytes(0, size.cx as usize * size.cy as usize);
            SetBkMode(dc, TRANSPARENT);
            SetTextColor(dc, COLORREF(0xffffff));
            Some(buffer)
        }
    }
}

fn text(dc: HDC, content: &str, mut r: RECT, alignment: DRAW_TEXT_FORMAT) {
    let mut wide = content.encode_utf16().collect::<Vec<_>>();
    unsafe {
        DrawTextW(
            dc,
            &mut wide,
            &mut r,
            DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS | alignment,
        );
    }
}

fn draw_mask(dc: HDC, view: &View, size: SIZE) {
    let px = |n: i32| ((i64::from(n) * i64::from(view.screen.dpi) + 48) / 96) as i32;
    let width = size.cx;
    let rect = |left, right| RECT {
        left,
        top: 0,
        right,
        bottom: size.cy,
    };
    unsafe {
        // Grayscale AA on a black mask avoids subpixel RGB fringe over video.
        let font = |face, weight| {
            CreateFontW(
                -px(13),
                0,
                0,
                0,
                weight,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                ANTIALIASED_QUALITY,
                0,
                face,
            )
        };
        let normal = font(w!("Microsoft YaHei UI"), 560);
        let icons = font(w!("Segoe Fluent Icons"), 400);
        let old = SelectObject(dc, normal.into());
        let name = if width >= px(269) {
            format!("Aether  台前调度 · {}组", view.count)
        } else {
            "Aether".to_owned()
        };
        text(dc, &name, rect(px(36), px(192).min(width)), DT_LEFT);
        if width >= px(680) {
            for ((start, end, label, _), glyph) in MENU
                .iter()
                .zip(["\u{e721}", "\u{e8a7}", "\u{e713}", "\u{e769}"])
            {
                let left = width - px(*start);
                let right = width - px(*end);
                let mut measured = SIZE::default();
                let wide = label.encode_utf16().collect::<Vec<_>>();
                let _ = GetTextExtentPoint32W(dc, &wide, &mut measured);
                let gap = px(18);
                if measured.cx + gap + px(3) <= right - left {
                    let x = left + (right - left - measured.cx - gap) / 2;
                    SelectObject(dc, icons.into());
                    text(dc, glyph, rect(x, x + px(15)), DT_CENTER);
                    SelectObject(dc, normal.into());
                    text(dc, label, rect(x + gap, right), DT_LEFT);
                } else {
                    text(dc, label, rect(left, right), DT_CENTER);
                }
            }
        }
        if width > px(366) {
            let t = GetLocalTime();
            let date = format!(
                "{}月{}日  {:02}:{:02}",
                t.wMonth, t.wDay, t.wHour, t.wMinute
            );
            text(dc, &date, rect(width - px(143), width - px(15)), DT_RIGHT);
        }
        SelectObject(dc, old);
        let _ = DeleteObject(normal.into());
        let _ = DeleteObject(icons.into());
        let _ = GdiFlush();
    }
}

// A small vector chevron with an inset spark, matching the Aether mark.
fn mark(x: f32, y: f32, scale: f32) -> u8 {
    let dx = (x - 22.).abs();
    let slope = (dx - 0.53 * (y - 10.)).abs() * 0.883;
    let strokes = (slope - 1.49).max(9. - y).max(y - 24.);
    let spark = dx.sqrt() + (y - 20.4).abs().sqrt() - 1.58;
    ((0.5 - strokes.min(spark) * scale).clamp(0., 1.) * 255.) as u8
}

// Premultiplied BGRA: white ink over a soft charcoal shadow and an optional
// translucent white hover pill. Keep alpha zero outside the controls.
fn combine(ink: u32, shadow: u32, base: u32) -> u32 {
    let rest = ((255 - ink) * (255 - shadow) + 127) / 255;
    let glow = (rest * base + 127) / 255;
    let alpha = 255 - rest + glow;
    (alpha << 24) | ((ink + glow) * 0x010101)
}
fn shade(bits: &mut [u32], size: SIZE, dpi: u32, hover: i32) {
    let w = size.cx as usize;
    let h = size.cy as usize;
    let scale = dpi.max(1) as f32 / 96.;
    let limit = size.cx as f32 / scale;
    let right = if limit >= 680. { 444. } else { 0. };
    let pill = match hover {
        0 => Some((6., 190.)),
        1..=4 if right > 0. => {
            let (a, b, _, _) = MENU[hover as usize - 1];
            Some((limit - a as f32 + 1., limit - b as f32 - 1.))
        }
        _ => None,
    };
    // Work only on the thin title surface. Blur the glyph mask in two
    // separable passes and offset the shadow down by one logical pixel.
    let radius = scale.round().clamp(1., 5.) as usize;
    let side = radius * 2 + 1;
    let mut soft = vec![0u16; w * h];
    for (y, row) in bits.chunks_exact_mut(w).enumerate() {
        let py = (y as f32 + 0.5) / scale;
        for (x, p) in row
            .iter_mut()
            .take(((32. * scale).ceil() as usize).min(w))
            .enumerate()
        {
            let alpha = mark((x as f32 + 0.5) / scale, py, scale);
            *p = u32::from(alpha);
        }
        let mut sum: u16 = row.iter().take(radius).map(|v| (v & 255) as u16).sum();
        for x in 0..w {
            if x + radius < w {
                sum += (row[x + radius] & 255) as u16;
            }
            if x > radius {
                sum -= (row[x - radius - 1] & 255) as u16;
            }
            soft[y * w + x] = sum;
        }
    }
    // For each output row the shadow footprint is [y-2r,y].
    let mut vertical = vec![0u16; w];
    for (y, row) in bits.chunks_exact_mut(w).enumerate() {
        let py = (y as f32 + 0.5) / scale;
        for (x, p) in row.iter_mut().enumerate() {
            vertical[x] += soft[y * w + x];
            if y >= side {
                vertical[x] -= soft[(y - side) * w + x];
            }
            let ink = *p & 255;
            let shadow = (u32::from(vertical[x]) * 192 / (side * side) as u32 / 255).min(192);
            let px = (x as f32 + 0.5) / scale;
            // A zero-alpha pixel in a layered window is click-through.
            // Only actual button interiors need a one-step input backstop.
            let mut base =
                u32::from(px < 195. || (right > 0. && px >= limit - right && px < limit - 146.));
            if let Some((left, right)) = pill
                && px >= left
                && px <= right
            {
                let radius = 8.;
                let dx = (left + radius - px).max(px - right + radius).max(0.);
                let dy = ((py - 17.).abs() - 5.).max(0.);
                let coverage = ((radius - (dx * dx + dy * dy).sqrt()) * scale + 0.5).clamp(0., 1.);
                base = base.max((coverage * 55.) as u32);
            }
            *p = combine(ink, shadow, base);
        }
    }
}
pub(super) fn composite(h: HWND, view: &View, hover: i32) -> bool {
    let rect = &view.screen.bounds;
    let size = SIZE {
        cx: rect.w,
        cy: header_height(view.screen.dpi).min(rect.h),
    };
    if size.cx < 1 || size.cy < 1 || i64::from(size.cx) * i64::from(size.cy) > 8_388_608 {
        return false;
    }
    let Some(buffer) = Buffer::new(size) else {
        return false;
    };
    draw_mask(buffer.dc, view, size);
    let blend = BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        BlendFlags: 0,
        SourceConstantAlpha: 255,
        AlphaFormat: AC_SRC_ALPHA as u8,
    };
    let location = POINT {
        x: rect.x,
        y: rect.y,
    };
    let origin = POINT::default();
    unsafe {
        // The selected 32-bit top-down DIB is tightly packed. GDI has been
        // flushed; the mutable borrow ends before the next GDI operation.
        shade(
            std::slice::from_raw_parts_mut(buffer.bits, size.cx as usize * size.cy as usize),
            size,
            view.screen.dpi,
            hover,
        );
        UpdateLayeredWindow(
            h,
            None,
            Some(&location),
            Some(&size),
            Some(buffer.dc),
            Some(&origin),
            COLORREF(0),
            Some(&blend),
            ULW_ALPHA,
        )
        .is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rasterize_menu_at_175_percent() {
        let size = SIZE { cx: 2560, cy: 60 };
        let view = View {
            screen: crate::model::Screen {
                dpi: 168,
                bounds: crate::model::Rect {
                    x: 0,
                    y: 0,
                    w: size.cx,
                    h: size.cy,
                },
                ..Default::default()
            },
            count: 7,
            dark: false,
            behind: 0,
            dock: 0,
        };
        for (hover, filename) in [(-1, "header.png"), (0, "header-hover.png")] {
            let buffer = Buffer::new(size).unwrap();
            draw_mask(buffer.dc, &view, size);
            let pixels = unsafe { std::slice::from_raw_parts_mut(buffer.bits, 2560 * 60) };
            shade(pixels, size, 168, hover);
            assert!(
                pixels
                    .as_chunks::<2560>()
                    .0
                    .iter()
                    .all(|row| row[450..1740].iter().all(|v| *v == 0))
            );
            assert!(pixels.iter().filter(|p| **p >> 24 > 220).count() > 1000);
            if let Some(root) = std::env::var_os("AETHER_MENU_SAMPLE") {
                let mut data = Vec::with_capacity(pixels.len() * 4);
                for value in pixels {
                    let a = *value >> 24;
                    let ink = ((*value & 255) * 255 / a.max(1)) as u8;
                    data.extend_from_slice(&[ink, ink, ink, a as u8]);
                }
                let f =
                    std::fs::File::create_new(std::path::Path::new(&root).join(filename)).unwrap();
                let mut encoder = png::Encoder::new(f, 2560, 60);
                encoder.set_color(png::ColorType::Rgba);
                encoder.set_depth(png::BitDepth::Eight);
                encoder
                    .write_header()
                    .unwrap()
                    .write_image_data(&data)
                    .unwrap();
            }
        }
    }
    #[test]
    fn toolbar_preserves_clear_space_and_hit_regions() {
        let size = SIZE { cx: 1000, cy: 34 };
        let mut plain = vec![0; 34_000];
        shade(&mut plain, size, 96, -1);
        assert_eq!(plain[17_450], 0);
        assert_eq!(plain[17_600] >> 24, 1);
        assert!(plain[15_000..16_000].iter().any(|n| *n >> 24 == 255));
        let mut hover = vec![0; 34_000];
        shade(&mut hover, size, 96, 1);
        assert_eq!(hover[17_450], 0);
        assert_eq!(hover[17_600] >> 24, 55);
        assert_eq!(hover[17_710] >> 24, 1);
        assert_ne!(plain, hover);
    }
    #[test]
    fn premultiplied_is_valid_on_white_and_dark_backgrounds() {
        for ink in [0, 1, 53, 134, 255] {
            for shadow in [0, 128, 192] {
                for fill in [0, 1, 55] {
                    let v = combine(ink, shadow, fill);
                    assert!((v & 255) <= v >> 24);
                    assert_eq!((v >> 8) & 255, v & 255);
                }
            }
        }
        assert_eq!(combine(0, 0, 0), 0);
        assert_eq!(combine(255, 180, 55), 0xffffffff);
    }
}
