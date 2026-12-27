//! Windows 11 stage transitions. This worker owns only an ephemeral, disabled
//! tool window and DWM thumbnail relationships. It never changes source HWNDs.
use crate::{
    metric,
    model::{Rect, Screen, Window},
    native,
};
use std::{
    mem::size_of,
    sync::{
        OnceLock,
        atomic::{AtomicU64, Ordering},
        mpsc::{self, Sender},
    },
    thread,
    time::{Duration, Instant},
};
use tauri::AppHandle;
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{
            DirectComposition::DCompositionWaitForCompositorClock, Dwm::*, Gdi::ValidateRect,
        },
        System::{
            LibraryLoader::GetModuleHandleW,
            Threading::{
                GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_ABOVE_NORMAL,
                THREAD_PRIORITY_NORMAL,
            },
        },
        UI::{Controls::MARGINS, WindowsAndMessaging::*},
    },
    core::{BOOL, w},
};

const CLASS: windows::core::PCWSTR = w!("AetherDesktop.Flight.0.1");
const DURATION: Duration = Duration::from_millis(164);
type Path = (Window, Rect, Rect, bool);
struct Job {
    app: AppHandle,
    area: Rect,
    mask: Option<RECT>,
    paths: Vec<Path>,
    generation: u64,
    ready: Sender<bool>,
    landing: Sender<()>,
    shown: mpsc::Receiver<()>,
}
pub struct Handoff {
    landing: mpsc::Receiver<()>,
    shown: Sender<()>,
}
impl Handoff {
    pub fn await_landing(&self) {
        let _ = self.landing.recv_timeout(Duration::from_millis(246));
    }
    pub fn shown(&self) {
        let _ = self.shown.send(());
    }
}
static EPOCH: AtomicU64 = AtomicU64::new(0);
static WORKER: OnceLock<Option<Sender<Job>>> = OnceLock::new();

/// Invalidate queued and running work. The owner checks before every frame,
/// including the first one. A late reply must not resurrect a cancelled job.
pub fn cancel() {
    EPOCH.fetch_add(1, Ordering::AcqRel);
}

/// Coordinates are physical screen pixels. Some means the first frame was
/// submitted. The caller can then retire the outgoing windows and reveal the
/// incoming ones near the end of the transition, or fall back immediately.
pub fn play(a: &AppHandle, screen: &Screen, paths: Vec<Path>) -> Option<Handoff> {
    let generation = EPOCH.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
    if paths.is_empty() || screen.work.w <= 0 || screen.work.h <= 0 {
        return None;
    }
    let Some(tx) = WORKER.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<Job>();
        thread::Builder::new()
            .name("aether-flight".into())
            .spawn(move || {
                let Ok(module) = (unsafe { GetModuleHandleW(None) }) else {
                    return;
                };
                let class = WNDCLASSW {
                    hInstance: module.into(),
                    lpfnWndProc: Some(proc),
                    lpszClassName: CLASS,
                    ..Default::default()
                };
                if unsafe { RegisterClassW(&class) } == 0 {
                    return;
                }
                // No HWND, frame polling, or retained source assets between jobs.
                for job in rx {
                    if !job.current() {
                        continue;
                    }
                    let worker = unsafe { GetCurrentThread() };
                    let raised =
                        unsafe { SetThreadPriority(worker, THREAD_PRIORITY_ABOVE_NORMAL) }.is_ok();
                    let outcome = render(&job, class.hInstance);
                    if raised {
                        let _ = unsafe { SetThreadPriority(worker, THREAD_PRIORITY_NORMAL) };
                    }
                    match outcome {
                        Some(stats) => stats.record(&job.app),
                        None => {
                            let _ = job.ready.send(false);
                            metric(&job.app, "flight_unavailable", 1.);
                        }
                    }
                }
            })
            .ok()?;
        Some(tx)
    }) else {
        return None;
    };
    let (ready, rx) = mpsc::channel();
    let (landing, done) = mpsc::channel();
    let (shown, ack) = mpsc::channel();
    let config = crate::settings_for(a);
    let px = |n: i32| ((n as i64 * screen.dpi as i64 + 48) / 96) as i32;
    let mask = config.stage_desktop.then(|| RECT {
        left: px(if config.stage_recent { 152 } else { 0 }),
        top: crate::desktop::header_height(screen.dpi),
        right: screen.bounds.w,
        bottom: screen.bounds.h
            - if config.dock && config.hide == "never" {
                px((config.size + config.margin + 25) as i32)
            } else {
                0
            },
    });
    let job = Job {
        app: a.clone(),
        mask,
        area: screen.work.clone(),
        paths,
        generation,
        ready,
        landing,
        shown: ack,
    };
    if tx.send(job).is_err() {
        return None;
    }
    match rx.recv_timeout(Duration::from_millis(24)) {
        Ok(true) => (EPOCH.load(Ordering::Acquire) == generation).then_some(Handoff {
            landing: done,
            shown,
        }),
        Ok(false) => None,
        Err(_) => {
            let _ = EPOCH.compare_exchange(
                generation,
                generation.wrapping_add(1),
                Ordering::AcqRel,
                Ordering::Acquire,
            );
            metric(a, "flight_start_timeout", 1.);
            None
        }
    }
}
impl Job {
    fn current(&self) -> bool {
        EPOCH.load(Ordering::Acquire) == self.generation
    }
}

unsafe extern "system" fn proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let _ = unsafe { ValidateRect(Some(h), None) };
            LRESULT(0)
        }
        WM_CLOSE | WM_DISPLAYCHANGE | WM_CANCELMODE => {
            cancel();
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(h, msg, wp, lp) },
    }
}

struct Overlay(HWND);
impl Drop for Overlay {
    fn drop(&mut self) {
        unsafe {
            let _ = ShowWindow(self.0, SW_HIDE);
            let _ = DestroyWindow(self.0);
        }
    }
}
impl Overlay {
    fn new(instance: HINSTANCE, area: &Rect) -> Option<Self> {
        unsafe {
            if !DwmIsCompositionEnabled().ok()?.as_bool() {
                return None;
            }
            // No redirection bitmap or background brush. Only the registered
            // DWM visuals cover pixels. Never paint a desktop-sized black fill.
            let styles = WS_EX_NOACTIVATE
                | WS_EX_TOOLWINDOW
                | WS_EX_TOPMOST
                | WS_EX_TRANSPARENT
                | WS_EX_NOREDIRECTIONBITMAP;
            let overlay = Self(
                CreateWindowExW(
                    styles,
                    CLASS,
                    w!("Aether Flight"),
                    WS_POPUP | WS_DISABLED,
                    area.x,
                    area.y,
                    area.w,
                    area.h,
                    None,
                    None,
                    Some(instance),
                    None,
                )
                .ok()?,
            );
            let off = BOOL::from(true);
            let _ = DwmSetWindowAttribute(
                overlay.0,
                DWMWA_TRANSITIONS_FORCEDISABLED,
                &off as *const _ as _,
                size_of::<BOOL>() as u32,
            );
            let _ = DwmSetWindowAttribute(
                overlay.0,
                DWMWA_EXCLUDED_FROM_PEEK,
                &off as *const _ as _,
                size_of::<BOOL>() as u32,
            );
            let color = DWMWA_COLOR_NONE;
            let _ = DwmSetWindowAttribute(
                overlay.0,
                DWMWA_BORDER_COLOR,
                &color as *const _ as _,
                size_of::<u32>() as u32,
            );
            DwmExtendFrameIntoClientArea(
                overlay.0,
                &MARGINS {
                    cxLeftWidth: -1,
                    cxRightWidth: -1,
                    cyTopHeight: -1,
                    cyBottomHeight: -1,
                },
            )
            .ok()?;
            Some(overlay)
        }
    }
}

// The duplicate of our own wallpaper occludes Windows' independent
// minimize animation. Do not sample or alter the system desktop or its windows.
struct Backdrop(isize);
impl Drop for Backdrop {
    fn drop(&mut self) {
        unsafe {
            let _ = DwmUnregisterThumbnail(self.0);
        }
    }
}
fn backdrop_from(host: HWND, source: HWND, area: &Rect, region: RECT) -> Option<Backdrop> {
    if (!native::own(source) && crate::we::source() != Some(source))
        || region.right <= region.left
        || region.bottom <= region.top
    {
        return None;
    }
    unsafe {
        let token = Backdrop(DwmRegisterThumbnail(host, source).ok()?);
        let size = DwmQueryThumbnailSourceSize(token.0).ok()?;
        let crop = crate::desktop::source_crop(source, size, area, region)?;
        let props = DWM_THUMBNAIL_PROPERTIES {
            dwFlags: DWM_TNP_VISIBLE
                | DWM_TNP_RECTDESTINATION
                | DWM_TNP_RECTSOURCE
                | DWM_TNP_OPACITY,
            rcSource: crop,
            rcDestination: region,
            opacity: 255,
            fVisible: true.into(),
            ..Default::default()
        };
        DwmUpdateThumbnailProperties(token.0, &props).ok()?;
        Some(token)
    }
}
fn backdrop(host: HWND, job: &Job, region: RECT) -> Option<Backdrop> {
    // DWM need not include nested thumbnails when mirroring our canvas.
    // Register the original media surface for this transition if it is ready.
    if let Some(source) = crate::media::source()
        && let Some(layer) = backdrop_from(host, source, &job.area, region)
    {
        metric(&job.app, "flight_media", 1.);
        return Some(layer);
    }
    backdrop_from(host, crate::desktop::background()?, &job.area, region)
}
struct Thumbnail {
    token: isize,
    from: Rect,
    to: Rect,
    incoming: bool,
    source: SIZE,
}
impl Drop for Thumbnail {
    fn drop(&mut self) {
        let _ = unsafe { DwmUnregisterThumbnail(self.token) };
    }
}
impl Thumbnail {
    fn new(host: HWND, (win, from, to, incoming): &Path) -> Option<Self> {
        if from.w <= 0 || from.h <= 0 || to.w <= 0 || to.h <= 0 {
            return None;
        }
        let source = native::handle(win.hwnd);
        if !native::window(source).is_some_and(|v| v.same_live(win)) {
            return None;
        }
        unsafe {
            let mut affinity = 0;
            if GetWindowDisplayAffinity(source, &mut affinity).is_ok() && affinity != WDA_NONE.0 {
                return None;
            }
            let mut picture = Self {
                token: DwmRegisterThumbnail(host, source).ok()?,
                from: from.clone(),
                to: to.clone(),
                incoming: *incoming,
                source: SIZE::default(),
            };
            let size = DwmQueryThumbnailSourceSize(picture.token).ok()?;
            picture.source = size;
            (size.cx > 0 && size.cy > 0).then_some(picture)
        }
    }
    fn show(&self, work: &Rect, t: f64) -> bool {
        let (dest, opacity) = frame(work, &self.from, &self.to, self.incoming, t);
        let src = crop(self.source, dest);
        let props = DWM_THUMBNAIL_PROPERTIES {
            dwFlags: DWM_TNP_VISIBLE
                | DWM_TNP_RECTDESTINATION
                | DWM_TNP_OPACITY
                | DWM_TNP_RECTSOURCE,
            rcSource: src,
            rcDestination: dest,
            opacity,
            fVisible: true.into(),
            ..Default::default()
        };
        unsafe { DwmUpdateThumbnailProperties(self.token, &props).is_ok() }
    }
}

// Use a uniform scale. The last rendered surface of a minimized window
// may be portrait while its destination is landscape. Crop from the top
// center during the transition so text and icons do not stretch sideways.
fn crop(size: SIZE, dest: RECT) -> RECT {
    let w = (dest.right - dest.left).max(1) as f64;
    let h = (dest.bottom - dest.top).max(1) as f64;
    let scale = (size.cx as f64 / w).min(size.cy as f64 / h);
    let sw = (w * scale).round().clamp(1., size.cx as f64) as i32;
    let sh = (h * scale).round().clamp(1., size.cy as f64) as i32;
    let left = (size.cx - sw) / 2;
    RECT {
        left,
        top: 0,
        right: left + sw,
        bottom: sh,
    }
}
/// A short lead for the outgoing group, then a decelerating curved handoff.
/// Bounds stay in the chosen work area, including on negative-coordinate screens.
fn frame(area: &Rect, from: &Rect, to: &Rect, incoming: bool, t: f64) -> (RECT, u8) {
    let p = if incoming {
        ((t - 0.035) / 0.965).clamp(0., 1.)
    } else {
        (t / 0.91).clamp(0., 1.)
    };
    let u = p * p * (3. - 2. * p);
    let mix = |a: i32, b: i32| a as f64 + (b as f64 - a as f64) * u;
    let width = mix(from.w, to.w).round().clamp(1., area.w as f64) as i32;
    let height = mix(from.h, to.h).round().clamp(1., area.h as f64) as i32;
    let lift = 4. * u * (1. - u) * f64::from(area.h) * if incoming { 0.026 } else { -0.021 };
    let left = (mix(from.x, to.x) - area.x as f64)
        .round()
        .clamp(0., (area.w - width) as f64) as i32;
    let top = (mix(from.y, to.y) - area.y as f64 - lift)
        .round()
        .clamp(0., (area.h - height) as f64) as i32;
    let opacity = if incoming {
        0.62 + 0.38 * (p / 0.40).min(1.)
    } else {
        ((1. - p) / 0.40).min(1.)
    };
    (
        RECT {
            left,
            top,
            right: left + width,
            bottom: top + height,
        },
        (255. * opacity).round() as u8,
    )
}

struct Samples {
    count: usize,
    first: f64,
    intervals: Vec<f64>,
    elapsed: f64,
    complete: bool,
    stalled: bool,
    prep: f64,
    transfer: f64,
}
impl Samples {
    fn record(self, app: &AppHandle) {
        metric(app, "flight_started", 1.);
        metric(app, "flight_sources", self.count as f64);
        if self.first > 0. {
            metric(app, "flight_first_ms", self.first);
        }
        for ms in self.intervals {
            metric(app, "flight_frame_ms", ms);
        }
        metric(app, "flight_duration_ms", self.elapsed);
        metric(app, "flight_prepare_ms", self.prep);
        metric(app, "flight_handoff_ms", self.transfer);
        if self.stalled {
            metric(app, "flight_clock_timeout", 1.);
        }
        metric(
            app,
            if self.complete {
                "flight_finished"
            } else {
                "flight_cancelled"
            },
            1.,
        );
    }
}

fn render(job: &Job, instance: HINSTANCE) -> Option<Samples> {
    let area = &job.area;
    let host = Overlay::new(instance, area)?;
    let cover = job.mask.and_then(|r| backdrop(host.0, job, r));
    if cover.is_some() {
        metric(&job.app, "flight_wallpaper", 1.);
    }
    let mut pictures = Vec::with_capacity(job.paths.len());
    // Register outgoing surfaces first so the incoming group is frontmost.
    for incoming in [false, true] {
        for path in job.paths.iter().filter(|p| p.3 == incoming) {
            if !job.current() {
                return None;
            }
            pictures.push(Thumbnail::new(host.0, path)?);
        }
    }
    if !job.current() || !pictures.iter().all(|p| p.show(area, 0.)) {
        return None;
    }
    unsafe {
        SetWindowPos(
            host.0,
            Some(HWND_TOPMOST),
            area.x,
            area.y,
            area.w,
            area.h,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        )
        .ok()?;
    }
    if !job.current() {
        return None;
    }
    let visible = Instant::now();
    job.ready.send(true).ok()?;
    // Pin the exact initial frame while Windows accepts the outgoing
    // minimize. Do not start translating a surface that is still changing.
    while job.current() && visible.elapsed() < Duration::from_millis(13) {
        if unsafe { DCompositionWaitForCompositorClock(None, 22) } != 0 {
            break;
        }
    }
    let start = Instant::now();
    let mut last = start;
    let mut stats = Samples {
        count: pictures.len(),
        first: 0.,
        intervals: Vec::with_capacity(88),
        elapsed: 0.,
        complete: false,
        stalled: false,
        prep: (start - visible).as_secs_f64() * 1000.,
        transfer: 0.,
    };
    let mut msg = MSG::default();
    while job.current() {
        unsafe {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&msg);
            }
        }
        if !job.current() {
            break;
        }
        if unsafe { DCompositionWaitForCompositorClock(None, 24) } != 0 {
            stats.stalled = true;
            break;
        }
        if !job.current() {
            break;
        }
        let now = Instant::now();
        let interval = (now - last).as_secs_f64() * 1000.;
        if last == start {
            stats.first = interval;
        } else {
            stats.intervals.push(interval);
        }
        last = now;
        let t = (now - start).as_secs_f64() / DURATION.as_secs_f64();
        if t >= 1. {
            stats.complete = true;
            break;
        }
        if !pictures.iter().all(|p| p.show(area, t)) {
            break;
        }
    }
    // The incoming frame remains at rest while the application restores.
    // A cancellation invalidates the group epoch before any late placement.
    let arrived = Instant::now();
    if job.current() && stats.complete {
        for picture in &pictures {
            picture.show(area, 1.);
        }
    }
    let _ = job.landing.send(());
    if job.current() && stats.complete {
        let _ = job.shown.recv_timeout(Duration::from_millis(24));
        if job.current() {
            unsafe {
                DCompositionWaitForCompositorClock(None, 16);
            }
        }
    }
    stats.transfer = arrived.elapsed().as_secs_f64() * 1000.;
    // Release the registration and the entire overlay before writing samples.
    drop(pictures);
    drop(cover);
    drop(host);
    stats.elapsed = visible.elapsed().as_secs_f64() * 1000.;
    Some(stats)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn flight_endpoints_and_monotone_size() {
        let work = Rect {
            x: -2560,
            y: -100,
            w: 2560,
            h: 1516,
        };
        let small = Rect {
            x: -2544,
            y: 440,
            w: 220,
            h: 160,
        };
        let large = Rect {
            x: -2283,
            y: -56,
            w: 1900,
            h: 1312,
        };
        let first = frame(&work, &small, &large, true, 0.);
        let last = frame(&work, &small, &large, true, 1.);
        assert_eq!(
            (first.0.left, first.0.top, first.0.right - first.0.left),
            (16, 540, 220)
        );
        assert_eq!(
            (last.0.left, last.0.top, last.0.right, last.0.bottom),
            (277, 44, 2177, 1356)
        );
        assert_eq!(last.1, 255);
        let mut widths = (0, work.w);
        for i in 0..=100 {
            let t = i as f64 / 100.;
            let (a, _) = frame(&work, &small, &large, true, t);
            let (b, _) = frame(&work, &large, &small, false, t);
            assert!(a.right - a.left >= widths.0 && b.right - b.left <= widths.1);
            widths = (a.right - a.left, b.right - b.left);
        }
    }
    #[test]
    fn preserves_shape_during_resize() {
        let src = crop(
            SIZE { cx: 800, cy: 1200 },
            RECT {
                left: 0,
                right: 1600,
                top: 0,
                bottom: 900,
            },
        );
        assert_eq!((src.left, src.top, src.right, src.bottom), (0, 0, 800, 450));
        let src = crop(
            SIZE { cx: 1800, cy: 900 },
            RECT {
                left: 0,
                right: 300,
                top: 0,
                bottom: 600,
            },
        );
        assert_eq!(
            (src.left, src.top, src.right, src.bottom),
            (675, 0, 1125, 900)
        );
    }
    #[test]
    fn flight_clips_to_work_area() {
        let work = Rect {
            x: 0,
            y: 0,
            w: 1920,
            h: 1040,
        };
        let a = Rect {
            x: -500,
            y: -90,
            w: 2600,
            h: 1200,
        };
        let b = Rect {
            x: 3000,
            y: 8000,
            w: 245,
            h: 270,
        };
        for i in 0..=100 {
            let (r, _) = frame(&work, &a, &b, false, i as f64 / 100.);
            assert!(0 <= r.left && r.left < r.right && r.right <= work.w);
            assert!(0 <= r.top && r.top < r.bottom && r.bottom <= work.h);
        }
    }
}
