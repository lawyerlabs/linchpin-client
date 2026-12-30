//! Private copies of completed synthetic turns. This database belongs to one firm.
use super::{
    Button, Code, Thread, chat_message, html_escape,
    samples::{SAMPLES, Sample},
    session_tag,
};
use rusqlite::{Connection, OpenFlags, TransactionBehavior, params};
use std::{collections::BTreeSet, path::PathBuf, time::Duration};

#[derive(Clone)]
pub(super) struct Archive {
    path: PathBuf,
    days: u32,
}

pub(super) enum Action {
    Save(String, String, String, Option<String>, i64),
    Resume(CopyVersion),
    List,
    ListArchived,
    Search(String),
    ListProject(String),
    SetProject(CopyVersion, Option<String>),
    Rename(CopyVersion, String),
    Pin(CopyVersion, bool),
    Archive(CopyVersion, bool),
    Delete(CopyVersion),
}

#[derive(Clone)]
pub(super) struct CopyVersion {
    id: String,
    revision: String,
}

impl Action {
    pub(super) fn save(thread: &Thread) -> Result<Self, Code> {
        let turns: Vec<_> = thread.history.turns().map(|t| (&t.question, &t.answer)).collect();
        if thread.active.is_some() || turns.is_empty() {
            return Err(Code::CONFLICT);
        }
        let text = serde_json::to_string(&turns).map_err(|_| Code::INTERNAL_SERVER_ERROR)?;
        let provenance = sample_provenance(thread.sample).map_err(|_| Code::INTERNAL_SERVER_ERROR)?;
        let revision = i64::try_from(thread.history.revision()).map_err(|_| Code::INTERNAL_SERVER_ERROR)?;
        Ok(Self::Save(thread.id.clone(), thread.sample.label.to_owned(), text, Some(provenance), revision))
    }

    pub(super) fn is_management(action: &str) -> bool {
        matches!(action, "search-copies" | "active-copies" | "archived-copies" | "project-copies")
            || action.split_once('-').is_some_and(|(verb, _)| {
                matches!(verb, "rename" | "pin" | "unpin" | "archive" | "unarchive" | "delete" | "resume" | "group" | "ungroup")
            })
    }

    pub(super) fn from_form(action: &str, value: String) -> Result<Self, Code> {
        let valid_text = |limit| !value.trim().is_empty() && value.len() <= limit && !value.chars().any(char::is_control);
        match action {
            "search-copies" if valid_text(128) => return Ok(Self::Search(value)),
            "project-copies" if valid_text(120) => return Ok(Self::ListProject(value)),
            "active-copies" => return Ok(Self::List),
            "archived-copies" => return Ok(Self::ListArchived),
            _ => {}
        }
        let (verb, target) = action.split_once('-').ok_or(Code::BAD_REQUEST)?;
        let (id, revision) = target.split_once('-').ok_or(Code::BAD_REQUEST)?;
        let is_hex = |text: &str| text.len() == 32 && text.bytes().all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'));
        if !is_hex(id) || !(revision == "0" || is_hex(revision)) {
            return Err(Code::BAD_REQUEST);
        }
        let copy = CopyVersion { id: id.into(), revision: revision.into() };
        match verb {
            "rename" if valid_text(120) => Ok(Self::Rename(copy, value)),
            "pin" => Ok(Self::Pin(copy, true)),
            "unpin" => Ok(Self::Pin(copy, false)),
            "archive" => Ok(Self::Archive(copy, true)),
            "unarchive" => Ok(Self::Archive(copy, false)),
            "delete" => Ok(Self::Delete(copy)),
            "resume" => Ok(Self::Resume(copy)),
            "group" if valid_text(120) => Ok(Self::SetProject(copy, Some(value))),
            "ungroup" => Ok(Self::SetProject(copy, None)),
            _ => Err(Code::BAD_REQUEST),
        }
    }
}

pub(super) enum Outcome {
    Fragment(String),
    Resume { sample: &'static Sample, transcript: String },
}

fn sample_provenance(sample: &Sample) -> rusqlite::Result<String> {
    let evidence = serde_json::to_string(&(sample.id, sample.label, sample.passages)).map_err(|_| rusqlite::Error::InvalidQuery)?;
    Ok(session_tag(&evidence))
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
        let mut db = Connection::open_with_flags(&self.path, OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW)?;
        db.execute_batch("PRAGMA secure_delete=ON;")?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS chat_copies (
            firm TEXT NOT NULL, owner TEXT NOT NULL, id TEXT NOT NULL,
            sample TEXT NOT NULL, turns TEXT NOT NULL, saved INTEGER NOT NULL, expires INTEGER NOT NULL,
            title TEXT, pinned INTEGER NOT NULL DEFAULT 0, archived INTEGER NOT NULL DEFAULT 0, provenance TEXT, project_name TEXT,
            copy_revision TEXT NOT NULL DEFAULT '0', turn_revision INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY(firm,owner,id));",
        )?;
        // The original snapshot table has only the seven required fields.
        let has_title: bool =
            tx.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('chat_copies') WHERE name='title')", [], |row| row.get(0))?;
        if !has_title {
            tx.execute_batch(
                "ALTER TABLE chat_copies ADD COLUMN title TEXT;
                ALTER TABLE chat_copies ADD COLUMN pinned INTEGER NOT NULL DEFAULT 0;
                ALTER TABLE chat_copies ADD COLUMN archived INTEGER NOT NULL DEFAULT 0;",
            )?;
        }
        let has_provenance: bool =
            tx.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('chat_copies') WHERE name='provenance')", [], |row| row.get(0))?;
        if !has_provenance {
            tx.execute("ALTER TABLE chat_copies ADD COLUMN provenance TEXT", [])?;
        }
        let has_project: bool =
            tx.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('chat_copies') WHERE name='project_name')", [], |row| row.get(0))?;
        if !has_project {
            tx.execute("ALTER TABLE chat_copies ADD COLUMN project_name TEXT", [])?;
        }
        let has_revision: bool =
            tx.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('chat_copies') WHERE name='copy_revision')", [], |row| row.get(0))?;
        if !has_revision {
            tx.execute_batch(
                "ALTER TABLE chat_copies ADD COLUMN copy_revision TEXT NOT NULL DEFAULT '0';
                 ALTER TABLE chat_copies ADD COLUMN turn_revision INTEGER NOT NULL DEFAULT 0;",
            )?;
        }
        if self.days > 0 {
            tx.execute("UPDATE chat_copies SET expires=saved+?1 WHERE expires>saved+?1", [i64::from(self.days) * 86400])?;
        }
        tx.execute("DELETE FROM chat_copies WHERE expires<=unixepoch()", [])?;
        tx.commit()?;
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

    pub(super) fn perform(&self, firm: &str, owner: &str, action: Action, controls: &str) -> rusqlite::Result<Outcome> {
        let Action::Resume(copy) = action else { return self.run(firm, owner, action, controls).map(Outcome::Fragment) };
        if firm.is_empty() || owner.is_empty() || self.days == 0 {
            return Err(rusqlite::Error::InvalidQuery);
        }
        let db = self.open()?;
        let unavailable = || Outcome::Fragment("<p role=\"status\">This copy cannot be reopened with its original sample.</p>".into());
        let mut stmt = db.prepare(
            "SELECT provenance,turns FROM chat_copies
             WHERE firm=?1 AND owner=?2 AND id=?3 AND expires>unixepoch() AND provenance IS NOT NULL AND copy_revision=?4",
        )?;
        let mut rows = stmt.query(params![firm, owner, copy.id, copy.revision])?;
        let Some(row) = rows.next()? else { return Ok(unavailable()) };
        let provenance: String = row.get(0)?;
        let mut sample = None;
        for candidate in SAMPLES {
            if sample_provenance(candidate)? == provenance {
                sample = Some(candidate);
                break;
            }
        }
        let Some(sample) = sample else { return Ok(unavailable()) };
        let turns: Vec<(String, String)> = serde_json::from_str(&row.get::<_, String>(1)?).map_err(|_| rusqlite::Error::InvalidQuery)?;
        let mut transcript = "<p role=\"status\">Fresh chat opened with the original sample. Saved messages stay out of new requests.</p><details open><summary>Read-only saved transcript</summary>".to_owned();
        for (question, answer) in turns {
            transcript.push_str(&chat_message("You", &question));
            transcript.push_str(&chat_message("Assistant", &answer));
        }
        transcript.push_str("</details>");
        Ok(Outcome::Resume { sample, transcript })
    }

    pub(super) fn run(&self, firm: &str, owner: &str, action: Action, controls: &str) -> rusqlite::Result<String> {
        if firm.is_empty() || owner.is_empty() || self.days == 0 {
            return Err(rusqlite::Error::InvalidQuery);
        }
        let mut db = self.open()?;
        match action {
            Action::Save(id, sample, turns, provenance, revision) => {
                let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
                tx.execute("DELETE FROM chat_copies WHERE firm=?1 AND owner=?2 AND id=?3 AND expires<=unixepoch()", params![firm, owner, id])?;
                let changed = tx.execute(
                    "INSERT INTO chat_copies (firm,owner,id,sample,turns,saved,expires,provenance,copy_revision,turn_revision)
                     SELECT ?1,?2,?3,?4,?5,unixepoch(),unixepoch()+?6,?7,lower(hex(randomblob(16))),?8
                     WHERE (SELECT count(*) FROM chat_copies WHERE firm=?1 AND owner=?2 AND id<>?3 AND expires>unixepoch())<10
                     ON CONFLICT(firm,owner,id) DO UPDATE SET
                         copy_revision=CASE WHEN excluded.turn_revision>chat_copies.turn_revision THEN excluded.copy_revision ELSE chat_copies.copy_revision END,
                         turns=excluded.turns, sample=excluded.sample, turn_revision=excluded.turn_revision
                     WHERE chat_copies.provenance IS excluded.provenance AND
                         (excluded.turn_revision>chat_copies.turn_revision OR
                          (excluded.turn_revision=chat_copies.turn_revision AND chat_copies.turns=excluded.turns AND chat_copies.sample=excluded.sample))",
                    params![firm, owner, id, sample, turns, i64::from(self.days) * 86400, provenance, revision],
                )?;
                if changed == 0 {
                    let exists: bool = tx.query_row(
                        "SELECT EXISTS(SELECT 1 FROM chat_copies WHERE firm=?1 AND owner=?2 AND id=?3)",
                        params![firm, owner, id],
                        |row| row.get(0),
                    )?;
                    return Ok(if exists {
                        update_notice(0, "")
                    } else {
                        "<p role=\"status\">Ten copies already saved. Delete one before saving another.</p>".into()
                    });
                }
                tx.commit()?;
                Ok("<p role=\"status\">Private copy saved. Updates keep the original expiry.</p>".into())
            }
            Action::Delete(copy) => {
                let changed = db.execute(
                    "DELETE FROM chat_copies WHERE firm=?1 AND owner=?2 AND id=?3 AND copy_revision=?4 AND expires>unixepoch()",
                    params![firm, owner, copy.id, copy.revision],
                )?;
                Ok(update_notice(changed, "Private copy removed."))
            }
            Action::Rename(copy, title) => {
                let changed = db.execute(
                    "UPDATE chat_copies SET title=?5, copy_revision=lower(hex(randomblob(16)))
                     WHERE firm=?1 AND owner=?2 AND id=?3 AND copy_revision=?4 AND expires>unixepoch()",
                    params![firm, owner, copy.id, copy.revision, title],
                )?;
                Ok(update_notice(changed, "Private copy renamed."))
            }
            Action::Pin(copy, pin) => {
                let changed = db.execute(
                    "UPDATE chat_copies SET pinned=?5, copy_revision=lower(hex(randomblob(16)))
                     WHERE firm=?1 AND owner=?2 AND id=?3 AND copy_revision=?4 AND expires>unixepoch() AND archived=0",
                    params![firm, owner, copy.id, copy.revision, pin],
                )?;
                Ok(update_notice(changed, if pin { "Private copy pinned." } else { "Private copy unpinned." }))
            }
            Action::Archive(copy, archive) => {
                let changed = db.execute(
                    "UPDATE chat_copies SET archived=?5, copy_revision=lower(hex(randomblob(16)))
                     WHERE firm=?1 AND owner=?2 AND id=?3 AND copy_revision=?4 AND expires>unixepoch()",
                    params![firm, owner, copy.id, copy.revision, archive],
                )?;
                Ok(update_notice(changed, if archive { "Private copy archived." } else { "Private copy restored to active copies." }))
            }
            Action::Resume(_) => Err(rusqlite::Error::InvalidQuery),
            Action::SetProject(copy, project) => {
                let changed = db.execute(
                    "UPDATE chat_copies SET project_name=?5, copy_revision=lower(hex(randomblob(16)))
                     WHERE firm=?1 AND owner=?2 AND id=?3 AND copy_revision=?4 AND expires>unixepoch()",
                    params![firm, owner, copy.id, copy.revision, project],
                )?;
                Ok(update_notice(changed, if project.is_some() { "Private copy added to project." } else { "Private copy removed from project." }))
            }
            Action::List => Self::list(&db, firm, owner, Some(false), None, None, controls),
            Action::ListArchived => Self::list(&db, firm, owner, Some(true), None, None, controls),
            Action::Search(query) => Self::list(&db, firm, owner, None, Some(&query), None, controls),
            Action::ListProject(project) => Self::list(&db, firm, owner, None, None, Some(&project), controls),
        }
    }

    fn list(
        db: &Connection,
        firm: &str,
        owner: &str,
        archived: Option<bool>,
        query: Option<&str>,
        project: Option<&str>,
        controls: &str,
    ) -> rusqlite::Result<String> {
        let mut stmt = db.prepare(
            "SELECT id,sample,turns,datetime(expires,'unixepoch'),title,pinned,archived,provenance,project_name,copy_revision FROM chat_copies
            WHERE firm=?1 AND owner=?2 AND expires>unixepoch() AND (?3 IS NULL OR archived=?3) AND (?4 IS NULL OR project_name=?4)
            ORDER BY pinned DESC, saved DESC, id LIMIT 10",
        )?;
        let mut rows = stmt.query(params![firm, owner, archived, project])?;
        let search = Button::main("Search private copies").sends("action", "search-copies");
        let active = Button::quiet("Active copies").sends("action", "active-copies").attr("formnovalidate", "");
        let archives = Button::quiet("Archived copies").sends("action", "archived-copies").attr("formnovalidate", "");
        let query_value = html_escape(query.unwrap_or(""));
        let heading = match (project, archived) {
            (Some(name), _) => format!("Private project · {}", html_escape(name)),
            (_, Some(true)) => "Archived private copies".into(),
            (_, Some(false)) => "Active private copies".into(),
            _ => "Private copy search results".into(),
        };
        let mut html = format!(
            r#"<h2>{heading}</h2><form method="post" action="/app/chat/panel">{controls}
            <label>Search all private copies <input name="question" type="search" maxlength="128" value="{query_value}" required></label>{search} {active} {archives}</form>"#
        );
        let term = query.map(str::to_lowercase);
        let mut shown = false;
        let mut projects = BTreeSet::new();
        while let Some(row) = rows.next()? {
            let id: String = row.get(0)?;
            let sample: String = row.get(1)?;
            let turns: Vec<(String, String)> = serde_json::from_str(&row.get::<_, String>(2)?).map_err(|_| rusqlite::Error::InvalidQuery)?;
            let expires = html_escape(&row.get::<_, String>(3)?);
            let renamed = row.get::<_, Option<String>>(4)?;
            let title = renamed.as_deref().unwrap_or(&sample);
            let pinned: bool = row.get(5)?;
            let archived: bool = row.get(6)?;
            let provenance: Option<String> = row.get(7)?;
            let group: Option<String> = row.get(8)?;
            let revision: String = row.get(9)?;
            let target = format!("{id}-{revision}");
            if let Some(term) = &term
                && !title.to_lowercase().contains(term)
                && !sample.to_lowercase().contains(term)
                && !group.as_ref().is_some_and(|name| name.to_lowercase().contains(term))
                && !turns.iter().any(|(q, a)| q.to_lowercase().contains(term) || a.to_lowercase().contains(term))
            {
                continue;
            }
            shown = true;
            let title = html_escape(title);
            let status = match (archived, pinned) {
                (true, _) => " · Archived",
                (false, true) => " · Pinned",
                (false, false) => "",
            };
            html.push_str(&format!("<details><summary>{title}{status} · expires {expires} UTC</summary>"));
            for (q, a) in turns {
                html.push_str(&chat_message("You", &q));
                html.push_str(&chat_message("Assistant", &a));
            }
            let rename = Button::soft("Rename").sends("action", &format!("rename-{target}"));
            let archive = if archived {
                Button::quiet("Unarchive").sends("action", &format!("unarchive-{target}"))
            } else {
                Button::quiet("Archive").sends("action", &format!("archive-{target}"))
            }
            .attr("formnovalidate", "");
            let pin = if archived {
                String::new()
            } else {
                let (label, action) = if pinned { ("Unpin", "unpin") } else { ("Pin", "pin") };
                Button::quiet(label).sends("action", &format!("{action}-{target}")).attr("formnovalidate", "").to_string()
            };
            let delete = Button::quiet("Delete private copy").sends("action", &format!("delete-{target}")).attr("formnovalidate", "");
            let resume = if provenance.is_some() {
                format!(
                    "<p>Opening a fresh chat replaces the current temporary chat and unsent question. Your copy stays saved.</p>{}",
                    Button::soft("Open fresh chat with this sample").sends("action", &format!("resume-{target}")).attr("formnovalidate", "")
                )
            } else {
                "<p>Read-only copy. The original sample version was not saved.</p>".into()
            };
            if let Some(name) = &group {
                projects.insert(name.clone());
            }
            let group_value = html_escape(group.as_deref().unwrap_or(""));
            let set_group = Button::soft("Set project").sends("action", &format!("group-{target}"));
            let clear_group = if group.is_some() {
                Button::quiet("Remove from project").sends("action", &format!("ungroup-{target}")).attr("formnovalidate", "").to_string()
            } else {
                String::new()
            };
            let edit_title = if renamed.is_some() { title.as_str() } else { "" };
            html.push_str(&format!(
                r#"<form method="post" action="/app/chat/panel">{controls}<label>New title <input name="question" maxlength="120" value="{edit_title}" required></label>{rename} {pin} {archive} {delete}{resume}</form>
                <form method="post" action="/app/chat/panel">{controls}<label>Private project name <input name="question" maxlength="120" value="{group_value}" required></label>{set_group} {clear_group}</form></details>"#
            ));
        }
        if project.is_none() && !projects.is_empty() {
            html.push_str("<h3>Projects in these results</h3>");
            for name in projects {
                let button = Button::quiet(&format!("Open project {name}")).sends("action", "project-copies");
                let name = html_escape(&name);
                html.push_str(&format!(
                    r#"<form method="post" action="/app/chat/panel">{controls}<input type="hidden" name="question" value="{name}">{button}</form>"#
                ));
            }
        }
        if !shown {
            html.push_str(if query.is_some() { "<p>No matching private copies.</p>" } else { "<p>No private copies.</p>" });
        }
        Ok(html)
    }
}

fn update_notice(changed: usize, notice: &str) -> String {
    let text = if changed == 0 { "Private copy changed or is unavailable. View copies again." } else { notice };
    format!("<p role=\"status\">{text}</p>")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn current_copy(db: &Archive, id: &str) -> CopyVersion {
        let conn = Connection::open(&db.path).unwrap();
        let revision =
            conn.query_row("SELECT copy_revision FROM chat_copies WHERE firm='firm' AND owner='staff' AND id=?1", [id], |row| row.get(0)).unwrap();
        CopyVersion { id: id.into(), revision }
    }

    #[test]
    fn copies_require_a_policy_and_stay_private_until_expiry() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let mut db = Archive { path: file.path().into(), days: 0 };
        let save = || Action::Save("one".into(), "Sample".into(), r#"[["isolated question marker","<script>"]]"#.into(), None, 1);
        assert!(db.run("firm", "staff", save(), "").is_err());
        db.days = 2;
        db.run("firm", "staff", save(), "").unwrap();
        let list = |firm, owner| db.run(firm, owner, Action::List, "").unwrap();
        assert!(!list("other", "staff").contains("isolated question marker"));
        assert!(!list("firm", "other").contains("isolated question marker"));
        db.run("firm", "other", Action::Delete(current_copy(&db, "one")), "").unwrap();
        assert!(list("firm", "staff").contains("&lt;script&gt;"));
        db.open().unwrap().execute("UPDATE chat_copies SET expires=unixepoch()+60", []).unwrap();
        db.run("firm", "staff", save(), "").unwrap();
        let conn = db.open().unwrap();
        let left: i64 = conn.query_row("SELECT expires-unixepoch() FROM chat_copies", [], |row| row.get(0)).unwrap();
        assert!(left <= 60);
        conn.execute("UPDATE chat_copies SET expires=unixepoch()", []).unwrap();
        assert!(!list("firm", "staff").contains("isolated question marker"));
        assert_eq!(conn.query_row("SELECT count(*) FROM chat_copies", [], |row| row.get::<_, i64>(0)).unwrap(), 0);
    }

    #[test]
    fn existing_copies_migrate_and_management_stays_private() {
        let file = tempfile::NamedTempFile::new().unwrap();
        {
            let conn = Connection::open(file.path()).unwrap();
            conn.execute_batch(
                "CREATE TABLE chat_copies (
                firm TEXT NOT NULL, owner TEXT NOT NULL, id TEXT NOT NULL,
                sample TEXT NOT NULL, turns TEXT NOT NULL, saved INTEGER NOT NULL, expires INTEGER NOT NULL,
                PRIMARY KEY(firm,owner,id));",
            )
            .unwrap();
            conn.execute(
                "INSERT INTO chat_copies VALUES ('firm','staff','one','Original sample',?1,unixepoch()-60,unixepoch()+120)",
                [r#"[["private question","Réponse"]]"#],
            )
            .unwrap();
        }
        let db = Archive { path: file.path().into(), days: 2 };
        let run = |action| db.run("firm", "staff", action, "").unwrap();
        assert!(run(Action::List).contains("Original sample"));
        run(Action::Save("two".into(), "Second sample".into(), "[]".into(), None, 1));
        let rename = || Action::Rename(current_copy(&db, "one"), "Changed <title>".into());
        for (firm, owner) in [("other", "staff"), ("firm", "other")] {
            assert!(db.run(firm, owner, rename(), "").unwrap().contains("unavailable"));
            assert!(!db.run(firm, owner, Action::Search("réponse".into()), "").unwrap().contains("private question"));
        }
        run(rename());
        run(Action::Pin(current_copy(&db, "one"), true));
        let active = run(Action::List);
        assert!(active.find("Changed &lt;title&gt; · Pinned").unwrap() < active.find("Second sample").unwrap());
        run(Action::Archive(current_copy(&db, "one"), true));
        assert!(!run(Action::List).contains("private question"));
        assert!(run(Action::ListArchived).contains("Changed &lt;title&gt; · Archived"));
        assert!(run(Action::Search("RÉPONSE".into())).contains("private question"));
        assert!(!run(Action::Search("RÉPONSE".into())).contains("Second sample"));
        run(Action::Archive(current_copy(&db, "one"), false));
        assert!(run(Action::List).contains("Changed &lt;title&gt; · Pinned"));
        run(Action::Save("one".into(), "Updated sample".into(), r#"[["private question","Réponse"]]"#.into(), None, 2));
        let conn = db.open().unwrap();
        let left: i64 = conn.query_row("SELECT expires-unixepoch() FROM chat_copies WHERE id='one'", [], |row| row.get(0)).unwrap();
        assert!(left <= 120);
        assert!(run(Action::List).contains("Changed &lt;title&gt; · Pinned"));
        conn.execute("UPDATE chat_copies SET expires=unixepoch() WHERE id='one'", []).unwrap();
        assert!(run(rename()).contains("unavailable"));
        assert!(!run(Action::Search("réponse".into())).contains("private question"));
    }

    #[test]
    fn archived_copies_count_toward_the_limit() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let db = Archive { path: file.path().into(), days: 2 };
        let run = |action| db.run("firm", "staff", action, "").unwrap();
        let save = |id: usize| Action::Save(id.to_string(), "Sample".into(), "[]".into(), None, 1);
        for id in 0..10 {
            run(save(id));
            run(Action::Archive(current_copy(&db, &id.to_string()), true));
        }
        assert!(run(save(10)).contains("Ten copies already saved"));
        run(Action::Delete(current_copy(&db, "0")));
        assert!(run(save(10)).contains("Private copy saved"));
    }

    #[test]
    fn shorter_retention_survives_a_restart_and_expired_backup_rows_are_purged() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let mut archive = Archive { path: file.path().into(), days: 7 };
        for (id, text) in [("recent", "recent sample"), ("aged", "aged sample"), ("expired", "expired backup sample")] {
            archive.run("firm", "staff", Action::Save(id.into(), text.into(), "[]".into(), None, 1), "").unwrap();
        }
        let conn = archive.open().unwrap();
        conn.execute("UPDATE chat_copies SET saved=saved-3*86400, expires=expires-3*86400 WHERE id='aged'", []).unwrap();
        drop(conn);

        archive.days = 2;
        let active = archive.run("firm", "staff", Action::List, "").unwrap();
        assert!(active.contains("recent sample"));
        assert!(!active.contains("aged sample"));

        archive.days = 7;
        let conn = archive.open().unwrap();
        let lifetime: i64 = conn.query_row("SELECT expires-saved FROM chat_copies WHERE id='recent'", [], |row| row.get(0)).unwrap();
        assert_eq!(lifetime, 2 * 86400);
        conn.execute("UPDATE chat_copies SET expires=unixepoch()-60 WHERE id='expired'", []).unwrap();
        drop(conn);

        let restored_file = tempfile::NamedTempFile::new().unwrap();
        std::fs::copy(file.path(), restored_file.path()).unwrap();
        let mut restored = Archive { path: restored_file.path().into(), days: 0 };
        assert!(restored.run("firm", "staff", Action::List, "").is_err());
        assert!(restored.run("firm", "staff", Action::Save("new".into(), "new sample".into(), "[]".into(), None, 1), "").is_err());
        // The configured cleanup task calls open even when retention is disabled.
        let conn = restored.open().unwrap();
        let remaining: Vec<String> =
            conn.prepare("SELECT id FROM chat_copies").unwrap().query_map([], |row| row.get(0)).unwrap().collect::<rusqlite::Result<_>>().unwrap();
        assert_eq!(remaining, ["recent"]);
        drop(conn);

        restored.days = 7;
        let active = restored.run("firm", "staff", Action::List, "").unwrap();
        assert!(active.contains("recent sample"));
        assert!(!active.contains("aged sample") && !active.contains("expired backup sample"));
    }

    #[test]
    fn reopening_requires_current_provenance_and_only_returns_a_read_only_transcript() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let db = Archive { path: file.path().into(), days: 2 };
        let id = "a".repeat(32);
        let turns = r#"[["Question","<answer>"]]"#;
        let sample = &SAMPLES[1];
        let provenance = sample_provenance(sample).unwrap();
        db.run("firm", "staff", Action::Save(id.clone(), sample.label.into(), turns.into(), Some(provenance), 1), "").unwrap();
        let displayed = current_copy(&db, &id);
        let reopen = |firm, owner| db.perform(firm, owner, Action::Resume(displayed.clone()), "").unwrap();
        let Outcome::Resume { sample: resumed, transcript } = reopen("firm", "staff") else { panic!("versioned copy should open") };
        assert_eq!(resumed.id, sample.id);
        assert!(transcript.contains("Read-only saved transcript") && transcript.contains("&lt;answer&gt;"));
        for (firm, owner) in [("other", "staff"), ("firm", "other")] {
            assert!(matches!(reopen(firm, owner), Outcome::Fragment(text) if !text.contains("Question")));
        }
        let conn = db.open().unwrap();
        conn.execute("UPDATE chat_copies SET provenance='stale'", []).unwrap();
        assert!(matches!(reopen("firm", "staff"), Outcome::Fragment(text) if !text.contains("Question")));
        conn.execute("UPDATE chat_copies SET provenance=NULL", []).unwrap();
        assert!(matches!(reopen("firm", "staff"), Outcome::Fragment(text) if !text.contains("Question")));
        let list = db.run("firm", "staff", Action::List, "").unwrap();
        assert!(list.contains("Read-only copy") && !list.contains("resume-"));
        conn.execute("UPDATE chat_copies SET expires=unixepoch()", []).unwrap();
        assert!(matches!(reopen("firm", "staff"), Outcome::Fragment(text) if !text.contains("Question")));
    }

    #[test]
    fn project_groups_follow_copy_ownership_and_expiry() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let db = Archive { path: file.path().into(), days: 2 };
        let run = |action| db.run("firm", "staff", action, "").unwrap();
        let group = "Review <Sample>";
        for (id, label) in [("one", "First copy"), ("two", "Second copy"), ("three", "Ungrouped copy")] {
            run(Action::Save(id.into(), label.into(), "[]".into(), None, 1));
        }
        let assign = |id: &str| Action::SetProject(current_copy(&db, id), Some(group.into()));
        run(assign("one"));
        run(assign("two"));
        assert!(run(Action::List).contains("Open project Review &lt;Sample&gt;"));
        let project = || Action::ListProject(group.into());
        let grouped = run(project());
        assert!(grouped.contains("First copy") && grouped.contains("Second copy") && !grouped.contains("Ungrouped copy"));
        assert!(run(Action::Search("review".into())).contains("First copy"));
        for (firm, owner) in [("other", "staff"), ("firm", "other")] {
            assert!(!db.run(firm, owner, project(), "").unwrap().contains("First copy"));
            assert!(db.run(firm, owner, assign("three"), "").unwrap().contains("unavailable"));
        }
        run(Action::SetProject(current_copy(&db, "one"), None));
        assert!(!run(project()).contains("First copy"));
        db.open().unwrap().execute("UPDATE chat_copies SET expires=unixepoch() WHERE id='two'", []).unwrap();
        assert!(!run(project()).contains("Second copy"));
        assert!(!run(Action::List).contains("Open project"));
    }

    #[test]
    fn stale_forms_and_older_saves_cannot_replace_a_current_copy() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let db = Archive { path: file.path().into(), days: 2 };
        let run = |action| db.run("firm", "staff", action, "").unwrap();
        let save = |revision, turns: &str| Action::Save("copy".into(), "Sample".into(), turns.into(), None, revision);
        run(save(1, r#"[["Question","Older answer"]]"#));
        let first = current_copy(&db, "copy");
        run(save(2, r#"[["Question","Latest answer"]]"#));
        assert!(run(save(1, r#"[["Question","Older answer"]]"#)).contains("changed"));
        assert!(run(Action::Rename(first.clone(), "Stale title".into())).contains("changed"));
        assert!(run(Action::Delete(first)).contains("changed"));
        let list = run(Action::List);
        assert!(list.contains("Latest answer") && !list.contains("Older answer") && !list.contains("Stale title"));

        let current = current_copy(&db, "copy");
        run(save(2, r#"[["Question","Latest answer"]]"#));
        assert_eq!(current.revision, current_copy(&db, "copy").revision);
        run(Action::Delete(current.clone()));
        assert!(run(Action::List).contains("No private copies."));
        run(save(2, r#"[["Question","Latest answer"]]"#));
        assert!(run(Action::Delete(current)).contains("changed"));
        assert!(run(Action::List).contains("Latest answer"));
    }

    #[test]
    fn management_rejects_bad_identifiers_and_unbounded_text() {
        let action = format!("rename-{}-0", "a".repeat(32));
        assert!(matches!(Action::from_form(&action, "Title".into()), Ok(Action::Rename(_, _))));
        assert!(Action::from_form("delete-invalid", String::new()).is_err());
        assert!(Action::from_form(&action, " ".into()).is_err());
        assert!(Action::from_form(&action, "a".repeat(121)).is_err());
        assert!(Action::from_form("search-copies", "a".repeat(129)).is_err());
    }
}
