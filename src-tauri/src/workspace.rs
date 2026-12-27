//! Layout only. No document, tab or process state is reconstructed here.
use crate::{model::*, native};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    thread,
    time::{Duration, Instant},
};

#[derive(Clone, Serialize)]
pub struct Slot {
    pub target: Window,
    pub candidates: Vec<Window>,
    pub selected: Option<isize>,
}
#[derive(Clone, Serialize)]
pub struct Plan {
    pub space: Space,
    pub slots: Vec<Slot>,
    pub undo: bool,
}

#[derive(Clone, Deserialize)]
pub struct Choice {
    pub hwnd: isize,
    pub pid: u32,
    pub born: String,
    pub launch: bool,
}
#[derive(Clone, Serialize, Default)]
pub struct Report {
    pub applied: usize,
    pub skipped: usize,
    pub launched: usize,
    pub cancelled: bool,
    pub notes: Vec<String>,
}
fn program_entry(w: &Window) -> bool {
    w.hwnd == 0 && w.pid == 0 && w.born.is_empty() && w.title == w.app.name
}
pub fn plan(space: Space, live: &[Window], undo: bool) -> Plan {
    let mut slots: Vec<_> = space
        .windows
        .iter()
        .map(|w| Slot {
            target: w.clone(),
            candidates: live
                .iter()
                .filter(|v| v.same_app(w) && (!undo || v.same_live(w)))
                .cloned()
                .collect(),
            selected: None,
        })
        .collect();
    let mut used = HashSet::new();
    // Resolve strong identities before titles. Never pair two saved windows to one HWND.
    for pass in 0..3 {
        for slot in &mut slots {
            if slot.selected.is_some() {
                continue;
            }
            let w = &slot.target;
            let matches: Vec<_> = slot
                .candidates
                .iter()
                .filter(|c| {
                    !used.contains(&c.hwnd)
                        && match pass {
                            0 => c.same_live(w),
                            1 => {
                                !undo
                                    && !program_entry(w)
                                    && c.title == w.title
                                    && space
                                        .windows
                                        .iter()
                                        .filter(|x| x.same_app(w) && x.title == w.title)
                                        .count()
                                        == 1
                            }
                            _ => {
                                !undo
                                    && program_entry(w)
                                    && slot.candidates.len() == 1
                                    && space.windows.iter().filter(|x| x.same_app(w)).count() == 1
                            }
                        }
                })
                .collect();
            if matches.len() == 1 {
                let h = matches[0].hwnd;
                used.insert(h);
                slot.selected = Some(h);
            }
        }
    }
    Plan { space, slots, undo }
}
pub fn near(a: &Rect, b: &Rect) -> bool {
    [
        a.x.abs_diff(b.x),
        a.y.abs_diff(b.y),
        a.w.abs_diff(b.w),
        a.h.abs_diff(b.h),
    ]
    .into_iter()
    .all(|d| d <= 4)
}
pub fn map_rect(w: &Window, s: &Screen) -> Rect {
    let old = &w.screen.work;
    let new = &s.work;
    let x = w.rect.x;
    let y = w.rect.y;
    let scale = |n: i32, numerator: i32, denominator: i32| {
        ((n as f64 * numerator as f64) / denominator.max(1) as f64).round() as i32
    };
    let (mut rw, mut rh) = (w.rect.w, w.rect.h);
    let (mut left, mut top) = (x, y);
    if old != new || w.screen.dpi != s.dpi {
        // Keep relative coverage and anchors as the work area changes. All inputs
        // are physical pixels so a second DPI scale would double-enlarge windows.
        rw = scale(rw, new.w, old.w);
        rh = scale(rh, new.h, old.h);
        left = new.x.saturating_add(scale(x - old.x, new.w, old.w));
        top = new.y.saturating_add(scale(y - old.y, new.h, old.h));
    }
    let border = ((s.dpi * 10) / 96) as i32;
    rw = rw.clamp(1, new.w + border * 2);
    rh = rh.clamp(1, new.h + border * 2);
    left = left.clamp(new.x - border, new.x + (new.w - rw + border).max(-border));
    top = top.clamp(new.y - border, new.y + (new.h - rh + border).max(-border));
    Rect {
        x: left,
        y: top,
        w: rw,
        h: rh,
    }
}
fn destination<'a>(screens: &'a [Screen], w: &Window) -> Option<&'a Screen> {
    screens
        .iter()
        .find(|s| {
            if w.screen.device.is_empty() {
                s.id == w.screen.id
            } else {
                s.device == w.screen.device
            }
        })
        .or_else(|| screens.iter().find(|s| s.primary))
        .or_else(|| screens.first())
}
fn stopped(mut report: Report, total: usize) -> Report {
    report.cancelled = true;
    report.skipped = total;
    report
        .notes
        .push("已停止，未移动窗口。已发出的启动请求不会被撤回。".into());
    report
}

// Only an explicitly selected, existing HWND may have siblings. A launch
// request alone never disambiguates which of several new windows to move.
fn sole_candidate<'a>(
    live: &'a [Window],
    target: &Window,
) -> Result<Option<&'a Window>, &'static str> {
    let mut matches = live.iter().filter(|w| w.same_app(target));
    let first = matches.next();
    if matches.next().is_some() {
        return Err("出现多个候选窗口");
    }
    Ok(first)
}

fn wait_for_launch(
    target: &Window,
    cancel: &impl Fn() -> bool,
) -> Result<Option<Window>, &'static str> {
    let until = Instant::now() + Duration::from_secs(6);
    let mut previous: Option<Window> = None;
    loop {
        let delay = Duration::from_millis(if previous.is_some() { 300 } else { 220 });
        thread::sleep(delay.min(until.saturating_duration_since(Instant::now())));
        if cancel() {
            return Ok(None);
        }
        if Instant::now() >= until {
            return Err("等待窗口超时（6 秒）");
        }
        let live = native::windows();
        if cancel() {
            return Ok(None);
        }
        if Instant::now() >= until {
            return Err("等待窗口超时（6 秒）");
        }
        let next = sole_candidate(&live, target)?;
        if let (Some(old), Some(now)) = (&previous, next)
            && now.same_live(old)
        {
            return Ok(Some(now.clone()));
        }
        previous = next.cloned();
    }
}

fn placement_candidate<'a>(
    live: &'a [Window],
    current: &Window,
    launched: bool,
) -> Result<&'a Window, &'static str> {
    if launched {
        sole_candidate(live, current)?
            .filter(|w| w.same_live(current))
            .ok_or("启动后的窗口已关闭或被替换")
    } else {
        live.iter()
            .find(|w| w.same_live(current))
            .ok_or("原窗口已关闭或发生变化")
    }
}

pub fn apply(
    plan: &Plan,
    choices: &[Choice],
    quiet_before: bool,
    mut save: impl FnMut(Option<Space>) -> Result<(), String>,
    cancel: impl Fn() -> bool,
) -> Result<Report, String> {
    if choices.len() != plan.slots.len() {
        return Err("工作空间已更改，请重新预览".into());
    }
    let mut used = HashSet::new();
    let mut pairs = vec![];
    let mut launch = vec![];
    let mut report = Report::default();
    let live = native::windows();
    for (slot, c) in plan.slots.iter().zip(choices) {
        let w = &slot.target;
        if c.hwnd != 0 {
            if c.launch || !used.insert(c.hwnd) {
                return Err("每个窗口只能选择一次".into());
            }
            let Some(current) = live
                .iter()
                .find(|v| v.hwnd == c.hwnd && v.pid == c.pid && v.born == c.born && v.same_app(w))
            else {
                return Err("目标窗口已改变，请重新选择".into());
            };
            if (plan.undo && !current.same_live(w))
                || !slot.candidates.iter().any(|v| v.same_live(current))
            {
                return Err("窗口身份已变更，请重新预览".into());
            }
            pairs.push((current.clone(), w, false));
        } else if c.launch {
            if plan.undo || !slot.candidates.is_empty() || live.iter().any(|v| v.same_app(w)) {
                return Err("应用已存在或禁止启动，请重新预览".into());
            }
            launch.push(w);
        } else {
            report.skipped += 1
        }
    }
    if pairs.is_empty() && launch.is_empty() {
        return Err("未选择要恢复的窗口".into());
    }
    let mut requested = HashSet::new();
    for w in launch {
        if cancel() {
            return Ok(stopped(report, plan.slots.len()));
        }
        let name = &w.app.name;
        if !requested.insert(w.app.path.to_lowercase()) {
            report
                .notes
                .push(format!("{name} · 同一应用只启动一次，请手动打开其余窗口"));
            report.skipped += 1;
            continue;
        }
        // A different launch or an intervening user action may have opened
        // this application while another slot was waiting.
        if native::windows().iter().any(|v| v.same_app(w)) {
            report.skipped += 1;
            report
                .notes
                .push(format!("{name} · 已出现新窗口，未重复启动，请重新选择"));
            continue;
        }
        if cancel() {
            return Ok(stopped(report, plan.slots.len()));
        }
        if let Err(e) = crate::shell::in_sta(|| native::launch(&w.app.path)) {
            report.notes.push(format!("{name} · {e}"));
            report.skipped += 1;
            continue;
        }
        report.launched += 1;
        match wait_for_launch(w, &cancel) {
            Ok(Some(stable)) => pairs.push((stable, w, true)),
            Ok(None) => return Ok(stopped(report, plan.slots.len())),
            Err(reason) => {
                report.notes.push(format!(
                    "{name} · 已请求启动，{reason}，未移动，请稍后重新选择"
                ));
                report.skipped += 1;
            }
        }
    }
    if cancel() {
        return Ok(stopped(report, plan.slots.len()));
    }
    // Re-read on the last boundary before placement. The old geometry may
    // already be seconds out of date after opening slow applications.
    let fresh = native::windows();
    pairs.retain_mut(|(current, target, launched)| {
        let reason = match placement_candidate(&fresh, current, *launched) {
            Ok(now) if native::check(now).is_ok() => {
                *current = now.clone();
                return true;
            }
            Ok(_) => "窗口无响应或有模态对话框",
            Err(e) => e,
        };
        report.skipped += 1;
        report.notes.push(format!(
            "{} · {reason}，未移动，请重新选择",
            target.app.name
        ));
        false
    });
    if pairs.is_empty() {
        return Ok(report);
    }
    pairs.sort_by_key(|(_, w, _)| plan.slots.iter().position(|s| std::ptr::eq(&s.target, *w)));
    let screens = native::screens();
    if screens.is_empty() {
        return Err("无法读取显示器信息".into());
    }
    let previous = Space {
        id: "undo".into(),
        name: "上一次布局".into(),
        icon: "history".into(),
        color: "#49bca7".into(),
        quiet: quiet_before,
        shortcut: 0,
        direct_key: String::new(),
        // Preserve the original stacking order, separately from the desired one.
        windows: fresh
            .into_iter()
            .filter(|w| pairs.iter().any(|p| w.same_live(&p.0)))
            .collect(),
    };
    if cancel() {
        return Ok(stopped(report, plan.slots.len()));
    }
    if !plan.undo {
        save(Some(previous.clone()))?;
    }
    let mut verify = vec![];
    for (i, (current, w, launched)) in pairs.iter().enumerate() {
        // Writing the undo journal and dispatching earlier slots can take time.
        if *launched
            && !cancel()
            && let Err(reason) = placement_candidate(&native::windows(), current, true)
        {
            report.skipped += 1;
            report
                .notes
                .push(format!("{} · {reason}，未移动，请重新选择", w.app.name));
            continue;
        }
        if cancel() {
            report.skipped += pairs.len() - i;
            report.cancelled = true;
            report.notes.push("已停止，未继续移动窗口".into());
            break;
        }
        let s = destination(&screens, w).unwrap();
        let rect = map_rect(w, s);
        if (w.screen.device.is_empty() && s.id != w.screen.id)
            || (!w.screen.device.is_empty() && s.device != w.screen.device)
        {
            report
                .notes
                .push(format!("{} · 原显示器不可用，改用主屏", w.app.name))
        }
        match native::place(current, w, s, &rect) {
            Ok(()) => verify.push((current, *w, s, rect)),
            Err(e) => {
                report.notes.push(format!("{} · {e}", w.app.name));
                report.skipped += 1;
            }
        }
    }
    // Keep only dispatched placements in the undo record, even on partial
    // cancellation. An undo never replaces itself with a second forward action.
    if !plan.undo && verify.len() != previous.windows.len() {
        let mut attempted = previous;
        attempted
            .windows
            .retain(|w| verify.iter().any(|v| v.0.same_live(w)));
        save((!attempted.windows.is_empty()).then_some(attempted))?;
    }
    thread::sleep(Duration::from_millis(240));
    let mut corrected = false;
    for (current, target, _, r) in &verify {
        if !cancel()
            && (current.minimized || current.maximized)
            && !target.maximized
            && !target.minimized
            && let Some(now) = native::window(native::handle(current.hwnd))
            && now.same_live(current)
            && !now.minimized
            && !now.maximized
            && now.rect != *r
        {
            corrected |= native::correct_normal(&now, r);
        }
    }
    if corrected {
        thread::sleep(Duration::from_millis(150));
    }
    let mut raise = Vec::new();
    let mut confirmed = HashSet::new();
    for (current, target, s, r) in verify {
        let after = native::window(native::handle(current.hwnd));
        if let Some(v) = after.filter(|v| v.same_live(current)) {
            let matched = v.maximized == target.maximized
                && v.minimized == target.minimized
                && v.screen.id == s.id
                && (v.maximized || v.minimized || near(&v.rect, &r));
            if matched {
                confirmed.insert(current.hwnd);
                report.applied += 1;
                if !target.minimized {
                    raise.push(current);
                }
                continue;
            }
            report.notes.push(format!(
                "{} · 应用限制、权限或响应延迟，未验证到目标布局",
                current.app.name
            ));
        } else {
            report
                .notes
                .push(format!("{} · 窗口已变化", current.app.name))
        }
        report.skipped += 1;
    }
    if plan.undo && !confirmed.is_empty() {
        let mut remaining = plan.space.clone();
        remaining.windows.retain(|w| !confirmed.contains(&w.hwnd));
        save((!remaining.windows.is_empty()).then_some(remaining))?;
    }
    if cancel() {
        if !report.cancelled {
            report
                .notes
                .push("已停止，已发出的位置请求可能已生效".into());
        }
        report.cancelled = true;
    } else {
        for w in raise.iter().rev() {
            if let Ok(h) = native::check(w) {
                use windows::Win32::UI::WindowsAndMessaging::*;
                unsafe {
                    let _ = SetWindowPos(
                        h,
                        Some(HWND_TOP),
                        0,
                        0,
                        0,
                        0,
                        SWP_NOSIZE | SWP_NOMOVE | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS,
                    );
                }
            }
        }
        if report.notes.is_empty()
            && report.skipped == 0
            && let Some(w) = raise.first()
        {
            let _ = native::activate(w, false);
        }
    }
    Ok(report)
}
#[cfg(test)]
mod tests {
    use super::*;
    fn win(h: isize, t: &str) -> Window {
        Window {
            hwnd: h,
            pid: 23,
            born: "2025".into(),
            title: t.into(),
            app: App {
                name: "Edit".into(),
                path: "C:\\edit.exe".into(),
            },
            ..Default::default()
        }
    }
    fn test(saved: Vec<Window>, live: &[Window]) -> Vec<Option<isize>> {
        plan(
            Space {
                windows: saved,
                ..Default::default()
            },
            live,
            false,
        )
        .slots
        .into_iter()
        .map(|s| s.selected)
        .collect()
    }
    #[test]
    fn ambiguous() {
        assert_eq!(
            test(vec![win(7, "work")], &[win(1, "a"), win(2, "b")]),
            vec![None]
        );
    }
    #[test]
    fn same_path_alone_never_selects_a_replacement_document() {
        let other = win(9, "another document");
        let mut stored = win(7, "draft");
        assert_eq!(
            test(vec![stored.clone()], std::slice::from_ref(&other)),
            vec![None]
        );
        stored.hwnd = 0;
        stored.pid = 0;
        stored.born.clear();
        assert_eq!(test(vec![stored.clone()], &[other]), vec![None]);
        assert_eq!(test(vec![stored], &[win(9, "draft")]), vec![Some(9)]);
    }
    #[test]
    fn only_an_explicit_program_entry_can_use_unique_path_matching() {
        let mut entry = win(0, "Edit");
        entry.pid = 0;
        entry.born.clear();
        assert_eq!(
            test(vec![entry.clone()], &[win(8, "report")]),
            vec![Some(8)]
        );
        assert_eq!(
            test(vec![entry.clone()], &[win(8, "Edit"), win(9, "report")]),
            vec![None]
        );
        assert_eq!(
            test(vec![entry.clone(), win(7, "draft")], &[win(8, "report")]),
            vec![None, None]
        );
        assert_eq!(test(vec![win(5, "Edit")], &[win(8, "report")]), vec![None]);
        let space = Space {
            windows: vec![entry],
            ..Default::default()
        };
        assert_eq!(
            plan(space, &[win(8, "report")], true).slots[0].selected,
            None
        );
    }
    #[test]
    fn delayed_second_window_invalidates_launch_but_not_an_explicit_choice() {
        let candidate = win(12, "new");
        let mut another = win(16, "late");
        another.app.path = another.app.path.to_uppercase();
        let live = [candidate.clone(), another];
        assert!(placement_candidate(&live, &candidate, true).is_err());
        assert_eq!(
            placement_candidate(&live, &candidate, false),
            Ok(&candidate)
        );
        assert!(placement_candidate(&[], &candidate, true).is_err());
        assert!(placement_candidate(&live[1..], &candidate, true).is_err());
        let mut reused = candidate.clone();
        reused.born = "different".into();
        assert!(placement_candidate(&[reused], &candidate, true).is_err());
        let mut unrelated = win(90, "other app");
        unrelated.app.path = "C:\\another.exe".into();
        let unique = [unrelated, win(12, "title changed")];
        assert_eq!(
            placement_candidate(&unique, &candidate, true),
            Ok(&unique[1])
        );
    }
    #[test]
    fn exact() {
        assert_eq!(
            test(vec![win(7, "a"), win(8, "b")], &[win(8, "a"), win(7, "b")]),
            vec![Some(7), Some(8)]
        );
    }
    #[test]
    fn titles() {
        assert_eq!(
            test(vec![win(7, "a"), win(8, "b")], &[win(1, "b"), win(2, "a")]),
            vec![Some(2), Some(1)]
        );
    }
    #[test]
    fn missing() {
        assert_eq!(
            test(vec![win(1, "a"), win(2, "a")], &[win(3, "a")]),
            vec![None, None]
        );
    }
    #[test]
    fn undo_does_not_pick_a_replacement() {
        let space = Space {
            windows: vec![win(1, "a")],
            ..Default::default()
        };
        let undo = plan(space, &[win(2, "a")], true);
        assert_eq!(undo.slots[0].selected, None);
        assert!(undo.slots[0].candidates.is_empty());
        let mut reused = win(1, "a");
        reused.born = "new".into();
        assert!(
            plan(undo.space, &[reused], true).slots[0]
                .candidates
                .is_empty()
        );
    }
    #[test]
    fn tolerate_only_small_native_rounding() {
        let a = Rect {
            x: -20,
            y: 4,
            w: 100,
            h: 90,
        };
        assert!(near(
            &a,
            &Rect {
                x: -16,
                ..a.clone()
            }
        ));
        assert!(!near(&a, &Rect { h: 95, ..a.clone() }));
    }
    #[test]
    fn persistent_device_survives_display_renumbering() {
        let screens = [
            Screen {
                id: "one".into(),
                device: "internal".into(),
                primary: true,
                ..Default::default()
            },
            Screen {
                id: "two".into(),
                device: "external".into(),
                ..Default::default()
            },
        ];
        let mut w = win(1, "probe");
        w.screen.id = "one".into();
        w.screen.device = "external".into();
        assert_eq!(destination(&screens, &w), Some(&screens[1]));
        assert_eq!(destination(&screens[..1], &w), Some(&screens[0]));
        assert_eq!(destination(&[], &w), None);
    }
    #[test]
    fn all_skipped_and_cancellation_do_not_write_undo() {
        let p = plan(
            Space {
                windows: vec![win(7, "nothing")],
                ..Default::default()
            },
            &[],
            false,
        );
        let mut choices = [Choice {
            hwnd: 0,
            pid: 0,
            born: String::new(),
            launch: false,
        }];
        assert!(apply(&p, &choices, false, |_| panic!("unexpected undo"), || true).is_err());
        choices[0].launch = true;
        let r = apply(&p, &choices, false, |_| panic!("unexpected undo"), || true).unwrap();
        assert!(r.cancelled);
        assert_eq!((r.applied, r.skipped, r.launched), (0, 1, 0));
    }
    #[test]
    fn unplug() {
        let mut w = win(1, "");
        w.screen.work = Rect {
            x: -1920,
            y: 0,
            w: 1920,
            h: 1080,
        };
        w.screen.dpi = 96;
        w.rect = Rect {
            x: -1920,
            y: 0,
            w: 960,
            h: 1080,
        };
        let s = Screen {
            dpi: 168,
            work: Rect {
                x: 0,
                y: 0,
                w: 2560,
                h: 1516,
            },
            ..Default::default()
        };
        assert_eq!(
            map_rect(&w, &s),
            Rect {
                x: 0,
                y: 0,
                w: 1280,
                h: 1516
            }
        );
    }
}
