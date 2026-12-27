//! Saved geometry is edited without touching the live desktop. Application
//! identities come from a saved slot, verified live window or a native dialog.
use crate::{Engine, Res, model::*, native, save, shell, store, ui};
use std::collections::{HashMap, HashSet};
use tauri::{AppHandle, Manager};

#[tauri::command]
pub async fn pick_program(app: AppHandle) -> Res<Option<Window>> {
    let owner = ui::hwnd(&app, "main").ok_or("主窗口不可用")?.0 as isize;
    let file = tauri::async_runtime::spawn_blocking(move || {
        shell::dialog(native::handle(owner), shell::Selection::Executable)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())??;
    let Some(file) = file else { return Ok(None) };
    let path = file.to_string_lossy().into_owned();
    if !valid_path(&path) || !file.is_file() {
        return Err("请选择本地驱动器上的 .exe 文件".into());
    }
    let name = file
        .file_stem()
        .ok_or("文件名无效")?
        .to_string_lossy()
        .into_owned();
    accept(&app, App { path, name }).map(Some)
}

#[derive(serde::Serialize)]
pub struct Entry {
    app: App,
    source: &'static str,
}

#[tauri::command]
pub fn programs(app: AppHandle) -> Vec<Entry> {
    let st = app.state::<Engine>();
    let mut seen = HashSet::new();
    let mut options = Vec::new();
    let mut insert = |program: App, source| {
        if valid_path(&program.path) && seen.insert(program.path.to_lowercase()) {
            options.push(Entry {
                app: program,
                source,
            });
        }
    };
    for pin in &st.store.lock().unwrap().profile.pins {
        insert(pin.clone(), "Dock 固定")
    }
    for win in native::windows() {
        insert(win.app, "运行中")
    }
    for action in st
        .actions
        .read()
        .unwrap()
        .iter()
        .filter(|v| v.kind == "app")
    {
        insert(
            App {
                name: action.label.clone(),
                path: action.path.clone(),
            },
            "已安装",
        );
    }
    options
}

#[tauri::command]
pub fn known_program(app: AppHandle, path: String) -> Res<Window> {
    let entry = programs(app.clone())
        .into_iter()
        .find(|v| v.app.path == path)
        .ok_or("程序列表已变更，请重新选择")?;
    accept(&app, entry.app)
}
fn accept(app: &AppHandle, program: App) -> Res<Window> {
    let screen = native::at_cursor().ok_or("未发现可用的显示器")?;
    let r = &screen.work;
    let rect = Rect {
        x: r.x + r.w / 8,
        y: r.y + r.h / 8,
        w: r.w * 3 / 4,
        h: r.h * 3 / 4,
    };
    let state = app.state::<Engine>();
    let mut chosen = state.picked.lock().unwrap();
    if chosen.len() >= 256 {
        chosen.clear()
    }
    chosen.insert(program.path.clone(), program.clone());
    Ok(Window {
        title: program.name.clone(),
        app: program,
        screen,
        rect,
        ..Default::default()
    })
}

fn verified_rows(
    base: Option<&Space>,
    items: &[Window],
    sources: &[Option<usize>],
    picked: &HashMap<String, App>,
    screens: &[Screen],
    live: &[Window],
) -> Res<Vec<Window>> {
    if items.is_empty() || items.len() > 64 || items.len() != sources.len() {
        return Err("请保留 1 至 64 个窗口".into());
    }
    let mut indices = HashSet::new();
    let mut programs = HashSet::new();
    let mut identities = HashSet::new();
    items
        .iter()
        .zip(sources)
        .map(|(item, origin)| {
            let mut saved = if let Some(n) = *origin {
                if !indices.insert(n) {
                    return Err("同一窗口不能重复添加".into());
                }
                base.and_then(|s| s.windows.get(n))
                    .cloned()
                    .ok_or("原窗口记录已变更")?
            } else if item.hwnd != 0 {
                live.iter()
                    .find(|w| w.same_live(item))
                    .cloned()
                    .ok_or("新添加的窗口已关闭或身份已变化，请重新选择")?
            } else {
                let app = picked
                    .get(&item.app.path)
                    .ok_or("请通过系统对话框重新选择程序")?;
                if !programs.insert(app.path.to_lowercase()) {
                    return Err("请勿重复添加同一程序".into());
                }
                Window {
                    app: app.clone(),
                    title: app.name.clone(),
                    ..Default::default()
                }
            };
            if saved.hwnd != 0 && !identities.insert((saved.hwnd, saved.pid, saved.born.clone())) {
                return Err("同一窗口不能重复添加".into());
            }
            let screen = screens.iter().find(|s| {
                s.id == item.screen.id
                    && (item.screen.device.is_empty() || item.screen.device == s.device)
            });
            if let Some(s) = screen {
                if s.work != item.screen.work {
                    return Err("屏幕工作区已变化，请重新打开布局编辑器".into());
                }
                saved.screen = s.clone();
            } else if origin.is_none() || saved.screen != item.screen {
                return Err("目标显示器已断开，请重新选择".into());
            }
            saved.rect = item.rect.clone();
            saved.maximized = item.maximized;
            saved.minimized = item.minimized;
            Ok(saved)
        })
        .collect()
}
#[tauri::command]
pub fn save_layout(
    app: AppHandle,
    base: Option<Space>,
    mut draft: Space,
    sources: Vec<Option<usize>>,
) -> Res<()> {
    let state = app.state::<Engine>();
    if state.busy.load(std::sync::atomic::Ordering::Acquire) {
        return Err("请等待本次恢复完成".into());
    }
    let monitors = native::screens();
    draft.windows = verified_rows(
        base.as_ref(),
        &draft.windows,
        &sources,
        &state.picked.lock().unwrap(),
        &monitors,
        &native::windows(),
    )?;
    save(&app, |p| {
        if let Some(original) = base {
            let current = p
                .spaces
                .iter_mut()
                .find(|sp| sp.id == original.id)
                .ok_or("工作空间已删除")?;
            if *current != original {
                return Err("工作空间已变更，请重新打开编辑器".into());
            }
            current.windows = draft.windows;
            current.name = draft.name;
            current.shortcut = draft.shortcut;
            current.direct_key = draft.direct_key;
            current.quiet = draft.quiet;
        } else {
            draft.id = store::now().to_string();
            p.spaces.push(draft)
        }
        Ok(())
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cannot_inject_an_executable() {
        let v = Window::default();
        assert!(verified_rows(None, &[v], &[None], &HashMap::new(), &[], &[]).is_err());
    }
    #[test]
    fn add_live_checks_birth_and_rejects_duplicates() {
        let screen = Screen::default();
        let mut v = Window {
            hwnd: 87,
            pid: 23,
            born: "today".into(),
            title: "native".into(),
            ..Default::default()
        };
        let live = [v.clone()];
        let screens = [screen];
        v.title = "spoofed".into();
        let result = verified_rows(
            None,
            &[v.clone()],
            &[None],
            &HashMap::new(),
            &screens,
            &live,
        )
        .unwrap();
        assert_eq!(result[0].title, "native");
        assert!(
            verified_rows(
                None,
                &[v.clone(), v.clone()],
                &[None, None],
                &HashMap::new(),
                &screens,
                &live
            )
            .is_err()
        );
        v.born = "old".into();
        assert!(verified_rows(None, &[v], &[None], &HashMap::new(), &screens, &live).is_err());
    }
    #[test]
    fn preserves_identity_and_order() {
        let a = Window {
            hwnd: 1,
            title: "One".into(),
            ..Default::default()
        };
        let b = Window {
            hwnd: 2,
            title: "Two".into(),
            ..Default::default()
        };
        let base = Space {
            windows: vec![a.clone(), b.clone()],
            ..Default::default()
        };
        let mut fake = a;
        fake.hwnd = 32;
        fake.title = "spoofed".into();
        fake.rect.x = 400;
        let result = verified_rows(
            Some(&base),
            &[fake.clone(), b],
            &[Some(1), Some(0)],
            &HashMap::new(),
            &[],
            &[],
        )
        .unwrap();
        assert_eq!(result[0].hwnd, 2);
        assert_eq!(result[0].title, "Two");
        assert_eq!(result[0].rect.x, 400);
        assert!(
            verified_rows(
                Some(&base),
                &[fake.clone(), fake],
                &[Some(1), Some(1)],
                &HashMap::new(),
                &[],
                &[]
            )
            .is_err()
        );
    }
}
