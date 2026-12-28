use crate::model::{Profile, Space, Window};
use rusqlite::{Connection, OptionalExtension, params};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};
type Res<T> = Result<T, String>;
fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

pub struct Store {
    db: Connection,
    pub dir: PathBuf,
    pub profile: Profile,
    pub undo: Option<Space>,
    pub stage: Option<Vec<Window>>,
    pub hold_auto: bool,
    pub history: HashMap<String, (u32, i64)>,
    pub recovery: String,
}
pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}
fn connect(path: &Path) -> Res<Connection> {
    let c = Connection::open(path).map_err(err)?;
    let check: String = c
        .query_row("PRAGMA quick_check", [], |r| r.get(0))
        .map_err(err)?;
    if check != "ok" {
        return Err(check);
    }
    c.execute_batch("PRAGMA synchronous=FULL;
 CREATE TABLE IF NOT EXISTS state(key TEXT PRIMARY KEY,value TEXT NOT NULL);
 CREATE TABLE IF NOT EXISTS usage(id TEXT PRIMARY KEY, count INTEGER NOT NULL, last INTEGER NOT NULL);").map_err(err)?;
    Ok(c)
}
fn read(db: &Connection, k: &str) -> Res<Option<String>> {
    db.query_row("SELECT value FROM state WHERE key=?1", [k], |r| r.get(0))
        .optional()
        .map_err(err)
}
fn write(db: &Connection, k: &str, v: &str) -> Res<()> {
    db.execute(
        "INSERT OR REPLACE INTO state(key,value) VALUES(?1,?2)",
        [k, v],
    )
    .map_err(err)?;
    Ok(())
}
// Do not move a sound database on sharing violations, a full disk, or
// temporary permissions errors. Confirm corruption using a read-only handle.
fn damaged(path: &Path) -> bool {
    use rusqlite::{ErrorCode, OpenFlags};
    let result =
        Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).and_then(|db| {
            let check: String = db.query_row("PRAGMA quick_check", [], |r| r.get(0))?;
            if check != "ok" {
                return Ok(true);
            }
            let profile: Option<String> = db
                .query_row("SELECT value FROM state WHERE key='profile'", [], |row| {
                    row.get(0)
                })
                .optional()?;
            Ok(profile.is_some_and(|s| serde_json::from_str::<serde_json::Value>(&s).is_err()))
        });
    match result {
        Ok(invalid) => invalid,
        Err(e) => matches!(
            e.sqlite_error_code(),
            Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase)
        ),
    }
}
fn load(path: &Path) -> Res<(Connection, Profile)> {
    let db = connect(path)?;
    let profile: Profile = read(&db, "profile")?
        .map(|s| serde_json::from_str(&s))
        .transpose()
        .map_err(err)?
        .unwrap_or_default();
    profile.validate()?;
    Ok((db, profile))
}
impl Store {
    pub fn open(dir: PathBuf) -> Res<Self> {
        std::fs::create_dir_all(&dir).map_err(err)?;
        let file = dir.join("aether.sqlite3");
        let backup = dir.join("backup.sqlite3");
        let mut recovery = String::new();
        let (db, profile) = match load(&file) {
            Ok(v) => v,
            Err(e) => {
                if !file.is_file() || !damaged(&file) {
                    return Err(e);
                }
                let old = dir.join(format!("unreadable-{}.sqlite3", now()));
                std::fs::rename(&file, &old).map_err(err)?;
                if backup.exists() && load(&backup).is_ok() {
                    std::fs::copy(&backup, &file).map_err(err)?;
                    recovery = "数据库异常，已从备份恢复，原文件已保留".into();
                } else {
                    recovery = "数据库异常，已保留原文件并启用默认配置".into();
                }
                load(&file)?
            }
        };
        let previous = read(&db, "running")?;
        if recovery.is_empty() && previous.as_deref() == Some("1") {
            recovery = "上次未正常退出。已暂停增强功能，检查配置后可恢复。".into();
        }
        write(&db, "running", "1")?;
        let undo = read(&db, "undo")?.and_then(|s| serde_json::from_str(&s).ok());
        let stage: Option<Vec<Window>> =
            read(&db, "stage")?.and_then(|s| serde_json::from_str(&s).ok());
        // A clean exit may retain a hidden window. Its original geometry is
        // carried into the next session without disabling the entire desktop.
        let hold_auto = stage.is_some()
            && (previous.as_deref() != Some("0")
                || !recovery.is_empty()
                || read(&db, "stageReview")?.as_deref() == Some("1"));
        if hold_auto {
            recovery = "上次台前调度未完成还原。恢复增强后，请在台前调度中确认还原。".into();
        }
        let history = db
            .prepare("SELECT id,count,last FROM usage")
            .map_err(err)?
            .query_map([], |row| Ok((row.get(0)?, (row.get(1)?, row.get(2)?))))
            .map_err(err)?
            .collect::<Result<_, _>>()
            .map_err(err)?;
        Ok(Self {
            db,
            dir,
            profile,
            undo,
            stage,
            hold_auto,
            history,
            recovery,
        })
    }
    pub fn file_options(&self) -> Res<crate::files::Options> {
        Ok(read(&self.db, "fileOptions")?
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default())
    }
    pub fn save_file_options(&self, options: &crate::files::Options) -> Res<()> {
        write(
            &self.db,
            "fileOptions",
            &serde_json::to_string(options).map_err(err)?,
        )
    }
    pub fn load_media(&self) -> Res<Option<crate::media::Choice>> {
        Ok(read(&self.db, "wallpaper")?.and_then(|s| serde_json::from_str(&s).ok()))
    }
    pub fn adjustments(&self, id: &str) -> Res<String> {
        Ok(read(&self.db, &format!("tune.{id}"))?.unwrap_or_else(|| "{}".into()))
    }
    pub fn save_adjustments(&self, id: &str, values: &str) -> Res<()> {
        write(&self.db, &format!("tune.{id}"), values)
    }
    pub fn save_media(&self, choice: Option<&crate::media::Choice>) -> Res<()> {
        write(
            &self.db,
            "wallpaper",
            &serde_json::to_string(&choice).map_err(err)?,
        )
    }
    pub fn finish(&self) {
        if write(
            &self.db,
            "stageReview",
            if self.hold_auto && self.stage.is_some() {
                "1"
            } else {
                "0"
            },
        )
        .is_ok()
        {
            let _ = write(&self.db, "running", "0");
        }
    }
    pub fn save(&mut self, p: Profile) -> Res<()> {
        p.validate()?;
        if p == self.profile {
            return Ok(());
        }
        let json = serde_json::to_string(&p).map_err(err)?;
        if json.len() > 8 * 1024 * 1024 {
            return Err("配置超过 8 MB".into());
        }
        self.db
            .backup(rusqlite::MAIN_DB, self.dir.join("backup.sqlite3"), None)
            .map_err(err)?;
        write(&self.db, "profile", &json)?;
        self.profile = p;
        Ok(())
    }
    pub fn save_stage(&mut self, windows: Option<Vec<Window>>) -> Res<()> {
        write(
            &self.db,
            "stage",
            &serde_json::to_string(&windows).map_err(err)?,
        )?;
        if windows.is_none() {
            self.hold_auto = false;
        }
        self.stage = windows;
        Ok(())
    }
    pub fn save_undo(&mut self, space: Option<Space>) -> Res<()> {
        write(
            &self.db,
            "undo",
            &serde_json::to_string(&space).map_err(err)?,
        )?;
        self.undo = space;
        Ok(())
    }
    pub fn used(&mut self, id: &str) -> Res<()> {
        let now = now();
        self.db.execute("INSERT INTO usage VALUES(?1,1,?2) ON CONFLICT(id) DO UPDATE SET count=count+1,last=excluded.last",params![id,now]).map_err(err)?;
        let entry = self.history.entry(id.into()).or_default();
        entry.0 += 1;
        entry.1 = now;
        Ok(())
    }
    pub fn reload_spaces(&mut self) -> Res<()> {
        let other: Profile = read(&self.db, "profile")?
            .map(|s| serde_json::from_str(&s))
            .transpose()
            .map_err(err)?
            .unwrap_or_default();
        other.validate()?;
        self.profile.spaces = other.spaces;
        Ok(())
    }
    pub fn clear_history(&mut self) -> Res<()> {
        self.db.execute("DELETE FROM usage", []).map_err(err)?;
        self.history.clear();
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unavailable_is_not_corruption() {
        let dir = std::env::temp_dir().join(format!("aether-not-present-{}", std::process::id()));
        assert!(!damaged(&dir.join("absent.sqlite3")));
    }
    #[test]
    fn stage_journal_does_not_overwrite_undo() {
        let dir =
            std::env::temp_dir().join(format!("aether-journal-{}-{}", std::process::id(), now()));
        let mut db = Store::open(dir.clone()).unwrap();
        db.save_undo(Some(Space {
            name: "prior".into(),
            ..Default::default()
        }))
        .unwrap();
        db.save_stage(Some(vec![Window {
            hwnd: 32,
            ..Default::default()
        }]))
        .unwrap();
        drop(db);
        let mut db = Store::open(dir.clone()).unwrap();
        assert!(db.recovery.contains("台前调度"));
        assert_eq!(db.stage.as_ref().unwrap()[0].hwnd, 32);
        assert_eq!(db.undo.as_ref().unwrap().name, "prior");
        db.save_stage(None).unwrap();
        db.finish();
        drop(db);
        let db = Store::open(dir.clone()).unwrap();
        assert!(db.recovery.is_empty() && db.stage.is_none() && db.undo.is_some());
        db.finish();
        drop(db);
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn clean_exit_carries_hidden_original_without_pausing_but_crash_requires_review() {
        let dir =
            std::env::temp_dir().join(format!("aether-carry-{}-{}", std::process::id(), now()));
        let mut store = Store::open(dir.clone()).unwrap();
        store
            .save_stage(Some(vec![Window {
                hwnd: 42,
                ..Default::default()
            }]))
            .unwrap();
        store.finish();
        drop(store);
        let store = Store::open(dir.clone()).unwrap();
        assert!(!store.hold_auto && store.recovery.is_empty());
        assert_eq!(store.stage.as_ref().unwrap()[0].hwnd, 42);
        drop(store);
        let store = Store::open(dir.clone()).unwrap();
        assert!(store.hold_auto && !store.recovery.is_empty());
        store.finish();
        drop(store);
        let mut store = Store::open(dir.clone()).unwrap();
        assert!(store.hold_auto);
        store.save_stage(None).unwrap();
        assert!(!store.hold_auto);
        store.finish();
        drop(store);
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn backup_and_crash() {
        let dir =
            std::env::temp_dir().join(format!("aether-test-{}-{}", std::process::id(), now()));
        let mut s = Store::open(dir.clone()).unwrap();
        let mut a = s.profile.clone();
        a.settings.size = 53;
        s.save(a.clone()).unwrap();
        s.used("app").unwrap();
        s.save(Profile::default()).unwrap();
        drop(s);
        let s = Store::open(dir.clone()).unwrap();
        assert!(!s.recovery.is_empty());
        assert_eq!(s.history["app"].0, 1);
        s.finish();
        drop(s);
        std::fs::write(dir.join("aether.sqlite3"), "damaged").unwrap();
        let s = Store::open(dir.clone()).unwrap();
        assert_eq!(s.profile, a);
        s.finish();
        drop(s);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
