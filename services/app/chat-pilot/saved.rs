//! Private copies of completed synthetic turns. This database belongs to one firm.
use super::{Button, Code, Thread, html_escape, utterance};
use rusqlite::{Connection, OpenFlags, params};
use std::{path::PathBuf, time::Duration};

#[derive(Clone)]
pub(super) struct Archive {
    path: PathBuf,
    days: u32,
}

pub(super) enum Action {
    Save(String, String, String),
    List,
    Delete(String),
}

impl Action {
    pub(super) fn save(thread: &Thread) -> Result<Self, Code> {
        let turns: Vec<_> = thread.history.turns().map(|t| (&t.question, &t.answer)).collect();
        if thread.active.is_some() || turns.is_empty() {
            return Err(Code::CONFLICT);
        }
        let text = serde_json::to_string(&turns).map_err(|_| Code::INTERNAL_SERVER_ERROR)?;
        Ok(Self::Save(thread.id.clone(), thread.sample.label.to_owned(), text))
    }
}

impl Archive {
    pub(super) fn configured() -> Option<Self> {
        let path = PathBuf::from(std::env::var_os("LINCHPIN_CHAT_DATABASE")?);
        if !path.is_absolute() || !path.is_file() {
            return None;
        }
        // Keep expiry within SQLite’s supported calendar range.
        let days: u32 = std::env::var("LINCHPIN_CHAT_RETENTION_DAYS").ok().and_then(|s| s.parse().ok()).filter(|d| *d <= 2_900_000).unwrap_or(0);
        let archive = Self { path, days };
        let cleaner = archive.clone();
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move {
                loop {
                    let db = cleaner.clone();
                    if !matches!(tokio::task::spawn_blocking(move || db.open().map(drop)).await, Ok(Ok(()))) {
                        eprintln!("Chat expiry cleanup unavailable");
                    }
                    tokio::time::sleep(Duration::from_secs(60)).await;
                }
            });
        }
        (days > 0).then_some(archive)
    }

    fn open(&self) -> rusqlite::Result<Connection> {
        let db = Connection::open_with_flags(&self.path, OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW)?;
        db.execute_batch(
            "PRAGMA secure_delete=ON;
            CREATE TABLE IF NOT EXISTS chat_copies (
            firm TEXT NOT NULL, owner TEXT NOT NULL, id TEXT NOT NULL,
            sample TEXT NOT NULL, turns TEXT NOT NULL, saved INTEGER NOT NULL, expires INTEGER NOT NULL,
            PRIMARY KEY(firm,owner,id));",
        )?;
        if self.days > 0 {
            db.execute("UPDATE chat_copies SET expires=saved+?1 WHERE expires>saved+?1", [i64::from(self.days) * 86400])?;
        }
        db.execute("DELETE FROM chat_copies WHERE expires<=unixepoch()", [])?;
        Ok(db)
    }

    pub(super) fn controls(&self, ready: bool) -> String {
        let save = if ready { Button::soft("Save private copy").sends("action", "save").to_string() } else { String::new() };
        format!(
            "<p>Private copies expire after {} days. Saving replaces your copy of this chat. Only completed messages are saved. Clearing the temporary chat leaves saved copies intact.</p>{save} {}",
            self.days,
            Button::quiet("View private copies").sends("action", "copies")
        )
    }

    pub(super) fn run(&self, firm: &str, owner: &str, action: Action, controls: &str) -> rusqlite::Result<String> {
        if firm.is_empty() || owner.is_empty() || self.days == 0 {
            return Err(rusqlite::Error::InvalidQuery);
        }
        let db = self.open()?;
        match action {
            Action::Save(id, sample, turns) => {
                let changed = db.execute(
                    "INSERT INTO chat_copies SELECT ?1,?2,?3,?4,?5,unixepoch(),unixepoch()+?6
                    WHERE (SELECT count(*) FROM chat_copies WHERE firm=?1 AND owner=?2 AND id<>?3)<10
                    ON CONFLICT(firm,owner,id) DO UPDATE SET turns=excluded.turns, sample=excluded.sample",
                    params![firm, owner, id, sample, turns, i64::from(self.days) * 86400],
                )?;
                if changed == 0 {
                    return Ok("<p role=\"status\">Ten copies already saved. Delete one before saving another.</p>".into());
                }
                Ok("<p role=\"status\">Private copy saved. Updates keep the original expiry.</p>".into())
            }
            Action::Delete(id) => {
                db.execute("DELETE FROM chat_copies WHERE firm=?1 AND owner=?2 AND id=?3", params![firm, owner, id])?;
                Ok("<p role=\"status\">Private copy removed.</p>".into())
            }
            Action::List => {
                let mut stmt = db.prepare(
                    "SELECT id,sample,turns,datetime(expires,'unixepoch') FROM chat_copies
                    WHERE firm=?1 AND owner=?2 AND expires>unixepoch() ORDER BY saved DESC LIMIT 10",
                )?;
                let mut rows = stmt.query(params![firm, owner])?;
                let mut html = String::new();
                while let Some(row) = rows.next()? {
                    let id: String = row.get(0)?;
                    let sample = html_escape(&row.get::<_, String>(1)?);
                    let turns: Vec<(String, String)> = serde_json::from_str(&row.get::<_, String>(2)?).map_err(|_| rusqlite::Error::InvalidQuery)?;
                    let expires = html_escape(&row.get::<_, String>(3)?);
                    html.push_str(&format!("<details><summary>{sample} · expires {expires} UTC</summary>"));
                    for (q, a) in turns {
                        html.push_str(&utterance("You", &q));
                        html.push_str(&utterance("Assistant", &a));
                    }
                    let delete = Button::quiet("Delete private copy").sends("action", &format!("delete-{id}")).to_string();
                    html.push_str(&format!(r#"<form method="post" action="/app/chat/panel">{controls}{delete}</form></details>"#));
                }
                if html.is_empty() {
                    html.push_str("<p>No private copies.</p>");
                }
                Ok(html)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn copies_require_a_policy_and_stay_private_until_expiry() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let mut db = Archive { path: file.path().into(), days: 0 };
        let save = || Action::Save("one".into(), "Sample".into(), r#"[["question","<script>"]]"#.into());
        assert!(db.run("firm", "staff", save(), "").is_err());
        db.days = 2;
        db.run("firm", "staff", save(), "").unwrap();
        let list = |firm, owner| db.run(firm, owner, Action::List, "").unwrap();
        assert!(!list("other", "staff").contains("question"));
        assert!(!list("firm", "other").contains("question"));
        db.run("firm", "other", Action::Delete("one".into()), "").unwrap();
        assert!(list("firm", "staff").contains("&lt;script&gt;"));
        db.open().unwrap().execute("UPDATE chat_copies SET expires=unixepoch()+60", []).unwrap();
        db.run("firm", "staff", save(), "").unwrap();
        let conn = db.open().unwrap();
        let left: i64 = conn.query_row("SELECT expires-unixepoch() FROM chat_copies", [], |row| row.get(0)).unwrap();
        assert!(left <= 60);
        conn.execute("UPDATE chat_copies SET expires=unixepoch()", []).unwrap();
        assert!(!list("firm", "staff").contains("question"));
        assert_eq!(conn.query_row("SELECT count(*) FROM chat_copies", [], |row| row.get::<_, i64>(0)).unwrap(), 0);
    }
}
