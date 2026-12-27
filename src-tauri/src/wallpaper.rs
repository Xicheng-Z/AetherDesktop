//! Original procedural backdrop for Aether's own windows. No wallpaper,
//! capture, file, or network APIs. Every pane shares one screen-space image.
use crate::model::Rect;
use std::{
    mem::size_of,
    sync::{Arc, Mutex},
};
use windows::Win32::{
    Foundation::{COLORREF, RECT},
    Graphics::Gdi::*,
};

const WIDTH: usize = 1152;
const HEIGHT: usize = 720;
type Pixels = Arc<Vec<u32>>;
static CACHE: Mutex<Option<(bool, Pixels)>> = Mutex::new(None);

// Uniform cubic splines, including one tangent control point at each end.
// Some ridges deliberately run out of frame. The nearer ones cross and
// partially obscure the more distant ones, like folds of translucent silk.
const RIDGES: [[f32; 11]; 6] = [
    [
        0.23, 0.16, 0.131, 0.185, 0.263, 0.257, 0.15, 0.028, -0.046, -0.057, -0.06,
    ],
    [
        0.105, 0.198, 0.294, 0.392, 0.442, 0.391, 0.253, 0.172, 0.153, 0.194, 0.28,
    ],
    [
        0.14, 0.262, 0.303, 0.377, 0.512, 0.615, 0.58, 0.366, 0.26, 0.207, 0.19,
    ],
    [
        0.99, 0.82, 0.676, 0.558, 0.516, 0.47, 0.397, 0.306, 0.214, 0.125, 0.074,
    ],
    [
        1.45, 1.09, 0.82, 0.694, 0.674, 0.72, 0.699, 0.58, 0.409, 0.304, 0.23,
    ],
    [
        0.76, 0.665, 0.64, 0.717, 0.846, 0.988, 1.02, 0.946, 0.843, 0.70, 0.63,
    ],
];
const LIGHT: [[u32; 5]; 6] = [
    [0x7169da, 0x5343b5, 0x433e86, 0x1c5282, 0x2683a1],
    [0x4c40ac, 0x8367d8, 0x9cb2fa, 0x5edef6, 0x34ddb8],
    [0xcb79be, 0x9953ed, 0x5543de, 0x5552b9, 0x25d1ee],
    [0x283889, 0x967eff, 0x6298ff, 0x39bdea, 0xabfafb],
    [0x473586, 0x6265ef, 0x4840b2, 0x318de4, 0x36bdc7],
    [0x4784d7, 0x363198, 0x281453, 0x137da0, 0x2ad7c8],
];
const SHADOW: [[u32; 5]; 6] = [
    [0x281854, 0x362647, 0x1c1c6e, 0x233274, 0x071e46],
    [0x322079, 0x2a1b74, 0x22206a, 0x062350, 0x063048],
    [0x461452, 0x251051, 0x101452, 0x161843, 0x051439],
    [0x241049, 0x16154b, 0x121a56, 0x0c2253, 0x095570],
    [0x161542, 0x14103d, 0x0a1542, 0x0a2749, 0x0d4859],
    [0x151541, 0x110c31, 0x0e0f35, 0x091433, 0x091c36],
];

#[derive(Clone, Copy)]
struct Rgb(f32, f32, f32);
impl Rgb {
    fn hex(v: u32) -> Self {
        Self((v >> 16) as f32, ((v >> 8) & 255) as f32, (v & 255) as f32)
    }
    fn mix(self, b: Self, t: f32) -> Self {
        Self(
            self.0 + (b.0 - self.0) * t,
            self.1 + (b.1 - self.1) * t,
            self.2 + (b.2 - self.2) * t,
        )
    }
    fn glow(self, b: Self, t: f32) -> Self {
        Self(self.0 + b.0 * t, self.1 + b.1 * t, self.2 + b.2 * t)
    }
    fn pack(self, index: u32) -> u32 {
        // Small, static triangular dither. Use the global texel index so a
        // repaint, thread count change, or pane boundary cannot move the grain.
        let n = index.wrapping_mul(0x9e3779b9);
        let z = (n ^ (n >> 16)).wrapping_mul(0x85ebca6b);
        let jitter = 0.5 + ((z >> 24) as f32 - ((z >> 8) & 255) as f32) * 0.009;
        let byte = |v: f32| (v + jitter) as u8 as u32;
        0xff000000 | (byte(self.0) << 16) | (byte(self.1) << 8) | byte(self.2)
    }
}
fn smooth(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    t * t * (3. - 2. * t)
}
fn bell(x: f32) -> f32 {
    1. / (1. + x * x)
}
fn peak(x: f32) -> f32 {
    let v = bell(x);
    v * v
}

struct Fold {
    edge: f32,
    normal: f32,
    width_inv: f32,
    stripe: f32,
    shine: f32,
    lit: Rgb,
    dim: Rgb,
}
impl Fold {
    fn at(x: f32, i: usize) -> Self {
        // Precompute derivative, lighting and palette once per column.
        let k = (x * 8.) as usize;
        let t = x * 8. - k as f32;
        let y = &RIDGES[i];
        let (a, b, c, d) = (y[k], y[k + 1], y[k + 2], y[k + 3]);
        let q = c - a;
        let r = 2. * a - 5. * b + 4. * c - d;
        let s = 3. * (b - c) + d - a;
        let slope = 4. * (q + t * (2. * r + 3. * s * t)) * HEIGHT as f32 / WIDTH as f32;
        let palette = |colors: &[u32; 5]| {
            let j = (x * 4.) as usize;
            Rgb::hex(colors[j]).mix(Rgb::hex(colors[j + 1]), smooth(x * 4. - j as f32))
        };
        let phase = i as f32;
        Self {
            edge: b + 0.5 * t * (q + t * (r + s * t)),
            normal: 1. / (1. + slope * slope).sqrt(),
            width_inv: 1. / (0.18 + 0.114 * (7.7 * x + 2.6 * phase + 0.45).sin()),
            stripe: 0.58 + 0.49 * (7.2 * x + 1.63 * phase).sin(),
            shine: 0.20 + 0.55 * smooth(0.5 + 0.5 * (8. * x + 1.8 * phase).cos()),
            lit: palette(&LIGHT[i]),
            dim: palette(&SHADOW[i]),
        }
    }
    fn surface(&self, d: f32) -> Rgb {
        let t = d * self.width_inv;
        let f = t - self.stripe;
        let fresnel = 0.37 * peak(t * 0.86)
            + 0.36 * peak(t * 3.2)
            + 0.16 * peak((t - 0.21) * 2.15)
            + 0.16 * peak(f * 3.4);
        self.dim
            .mix(self.lit, fresnel)
            .glow(
                self.lit,
                0.06 * peak((t - 0.44) * 7.) * self.shine + 0.11 * peak(t * 14.),
            )
            .glow(Rgb(95., 116., 141.), 0.34 * self.shine * bell(f * 12.))
            .mix(
                self.dim,
                0.38 * smooth(24. * (f - 0.075)) * peak((f - 0.22) * 2.),
            )
            .mix(
                Rgb(223., 238., 255.),
                self.shine * (0.49 * peak(d / 0.0018) + 0.25 * peak(t * 8.)),
            )
    }
}
fn build(dark: bool) -> Vec<u32> {
    const AA: f32 = 0.72 / HEIGHT as f32;
    let mut pixels = vec![0; WIDTH * HEIGHT];
    // Work in vertical strips so the expensive terms are reused along y.
    // Skip fully occluded folds, keeping the antialiased silhouette intact.
    let mut seed = Vec::with_capacity(WIDTH);
    for col in 0..WIDTH {
        let x = (col as f32 + 0.5) / WIDTH as f32;
        let folds: [Fold; 6] = std::array::from_fn(|i| Fold::at(x, i));
        let sky = Rgb::hex(0x14123e).mix(Rgb::hex(0x081838), x);
        let west = peak((x - 0.16) * 3.5);
        let east = peak((x - 0.93) * 3.);
        let light = bell((x - 0.44) * 2.5);
        let exposure = 0.68 + 0.39 * bell((x - 0.57) * 2.5);
        seed.push((folds, sky, west, east, light, exposure));
    }
    let paint_rows = |start: usize, rows: &mut [u32]| {
        for (offset, row) in rows.as_chunks_mut::<WIDTH>().0.iter_mut().enumerate() {
            let y = (start as f32 + offset as f32 + 0.5) / HEIGHT as f32;
            let pink = peak((y - 0.1) * 4.);
            let jade = peak((y - 0.2) * 3.4);
            for (x, pixel) in row.iter_mut().enumerate() {
                let (folds, sky, west, east, light, exposure) = &seed[x];
                let base = folds.iter().rposition(|f| (y - f.edge) * f.normal >= AA);
                let (mut color, first) = if let Some(i) = base {
                    let f = &folds[i];
                    (f.surface((y - f.edge) * f.normal), i + 1)
                } else {
                    (
                        sky.glow(Rgb(55., 29., 91.), pink * west)
                            .glow(Rgb(27., 90., 104.), jade * east),
                        0,
                    )
                };
                for f in &folds[first..] {
                    let d = (y - f.edge) * f.normal;
                    if d < -0.51 {
                        continue;
                    }
                    color = color
                        .glow(f.lit, 0.32 * peak(d / 0.13) * f.shine)
                        .mix(f.dim, 0.52 * peak(d / 0.046) * (1. - f.shine));
                    if d > -AA {
                        color = color.mix(f.surface(d.max(0.)), smooth(0.5 + d / (2. * AA)));
                    }
                }
                let toned = if dark {
                    Rgb(0., 0., 0.).mix(color, *exposure)
                } else {
                    color
                        .mix(Rgb(228., 235., 255.), 0.64 - 0.32 * y)
                        .glow(Rgb(27., 31., 38.), *light)
                };
                *pixel = toned.pack(((start + offset) * WIDTH + x) as u32);
            }
        }
    };
    // No persistent pool. A cold theme can be prepared off the UI thread.
    let workers = std::thread::available_parallelism().map_or(1, |n| n.get().min(4));
    let height = HEIGHT.div_ceil(workers);
    std::thread::scope(|scope| {
        for (i, rows) in pixels.chunks_mut(WIDTH * height).enumerate() {
            scope.spawn(move || paint_rows(i * height, rows));
        }
    });
    pixels
}

pub fn release() {
    *CACHE.lock().unwrap_or_else(|e| e.into_inner()) = None;
}
/// Optional warm-up from a worker before creating the first backing window.
/// Only one theme (3.16 MiB) is cached. Painters borrow it without copying.
pub fn prepare(dark: bool) -> Pixels {
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((key, image)) = &*cache
        && *key == dark
    {
        return Arc::clone(image);
    }
    let image = Arc::new(build(dark));
    *cache = Some((dark, Arc::clone(&image)));
    image
}

/// Render the exact screen-space slice into a pane whose client origin is
/// region.x,region.y in physical desktop coordinates, including negative ones.
pub fn paint(dc: HDC, screen: &Rect, region: &Rect, dark: bool) {
    if dc.0.is_null() || region.w <= 0 || region.h <= 0 {
        return;
    }
    let pixels = prepare(dark);
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: WIDTH as i32,
            biHeight: -(HEIGHT as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let dx = screen.x.saturating_sub(region.x);
    let dy = screen.y.saturating_sub(region.y);
    let bounds = RECT {
        left: 0,
        top: 0,
        right: region.w,
        bottom: region.h,
    };
    unsafe {
        let fill = || {
            let color = COLORREF(if dark { 0x36180a } else { 0xffe4cf });
            let brush = CreateSolidBrush(color);
            FillRect(dc, &bounds, brush);
            let _ = DeleteObject(brush.into());
        };
        let saved = SaveDC(dc);
        if saved == 0 {
            fill();
            return;
        }
        IntersectClipRect(dc, 0, 0, region.w, region.h);
        if dx > 0
            || dy > 0
            || dx.saturating_add(screen.w) < region.w
            || dy.saturating_add(screen.h) < region.h
        {
            fill();
        }
        // Clip the same scaled destination in every pane instead of rounding
        // per-pane source rectangles. Align the halftone origin as well.
        SetStretchBltMode(dc, HALFTONE);
        let _ = SetBrushOrgEx(dc, dx, dy, None);
        if screen.w > 0 && screen.h > 0 {
            let count = StretchDIBits(
                dc,
                dx,
                dy,
                screen.w,
                screen.h,
                0,
                0,
                WIDTH as i32,
                HEIGHT as i32,
                Some(pixels.as_ptr().cast()),
                &info,
                DIB_RGB_COLORS,
                SRCCOPY,
            );
            if count == 0 || count == GDI_ERROR {
                fill();
            }
        }
        let _ = RestoreDC(dc, saved);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn themes_are_opaque_and_distinct() {
        let dark = prepare(true);
        assert!(Arc::ptr_eq(&dark, &prepare(true)));
        let light = prepare(false);
        assert_eq!(light.len(), WIDTH * HEIGHT);
        assert!(dark.iter().chain(light.iter()).all(|v| v >> 24 == 255));
        assert!(
            dark.iter()
                .zip(light.iter())
                .filter(|(a, b)| a != b)
                .count()
                > WIDTH * HEIGHT * 9 / 10
        );
    }
}
