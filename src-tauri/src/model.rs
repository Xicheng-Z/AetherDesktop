use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Screen {
    pub id: String,
    #[serde(default)]
    pub device: String,
    #[serde(default)]
    pub label: String,
    pub bounds: Rect,
    pub work: Rect,
    pub dpi: u32,
    pub primary: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct App {
    pub name: String,
    pub path: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Window {
    pub hwnd: isize,
    pub pid: u32,
    pub born: String,
    pub title: String,
    pub app: App,
    pub screen: Screen,
    pub rect: Rect,
    pub maximized: bool,
    pub minimized: bool,
}
impl Window {
    pub fn same_live(&self, w: &Self) -> bool {
        self.hwnd != 0
            && self.hwnd == w.hwnd
            && self.pid == w.pid
            && !self.born.is_empty()
            && self.born == w.born
            && self.same_app(w)
    }
    pub fn same_app(&self, w: &Self) -> bool {
        self.app.path.eq_ignore_ascii_case(&w.app.path)
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Space {
    pub id: String,
    pub name: String,
    pub icon: String,
    pub color: String,
    pub quiet: bool,
    #[serde(default)]
    pub shortcut: u8,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub direct_key: String,
    pub windows: Vec<Window>,
}

impl Space {
    pub fn binding(&self) -> Option<String> {
        if !self.direct_key.is_empty() {
            Some(self.direct_key.clone())
        } else if self.shortcut > 0 {
            Some(format!("Ctrl+Alt+{}", self.shortcut))
        } else {
            None
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub theme: String,
    pub frost: bool,
    pub motion: bool,
    pub dock: bool,
    pub launcher: bool,
    pub workspace: bool,
    pub stage: bool,
    pub stage_recent: bool,
    pub stage_auto: bool,
    pub stage_desktop: bool,
    pub stage_wide: bool,
    pub stage_flight: bool,
    pub size: u32,
    pub opacity: u32,
    pub margin: u32,
    pub offset: i32,
    pub monitor: String,
    pub hide: String,
    pub hotkey: String,
    pub fallback: String,
    pub switch_key: String,
    pub eco: bool,
    pub hardware: bool,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: "system".into(),
            frost: false,
            motion: true,
            dock: true,
            launcher: true,
            workspace: true,
            stage: true,
            stage_recent: true,
            stage_auto: true,
            stage_desktop: true,
            stage_wide: true,
            stage_flight: true,
            size: 42,
            opacity: 76,
            margin: 12,
            offset: 0,
            monitor: String::new(),
            hide: "never".into(),
            hotkey: "Alt+Space".into(),
            fallback: "Ctrl+Alt+Space".into(),
            switch_key: "Ctrl+Alt+D".into(),
            eco: false,
            hardware: false,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
pub struct Profile {
    pub settings: Settings,
    pub pins: Vec<App>,
    pub spaces: Vec<Space>,
}

pub fn valid_path(path: &str) -> bool {
    !path.contains(['\0', '"', '\n', '\r'])
        && path.len() < 2048
        && (path.strip_prefix("shell:AppsFolder\\").is_some_and(|id| {
            !id.is_empty()
                && id.contains('!')
                && id
                    .chars()
                    .all(|c| c.is_alphanumeric() || ".-_!".contains(c))
        }) || (path.as_bytes().get(1..3) == Some(b":\\")
            && path.as_bytes()[0].is_ascii_alphabetic()
            && path.to_ascii_lowercase().ends_with(".exe")
            && !path[2..].contains(':')))
}
impl Profile {
    pub fn validate(&self) -> Result<(), String> {
        let s = &self.settings;
        if !["light", "dark", "system"].contains(&s.theme.as_str())
            || !["smart", "always", "never"].contains(&s.hide.as_str())
            || !(28..=64).contains(&s.size)
            || !(20..=100).contains(&s.opacity)
            || s.margin > 80
            || !(-100..=100).contains(&s.offset)
            || self.pins.len() > 80
            || self.spaces.len() > 64
            || s.monitor.len() > 1024
        {
            return Err("配置超出范围".into());
        }
        crate::events::validate(s)?;

        let mut pins = std::collections::HashSet::new();
        if self
            .pins
            .iter()
            .any(|app| !pins.insert(app.path.to_lowercase()))
        {
            return Err("固定应用重复".into());
        }
        let mut bound = vec![
            crate::events::key(crate::events::EXIT_KEY)?,
            crate::events::key(&s.hotkey)?,
            crate::events::key(&s.fallback)?,
            crate::events::key(&s.switch_key)?,
        ];
        let mut ids = std::collections::HashSet::new();
        for sp in &self.spaces {
            if sp.shortcut > 9 || (sp.shortcut != 0 && !sp.direct_key.is_empty()) {
                return Err("请为每个工作空间保留一个有效快捷键".into());
            }
            if let Some(text) = sp.binding() {
                let shortcut = crate::events::key(&text)?;
                if bound.contains(&shortcut) {
                    return Err(format!("「{}」的 {text} 与其他快捷键冲突", sp.name));
                }
                bound.push(shortcut);
            }
            if !ids.insert(&sp.id)
                || sp.id == "undo"
                || sp.id.is_empty()
                || sp.id.len() > 64
                || sp.name.trim().is_empty()
                || sp.name.chars().count() > 48
                || sp.icon.len() > 32
                || !sp.color.starts_with('#')
                || sp.color.len() != 7
                || !sp.color[1..].chars().all(|c| c.is_ascii_hexdigit())
                || sp.windows.is_empty()
                || sp.windows.len() > 64
            {
                return Err("工作空间名称、颜色或窗口数量无效".into());
            }
            for w in &sp.windows {
                for r in [&w.rect, &w.screen.work, &w.screen.bounds] {
                    if !(1..=100000).contains(&r.w)
                        || !(1..=100000).contains(&r.h)
                        || r.x.unsigned_abs() > 500000
                        || r.y.unsigned_abs() > 500000
                    {
                        return Err("窗口坐标无效".into());
                    }
                }
                if w.screen.device.len() > 1024
                    || w.screen.label.len() > 512
                    || w.title.len() > 16384
                    || !(48..=1000).contains(&w.screen.dpi)
                {
                    return Err("窗口记录无效".into());
                }
            }
        }
        for app in self.pins.iter().chain(
            self.spaces
                .iter()
                .flat_map(|s| s.windows.iter().map(|w| &w.app)),
        ) {
            if !valid_path(&app.path) || app.name.len() > 512 {
                return Err(format!("不支持此应用路径 · {}", app.name));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn valid_space(id: &str) -> Space {
        let area = Rect {
            x: 0,
            y: 0,
            w: 1280,
            h: 720,
        };
        Space {
            id: id.into(),
            name: id.into(),
            color: "#aabbcc".into(),
            windows: vec![Window {
                rect: area.clone(),
                screen: Screen {
                    bounds: area.clone(),
                    work: area,
                    dpi: 96,
                    ..Default::default()
                },
                app: App {
                    name: "A".into(),
                    path: r"C:\Test\A.exe".into(),
                },
                ..Default::default()
            }],
            ..Default::default()
        }
    }
    #[test]
    fn previous_profile_defaults_and_digit_keys() {
        let settings: Settings = serde_json::from_str(r#"{"theme":"light","size":31}"#).unwrap();
        assert!(settings.stage && settings.stage_recent);
        assert_eq!(settings.size, 31);
        let mut sp = valid_space("old");
        sp.shortcut = 4;
        assert_eq!(sp.binding().as_deref(), Some("Ctrl+Alt+4"));
        let mut json = serde_json::to_value(&sp).unwrap();
        json.as_object_mut().unwrap().remove("shortcut");
        let original: Space = serde_json::from_value(json).unwrap();
        assert!(original.binding().is_none());
    }
    #[test]
    fn direct_keys_normalize_conflicts() {
        let mut p = Profile {
            spaces: vec![valid_space("a"), valid_space("b")],
            ..Default::default()
        };
        p.spaces[0].shortcut = 7;
        for bad in [
            "Alt+Ctrl+7",
            "Ctrl+Alt+d",
            "Alt+Space",
            "Alt+Ctrl+Space",
            "Alt+Shift+Ctrl+Q",
            "A",
            "Shift+X",
        ] {
            p.spaces[1].direct_key = bad.into();
            assert!(p.validate().is_err(), "{bad}");
        }
        p.spaces[1].direct_key = "Ctrl+Shift+K".into();
        assert!(p.validate().is_ok());
        p.spaces[1].shortcut = 9;
        assert!(p.validate().is_err());
    }
    #[test]
    fn imported_layout_bounds() {
        let mut p = Profile {
            spaces: vec![valid_space("safe")],
            ..Default::default()
        };
        p.spaces[0].windows[0].rect.x = i32::MIN;
        assert!(p.validate().is_err());
        p.spaces[0] = valid_space("undo");
        assert!(p.validate().is_err());
    }
    #[test]
    fn import_paths() {
        assert!(valid_path(r"C:\Apps\程序.exe"));
        assert!(valid_path(r"shell:AppsFolder\Example_01!App"));
        for p in [
            r"\\remote\tool.exe",
            r"C:\x.lnk",
            "http://a.exe",
            r"C:\x.exe:foo.exe",
            "shell:AppsFolder\\..\\bad.exe",
        ] {
            assert!(!valid_path(p), "{p}")
        }
    }
}
