//! Closed action registry. The renderer sends action IDs, never a command line.
use crate::model::{App, Space};
use pinyin::ToPinyin;
use serde::Serialize;
use std::collections::HashMap;

#[derive(Clone, Serialize, Debug)]
pub struct Action {
    pub id: String,
    pub label: String,
    pub kind: &'static str,
    pub sub: String,
    pub path: String,
    #[serde(skip)]
    pub(crate) tokens: Vec<String>,
    #[serde(skip)]
    pub target: String,
}
pub fn norm(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '！'..='～' => char::from_u32(c as u32 - 0xfee0).unwrap_or(c),
            '−' => '-',
            _ => c,
        })
        .filter(|c| !c.is_whitespace() && *c != '\'')
        .flat_map(char::to_lowercase)
        .collect()
}
pub fn tokens(s: &str) -> Vec<String> {
    let clean = norm(s);
    let (mut full, mut short) = (String::new(), String::new());
    for c in clean.chars() {
        if let Some(p) = c.to_pinyin() {
            full.push_str(p.plain());
            short.push(p.plain().chars().next().unwrap_or(c));
        } else {
            full.push(c);
            short.push(c)
        }
    }
    let mut variants = vec![clean.clone()];
    if full != clean {
        variants.push(full);
        variants.push(short)
    }
    let initials: String = s
        .split(|c: char| !c.is_alphanumeric())
        .filter_map(|word| word.chars().next())
        .flat_map(char::to_lowercase)
        .collect();
    if initials.len() >= 2 && !variants.contains(&initials) {
        variants.push(initials);
    }
    variants
}
impl Action {
    fn new(kind: &'static str, label: &str, sub: &str, target: &str, aliases: &str) -> Self {
        let mut keys = tokens(label);
        keys.extend(aliases.split_whitespace().map(norm));
        Self {
            id: format!("{kind}:{target}"),
            label: label.into(),
            kind,
            sub: sub.into(),
            path: if kind == "app" {
                target.into()
            } else {
                String::new()
            },
            tokens: keys,
            target: target.into(),
        }
    }
    pub fn pin(app: &App) -> Self {
        Self::new(
            "app",
            &app.name,
            "应用 · Dock 固定",
            &app.path,
            aliases(&app.name),
        )
    }
    pub fn space(space: &Space) -> Self {
        Self::new(
            "space",
            &space.name,
            &format!("工作空间 · {} 个窗口", space.windows.len()),
            &space.id,
            "workspace 工作空间",
        )
    }
}
fn aliases(label: &str) -> &'static str {
    match norm(label).as_str() {
        "计算器" | "calculator" | "calculatorapp" => "calc calculator 计算器 jsq jisuanqi",
        "记事本" | "notepad" => "notepad 记事本 jsb jishiben",
        "截图工具" | "snippingtool" => "screenshot snip jtgj 截图工具",
        "终端" | "windowsterminal" => "wt terminal 终端 zhongduan zd",
        "画图" | "paint" => "mspaint paint 画图 huatu ht",
        "微信" | "wechat" | "weixin" => "wx weixin wechat 微信",
        "照片" | "photos" => "photos zhaopian zp 照片",
        "visualstudiocode" => "vscode code",
        "资源管理器" | "文件资源管理器" | "fileexplorer" => {
            "explorer 文件资源管理器 zyglq"
        }
        _ => "",
    }
}
pub fn catalog(apps: Vec<App>) -> Vec<Action> {
    let mut actions = vec![
        Action::new(
            "panel",
            "工作空间",
            "保存和恢复窗口布局",
            "spaces",
            "workspace gongzuokongjian gzkj",
        ),
        Action::new(
            "panel",
            "Aether 设置",
            "外观、Dock 与快捷键",
            "settings",
            "preferences shezhi sz settings",
        ),
    ];
    for (label, path, aliases) in [
        ("显示设置", "display", "display monitor screen"),
        ("声音设置", "sound", "audio sound volume"),
        ("蓝牙和设备", "bluetooth", "bluetooth devices"),
        ("网络和 Internet", "network", "network wifi wlan"),
        ("个性化", "personalization", "theme wallpaper"),
        ("已安装的应用", "appsfeatures", "apps uninstall"),
        ("Windows 更新", "windowsupdate", "update"),
        ("存储设置", "storagesense", "storage disk"),
        ("电源和电池", "powersleep", "battery power"),
        ("专注", "quiethours", "focus"),
        ("通知", "notifications", "notification"),
        ("系统信息", "about", "about system"),
    ] {
        actions.push(Action::new(
            "system",
            label,
            "Windows 设置",
            &format!("ms-settings:{path}"),
            aliases,
        ))
    }
    for a in apps {
        let sub = if a.path.starts_with("shell:") {
            "应用 · Windows"
        } else if a.path.to_ascii_lowercase().ends_with(".lnk") {
            "应用 · 开始菜单"
        } else {
            "应用 · 已安装"
        };
        actions.push(Action::new("app", &a.name, sub, &a.path, aliases(&a.name)));
    }
    actions
}
fn score(s: &str, q: &str) -> Option<i32> {
    if s == q {
        return Some(1800);
    }
    if s.starts_with(q) {
        return Some(1250 - s.len().min(100) as i32);
    }
    if let Some(i) = s.find(q) {
        return Some(850 - i.min(200) as i32);
    }
    let mut it = s.chars();
    let mut skip = 0;
    for c in q.chars() {
        skip += it.position(|v| v == c)?;
    }
    Some(420 - (skip.min(60) as i32 * 6))
}
pub fn search(
    actions: &[Action],
    spaces: &[Space],
    pins: &[App],
    history: &HashMap<String, (u32, i64)>,
    query: &str,
    workspace: bool,
) -> Vec<Action> {
    let q = norm(query);
    if q.len() > 384 {
        return vec![];
    }
    let extras = spaces
        .iter()
        .filter(|_| workspace)
        .map(Action::space)
        .chain(
            pins.iter()
                .filter(|p| !actions.iter().any(|a| a.path.eq_ignore_ascii_case(&p.path)))
                .map(Action::pin),
        )
        .collect::<Vec<_>>();
    let mut candidates = Vec::new();
    for (index, a) in actions.iter().chain(&extras).enumerate() {
        if !workspace && (a.kind == "space" || a.target == "spaces") {
            continue;
        }
        let (freq, last) = history.get(&a.id).copied().unwrap_or_default();
        let rank = if q.is_empty() {
            if freq > 0 {
                last
            } else if a.kind == "space" || a.sub == "应用 · Dock 固定" {
                -1
            } else if a.kind == "panel" {
                -2
            } else if a.kind == "system" {
                -3
            } else {
                -4
            }
        } else {
            let Some(base) = a.tokens.iter().filter_map(|v| score(v, &q)).max() else {
                continue;
            };
            (base + (freq.min(12) as i32) * 12 + if a.kind == "space" { 30 } else { 0 }) as i64
        };
        candidates.push((rank, index, a));
    }
    candidates.sort_unstable_by_key(|(rank, i, _)| (std::cmp::Reverse(*rank), *i));
    let mut result: Vec<_> = candidates
        .into_iter()
        .take(32)
        .map(|(_, _, a)| {
            let mut a = a.clone();
            if q.is_empty() && history.contains_key(&a.id) {
                a.sub = format!("最近使用 · {}", a.sub.split(" · ").next().unwrap_or(""))
            }
            a
        })
        .collect();
    if let Some(v) = calculate(&q) {
        result.truncate(31);
        result.insert(0, Action::new("calc", &v, "计算结果 · 回车复制", &v, ""));
    }
    result
}
pub fn combine(actions: Vec<Action>, files: Vec<(i32, Action)>, query: &str) -> Vec<Action> {
    if files.is_empty() {
        return actions;
    }
    let q = norm(query);
    // Preserve the existing history-aware order among app and workspace hits.
    let mut merged = Vec::with_capacity(40);
    let mut files = files.into_iter().peekable();
    for a in actions {
        let rank = if a.kind == "calc" {
            i32::MAX
        } else {
            a.tokens
                .iter()
                .filter_map(|k| score(k, &q))
                .max()
                .unwrap_or_default()
        };
        while merged.len() < 40 && files.peek().is_some_and(|(s, _)| *s > rank) {
            merged.push(files.next().unwrap().1);
        }
        if merged.len() == 40 {
            break;
        }
        merged.push(a);
    }
    merged.extend(files.take(40 - merged.len()).map(|(_, a)| a));
    merged
}
struct Parser<'a> {
    s: &'a [u8],
    i: usize,
}
impl Parser<'_> {
    fn peek(&self) -> u8 {
        self.s.get(self.i).copied().unwrap_or(0)
    }
    fn expr(&mut self, min: u8) -> Option<f64> {
        let mut v = match self.peek() {
            b'(' => {
                self.i += 1;
                let v = self.expr(0)?;
                if self.peek() != b')' {
                    return None;
                }
                self.i += 1;
                v
            }
            b'-' | b'+' => {
                let neg = self.peek() == b'-';
                self.i += 1;
                self.expr(3)? * if neg { -1. } else { 1. }
            }
            _ => {
                let start = self.i;
                while self.peek().is_ascii_digit() || self.peek() == b'.' {
                    self.i += 1;
                }
                std::str::from_utf8(&self.s[start..self.i])
                    .ok()?
                    .parse::<f64>()
                    .ok()?
            }
        };
        loop {
            let op = self.peek();
            let p = match op {
                b'+' | b'-' => 1,
                b'*' | b'/' => 2,
                b'^' => 3,
                b'%' => 4,
                _ => break,
            };
            if p < min {
                break;
            }
            self.i += 1;
            if op == b'%' {
                v /= 100.;
                continue;
            }
            let rhs = self.expr(p + u8::from(op != b'^'))?;
            v = match op {
                b'+' => v + rhs,
                b'-' => v - rhs,
                b'*' => v * rhs,
                b'/' => v / rhs,
                _ => v.powf(rhs),
            };
        }
        v.is_finite().then_some(v)
    }
}
pub fn calculate(s: &str) -> Option<String> {
    if s.len() > 128 || !s.contains(['+', '-', '*', '/', '(', ')', '^', '%', '×', '÷', '=']) {
        return None;
    }
    let text = s.trim_matches('=').replace('×', "*").replace('÷', "/");
    let mut p = Parser {
        s: text.as_bytes(),
        i: 0,
    };
    let v = p.expr(0)?;
    if p.i != text.len() {
        return None;
    }
    if v == 0. {
        return Some("0".into());
    }
    if v.abs() >= 1e14 || (v != 0. && v.abs() < 1e-10) {
        return Some(format!("{v:e}"));
    }
    let value = format!("{v:.10}");
    Some(
        value
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_string(),
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn math() {
        for (q, expected) in [
            ("1+2*3", "7"),
            ("=(2.5+1)×2", "7"),
            ("-2^2", "-4"),
            ("2^3^2", "512"),
            ("200*15%", "30"),
            ("0.1+0.2", "0.3"),
        ] {
            assert_eq!(calculate(q).as_deref(), Some(expected));
        }
        for q in ["1/0", "1+", "cmd(1)", "--", "(3+4", "1..2+1"] {
            assert_eq!(calculate(q), None);
        }
    }
    #[test]
    fn chinese() {
        let a = catalog(vec![App {
            name: "计算器".into(),
            path: "calc".into(),
        }]);
        for q in ["计算", "jisuanqi", "jsq", "jiqi"] {
            assert_eq!(
                search(&a, &[], &[], &HashMap::new(), q, true)[0].label,
                "计算器"
            );
        }
    }
    #[test]
    fn normalized_alias_and_fullwidth_calculation() {
        let a = catalog(vec![App {
            name: "计算器".into(),
            path: "calc".into(),
        }]);
        for q in ["calc", "ＣＡＬＣ", " calculator "] {
            let r = search(&a, &[], &[], &HashMap::new(), q, true);
            assert_eq!(r[0].label, "计算器");
        }
        let r = search(&a, &[], &[], &HashMap::new(), "（２４＋６）×３", true);
        assert_eq!(r[0].label, "90");
        assert_eq!(calculate("-0+0").as_deref(), Some("0"));
    }
    #[test]
    fn pinned_portable_is_searchable_once() {
        let p = App {
            name: "Studio Writer".into(),
            path: r"C:\A\Writer.exe".into(),
        };
        for installed in [vec![], vec![p.clone()]] {
            let a = catalog(installed);
            let r = search(
                &a,
                &[],
                std::slice::from_ref(&p),
                &HashMap::new(),
                "sw",
                true,
            );
            assert_eq!(r.iter().filter(|row| row.path == p.path).count(), 1);
            assert_eq!(r[0].id, format!("app:{}", p.path));
        }
    }
    #[test]
    fn disabled_workspace_removes_all_space_actions() {
        let a = catalog(vec![]);
        let s = Space {
            name: "Work".into(),
            id: "123".into(),
            ..Default::default()
        };
        let hits = search(&a, &[s], &[], &HashMap::new(), "work", false);
        assert!(
            hits.iter()
                .all(|r| r.kind != "space" && r.target != "spaces")
        );
    }
    #[test]
    fn history() {
        let a = catalog(vec![]);
        let h = HashMap::from([(a[5].id.clone(), (4, 99))]);
        assert_eq!(search(&a, &[], &[], &h, "", false)[0].id, a[5].id);
    }
}
