//! Five native, non-activating cards. DWM composites the sources directly.
//! The thread blocks in GetMessage when idle, and uses the Windows 11
//! compositor clock only during a short transition. No bitmap readback or permanent frame loop.
use crate::{model::*, native, stage, ui};
use std::{
    cell::{Cell, RefCell},
    mem::size_of,
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicU32, Ordering::*},
    },
    thread,
    time::{Duration, Instant},
};
use tauri::AppHandle;
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{DirectComposition::DCompositionWaitForCompositorClock, Dwm::*, Gdi::*},
        System::{
            LibraryLoader::GetModuleHandleW,
            Threading::{
                GetCurrentThread, GetCurrentThreadId, SetThreadPriority,
                THREAD_PRIORITY_ABOVE_NORMAL, THREAD_PRIORITY_NORMAL,
            },
        },
        UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::w,
};

pub const MAX_CARDS: usize = 5;
const HOVER_GROWTH: f64 = 0.095;
const REDRAW: u32 = WM_APP + 72;
const LEAVE: u32 = 0x02a3;
const CLASS: windows::core::PCWSTR = w!("AetherDesktop.Stage.0.1");
static OWNER: OnceLock<AppHandle> = OnceLock::new();
static THREAD: AtomicU32 = AtomicU32::new(0);
static PENDING: Mutex<Option<Scene>> = Mutex::new(None);
#[derive(Clone, Debug)]
struct Tile {
    id: u8,
    windows: Vec<Window>,
}
impl PartialEq for Tile {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
            && self.windows.len() == other.windows.len()
            && self
                .windows
                .iter()
                .zip(&other.windows)
                .all(|(a, b)| a.same_live(b) && a.rect.w == b.rect.w && a.rect.h == b.rect.h)
    }
}
impl Eq for Tile {}
#[derive(Clone, PartialEq, Eq, Debug)]
struct Scene {
    area: Rect,
    dpi: u32,
    dark: bool,
    motion: bool,
    folded: bool,
    cards: Vec<Tile>,
}
thread_local! {
    static DOWN_TILE:RefCell<Option<Tile>>=const{RefCell::new(None)};
    static DRAGGING:Cell<bool>=const{Cell::new(false)};
    static HOVER: Cell<isize> = const {Cell::new(0)};
    static OPEN: Cell<bool> = const {Cell::new(false)};
    static PRESSED: Cell<Option<(isize,i32,i32)>> = const {Cell::new(None)};
    static MODEL:RefCell<Vec<(isize,Tile,bool,bool)>>=const{RefCell::new(Vec::new())};
    static ICONS:RefCell<Vec<(isize,usize)>>=const{RefCell::new(Vec::new())};
}
fn post() {
    let tid = THREAD.load(Acquire);
    if tid != 0 {
        unsafe {
            let _ = PostThreadMessageW(tid, REDRAW, WPARAM(0), LPARAM(0));
        }
    }
}
fn replace(scene: Option<Scene>) {
    let mut current = PENDING.lock().unwrap_or_else(|e| e.into_inner());
    if *current != scene {
        *current = scene;
        drop(current);
        post()
    }
}
pub fn clear() {
    replace(None)
}
pub fn update(
    _app: &AppHandle,
    screen: &Screen,
    settings: &Settings,
    groups: Vec<(u8, Vec<Window>)>,
    yield_to_window: bool,
    fg: isize,
) {
    if groups.is_empty() {
        clear();
        return;
    }
    let area = card_area(&screen.work, screen.dpi, settings);
    let overlap = fg != 0
        && native::foreground_rect(native::handle(fg))
            .is_some_and(|r| overlaps(&r, &area, screen.dpi));
    let limit = capacity(&area, screen.dpi);
    replace(Some(Scene {
        area,
        dpi: screen.dpi,
        dark: ui::dark(settings),
        motion: settings.motion && !settings.eco,
        folded: !settings.stage_recent || yield_to_window || overlap,
        cards: groups
            .into_iter()
            .take(limit)
            .map(|(id, windows)| Tile { id, windows })
            .collect(),
    }))
}
fn px(n: i32, dpi: u32) -> i32 {
    (n as f64 * dpi as f64 / 96.).round() as i32
}
// Horizontal placement depends on neither the number of groups nor their
// order. Reserve the entire hovered width plus a physical gap, including on
// portrait displays where the strip is capped at one fifth of the screen.
fn card_span(area: &Rect, dpi: u32) -> (i32, i32, i32) {
    let limit = (area.w / 5).max(3);
    let edge = px(9, dpi).min(limit / 5).max(1);
    let gap = px(10, dpi).min(limit / 5).max(1);
    let width = ((limit - edge - gap) as f64 / (1.0 + HOVER_GROWTH)).floor() as i32;
    (edge, px(132, dpi).min(width).max(1), gap)
}
pub fn gutter(area: &Rect, dpi: u32) -> i32 {
    let (edge, width, gap) = card_span(area, dpi);
    edge + width + (width as f64 * HOVER_GROWTH).round() as i32 + gap
}
pub fn overlaps(window: &Rect, area: &Rect, dpi: u32) -> bool {
    let (_, _, gap) = card_span(area, dpi);
    window.x < area.x + gutter(area, dpi) - gap
        && window.x + window.w > area.x
        && window.y < area.y + area.h
        && window.y + window.h > area.y
}
// Fit all rows between the desktop header and the highest possible Dock
// position. Both flight endpoints and real thumbnails use this exact band.
pub fn card_area(area: &Rect, dpi: u32, settings: &Settings) -> Rect {
    let top = px(if settings.stage_desktop { 39 } else { 12 }, dpi).min(area.h / 6);
    let bottom = if settings.dock {
        px((settings.margin + settings.size + 30) as i32, dpi)
    } else {
        px(12, dpi)
    }
    .min(area.h / 3);
    Rect {
        x: area.x,
        y: area.y + top,
        w: area.w,
        h: (area.h - top - bottom).max(1),
    }
}
pub fn capacity(area: &Rect, dpi: u32) -> usize {
    (area.h / px(99, dpi).max(1)).clamp(2, MAX_CARDS as i32) as usize
}
fn geometry(s: &Scene, folded: bool) -> Vec<Rect> {
    card_rects(&s.area, s.dpi, s.cards.len(), folded)
}
pub fn card_rects(a: &Rect, dpi: u32, count: usize, folded: bool) -> Vec<Rect> {
    let scale = |n| px(n, dpi);
    if folded {
        let h = scale(100).min(a.h).max(1);
        return vec![Rect {
            x: a.x,
            y: a.y + (a.h - h) / 2,
            w: scale(6).min(a.w).max(1),
            h,
        }];
    }
    let n = count.clamp(1, capacity(a, dpi)) as i32;
    let gap = scale(14).min(a.h / (n * 6)).max(1);
    let h = scale(111).min((a.h - gap * (n + 1)) / n).max(1);
    let (edge, w, _) = card_span(a, dpi);
    let y = a.y + (a.h - h * n - gap * (n - 1)) / 2;
    (0..n)
        .map(|i| Rect {
            x: a.x + edge,
            y: y + i * (h + gap),
            w,
            h,
        })
        .collect()
}
// Keep the left hit edge fixed. Even adjacent cards at full scale fit
// inside the adaptive gap. Only our tool windows ever receive these bounds.
fn magnified(r: &Rect, amount: f64) -> Rect {
    let factor = HOVER_GROWTH * amount.clamp(0., 1.);
    let dh = (r.h as f64 * factor).round() as i32;
    Rect {
        x: r.x,
        y: r.y - dh / 2,
        w: r.w + (r.w as f64 * factor).round() as i32,
        h: r.h + dh,
    }
}
struct Preview {
    token: isize,
    rect: RECT,
}
impl Drop for Preview {
    fn drop(&mut self) {
        unsafe {
            let _ = DwmUnregisterThumbnail(self.token);
        }
    }
}
impl Preview {
    fn new(
        host: HWND,
        win: &Window,
        frame: &Rect,
        dpi: u32,
        index: usize,
        n: usize,
    ) -> Option<Self> {
        let source = native::handle(win.hwnd);
        if !native::window(source).is_some_and(|v| v.same_live(win)) {
            return None;
        }
        unsafe {
            let token = DwmRegisterThumbnail(host, source).ok()?;
            let mut p = Self {
                token,
                rect: RECT::default(),
            };
            let size = DwmQueryThumbnailSourceSize(token).ok()?;
            let dpi = card_dpi(dpi, frame.h);
            let margin = px(6, dpi);
            let shift = px(7, dpi);
            let w = (frame.w - 2 * margin - shift * (n as i32 - 1)).max(1);
            let h = (frame.h - px(30, dpi) - shift * (n as i32 - 1)).max(1);
            let f = (w as f64 / size.cx.max(1) as f64).min(h as f64 / size.cy.max(1) as f64);
            let rw = (size.cx as f64 * f).round() as i32;
            let rh = (size.cy as f64 * f).round() as i32;
            let x = margin + (w - rw) / 2 + index as i32 * shift;
            let y = margin + (h - rh) / 2 + ((n - 1 - index) as i32) * shift;
            p.rect = RECT {
                left: x,
                top: y,
                right: x + rw,
                bottom: y + rh,
            };
            Some(p)
        }
    }
    fn show(&self, t: f64, amount: f64) -> bool {
        let mut r = self.rect;
        let scaled = |n: i32| (n as f64 * (1. + HOVER_GROWTH * amount)).round() as i32;
        r.left = scaled(r.left);
        r.right = scaled(r.right);
        r.top = scaled(r.top);
        r.bottom = scaled(r.bottom);
        let dw = ((r.right - r.left) as f64 * (1. - t) * 0.075).round() as i32;
        let dh = ((r.bottom - r.top) as f64 * (1. - t) * 0.075).round() as i32;
        r.left += dw;
        r.right -= dw;
        r.top += dh;
        r.bottom -= dh;
        let cfg = DWM_THUMBNAIL_PROPERTIES {
            dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE | DWM_TNP_OPACITY,
            rcDestination: r,
            fVisible: true.into(),
            opacity: (160. + 95. * t) as u8,
            ..Default::default()
        };
        unsafe { DwmUpdateThumbnailProperties(self.token, &cfg).is_ok() }
    }
}

fn card_dpi(dpi: u32, height: i32) -> u32 {
    dpi.min((height.max(1) as u32 * 96 / 86).max(1))
}
fn paint(h: HWND) {
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let dc = BeginPaint(h, &mut ps);
        MODEL.with_borrow(|list| {
            let Some((_, tile, dark, folded)) = list.iter().find(|v| v.0 == h.0 as isize) else {
                return;
            };
            let hover = HOVER.get() == h.0 as isize;
            let mut r = RECT::default();
            let _ = GetClientRect(h, &mut r);
            let dpi = card_dpi(windows::Win32::UI::HiDpi::GetDpiForWindow(h), r.bottom);
            let shade = match (*dark, hover) {
                (true, false) => 0x2c241f,
                (true, true) => 0x443c30,
                // Muted blue-grey under the live thumbnails. Avoid opaque
                // white margins when the desktop theme follows Windows.
                (false, false) => 0x655242,
                (false, true) => 0x806958,
            };
            let brush = GetStockObject(DC_BRUSH);
            SetDCBrushColor(dc, COLORREF(if *folded { 0xcfe071 } else { shade }));
            FillRect(dc, &r, HBRUSH(brush.0));
            if *folded {
                return;
            }
            let caption_rect = RECT {
                left: 0,
                top: r.bottom - px(25, dpi),
                right: r.right,
                bottom: r.bottom,
            };
            let label = match (*dark, hover) {
                (true, false) => 0x281f1a,
                (true, true) => 0x382d23,
                (false, false) => 0x514030,
                (false, true) => 0x66513a,
            };
            SetDCBrushColor(dc, COLORREF(label));
            FillRect(dc, &caption_rect, HBRUSH(brush.0));
            let icon = px(17, dpi);
            let mut caption = tile.windows[0].app.name.clone();
            if tile.windows.len() > 1 {
                caption = format!("{} · {}", tile.windows.len(), caption);
            }
            if DRAGGING.get() && PRESSED.get().is_some_and(|p| p.0 == h.0 as isize) {
                caption = "松开合入前台组".into();
            }
            let mut text: Vec<_> = caption.encode_utf16().collect();
            let font = CreateFontW(
                -px(11, dpi),
                0,
                0,
                0,
                550,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                CLEARTYPE_QUALITY,
                0,
                w!("Microsoft YaHei UI"),
            );
            let before = SelectObject(dc, font.into());
            SetBkMode(dc, TRANSPARENT);
            SetTextColor(dc, COLORREF(0xfff9f3));
            r.left = px(8, dpi);
            r.right -= px(6, dpi);
            r.top = r.bottom - px(24, dpi);
            let raw = ICONS.with_borrow(|v| {
                v.iter()
                    .find(|(id, _)| *id == tile.windows[0].hwnd)
                    .map(|p| p.1)
                    .unwrap_or(0)
            });
            if raw != 0
                && DrawIconEx(
                    dc,
                    r.left,
                    r.top + px(3, dpi),
                    HICON(raw as _),
                    icon,
                    icon,
                    0,
                    None,
                    DI_NORMAL,
                )
                .is_ok()
            {
                r.left += icon + px(5, dpi);
            }
            DrawTextW(
                dc,
                &mut text,
                &mut r,
                DT_SINGLELINE | DT_END_ELLIPSIS | DT_VCENTER | DT_NOPREFIX,
            );
            SelectObject(dc, before);
            let _ = DeleteObject(font.into());
        });
        let _ = EndPaint(h, &ps);
    }
}
fn command(h: HWND, drag: bool) {
    let item = MODEL.with_borrow(|m| {
        m.iter()
            .find(|v| v.0 == h.0 as isize && !v.3)
            .map(|v| v.1.clone())
    });
    let Some(tile) = item else { return };
    let Some(a) = OWNER.get() else { return };
    let w = &tile.windows[0];
    if tile.id == 0 {
        if !drag {
            let _ = native::activate(w, false);
        }
    } else if stage::change(
        a,
        if drag { "join" } else { "switch" },
        tile.id,
        w.hwnd,
        false,
    )
    .is_err()
    {
        ui::open(a, "settings", "stage", None);
    }
}
unsafe extern "system" fn proc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let cursor = POINT {
            x: l.0 as i16 as i32,
            y: (l.0 >> 16) as i16 as i32,
        };
        match msg {
            WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
            WM_ERASEBKGND => return LRESULT(1),
            WM_PAINT => {
                paint(h);
                return LRESULT(0);
            }
            WM_MOUSEMOVE => {
                if let Some((start, x, _)) = PRESSED.get()
                    && start == h.0 as isize
                    && MODEL.with_borrow(|m| m.iter().any(|v| v.0 == start && v.1.id != 0))
                {
                    let moved = cursor.x > x + 48;
                    if DRAGGING.replace(moved) != moved {
                        let _ = InvalidateRect(Some(h), None, false);
                    }
                }
                if HOVER.replace(h.0 as isize) != h.0 as isize {
                    let mut track = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: h,
                        ..Default::default()
                    };
                    let _ = TrackMouseEvent(&mut track);
                    let _ = InvalidateRect(Some(h), None, false);
                    OPEN.set(true);
                    post();
                }
            }
            LEAVE => {
                if HOVER.get() == h.0 as isize {
                    HOVER.set(0);
                    post();
                }
                let _ = InvalidateRect(Some(h), None, false);
                let _ = SetTimer(Some(h), 1, 430, None);
            }
            WM_TIMER => {
                let _ = KillTimer(Some(h), 1);
                if HOVER.get() == 0
                    && PRESSED.get().is_none()
                    && OPEN.replace(false)
                    && PENDING
                        .lock()
                        .is_ok_and(|s| s.as_ref().is_some_and(|v| v.folded))
                {
                    post()
                }
            }
            WM_LBUTTONDOWN => {
                let pt = cursor;
                DOWN_TILE.set(MODEL.with_borrow(|m| {
                    m.iter()
                        .find(|v| v.0 == h.0 as isize && !v.3)
                        .map(|v| v.1.clone())
                }));
                PRESSED.set(Some((h.0 as isize, pt.x, pt.y)));
                let _ = SetCapture(h);
            }
            WM_CAPTURECHANGED | WM_CANCELMODE => {
                PRESSED.set(None);
                DRAGGING.set(false);
                let _ = InvalidateRect(Some(h), None, false);
            }
            WM_LBUTTONUP => {
                let press = PRESSED.take();
                let original = DOWN_TILE.take();
                let _ = ReleaseCapture();
                if !MODEL.with_borrow(|m| {
                    m.iter()
                        .any(|v| v.0 == h.0 as isize && !v.3 && original.as_ref() == Some(&v.1))
                }) {
                    return LRESULT(0);
                }
                if let Some((start, x, y)) = press
                    && start == h.0 as isize
                {
                    let pt = cursor;
                    if pt.x > x + 48 {
                        command(h, true)
                    } else if (pt.x - x).abs() + (pt.y - y).abs() < 15 {
                        command(h, w.0 & 4 != 0)
                    }
                }
            }
            WM_MOUSEWHEEL => {
                let delta = (w.0 >> 16) as i16;
                if delta != 0
                    && PRESSED.get().is_none()
                    && let Some(a) = OWNER.get()
                {
                    stage::scroll_groups(a, delta < 0);
                }
                return LRESULT(0);
            }
            WM_RBUTTONUP => {
                if let Some(a) = OWNER.get() {
                    ui::open(a, "settings", "stage", None)
                }
            }
            _ => {}
        }
        DefWindowProcW(h, msg, w, l)
    }
}
pub fn start(a: AppHandle) {
    let _ = OWNER.set(a.clone());
    thread::spawn(move || unsafe {
        let instance = GetModuleHandleW(None).unwrap_or_default();
        let wc = WNDCLASSW {
            lpfnWndProc: Some(proc),
            hInstance: instance.into(),
            lpszClassName: CLASS,
            hCursor: LoadCursorW(None, IDC_HAND).unwrap_or_default(),
            ..Default::default()
        };
        if RegisterClassW(&wc) == 0 {
            return;
        }
        let mut hosts = vec![];
        for _ in 0..MAX_CARDS {
            if let Ok(h) = CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                CLASS,
                w!("Aether Stage"),
                WS_POPUP,
                0,
                0,
                1,
                1,
                None,
                None,
                Some(instance.into()),
                None,
            ) {
                let corner = DWMWCP_ROUND;
                let _ = DwmSetWindowAttribute(
                    h,
                    DWMWA_WINDOW_CORNER_PREFERENCE,
                    &corner as *const _ as _,
                    4,
                );
                hosts.push(h)
            }
        }
        let mut layers: Vec<Vec<Preview>> = (0..hosts.len()).map(|_| vec![]).collect();
        let mut previous: Option<(Scene, bool)> = None;
        let mut amount = [0.; MAX_CARDS];
        let mut msg = MSG::default();
        THREAD.store(GetCurrentThreadId(), Release);
        post();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            if msg.message != REDRAW {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
                continue;
            }
            let scene = PENDING.lock().unwrap_or_else(|e| e.into_inner()).clone();
            let mut changed = vec![];
            MODEL.with_borrow_mut(|m| m.clear());
            let Some(s) = scene else {
                for group in &mut layers {
                    group.clear();
                }
                previous = None;
                amount.fill(0.);
                ICONS.with_borrow_mut(|v| v.clear());
                OPEN.set(false);
                HOVER.set(0);
                for &h in &hosts {
                    let _ = ShowWindow(h, SW_HIDE);
                }
                continue;
            };
            let folded = s.folded && !OPEN.get();
            let rects = geometry(&s, folded);
            let old_rects = previous
                .as_ref()
                .map(|(old, small)| geometry(old, *small))
                .unwrap_or_default();
            ICONS.with_borrow_mut(|cache| {
                cache.retain(|(id, _)| s.cards.iter().any(|v| v.windows[0].hwnd == *id));
                for tile in &s.cards {
                    let id = tile.windows[0].hwnd;
                    if folded || cache.iter().any(|v| v.0 == id) {
                        continue;
                    }
                    let source = native::handle(id);
                    let mut icon = GetClassLongPtrW(source, GCLP_HICON);
                    if icon == 0 {
                        let _ = SendMessageTimeoutW(
                            source,
                            WM_GETICON,
                            WPARAM(ICON_BIG as _),
                            LPARAM(s.dpi as _),
                            SMTO_ABORTIFHUNG | SMTO_BLOCK,
                            6,
                            Some(&mut icon),
                        );
                    }
                    cache.push((id, icon));
                }
            });
            for (i, &h) in hosts.iter().enumerate() {
                let Some(r) = rects.get(i) else {
                    layers[i].clear();
                    amount[i] = 0.;
                    if HOVER.get() == h.0 as isize {
                        HOVER.set(0);
                    }
                    let _ = ShowWindow(h, SW_HIDE);
                    continue;
                };
                let tile = &s.cards[i];
                MODEL.with_borrow_mut(|m| m.push((h.0 as isize, tile.clone(), s.dark, folded)));
                if old_rects.get(i) == Some(r)
                    && previous.as_ref().is_some_and(|(old, small)| {
                        *small == folded && old.dark == s.dark && old.cards.get(i) == Some(tile)
                    })
                {
                    continue;
                }
                changed.push(i);
                layers[i].clear();
                if folded {
                    amount[i] = 0.;
                }
                let current = magnified(r, amount[i]);
                let _ = SetWindowPos(
                    h,
                    Some(HWND_TOPMOST),
                    current.x,
                    current.y,
                    current.w,
                    current.h,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
                let _ = InvalidateRect(Some(h), None, false);
                let _ = UpdateWindow(h);
                if !folded {
                    for (j, w) in tile.windows.iter().enumerate().rev() {
                        if let Some(p) = Preview::new(h, w, r, s.dpi, j, tile.windows.len()) {
                            layers[i].push(p)
                        }
                    }
                }
            }
            let motion = s.motion;
            previous = Some((s, folded));
            let from = amount;
            let mut to = [0.; MAX_CARDS];
            if !folded
                && let Some(i) = hosts.iter().position(|h| h.0 as isize == HOVER.get())
                && i < rects.len()
            {
                to[i] = 1.;
            }
            let zoom = from != to;
            let reveal = changed.iter().any(|&i| !layers[i].is_empty());
            if !changed.is_empty() {
                crate::metric(
                    &a,
                    "stage_previews",
                    layers.iter().map(Vec::len).sum::<usize>() as f64,
                );
            }
            if !zoom && !reveal {
                continue;
            }
            let mut drawn: Vec<_> = rects
                .iter()
                .zip(&from)
                .map(|(r, &v)| magnified(r, v))
                .collect();
            let worker = GetCurrentThread();
            let raised = motion && SetThreadPriority(worker, THREAD_PRIORITY_ABOVE_NORMAL).is_ok();
            let started = Instant::now();
            let mut last = started;
            let mut frames = Vec::with_capacity(72);
            loop {
                let f = if motion {
                    (started.elapsed().as_secs_f64() / 0.145).min(1.)
                } else {
                    1.
                };
                let ease = 1. - (1. - f).powi(3);
                for (i, r) in rects.iter().enumerate().take(hosts.len()) {
                    let enter = changed.contains(&i);
                    if !enter && from[i] == to[i] {
                        continue;
                    }
                    amount[i] = from[i] + (to[i] - from[i]) * ease;
                    let dest = magnified(r, amount[i]);
                    if dest != drawn[i] {
                        let h = hosts[i];
                        let _ = SetWindowPos(
                            h,
                            None,
                            dest.x,
                            dest.y,
                            dest.w,
                            dest.h,
                            SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOCOPYBITS,
                        );
                        let _ = InvalidateRect(Some(h), None, false);
                        let _ = UpdateWindow(h);
                        drawn[i] = dest;
                    }
                    for p in &layers[i] {
                        p.show(if enter { ease } else { 1. }, amount[i]);
                    }
                }
                if f >= 1. {
                    break;
                }
                // Pace with composition, instead of synchronously flushing all
                // in-flight DWM work. A lost or quiescent display must not hang input.
                if DCompositionWaitForCompositorClock(None, 32) != 0 {
                    crate::metric(&a, "stage_clock_timeout", 1.);
                    if DwmFlush().is_err() {
                        thread::sleep(Duration::from_millis(6));
                    }
                }
                let now = Instant::now();
                frames.push((now - last).as_secs_f64() * 1000.);
                last = now;
                for _ in 0..8 {
                    if PeekMessageW(&mut msg, None, WM_MOUSEMOVE, WM_RBUTTONUP, PM_REMOVE).as_bool()
                        || PeekMessageW(&mut msg, None, LEAVE, LEAVE, PM_REMOVE).as_bool()
                    {
                        DispatchMessageW(&msg);
                    } else {
                        break;
                    }
                }
                if PeekMessageW(&mut msg, None, REDRAW, REDRAW, PM_NOREMOVE).as_bool() {
                    // Handle the pointer now. Keep the interpolated size so a
                    // reversed or interrupted hover never jumps to an endpoint.
                    for &i in &changed {
                        for p in &layers[i] {
                            p.show(1., amount[i]);
                        }
                    }
                    break;
                }
            }
            if raised {
                let _ = SetThreadPriority(worker, THREAD_PRIORITY_NORMAL);
            }
            if zoom {
                for ms in frames.iter().skip(1) {
                    crate::metric(&a, "stage_hover_ms", *ms);
                }
            }
            // Time to the first clock edge can be a partial refresh interval.
            for (i, ms) in frames.into_iter().enumerate() {
                crate::metric(
                    &a,
                    if i == 0 {
                        "stage_first_ms"
                    } else {
                        "stage_frame_ms"
                    },
                    ms,
                )
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cards_fit_short_negative_and_scaled_screens() {
        for (x, y, w, h, dpi) in [
            (-1920, 0, 1920, 1080, 120),
            (0, -1600, 2560, 1516, 168),
            (0, 0, 1280, 700, 192),
        ] {
            for n in 1..=MAX_CARDS + 2 {
                let s = Scene {
                    area: Rect { x, y, w, h },
                    dpi,
                    dark: true,
                    motion: true,
                    folded: false,
                    cards: vec![
                        Tile {
                            id: 0,
                            windows: vec![]
                        };
                        n
                    ],
                };
                let r = geometry(&s, false);
                assert_eq!(r.len(), n.min(capacity(&s.area, dpi)));
                let large: Vec<_> = r.iter().map(|b| magnified(b, 1.)).collect();
                assert!(large.iter().all(|a| a.x + a.w < x + gutter(&s.area, dpi)
                    && a.y >= y
                    && a.y + a.h <= y + h));
                assert!(large.windows(2).all(|p| p[0].y + p[0].h < p[1].y));
                assert!(
                    r.iter().all(|a| a.x >= x
                        && a.x + a.w <= x + w / 5
                        && a.y >= y
                        && a.y + a.h <= y + h)
                );
                assert!(r.windows(2).all(|p| p[0].y + p[0].h < p[1].y));
                assert_eq!(geometry(&s, true)[0].x, x);
            }
        }
    }
    #[test]
    fn five_cards_at_full_height_and_fewer_on_small_workareas() {
        let monitor = Rect {
            x: 0,
            y: 0,
            w: 2560,
            h: 1600,
        };
        let band = card_area(&monitor, 168, &Settings::default());
        assert_eq!(capacity(&band, 168), 5);
        assert_eq!(card_rects(&band, 168, 8, false).len(), 5);
        assert_eq!(
            capacity(
                &Rect {
                    h: 700,
                    ..monitor.clone()
                },
                192
            ),
            3
        );
        assert_eq!(
            capacity(
                &Rect {
                    h: 320,
                    ..monitor.clone()
                },
                192
            ),
            2
        );
        let stack = card_rects(&band, 168, 5, false);
        for card in &stack {
            let zoom = magnified(card, 1.);
            assert!(zoom.y >= band.y && zoom.y + zoom.h <= band.y + band.h);
            assert!(zoom.x + zoom.w + px(10, 168) <= gutter(&monitor, 168));
        }
    }
    #[test]
    fn magnification_keeps_cursor_hit_and_gap() {
        let a = Rect {
            x: -2560,
            y: 100,
            w: 231,
            h: 194,
        };
        let b = Rect {
            y: 315,
            ..a.clone()
        };
        let large = magnified(&a, 1.);
        assert_eq!(large.x, a.x);
        assert!(large.y < a.y && large.w > a.w && large.y + large.h > a.y + a.h);
        assert!(large.y + large.h < magnified(&b, 1.).y);
        assert_eq!(magnified(&a, 0.), a);
    }
    #[test]
    fn title_changes_do_not_recreate_dwm_layers() {
        let a = Tile {
            id: 1,
            windows: vec![Window {
                hwnd: 5,
                pid: 2,
                born: "a".into(),
                ..Default::default()
            }],
        };
        let mut b = a.clone();
        b.windows[0].title = "playing".into();
        b.windows[0].rect.x = 422;
        assert_eq!(a, b);
        b.windows[0].born = "b".into();
        assert_ne!(a, b);
    }
}
