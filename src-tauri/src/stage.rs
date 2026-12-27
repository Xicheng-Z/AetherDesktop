//! Automatic and manual sessions share identity checks, an on-disk restore
//! journal and a single owner for window placement and transitions.
use crate::{Engine, Res, events, model::*, native, notify, shelf, ui, workspace};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    sync::atomic::Ordering::*,
    time::{Duration, Instant},
};
use tauri::{AppHandle, Emitter, Manager};

#[derive(Clone, Deserialize)]
pub struct Member {
    pub window: Window,
    pub group: u8,
}
#[derive(Default, Clone)]
pub struct Session {
    members: Vec<Member>,
    pub active: u8,
    pub automatic: bool,
    preferred: isize,
    wide: bool,
    last_canvas: Option<Rect>,
    adjusted: HashMap<isize, Rect>,
    enlarged: HashSet<isize>,
    order: Vec<u8>,
    screen: Screen,
    generation: u64,
    transitioning: bool,
    pub issue: String,
}
#[derive(Serialize, Clone)]
pub struct State {
    active: u8,
    groups: Vec<Group>,
    recovery: bool,
    issue: String,
}
#[derive(Serialize, Clone)]
pub struct Group {
    id: u8,
    windows: Vec<Window>,
}
pub fn snapshot(st: &Engine) -> State {
    let s = st.stage.lock().unwrap();
    State {
        active: s.active,
        recovery: s.active == 0 && st.store.lock().unwrap().stage.is_some(),
        groups: s
            .order
            .iter()
            .map(|&id| Group {
                id,
                windows: s
                    .members
                    .iter()
                    .filter(|m| m.group == id)
                    .map(|m| m.window.clone())
                    .collect(),
            })
            .collect(),
        issue: s.issue.clone(),
    }
}
pub fn changed(a: &AppHandle) {
    let st = a.state::<Engine>();
    {
        let mut panel = st.panel.lock().unwrap();
        if panel.sleeping || (panel.ready && !panel.visible && panel.route.page.is_empty()) {
            panel.stage_dirty = true;
            return;
        }
        panel.stage_dirty = false;
    }
    let _ = a.emit_to("main", "stage-state", snapshot(&st));
}
fn checked_members(rows: &[Member], live: &[Window]) -> Res<Vec<Member>> {
    if !(2..=12).contains(&rows.len()) {
        return Err("请选择 2 至 12 个窗口".into());
    }
    let mut seen = HashSet::new();
    let mut count = [0; 6];
    let mut result = vec![];
    for item in rows {
        if !(1..=5).contains(&item.group) || !seen.insert(item.window.hwnd) {
            return Err("分组或窗口重复，请刷新".into());
        }
        count[item.group as usize] += 1;
        if count[item.group as usize] > 4 {
            return Err("每组最多 4 个窗口".into());
        }
        let w = live
            .iter()
            .find(|v| v.same_live(&item.window))
            .ok_or("窗口已变化，请刷新后重新选择")?;
        result.push(Member {
            window: w.clone(),
            group: item.group,
        });
    }
    if count.iter().filter(|v| **v > 0).count() < 2 {
        return Err("至少需要两个组".into());
    }
    Ok(result)
}
fn layout_area<'a>(screen: &'a Screen, settings: &Settings) -> &'a Rect {
    if settings.stage_desktop && screen.bounds.w > 0 && screen.bounds.h > 0 {
        &screen.bounds
    } else {
        &screen.work
    }
}
// Reposition ordinary windows without resizing. Explicitly enlarged windows
// and applications too wide for the reserved column keep their dimensions.
fn avoid_shelf(r: &Rect, area: &Rect, dpi: u32, expanded: bool) -> Rect {
    let mut result = r.clone();
    let left = area.x + shelf::gutter(area, dpi);
    if !expanded && r.x < left && r.x + r.w > area.x && left + r.w <= area.x + area.w {
        result.x = left;
    }
    result
}
fn canvas(screen: &Screen, settings: &Settings, count: usize) -> Vec<Rect> {
    let area = layout_area(screen, settings);
    let px = |n: i32| ((n as i64 * screen.dpi as i64 + 48) / 96) as i32;
    let inset = if settings.stage_wide && !settings.stage_recent {
        px(14).min(area.w / 5)
    } else {
        shelf::gutter(area, screen.dpi)
    };
    let gap = px(9).min(area.h / 20);
    let bottom = if settings.dock && settings.hide == "never" {
        px((settings.margin + settings.size + 30) as i32)
    } else {
        px(28)
    };
    let left = area.x + inset;
    let top = area.y
        + px(if settings.stage_desktop {
            39
        } else if settings.stage_wide {
            12
        } else {
            25
        })
        .min(area.h / 8);
    let width = area.w
        - inset
        - if settings.stage_wide {
            px(14).min(area.w / 10)
        } else {
            inset.min((area.w / 13).max(1))
        };
    let height = (area.y + area.h - top - bottom.min(area.h / 3)).max(1);
    (0..count)
        .map(|i| {
            let (cols, rows, c, r) = match count {
                1 => (1, 1, 0, 0),
                2 => (2, 1, i as i32, 0),
                3 if i == 0 => (2, 1, 0, 0),
                3 => (2, 2, 1, i as i32 - 1),
                _ => (2, 2, i as i32 % 2, i as i32 / 2),
            };
            let x = c * (width + gap) / cols;
            let y = r * (height + gap) / rows;
            Rect {
                x: left + x,
                y: top + y,
                w: ((c + 1) * (width + gap) / cols - x - gap).max(1),
                h: ((r + 1) * (height + gap) / rows - y - gap).max(1),
            }
        })
        .collect()
}

#[tauri::command]
pub async fn stage_start(app: AppHandle, members: Vec<Member>) -> Res<()> {
    let st = app.state::<Engine>();
    let settings = st.store.lock().unwrap().profile.settings.clone();
    if st.paused.load(Acquire) || st.quiet.load(Acquire) || !settings.stage || !settings.workspace {
        return Err("请先启用工作空间与台前调度，并退出暂停或专注模式".into());
    }
    if settings.stage_auto {
        return Err("请先关闭自动管理，再使用手动分组".into());
    }
    let live = native::windows();
    let members = checked_members(&members, &live)?;
    for item in &members {
        native::check(&item.window)?;
    }
    let screen = native::at_cursor().ok_or("未找到显示器")?;
    let mut order: Vec<u8> = members.iter().map(|v| v.group).collect();
    order.sort_unstable();
    order.dedup();
    let active = order[0];
    {
        let mut s = st.stage.lock().unwrap();
        let mut db = st.store.lock().unwrap();
        if st.busy.load(Acquire) || s.active != 0 || db.stage.is_some() {
            return Err("请先结束现有调度或恢复上次布局".into());
        }
        let original = live
            .into_iter()
            .filter(|w| members.iter().any(|m| m.window.same_live(w)))
            .collect();
        db.save_stage(Some(original))?;
        *s = Session {
            members,
            active,
            order,
            screen,
            generation: s.generation + 1,
            ..Default::default()
        };
    }
    events::rebind();
    arrange(&app, active, true, true)
}

/// A Dock click should select the group through the same transition
/// as the native shelf, rather than restoring one window ahead of it.
pub fn activate_member(app: &AppHandle, w: &Window, dismiss: bool) -> Res<bool> {
    let st = app.state::<Engine>();
    let id = {
        let mut s = st.stage.lock().unwrap();
        let Some(id) = s
            .members
            .iter()
            .find(|m| m.window.same_live(w) && m.group != s.active)
            .map(|m| m.group)
        else {
            return Ok(false);
        };
        s.preferred = w.hwnd;
        id
    };
    arrange(app, id, false, dismiss)?;
    Ok(true)
}
pub fn return_to_front(a: &AppHandle) {
    let st = a.state::<Engine>();
    if st.busy.load(Acquire) || st.paused.load(Acquire) {
        return;
    }
    let current = {
        let Ok(s) = st.stage.try_lock() else { return };
        if s.transitioning || s.active == 0 {
            return;
        }
        s.members
            .iter()
            .find(|m| m.group == s.active)
            .map(|m| m.window.clone())
    };
    if let Some(w) = current
        && let Some(actual) = native::window(native::handle(w.hwnd))
        && actual.same_live(&w)
        && !actual.minimized
    {
        focus(Some(&actual));
    }
}
fn focus(w: Option<&Window>) {
    if let Some(w) = w
        && let Ok(h) = native::check(w)
    {
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::SetForegroundWindow(h);
        }
    }
}
fn arrange(a: &AppHandle, id: u8, reflow: bool, dismiss: bool) -> Res<()> {
    let start = Instant::now();
    let st = a.state::<Engine>();
    let settings = st.store.lock().unwrap().profile.settings.clone();
    if st.paused.load(Acquire) || !settings.stage || !settings.workspace {
        return Err("台前调度已暂停".into());
    }
    let mut targets = Vec::new();
    let mut deferred = vec![];
    let handoff;
    let epoch;
    let mut failed = 0;
    let mut bring = None;
    {
        let mut s = st.stage.lock().unwrap();
        if s.automatic != settings.stage_auto || id == 0 || !s.order.contains(&id) {
            return Err("此窗口组已失效".into());
        }
        let screens = native::screens();
        let screen = screens
            .iter()
            .find(|x| {
                if s.screen.device.is_empty() {
                    x.id == s.screen.id
                } else {
                    x.device == s.screen.device
                }
            })
            .or_else(|| screens.iter().find(|x| x.primary))
            .or_else(|| screens.first())
            .ok_or("未找到显示器")?
            .clone();
        let reflow = reflow || screen != s.screen;
        s.screen = screen.clone();
        let live = native::windows();
        let valid = |m: &Member| live.iter().find(|w| w.same_live(&m.window));
        let count = s
            .members
            .iter()
            .filter(|m| m.group == id && valid(m).is_some())
            .count();
        if count == 0 {
            return Err("组内窗口已关闭，请切换其他组或结束调度".into());
        }
        let layout = canvas(&screen, &settings, count);
        let mut cursor = 0;
        let old = s.active;
        let other_count = s.order.len().saturating_sub(1);
        let mut surface = screen.clone();
        if settings.stage_desktop {
            surface.work = screen.bounds.clone();
        }
        let band = shelf::card_area(&surface.work, screen.dpi, &settings);
        let cards = shelf::card_rects(&band, screen.dpi, other_count, !settings.stage_recent);
        let clicked = s
            .order
            .iter()
            .filter(|g| **g != old)
            .position(|&g| g == id)
            .unwrap_or(0)
            .min(cards.len() - 1);
        let animate = old != id && settings.stage_flight && settings.motion && !settings.eco;
        let mut paths = vec![];
        let mut placements = vec![];
        let had_layout = s.last_canvas.is_some();
        s.adjusted.clear();
        if reflow {
            s.enlarged.clear();
        }
        let expanded = s.enlarged.clone();
        s.wide = settings.stage_wide;
        s.last_canvas = canvas(&screen, &settings, 1).pop();
        s.active = id;
        s.order.retain(|n| *n != id);
        s.order.insert(0, id);
        s.generation += 1;
        epoch = s.generation;
        s.transitioning = true;
        let preferred = std::mem::take(&mut s.preferred);
        for m in &mut s.members {
            let Some(now) = valid(m) else { continue };
            let mut goal = now.clone();
            if m.group != id {
                if now.minimized {
                    continue;
                }
                // Preserve manual size and position on the next visit to a group.
                if !reflow && m.group == old {
                    m.window = now.clone();
                }
                goal.minimized = true;
            } else {
                goal.minimized = false;
                let retain = !reflow && m.window.screen == screen && !m.window.minimized;
                goal.maximized = (retain && m.window.maximized)
                    || (old == id && had_layout && now.maximized && !now.minimized);
                goal.screen = screen.clone();
                goal.rect = if retain {
                    if settings.stage_recent {
                        avoid_shelf(
                            &m.window.rect,
                            &surface.work,
                            screen.dpi,
                            goal.maximized || expanded.contains(&now.hwnd),
                        )
                    } else {
                        m.window.rect.clone()
                    }
                } else {
                    layout[cursor].clone()
                };
                cursor += 1;
                m.window = goal.clone();
                if bring.is_none() || now.hwnd == preferred {
                    bring = Some(now.clone());
                }
            }
            if animate {
                if m.group == old && !now.minimized {
                    let origin = native::real_rect(native::handle(now.hwnd))
                        .unwrap_or_else(|| now.rect.clone());
                    paths.push((now.clone(), origin, cards[0].clone(), false));
                } else if m.group == id {
                    paths.push((now.clone(), cards[clicked].clone(), goal.rect.clone(), true));
                }
            }
            placements.push((now.clone(), goal));
        }
        handoff = if animate && !paths.is_empty() {
            crate::flight::play(a, &surface, paths)
        } else {
            None
        };
        let playing = handoff.is_some();
        if playing && settings.stage_desktop {
            crate::desktop::hold();
        }
        if !playing {
            crate::flight::cancel();
        }
        for (now, goal) in placements {
            if playing && !goal.minimized {
                deferred.push((now, goal));
            } else if native::place(&now, &goal, &goal.screen, &goal.rect).is_ok() {
                targets.push(goal);
            } else {
                failed += 1;
            }
        }
        // Initialize the normal geometry for groups that have not yet been brought forward.
        if reflow {
            for group in s.order.clone() {
                if group == id {
                    continue;
                }
                let count = s.members.iter().filter(|m| m.group == group).count();
                for (m, r) in s
                    .members
                    .iter_mut()
                    .filter(|m| m.group == group)
                    .zip(canvas(&screen, &settings, count))
                {
                    m.window.rect = r;
                    m.window.screen = screen.clone();
                    m.window.maximized = false;
                    m.window.minimized = false;
                }
            }
        }
        s.issue.clear();
    }
    if dismiss {
        ui::hide(a);
    }
    if !dismiss && a.state::<Engine>().panel.lock().unwrap().visible {
        bring = None
    }
    if deferred.is_empty() {
        focus(bring.take().as_ref());
    }
    crate::metric(
        a,
        "stage_dispatch_ms",
        start.elapsed().as_secs_f64() * 1000.,
    );
    events::immediate();
    changed(a);
    let app = a.clone();
    std::thread::spawn(move || {
        let st = app.state::<Engine>();
        if !deferred.is_empty() {
            // Let DWM travel first. Never run a late restore after another
            // selection, a pause or an exit.
            if let Some(ref ticket) = handoff {
                ticket.await_landing();
            }
            {
                let s = st.stage.lock().unwrap();
                if s.generation != epoch || s.active != id || st.paused.load(Acquire) {
                    return;
                }
                for (now, goal) in deferred {
                    if native::place(&now, &goal, &goal.screen, &goal.rect).is_ok() {
                        targets.push(goal)
                    } else {
                        failed += 1;
                    }
                }
                focus(bring.as_ref());
                if let Some(ref ticket) = handoff {
                    ticket.shown();
                }
            }
        }
        let mut corrected = HashSet::new();
        for pass in 0..4 {
            std::thread::sleep(Duration::from_millis([9, 18, 40, 156][pass]));
            let mut s = st.stage.lock().unwrap();
            if s.generation != epoch || s.active == 0 {
                return;
            }
            let mut ok = 0;
            for target in &targets {
                let Some(now) =
                    native::window(native::handle(target.hwnd)).filter(|v| v.same_live(target))
                else {
                    continue;
                };
                if now.minimized == target.minimized
                    && (target.minimized
                        || (target.maximized && now.maximized && now.screen.id == target.screen.id)
                        || (!target.maximized
                            && !now.maximized
                            && now.screen.id == target.screen.id
                            && workspace::near(&now.rect, &target.rect)))
                {
                    ok += 1;
                } else if pass < 3
                    && !target.maximized
                    && !target.minimized
                    && !now.minimized
                    && !now.maximized
                    && corrected.insert(target.hwnd)
                {
                    native::correct_normal(&now, &target.rect);
                }
            }
            if pass < 3 && ok != targets.len() {
                continue;
            }
            let missing = failed + targets.len() - ok;
            s.transitioning = false;
            if missing > 0 {
                s.issue =
                    format!("有 {missing} 个窗口未达到目标位置，应用可能限制尺寸或拒绝操作。");
            }
            drop(s);
            crate::metric(
                &app,
                "stage_readback_ms",
                start.elapsed().as_secs_f64() * 1000.,
            );
            crate::metric(&app, "stage_verified", ok as f64);
            crate::metric(&app, "stage_unconfirmed", missing as f64);
            if missing > 0 {
                changed(&app);
            }
            events::refresh();
            break;
        }
    });
    Ok(())
}

#[tauri::command]
pub async fn stage_enroll(app: AppHandle, window: Window, independent: bool) -> Res<()> {
    let st = app.state::<Engine>();
    let active = {
        let mut s = st.stage.lock().unwrap();
        if s.automatic || s.active == 0 || s.members.len() >= 12 || st.paused.load(Acquire) {
            return Err("未开始调度或已达 12 个窗口".into());
        }
        if s.members.iter().any(|v| v.window.same_live(&window)) {
            return Err("窗口已在调度中".into());
        }
        let w = native::window(native::check(&window)?)
            .filter(|v| v.same_live(&window))
            .ok_or("该窗口已失效")?;
        let group = if independent {
            (1..=5)
                .find(|n| !s.order.contains(n))
                .ok_or("最多 5 个分组")?
        } else {
            if s.members.iter().filter(|m| m.group == s.active).count() >= 4 {
                return Err("前台组已有 4 个窗口".into());
            }
            s.active
        };
        let mut db = st.store.lock().unwrap();
        let mut original = db.stage.clone().ok_or("原布局不可用")?;
        original.push(w.clone());
        db.save_stage(Some(original))?;
        if independent {
            s.order.push(group);
        }
        s.members.push(Member { window: w, group });
        s.active
    };
    arrange(&app, active, true, false)
}
#[tauri::command]
pub async fn stage_change(app: AppHandle, action: String, group: u8, hwnd: isize) -> Res<()> {
    change(&app, &action, group, hwnd, action == "switch")
}
pub fn change(a: &AppHandle, action: &str, group: u8, hwnd: isize, dismiss: bool) -> Res<()> {
    if action == "end" {
        if crate::settings_for(a).stage_auto
            && a.state::<Engine>().stage.lock().unwrap().active != 0
        {
            crate::save(a, |p| {
                p.settings.stage_auto = false;
                Ok(())
            })?;
        }
        return end(a, true);
    }
    if action == "switch" {
        return arrange(a, group, false, dismiss);
    }
    let active = {
        let st = a.state::<Engine>();
        let mut s = st.stage.lock().unwrap();
        let active = s.active;
        if active == 0 {
            return Err("台前调度尚未分组".into());
        }
        let source = s
            .members
            .iter()
            .position(|m| m.window.hwnd == hwnd && m.group == group)
            .ok_or("未找到该窗口")?;
        native::check(&s.members[source].window)?;
        let dest = match action {
            "join" if group != active => {
                if s.members.iter().filter(|m| m.group == active).count() >= 4 {
                    return Err("前台组已有 4 个窗口".into());
                }
                active
            }
            "split" if s.members.iter().filter(|m| m.group == group).count() > 1 => {
                let n = (1..=if s.automatic { 254 } else { 5 })
                    .find(|i| !s.order.contains(i))
                    .ok_or("已达到 5 个组")?;
                s.order.push(n);
                n
            }
            _ => return Err("无法调整分组".into()),
        };
        s.members[source].group = dest;
        if !s.members.iter().any(|m| m.group == group) {
            s.order.retain(|i| *i != group);
        }
        active
    };
    arrange(a, active, true, dismiss)
}
// The restore worker sees only eligible windows. Its residual list cannot
// replace the entire journal: keep omitted originals until their identities
// are known to have expired. Preserve the original stacking order on retry.
fn pending_restore(
    originals: Vec<Window>,
    attempted: &[Window],
    unresolved: &[Window],
    possibly_present: impl Fn(&Window) -> bool,
) -> Vec<Window> {
    originals
        .into_iter()
        .filter(|w| {
            (!attempted.iter().any(|v| v.same_live(w)) || unresolved.iter().any(|v| v.same_live(w)))
                && possibly_present(w)
        })
        .collect()
}

pub fn end(a: &AppHandle, update: bool) -> Res<()> {
    let st = a.state::<Engine>();
    let mut s = st.stage.lock().unwrap();
    crate::flight::cancel();
    crate::desktop::hide();
    let Some(originals) = st.store.lock().unwrap().stage.clone() else {
        return Ok(());
    };
    let live = native::windows();
    let windows: Vec<_> = originals
        .iter()
        .filter(|w| live.iter().any(|v| v.same_live(w)))
        .cloned()
        .collect();
    let mut unresolved = windows.clone();
    let mut failure = None;
    if !windows.is_empty() {
        let plan = workspace::plan(
            Space {
                id: "undo".into(),
                windows: windows.clone(),
                ..Default::default()
            },
            &live,
            true,
        );
        let choices: Vec<_> = plan
            .slots
            .iter()
            .map(|slot| {
                let w = &slot.target;
                workspace::Choice {
                    hwnd: w.hwnd,
                    pid: w.pid,
                    born: w.born.clone(),
                    launch: false,
                }
            })
            .collect();
        let report = workspace::apply(
            &plan,
            &choices,
            false,
            |left| {
                unresolved = left.map(|sp| sp.windows).unwrap_or_default();
                Ok(())
            },
            || false,
        );
        match report {
            Ok(report) => crate::metric(a, "stage_restored", report.applied as f64),
            Err(reason) => failure = Some(reason),
        }
    }
    let remaining = pending_restore(originals, &windows, &unresolved, native::possibly_present);
    crate::metric(a, "stage_pending", remaining.len() as f64);
    let issue = if remaining.is_empty() {
        String::new()
    } else {
        let reason = failure.as_deref().unwrap_or("部分窗口暂不可见或未确认位置");
        format!(
            "{reason}。已保留 {} 个窗口的原布局，回到对应桌面并显示窗口后可重试。",
            remaining.len()
        )
    };
    st.store
        .lock()
        .unwrap()
        .save_stage((!remaining.is_empty()).then_some(remaining))?;
    *s = Session {
        generation: s.generation + 1,
        issue,
        ..Default::default()
    };
    drop(s);
    if update {
        events::rebind();
        notify(a);
    }
    Ok(())
}

// Preserve user merges and splits. Only new identities use the default
// same-application grouping. Reserve group zero for passive recent previews.
fn allocate(members: &[Member], w: &Window) -> Option<u8> {
    members
        .iter()
        .find(|m| m.window.same_app(w) && members.iter().filter(|n| n.group == m.group).count() < 4)
        .map(|m| m.group)
        .or_else(|| (1..=254).find(|g| members.iter().all(|m| m.group != *g)))
}

// A window that reappears after a clean shutdown must not overwrite the
// original restore rectangle with a temporary, stage-managed rectangle.
fn extend_originals(originals: &mut Vec<Window>, added: Vec<Window>) {
    for w in added {
        if !originals.iter().any(|old| old.same_live(&w)) {
            originals.push(w);
        }
    }
}
enum Update {
    None,
    Layout(u8, bool),
    End,
}
fn automatic_update(
    st: &Engine,
    session: &mut Session,
    live: &[Window],
    screen: &Screen,
    fg: isize,
    settings: &Settings,
) -> Res<Update> {
    if session.transitioning || st.busy.load(Acquire) || (session.active != 0 && !session.automatic)
    {
        return Ok(Update::None);
    }
    let mut db = st.store.lock().unwrap();
    if !db.profile.settings.stage_auto
        || !db.profile.settings.stage
        || !db.profile.settings.workspace
        || st.paused.load(Acquire)
        || st.quiet.load(Acquire)
        || (session.active == 0 && db.hold_auto)
    {
        return Ok(Update::None);
    }
    let mut next = None;
    let mut added = Vec::new();
    let mut dropped = false;
    // No journal or SQLite write for mere title changes. A hidden HWND may
    // still belong to this group on another virtual desktop.
    if session
        .members
        .iter()
        .any(|m| native::pid(native::handle(m.window.hwnd)) != m.window.pid)
    {
        let mut copy = session.clone();
        copy.members
            .retain(|m| native::pid(native::handle(m.window.hwnd)) == m.window.pid);
        copy.order
            .retain(|g| copy.members.iter().any(|m| m.group == *g));
        dropped = true;
        next = Some(copy);
    }
    for w in live {
        if w.screen.id != screen.id
            || next
                .as_ref()
                .unwrap_or(session)
                .members
                .iter()
                .any(|m| m.window.same_live(w))
            || !native::automatic_candidate(w)
        {
            continue;
        }
        let draft = next.get_or_insert_with(|| session.clone());
        let Some(group) = allocate(&draft.members, w) else {
            continue;
        };
        draft.members.push(Member {
            window: w.clone(),
            group,
        });
        if !draft.order.contains(&group) {
            draft.order.push(group)
        }
        added.push(w.clone());
    }
    let layout_changed = session.active != 0
        && (session.screen != *screen
            || session.wide != settings.stage_wide
            || session.last_canvas != canvas(screen, settings, 1).pop());
    if next.is_none() {
        if layout_changed {
            session.screen = screen.clone();
            return Ok(Update::Layout(session.active, true));
        }
        return Ok(Update::None);
    }
    let mut next = next.unwrap();
    if next.members.is_empty() {
        return Ok(Update::End);
    }
    let matches = |w: &Window| {
        next.members
            .iter()
            .find(|m| m.window.same_live(w))
            .map(|m| m.group)
    };
    let front = live
        .iter()
        .filter(|w| !w.minimized && w.hwnd == fg)
        .find_map(matches);
    let valid_old = next.order.contains(&session.active);
    let visible = live.iter().filter(|w| !w.minimized).find_map(matches);
    if session.active == 0 && visible.is_none() {
        return Ok(Update::None);
    }
    let id = front
        .or({
            if valid_old {
                Some(session.active)
            } else {
                visible
            }
        })
        .unwrap_or(next.order[0]);
    let mut originals = db.stage.clone().unwrap_or_default();
    if dropped || session.active == 0 {
        originals.retain(|w| {
            next.members.iter().any(|m| m.window.same_live(w)) || native::possibly_present(w)
        });
    }
    extend_originals(&mut originals, added);
    db.save_stage(Some(originals))?;
    next.automatic = true;
    next.screen = screen.clone();
    if !valid_old {
        next.active = id;
    }
    *session = next;
    Ok(Update::Layout(id, true))
}
pub fn group_fullscreen(st: &Engine, screen: &Screen) -> bool {
    let Ok(s) = st.stage.try_lock() else {
        return false;
    };
    if s.active == 0 || s.transitioning {
        return false;
    }
    let b = &screen.bounds;
    s.members.iter().filter(|m| m.group == s.active).any(|m| {
        let h = native::handle(m.window.hwnd);
        native::pid(h) == m.window.pid
            && native::foreground_rect(h).is_some_and(|r| {
                r.x <= b.x && r.y <= b.y && r.x + r.w >= b.x + b.w && r.y + r.h >= b.y + b.h
            })
    })
}
fn rotate_groups(order: &mut [u8], active: u8, limit: usize, down: bool) -> bool {
    if active == 0 || order.first() != Some(&active) || order.len() <= limit + 1 {
        return false;
    }
    if down {
        order[1..].rotate_left(1)
    } else {
        order[1..].rotate_right(1)
    }
    true
}
pub fn scroll_groups(a: &AppHandle, down: bool) {
    let st = a.state::<Engine>();
    let settings = crate::settings_for(a);
    let Ok(mut s) = st.stage.try_lock() else {
        return;
    };
    if s.transitioning || st.paused.load(Acquire) {
        return;
    }
    let active = s.active;
    let dpi = s.screen.dpi;
    let band = shelf::card_area(layout_area(&s.screen, &settings), dpi, &settings);
    if rotate_groups(&mut s.order, active, shelf::capacity(&band, dpi), down) {
        drop(s);
        events::immediate();
        changed(a);
    }
}
pub fn sync(
    a: &AppHandle,
    live: &[Window],
    (screen, screens): (&Screen, &[Screen]),
    fg: isize,
    settings: &Settings,
    hidden: bool,
    update: bool,
) {
    let st = a.state::<Engine>();
    if hidden
        || !settings.stage
        || !settings.workspace
        || st.paused.load(Acquire)
        || st.quiet.load(Acquire)
    {
        crate::flight::cancel();
        crate::desktop::hide();
        shelf::clear();
        return;
    }
    let Ok(mut s) = st.stage.try_lock() else {
        return;
    };
    if settings.stage_auto && update {
        let before = s.members.len();
        match automatic_update(&st, &mut s, live, screen, fg, settings) {
            Ok(Update::Layout(id, reflow)) => {
                let count = s.order.len();
                let added = s.members.len().saturating_sub(before);
                drop(s);
                crate::metric(a, "auto_added", added as f64);
                crate::metric(a, "auto_groups", count as f64);
                if let Err(error) = arrange(a, id, reflow, false) {
                    st.stage.lock().unwrap().issue = error;
                    changed(a);
                }
                return;
            }
            Ok(Update::End) => {
                drop(s);
                let _ = end(a, true);
                return;
            }
            Ok(Update::None) => {}
            Err(e) => {
                s.issue = e;
                drop(s);
                changed(a);
                return;
            }
        }
    }
    if s.active != 0 && !s.transitioning && !s.automatic {
        let before = s.members.len();
        // Absence from the current virtual desktop is not a close event.
        s.members
            .retain(|m| native::pid(native::handle(m.window.hwnd)) == m.window.pid);
        let resized =
            !screens.contains(&s.screen) || canvas(&s.screen, settings, 1).pop() != s.last_canvas;
        if before != s.members.len() || resized {
            let retained: HashSet<_> = s.members.iter().map(|m| m.group).collect();
            s.order.retain(|g| retained.contains(g));
            let next = s.order.first().copied();
            drop(s);
            if let Some(id) = next {
                if arrange(a, id, true, false).is_err() {
                    changed(a);
                }
            } else {
                let _ = end(a, true);
            }
            return;
        }
    }
    let mut groups = vec![];
    let screen = if s.active != 0 {
        s.screen.clone()
    } else {
        screen.clone()
    };
    if s.active != 0 {
        if !s.transitioning
            && let Some(w) = live.iter().find(|w| w.hwnd == fg && !w.minimized)
            && let Some(m) = s
                .members
                .iter()
                .find(|m| m.window.same_live(w) && m.group != s.active)
        {
            let id = m.group;
            drop(s);
            let _ = arrange(a, id, false, false);
            return;
        }
        for &group in &s.order {
            if group == s.active {
                continue;
            }
            let entries: Vec<_> = s
                .members
                .iter()
                .filter(|m| m.group == group)
                .filter_map(|m| live.iter().find(|w| w.same_live(&m.window)).cloned())
                .collect();
            if !entries.is_empty() {
                groups.push((group, entries))
            }
        }
    } else {
        for w in live
            .iter()
            .filter(|w| w.hwnd != fg && w.screen.id == screen.id)
        {
            if let Some((_, items)) = groups.iter_mut().find(|(_, items)| items[0].same_app(w)) {
                if items.len() < 4 {
                    items.push(w.clone())
                }
            } else if groups.len() < shelf::MAX_CARDS {
                groups.push((0, vec![w.clone()]));
            }
        }
    }
    let idle = s.active == 0;
    let mut surface = screen.clone();
    if settings.stage_desktop {
        surface.work = surface.bounds.clone();
        let owned = |w: &&Window| {
            s.members
                .iter()
                .any(|m| m.group == s.active && m.window.same_live(w))
                && !w.minimized
        };
        let front = live.iter().rev().find(owned);
        if front.is_some() || !s.transitioning {
            // An independent desktop also exists without a front group.
            // Unmanaged apps must stay above it when automatic mode is off.
            let behind = front
                .or_else(|| {
                    live.iter()
                        .rev()
                        .find(|w| !w.minimized && w.screen.id == screen.id)
                })
                .map_or(0, |w| w.hwnd);
            let dock = if settings.dock {
                st.dock_handle.load(Acquire)
            } else {
                0
            };
            crate::desktop::present(&screen, behind, dock, ui::dark(settings), s.order.len());
        }
    } else {
        crate::desktop::hide()
    }
    let mut yield_to_window = false;
    if !idle && settings.stage_recent && !s.transitioning && !groups.is_empty() {
        let active = s.active;
        for i in 0..s.members.len() {
            let m = &s.members[i];
            if m.group != active {
                continue;
            }
            let hwnd = m.window.hwnd;
            // Reuse the freshly enumerated list. Geometry-only events may
            // arrive without an enumeration, so read the original HWND then.
            let current = if update {
                live.iter().find(|w| w.hwnd == hwnd).cloned()
            } else {
                native::window(native::handle(hwnd))
            };
            let Some(now) = current
                .filter(|w| w.same_live(&m.window) && !w.minimized && w.screen.id == screen.id)
            else {
                continue;
            };
            if now.maximized || shelf::overlaps(&now.rect, &surface.work, screen.dpi) {
                yield_to_window = true;
            }
            if !s.automatic || now.maximized || events::moving(hwnd) {
                continue;
            }
            let wider = now.rect.w > m.window.rect.w + 4;
            let smaller = now.rect.w < m.window.rect.w - 4;
            if wider && shelf::overlaps(&now.rect, &surface.work, screen.dpi) {
                s.enlarged.insert(hwnd);
            } else if smaller
                || now.rect.x >= surface.work.x + shelf::gutter(&surface.work, screen.dpi)
            {
                s.enlarged.remove(&hwnd);
            }
            let next = avoid_shelf(
                &now.rect,
                &surface.work,
                screen.dpi,
                s.enlarged.contains(&hwnd),
            );
            // Each member gets one attempt for a blocked rectangle. A pair
            // of applications that reject placement must not wake each other.
            if next == now.rect {
                s.adjusted.remove(&hwnd);
            } else if s.adjusted.get(&hwnd) != Some(&now.rect) {
                s.adjusted.insert(hwnd, now.rect.clone());
                if native::correct_normal(&now, &next) {
                    events::refresh();
                }
            }
            s.members[i].window = now;
        }
    }
    drop(s);
    shelf::update(
        a,
        &surface,
        settings,
        groups,
        yield_to_window,
        if idle { fg } else { 0 },
    );
}

// Releasing an enrolled group member over the left thumbnail strip detaches
// only that identity. Maximize/snap at the screen edge is not intercepted.
pub fn detach_at_edge(app: &AppHandle, hwnd: isize) {
    let st = app.state::<Engine>();
    let Ok(s) = st.stage.try_lock() else { return };
    let group = s.active;
    if group == 0 || s.transitioning || s.members.iter().filter(|m| m.group == group).count() < 2 {
        return;
    }
    let Some(m) = s
        .members
        .iter()
        .find(|m| m.group == group && m.window.hwnd == hwnd)
    else {
        return;
    };
    let p = native::point();
    let cfg = crate::settings_for(app);
    let area = layout_area(&s.screen, &cfg);
    if p.x < area.x + 6
        || p.x > area.x + shelf::gutter(area, s.screen.dpi)
        || p.y < area.y + 24
        || p.y > area.y + area.h - 24
        || !native::window(native::handle(hwnd)).is_some_and(|v| {
            v.same_live(&m.window)
                && !v.maximized
                && !v.minimized
                && v.rect.w.abs_diff(m.window.rect.w) <= 4
                && v.rect.h.abs_diff(m.window.rect.h) <= 4
        })
    {
        return;
    }
    drop(s);
    let _ = change(app, "split", group, hwnd, false);
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture(hwnd: isize) -> Window {
        Window {
            hwnd,
            pid: 12,
            born: "owned".into(),
            title: "actual".into(),
            ..Default::default()
        }
    }
    #[test]
    fn reappearing_member_keeps_pre_session_position() {
        let mut original = fixture(1);
        original.rect.x = 93;
        let mut current = original.clone();
        current.rect.x = 287;
        let mut prior = vec![original];
        extend_originals(&mut prior, vec![current, fixture(2)]);
        assert_eq!(prior.len(), 2);
        assert_eq!(prior[0].rect.x, 93);
        assert_eq!(prior[1].hwnd, 2);
    }
    #[test]
    fn hidden_and_unconfirmed_members_survive_in_original_order() {
        let originals = (1..=5).map(fixture).collect();
        // 1 verified, 2 hidden, 3 failed placement, 4 closed, 5 replaced.
        let pending = pending_restore(originals, &[fixture(1), fixture(3)], &[fixture(3)], |w| {
            w.hwnd < 4
        });
        assert_eq!(pending, [fixture(2), fixture(3)]);
        let retry = pending_restore(pending, &[fixture(2), fixture(3)], &[], |_| true);
        assert!(retry.is_empty());
    }
    #[test]
    fn no_visible_windows_does_not_discard_the_journal() {
        let originals = vec![fixture(1), fixture(2)];
        let pending = pending_restore(originals.clone(), &[], &[], |_| true);
        assert_eq!(pending, originals);
        assert_eq!(
            pending_restore(originals.clone(), &originals, &originals, |_| true),
            originals
        );
    }
    #[test]
    fn enrollment_uses_real_identity_and_geometry() {
        let live = [fixture(1), fixture(2)];
        let mut first = live[0].clone();
        first.title = "stale".into();
        first.rect.x = 888;
        let mut list = [
            Member {
                window: first,
                group: 1,
            },
            Member {
                window: live[1].clone(),
                group: 2,
            },
        ];
        let verified = checked_members(&list, &live).unwrap();
        assert_eq!(verified[0].window, live[0]);
        list[0].window.born = "recycled".into();
        assert!(checked_members(&list, &live).is_err());
        list[0].window = live[1].clone();
        assert!(checked_members(&list, &live).is_err());
    }
    #[test]
    fn auto_keeps_groups_and_spills_after_four() {
        let mut all = vec![];
        for i in 1..=5 {
            let window = fixture(i);
            let group = allocate(&all, &window).unwrap();
            assert_eq!(group, if i <= 4 { 1 } else { 2 });
            all.push(Member { window, group });
        }
        let mut other = fixture(6);
        other.app.path = r"C:\Test\Other.exe".into();
        assert_eq!(allocate(&all, &other), Some(3));
        all[0].group = 7;
        assert_eq!(allocate(&all, &fixture(8)), Some(7));
        assert_eq!(all[1].group, 1);
    }
    #[test]
    fn group_limits() {
        let live: Vec<_> = (1..=13).map(fixture).collect();
        let mut items: Vec<_> = live
            .iter()
            .map(|w| Member {
                window: w.clone(),
                group: 1,
            })
            .collect();
        assert!(checked_members(&items[..2], &live).is_err());
        items[0].group = 5;
        assert!(checked_members(&items[..5], &live).is_ok());
        assert!(checked_members(&items[..6], &live).is_err());
        assert!(checked_members(&items, &live).is_err());
        items[0].group = 6;
        assert!(checked_members(&items[..2], &live).is_err());
    }
    #[test]
    fn overflowing_groups_can_rotate_without_switching_the_foreground() {
        let mut order = [6, 1, 4, 2, 3, 5, 7, 8];
        let original = order;
        assert!(rotate_groups(&mut order, 6, shelf::MAX_CARDS, true));
        assert_eq!(&order[..6], &[6, 4, 2, 3, 5, 7]);
        assert!(rotate_groups(&mut order, 6, shelf::MAX_CARDS, false));
        assert_eq!(order, original);
        assert!(!rotate_groups(&mut order[..6], 6, shelf::MAX_CARDS, false));
    }
    #[test]
    fn dragged_normal_window_yields_but_an_enlarged_one_keeps_its_size() {
        let area = Rect {
            x: -2560,
            y: 20,
            w: 2560,
            h: 1500,
        };
        let r = Rect {
            x: -2450,
            y: 80,
            w: 720,
            h: 504,
        };
        let aligned = avoid_shelf(&r, &area, 168, false);
        assert_eq!(aligned.x, area.x + shelf::gutter(&area, 168));
        assert_eq!((aligned.y, aligned.w, aligned.h), (r.y, r.w, r.h));
        assert_eq!(avoid_shelf(&aligned, &area, 168, false), aligned);
        assert_eq!(avoid_shelf(&r, &area, 168, true), r);
        let wide = Rect { w: 2450, ..r };
        assert_eq!(avoid_shelf(&wide, &area, 168, false), wide);
    }
    #[test]
    fn tiles_are_disjoint_and_reserve_dock_and_left_strip() {
        for (x, y, w, h, dpi) in [
            (0, 0, 2560, 1516, 168),
            (-1920, 75, 1920, 1032, 96),
            (1200, -2160, 3840, 2080, 192),
            (0, 0, 1365, 735, 144),
        ] {
            let screen = Screen {
                work: Rect { x, y, w, h },
                dpi,
                ..Default::default()
            };
            for n in 1..=4 {
                let tiled = canvas(&screen, &Settings::default(), n);
                assert_eq!(tiled.len(), n);
                for (i, r) in tiled.iter().enumerate() {
                    assert!(r.x >= x + (140 * dpi / 96) as i32 && r.y >= y && r.w > 0 && r.h > 0);
                    assert!(r.x + r.w <= x + w && r.y + r.h <= y + h - (78 * dpi / 96) as i32);
                    for other in &tiled[..i] {
                        assert!(
                            other.x + other.w <= r.x
                                || r.x + r.w <= other.x
                                || other.y + other.h <= r.y
                                || r.y + r.h <= other.y
                        );
                    }
                }
            }
        }
    }
}
