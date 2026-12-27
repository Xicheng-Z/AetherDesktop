//! Aether's own monitor-sized desktop. Never look up, hide, resize, reparent or
//! subclass Explorer or the taskbar. A narrow matching tool window fills the
//! system-reserved band only while this session is presenting its desktop.
#[path = "desktop_header.rs"]
mod desktop_header;
use crate::{
    media,
    model::{Rect, Screen},
    native, ui, wallpaper,
};
use std::{
    cell::{Cell, RefCell},
    mem::size_of,
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicIsize, AtomicU32, Ordering::*},
    },
    thread,
};
use tauri::AppHandle;
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{Dwm::*, Gdi::*},
        System::{LibraryLoader::GetModuleHandleW, Threading::GetCurrentThreadId},
        UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::{BOOL, w},
};
const CLASS: windows::core::PCWSTR = w!("AetherDesktop.Canvas.0.1");
const APPLY: u32 = WM_APP + 83;
static THREAD: AtomicU32 = AtomicU32::new(0);
static OWNER: OnceLock<AppHandle> = OnceLock::new();
static BACK: AtomicIsize = AtomicIsize::new(0);
static REQUEST: Mutex<Option<View>> = Mutex::new(None);

#[derive(Clone, PartialEq, Eq)]
struct View {
    screen: Screen,
    behind: isize,
    dock: isize,
    dark: bool,
    count: usize,
}
thread_local! {
    static TOPBAR:Cell<isize>=const{Cell::new(0)};
    static MENU_HOVER:Cell<(isize,i32)>=const{Cell::new((0,-1))};
    static MODEL:RefCell<Option<(View,isize)>>=const{RefCell::new(None)};
}
fn request(value: Option<View>) {
    let mut next = REQUEST.lock().unwrap_or_else(|e| e.into_inner());
    if *next == value {
        // Windows can restack a reserved band after a foreground change.
        // Reassert only our own non-activating surfaces and never manipulate
        // a foreign window. No polling while the desktop is idle.
        if !value.as_ref().is_some_and(|v| {
            band_obscured(&v.screen)
                || background().is_none_or(|h| unsafe {
                    !IsWindowVisible(h).as_bool() || IsIconic(h).as_bool()
                })
        }) {
            return;
        }
    }
    *next = value;
    drop(next);
    refresh_media();
}
/// Media changes are independent of the latest desktop geometry.
pub fn refresh_media() {
    let id = THREAD.load(Acquire);
    if id != 0 {
        unsafe {
            let _ = PostThreadMessageW(id, APPLY, WPARAM(0), LPARAM(0));
        }
    }
}
pub fn reenter() {
    let id = THREAD.load(Acquire);
    if id != 0 {
        unsafe {
            let _ = PostThreadMessageW(id, APPLY, WPARAM(1), LPARAM(0));
        }
    }
}
pub fn hide() {
    request(None)
}
pub fn present(screen: &Screen, behind: isize, dock: isize, dark: bool, count: usize) {
    request(Some(View {
        screen: screen.clone(),
        behind,
        dock,
        dark,
        count,
    }));
}
// During a handoff both groups can be minimized for a fraction of a
// second. Keep the same background immediately below the moving surfaces.
pub fn hold() {
    if let Some(h) = background() {
        unsafe {
            let _ = SetWindowPos(
                h,
                Some(HWND_TOP),
                0,
                0,
                0,
                0,
                SWP_NOSIZE | SWP_NOMOVE | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_ASYNCWINDOWPOS,
            );
        }
    }
}
pub fn background() -> Option<HWND> {
    let n = BACK.load(Acquire);
    (n != 0).then(|| native::handle(n))
}

// A decoder may render below monitor resolution. Scale both edges of each
// crop, rather than scaling widths separately, so adjacent panels meet.
pub(crate) fn media_crop(size: SIZE, bounds: &Rect, local: RECT) -> Option<RECT> {
    if size.cx <= 0 || size.cy <= 0 || bounds.w <= 0 || bounds.h <= 0 {
        return None;
    }
    let scale = |v: i32, extent: i32, pixels: i32| {
        ((i64::from(v.clamp(0, extent)) * i64::from(pixels) + i64::from(extent) / 2)
            / i64::from(extent)) as i32
    };
    let src = RECT {
        left: scale(local.left, bounds.w, size.cx),
        right: scale(local.right, bounds.w, size.cx),
        top: scale(local.top, bounds.h, size.cy),
        bottom: scale(local.bottom, bounds.h, size.cy),
    };
    (src.left < src.right && src.top < src.bottom).then_some(src)
}

pub(crate) fn source_crop(h: HWND, size: SIZE, bounds: &Rect, local: RECT) -> Option<RECT> {
    if native::own(h) {
        return media_crop(size, bounds, local);
    }
    if crate::we::source() != Some(h) {
        return None;
    }
    let mut window = RECT::default();
    let mut client = RECT::default();
    let mut origin = POINT::default();
    unsafe {
        GetWindowRect(h, &mut window).ok()?;
        GetClientRect(h, &mut client).ok()?;
        if !ClientToScreen(h, &mut origin).as_bool() {
            return None;
        }
    }
    let offset = |n: i32, dimension: i32, client: i32| n.clamp(0, (dimension - client).max(0));
    let x = offset(origin.x - window.left, size.cx, client.right);
    let y = offset(origin.y - window.top, size.cy, client.bottom);
    let mut crop = media_crop(
        SIZE {
            cx: client.right.min(size.cx),
            cy: client.bottom.min(size.cy),
        },
        bounds,
        local,
    )?;
    crop.left += x;
    crop.right += x;
    crop.top += y;
    crop.bottom += y;
    Some(crop)
}
pub(crate) fn header_height(dpi: u32) -> i32 {
    ((34 * u64::from(dpi) + 48) / 96) as i32
}

fn media_region(screen: &Screen, region: &Rect) -> Option<(RECT, RECT)> {
    let full = &screen.bounds;
    let x = region.x - full.x;
    let y = region.y - full.y;
    let local = RECT {
        left: x.max(0),
        top: y.max(0),
        right: (x + region.w).min(full.w),
        bottom: (y + region.h).min(full.h),
    };
    if local.left >= local.right || local.top >= local.bottom {
        return None;
    }
    let dest = RECT {
        left: local.left - x,
        top: local.top - y,
        right: local.right - x,
        bottom: local.bottom - y,
    };
    Some((local, dest))
}

// All registrations are owned by the canvas message thread. A source frame
// change is composited by DWM and never results in Rust polling or a copy.
struct MediaLayer {
    source: HWND,
    token: isize,
    applied: Option<(RECT, RECT)>,
}
impl Drop for MediaLayer {
    fn drop(&mut self) {
        unsafe {
            let _ = DwmUnregisterThumbnail(self.token);
        }
    }
}
fn mirror(
    slot: &mut Option<MediaLayer>,
    host: HWND,
    source: Option<HWND>,
    screen: &Screen,
    region: &Rect,
) {
    let Some((src, (local, destination))) = source.zip(media_region(screen, region)) else {
        *slot = None;
        return;
    };
    unsafe {
        // A wall WebView can be destroyed on pause and re-created on resume.
        // Reuse a working registration even if the selected file has changed.
        let previous = slot
            .as_ref()
            .filter(|v| v.source == src)
            .and_then(|v| DwmQueryThumbnailSourceSize(v.token).ok());
        let size = if let Some(existing) = previous {
            existing
        } else {
            *slot = None;
            let Ok(token) = DwmRegisterThumbnail(host, src) else {
                return;
            };
            let layer = MediaLayer {
                source: src,
                token,
                applied: None,
            };
            let Ok(size) = DwmQueryThumbnailSourceSize(token) else {
                return;
            };
            *slot = Some(layer);
            size
        };
        let Some(crop) = source_crop(src, size, &screen.bounds, local) else {
            *slot = None;
            return;
        };
        let Some(layer) = slot.as_mut() else { return };
        if layer.applied == Some((crop, destination)) {
            return;
        }
        if region == &screen.bounds
            && let Some(app) = OWNER.get()
        {
            crate::metric(app, "wall_crop_width", (crop.right - crop.left) as f64);
            crate::metric(app, "wall_crop_height", (crop.bottom - crop.top) as f64);
            crate::metric(
                app,
                "wall_1to1",
                u8::from(
                    crop.right - crop.left == destination.right - destination.left
                        && crop.bottom - crop.top == destination.bottom - destination.top,
                ) as f64,
            );
        }
        let props = DWM_THUMBNAIL_PROPERTIES {
            dwFlags: DWM_TNP_VISIBLE
                | DWM_TNP_RECTDESTINATION
                | DWM_TNP_RECTSOURCE
                | DWM_TNP_OPACITY,
            rcSource: crop,
            rcDestination: destination,
            fVisible: true.into(),
            opacity: 255,
            ..Default::default()
        };
        if DwmUpdateThumbnailProperties(layer.token, &props).is_ok() {
            layer.applied = Some((crop, destination));
        } else {
            *slot = None;
        }
    }
}

fn bands(b: &Rect, r: &Rect) -> Vec<Rect> {
    let left = (r.x - b.x).clamp(0, b.w);
    let right = (b.x + b.w - r.x - r.w).clamp(0, b.w);
    let top = (r.y - b.y).clamp(0, b.h);
    let bottom = (b.y + b.h - r.y - r.h).clamp(0, b.h);
    [
        Rect {
            x: b.x,
            y: b.y,
            w: b.w,
            h: top,
        },
        Rect {
            x: b.x,
            y: b.y + b.h - bottom,
            w: b.w,
            h: bottom,
        },
        Rect {
            x: b.x,
            y: b.y + top,
            w: left,
            h: b.h - top - bottom,
        },
        Rect {
            x: b.x + b.w - right,
            y: b.y + top,
            w: right,
            h: b.h - top - bottom,
        },
    ]
    .into_iter()
    .filter(|r| r.w > 0 && r.h > 0)
    .collect()
}

const MENU: [(i32, i32, &str, &str); 4] = [
    (444, 363, "启动器", "launcher"),
    (363, 280, "工作空间", "spaces"),
    (280, 223, "设置", "settings"),
    (223, 146, "暂停增强", "pause"),
];
fn header() {
    let h = native::handle(TOPBAR.get());
    if h.0.is_null() {
        return;
    }
    MODEL.with_borrow(|m| {
        if let Some((view, _)) = m {
            let hover = MENU_HOVER.get().1;
            let ready = desktop_header::composite(h, view, hover);
            if let Some(a) = OWNER.get() {
                crate::metric(a, "header_composite", u8::from(ready) as f64);
            }
        }
    })
}
fn band_obscured(screen: &Screen) -> bool {
    bands(&screen.bounds, &screen.work).iter().any(|r| {
        [1, 9].into_iter().any(|t| {
            let p = POINT {
                x: r.x + r.w * t / 10,
                y: r.y + r.h * t / 10,
            };
            let h = unsafe { WindowFromPoint(p) };
            !native::own(h)
        })
    })
}
fn paint(h: HWND) {
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let dc = BeginPaint(h, &mut ps);
        MODEL.with_borrow(|m| {
            let Some((view, _)) = m else { return };
            let mut rect = RECT::default();
            if GetWindowRect(h, &mut rect).is_err() {
                return;
            }
            let region = Rect {
                x: rect.left,
                y: rect.top,
                w: rect.right - rect.left,
                h: rect.bottom - rect.top,
            };
            let bounds = &view.screen.bounds;
            wallpaper::paint(dc, bounds, &region, view.dark);
        });
        let _ = EndPaint(h, &ps);
    }
}
unsafe extern "system" fn proc(h: HWND, message: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match message {
            WM_PAINT => {
                if TOPBAR.get() == h.0 as isize {
                    let _ = ValidateRect(Some(h), None);
                } else {
                    paint(h);
                }
                return LRESULT(0);
            }
            WM_ERASEBKGND => return LRESULT(1),
            WM_TIMER if wp.0 == 2 => {
                let _ = KillTimer(Some(h), 2);
                let blocked = MODEL
                    .with_borrow(|m| m.as_ref().is_some_and(|(v, _)| band_obscured(&v.screen)));
                if blocked {
                    crate::events::geometry();
                }
                return LRESULT(0);
            }
            WM_TIMER | WM_TIMECHANGE => {
                if IsWindowVisible(h).as_bool() {
                    header();
                    let t = windows::Win32::System::SystemInformation::GetLocalTime();
                    let _ = SetTimer(
                        Some(h),
                        1,
                        60030 - u32::from(t.wSecond) * 1000 - u32::from(t.wMilliseconds),
                        None,
                    );
                }
                return LRESULT(0);
            }
            WM_MOUSEMOVE if TOPBAR.get() == h.0 as isize => {
                let mut p = POINT {
                    x: lp.0 as i16 as i32,
                    y: (lp.0 >> 16) as i16 as i32,
                };
                let _ = ClientToScreen(h, &mut p);
                let hit = MODEL.with_borrow(|m| {
                    let Some((v, _)) = m else { return -1 };
                    let b = &v.screen.bounds;
                    let px = |n: i32| n * 96 / v.screen.dpi.max(1) as i32;
                    if px(p.y - b.y) > 33 {
                        return -1;
                    }
                    if px(p.x - b.x) < 195 {
                        return 0;
                    }
                    if px(b.w) < 680 {
                        return -1;
                    }
                    let dx = px(b.x + b.w - p.x);
                    MENU.iter()
                        .position(|(l, r, _, _)| dx <= *l && dx > *r)
                        .map_or(-1, |i| i as i32 + 1)
                });
                let owner = h.0 as isize;
                if MENU_HOVER.replace((owner, hit)) != (owner, hit) {
                    if hit >= 0 {
                        let mut track = TRACKMOUSEEVENT {
                            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                            dwFlags: TME_LEAVE,
                            hwndTrack: h,
                            ..Default::default()
                        };
                        let _ = TrackMouseEvent(&mut track);
                    }
                    header();
                }
                return LRESULT(0);
            }
            0x02a3 if TOPBAR.get() == h.0 as isize => {
                if MENU_HOVER.get().0 == h.0 as isize {
                    MENU_HOVER.set((0, -1));
                    header();
                }
                return LRESULT(0);
            }
            WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as _),
            WM_LBUTTONUP | WM_LBUTTONDBLCLK | WM_RBUTTONUP => {
                let Some(app) = OWNER.get() else {
                    return LRESULT(0);
                };
                let mut p = POINT {
                    x: lp.0 as i16 as i32,
                    y: (lp.0 >> 16) as i16 as i32,
                };
                let _ = ClientToScreen(h, &mut p);
                let top = MODEL.with_borrow(|m| {
                    m.as_ref().and_then(|(v, _)| {
                        let b = &v.screen.bounds;
                        let px = |x: i32| x * 96 / v.screen.dpi.max(1) as i32;
                        if px(p.y - b.y) > 33 {
                            return None;
                        }
                        let dx = px(b.x + b.w - p.x);
                        if px(p.x - b.x) < 195 {
                            Some("stage")
                        } else if px(b.w) < 680 {
                            None
                        } else {
                            MENU.iter()
                                .find(|(start, end, _, _)| dx <= *start && dx > *end)
                                .map(|(_, _, _, item)| *item)
                        }
                    })
                });
                if message == WM_RBUTTONUP || top == Some("stage") {
                    ui::open(app, "settings", "stage", None);
                } else if let Some(page) = top {
                    if message == WM_LBUTTONUP {
                        if page == "pause" {
                            let a = app.clone();
                            thread::spawn(move || crate::pause(&a, true));
                        } else {
                            ui::open(app, page, "", None);
                        }
                    }
                } else if message == WM_LBUTTONDBLCLK {
                    ui::open(app, "launcher", "", None);
                }
                return LRESULT(0);
            }
            _ => {}
        }
        DefWindowProcW(h, message, wp, lp)
    }
}
fn position(h: HWND, after: HWND, r: &Rect, repaint: bool) {
    unsafe {
        if SetWindowPos(
            h,
            Some(after),
            r.x,
            r.y,
            r.w,
            r.h,
            SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_NOOWNERZORDER,
        )
        .is_ok()
        {
            if repaint {
                let _ = InvalidateRect(Some(h), None, false);
            }
            let _ = UpdateWindow(h);
        }
    }
}
pub fn start(a: AppHandle) {
    let _ = OWNER.set(a.clone());
    thread::spawn(move || unsafe {
        let instance = GetModuleHandleW(None).unwrap_or_default();
        let wc = WNDCLASSW {
            style: CS_DBLCLKS,
            lpfnWndProc: Some(proc),
            hInstance: instance.into(),
            lpszClassName: CLASS,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            ..Default::default()
        };
        if RegisterClassW(&wc) == 0 {
            return;
        }
        let make = |edge: bool| {
            let mut style = WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW;
            if edge {
                style |= WS_EX_TOPMOST;
            }
            let h = CreateWindowExW(
                style,
                CLASS,
                if edge {
                    w!("Aether Edge")
                } else {
                    w!("Aether Canvas")
                },
                WS_POPUP,
                0,
                0,
                1,
                1,
                None,
                None,
                Some(instance.into()),
                None,
            )
            .ok()?;
            let off = BOOL::from(true);
            let _ = DwmSetWindowAttribute(
                h,
                DWMWA_TRANSITIONS_FORCEDISABLED,
                &off as *const _ as _,
                size_of::<BOOL>() as _,
            );
            let square = DWMWCP_DONOTROUND;
            let _ = DwmSetWindowAttribute(
                h,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                &square as *const _ as _,
                4,
            );
            let color = DWMWA_COLOR_NONE;
            let _ = DwmSetWindowAttribute(h, DWMWA_BORDER_COLOR, &color as *const _ as _, 4);
            Some(h)
        };
        let Some(canvas) = make(false) else { return };
        let Ok(bar) = CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_TOPMOST,
            CLASS,
            w!("Aether Header"),
            WS_POPUP,
            0,
            0,
            1,
            1,
            None,
            None,
            Some(instance.into()),
            None,
        ) else {
            return;
        };
        TOPBAR.set(bar.0 as isize);
        let edges: Vec<_> = (0..4).filter_map(|_| make(true)).collect();
        let mut layers: Vec<Option<MediaLayer>> = (0..=edges.len()).map(|_| None).collect();
        let mut msg = MSG::default();
        let id = GetCurrentThreadId();
        THREAD.store(id, Release);
        let _ = PostThreadMessageW(id, APPLY, WPARAM(0), LPARAM(0));
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            if msg.message != APPLY {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
                continue;
            }
            let latest = || REQUEST.lock().unwrap_or_else(|e| e.into_inner()).clone();
            let Some(view) = latest() else {
                BACK.store(0, Release);
                let _ = ShowWindow(bar, SW_HIDE);
                MENU_HOVER.set((0, -1));
                layers.fill_with(|| None);
                media::sync(&a, None);
                let _ = KillTimer(Some(canvas), 1);
                let _ = KillTimer(Some(canvas), 2);
                for &edge in &edges {
                    let _ = KillTimer(Some(edge), 1);
                    let _ = ShowWindow(edge, SW_HIDE);
                }
                let _ = ShowWindow(canvas, SW_HIDE);
                MODEL.set(None);
                wallpaper::release();
                continue;
            };
            wallpaper::prepare(view.dark);
            if latest().as_ref() != Some(&view) {
                continue;
            }
            let force = msg.wParam.0 != 0;
            let minimized = IsIconic(canvas).as_bool();
            let revive = minimized || !IsWindowVisible(canvas).as_bool();
            if minimized {
                let _ = ShowWindow(canvas, SW_SHOWNOACTIVATE);
            }
            let target = if view.behind != 0 {
                native::handle(view.behind)
            } else {
                let fg = GetForegroundWindow();
                if !force && !native::own(fg) && native::foreground_rect(fg).is_some() {
                    fg
                } else {
                    HWND_TOP
                }
            };
            if view.behind != 0 && !IsWindow(Some(target)).as_bool() {
                crate::events::refresh();
                continue;
            }
            let repaint = MODEL.with_borrow(|m| {
                m.as_ref()
                    .is_none_or(|(old, _)| old.dark != view.dark || old.screen != view.screen)
            });
            let label_only =
                MODEL.with_borrow(|m| m.as_ref().is_some_and(|(old, _)| old.count != view.count));
            MODEL.set(Some((view.clone(), canvas.0 as isize)));
            // Keep the empty canvas in place on an ordinary clock/media refresh.
            if view.behind != 0 || force || revive || repaint {
                position(
                    canvas,
                    target,
                    &view.screen.bounds,
                    repaint || revive || force,
                );
            }

            if repaint || label_only {
                let _ = SetTimer(Some(canvas), 2, 190, None);
            }
            if repaint {
                let t = windows::Win32::System::SystemInformation::GetLocalTime();
                let _ = SetTimer(
                    Some(canvas),
                    1,
                    60030 - u32::from(t.wSecond) * 1000 - u32::from(t.wMilliseconds),
                    None,
                );
            }
            if !IsWindowVisible(canvas).as_bool() {
                layers.fill_with(|| None);
                media::sync(&a, None);
                continue;
            }
            media::sync(&a, Some(&view.screen.bounds));
            let source = media::source();

            if let Some(src) = source
                && native::own(src)
                && view.behind == 0
            {
                // The source never stands between the user and an empty canvas.
                let _ = SetWindowPos(
                    src,
                    Some(HWND_BOTTOM),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOACTIVATE
                        | SWP_NOOWNERZORDER
                        | SWP_NOSIZE
                        | SWP_NOMOVE
                        | SWP_ASYNCWINDOWPOS,
                );
            }
            mirror(
                &mut layers[0],
                canvas,
                source,
                &view.screen,
                &view.screen.bounds,
            );
            BACK.store(canvas.0 as isize, Release);
            let reserved = bands(&view.screen.bounds, &view.screen.work);
            let dock = native::handle(view.dock);
            let has_dock = view.dock != 0
                && native::own(dock)
                && GetWindowLongPtrW(dock, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0;
            for (i, &edge) in edges.iter().enumerate() {
                if let Some(r) = reserved.get(i) {
                    position(edge, HWND_TOPMOST, r, repaint);
                    mirror(&mut layers[i + 1], edge, source, &view.screen, r);
                } else {
                    layers[i + 1] = None;
                    let _ = KillTimer(Some(edge), 1);
                    let _ = ShowWindow(edge, SW_HIDE);
                }
            }
            if repaint || label_only || force || revive || !IsWindowVisible(bar).as_bool() {
                header();
                let _ = SetWindowPos(
                    bar,
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_NOSIZE | SWP_NOMOVE,
                );
            }
            if source.is_some() {
                crate::metric(&a, "wall_layers", layers.iter().flatten().count() as f64);
            }
            if has_dock {
                let _ = SetWindowPos(
                    dock,
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_ASYNCWINDOWPOS,
                );
            }
            crate::metric(&a, "desktop_bands", reserved.len() as f64);
        }
        THREAD.store(0, Release);
        BACK.store(0, Release);
        drop(layers);
        media::sync(&a, None);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn media_slices_keep_header_and_match_reduced_source() {
        let screen = Screen {
            bounds: Rect {
                x: -2560,
                y: -90,
                w: 2560,
                h: 1600,
            },
            dpi: 168,
            ..Default::default()
        };
        let size = SIZE { cx: 1920, cy: 1200 };
        let (canvas, dest) = media_region(&screen, &screen.bounds).unwrap();
        assert_eq!(canvas, dest);
        assert_eq!(canvas.top, 0);
        let whole = media_crop(size, &screen.bounds, canvas).unwrap();
        assert_eq!(
            (whole.left, whole.top, whole.right, whole.bottom),
            (0, 0, 1920, 1200)
        );
        let edge = Rect {
            x: -2560,
            y: 1426,
            w: 2560,
            h: 84,
        };
        let (part, dest) = media_region(&screen, &edge).unwrap();
        let source = media_crop(size, &screen.bounds, part).unwrap();
        assert_eq!(
            (source.top, source.bottom, dest.top, dest.bottom),
            (1137, 1200, 0, 84)
        );
        let top = Rect {
            x: -2560,
            y: -90,
            w: 2560,
            h: 44,
        };
        assert_eq!(media_region(&screen, &top).unwrap().0.bottom, 44);
        let top = Rect { h: 100, ..top };
        let (_, dest) = media_region(&screen, &top).unwrap();
        assert_eq!(dest.top, 0);
    }

    #[test]
    fn adjacent_media_regions_never_round_apart() {
        let full = Rect {
            x: -500,
            y: 20,
            w: 3841,
            h: 2161,
        };
        let size = SIZE { cx: 1920, cy: 1080 };
        let a = RECT {
            left: 0,
            top: 80,
            right: 129,
            bottom: 2161,
        };
        let b = RECT {
            left: 129,
            right: 3841,
            ..a
        };
        let first = media_crop(size, &full, a).unwrap();
        let second = media_crop(size, &full, b).unwrap();
        assert_eq!(first.right, second.left);
        assert_eq!(second.right, 1920);
        assert!(media_crop(SIZE::default(), &full, a).is_none());
    }

    #[test]
    fn reserves_only_monitor_margins() {
        let full = Rect {
            x: -1920,
            y: -100,
            w: 1920,
            h: 1080,
        };
        assert!(bands(&full, &full).is_empty());
        let v = bands(
            &full,
            &Rect {
                x: -1872,
                y: -70,
                w: 1872,
                h: 1000,
            },
        );
        assert_eq!(v.len(), 3);
        assert_eq!(
            v.iter().map(|r| r.w * r.h).sum::<i32>(),
            1920 * 1080 - 1872 * 1000
        );
        assert_eq!(v[1].y, 930);
    }
}
