//! Comments pinned to elements of a live page, and the T3 threads they become.
//!
//! A comment starts as a draft on a page. Sending a page's drafts makes a batch: one T3
//! prompt. The batch follows its T3 thread through T3's read-only shell endpoint:
//! sending → working → needs you / done / failed. Nothing here talks to T3 directly.
use crate::storage::BrowserStorage;
use crate::workspace::Handoff;
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

pub const MAX_TEXT: usize = 2_000;
pub const MAX_LABEL: usize = 160;
pub const MAX_SELECTOR: usize = 512;
pub const MAX_REPORT: usize = 1_200;
/// A draft opened in T3 that nobody sent within this long goes back to the page.
pub const UNSENT_AFTER_SECS: i64 = 30 * 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BatchStatus {
    /// The draft is open in T3; waiting for Send
    Sending,
    Working,
    NeedsYou,
    Done,
    Failed,
    /// Never sent; its comments went back to drafts
    Unsent,
    /// Accepted or dismissed by you
    Closed,
}

impl BatchStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Sending => "sending",
            Self::Working => "working",
            Self::NeedsYou => "needs-you",
            Self::Done => "done",
            Self::Failed => "failed",
            Self::Unsent => "unsent",
            Self::Closed => "closed",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "working" => Self::Working,
            "needs-you" => Self::NeedsYou,
            "done" => Self::Done,
            "failed" => Self::Failed,
            "unsent" => Self::Unsent,
            "closed" => Self::Closed,
            _ => Self::Sending,
        }
    }

    /// Still followed in T3
    pub fn is_live(self) -> bool {
        matches!(self, Self::Sending | Self::Working | Self::NeedsYou)
    }
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Comment {
    pub id: i64,
    pub workspace: String,
    /// Page URL without its fragment
    pub page: String,
    pub selector: String,
    /// What was clicked, e.g. `button "Save"`
    pub label: String,
    pub text: String,
    pub batch: Option<i64>,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Batch {
    pub id: i64,
    pub workspace: String,
    pub page: String,
    pub title: String,
    pub thread_id: Option<String>,
    pub status: BatchStatus,
    /// The agent's latest message (or error)
    pub report: String,
    pub created_at: i64,
    pub updated_at: i64,
    /// Snapshot files, if taken
    pub before: Option<String>,
    pub after: Option<String>,
}

/// The fields of a T3 shell thread that decide a batch's status.
#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq)]
pub struct ThreadState {
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub project: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
    /// A run is in progress (activityRunStatus is set, or the status is a running one)
    #[serde(default)]
    pub active: bool,
    /// A question, approval or plan waits for the user
    #[serde(default, rename = "needsYou")]
    pub needs_you: bool,
    /// RFC 3339 times
    #[serde(default)]
    pub created: Option<String>,
    #[serde(default)]
    pub completed: Option<String>,
    #[serde(default, rename = "userAt")]
    pub user_at: Option<String>,
    /// Latest visible assistant message
    #[serde(default)]
    pub message: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
}

fn unix(rfc3339: &Option<String>) -> Option<i64> {
    rfc3339
        .as_deref()
        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
        .map(|t| t.timestamp())
}

fn clip(s: &str, max: usize) -> String {
    let s = s.trim();
    if s.chars().count() <= max {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// The page a comment belongs to: the URL without its fragment.
pub fn page_key(url: &str) -> String {
    match url::Url::parse(url) {
        Ok(mut u) => {
            u.set_fragment(None);
            u.to_string()
        }
        Err(_) => url.split('#').next().unwrap_or(url).to_string(),
    }
}

/// T3 project titles are usually the repo or folder name.
pub fn project_hint(t3_repo: &str, repo_folder: &str) -> Option<String> {
    let pick = |s: &str| {
        s.trim_end_matches('/')
            .trim_end_matches(".git")
            .rsplit(['/', ':'])
            .next()
            .map(|s| s.to_lowercase())
            .filter(|s| !s.is_empty())
    };
    pick(t3_repo).or_else(|| pick(repo_folder))
}

/// Matches batches waiting for Send to the T3 threads that appeared after them.
/// Returns (batch id, thread id) pairs. Each thread is used once, oldest batch first.
pub fn bind(batches: &[Batch], threads: &[ThreadState], hint: Option<&str>) -> Vec<(i64, String)> {
    let taken: std::collections::HashSet<&str> =
        batches.iter().filter_map(|b| b.thread_id.as_deref()).collect();
    let in_project = |t: &ThreadState| match (hint, &t.project) {
        (Some(h), Some(p)) => p.to_lowercase() == h,
        _ => true,
    };
    // Only filter by project when some thread actually is in it
    let project_known = hint.is_some() && threads.iter().any(|t| in_project(t) && t.project.is_some());
    let mut pending: Vec<&Batch> = batches
        .iter()
        .filter(|b| b.status == BatchStatus::Sending && b.thread_id.is_none())
        .collect();
    pending.sort_by_key(|b| b.created_at);
    let mut used: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut out = Vec::new();
    for b in pending {
        let best = threads
            .iter()
            .filter(|t| !taken.contains(t.id.as_str()) && !used.contains(&t.id))
            .filter(|t| !project_known || in_project(t))
            .filter_map(|t| unix(&t.created).map(|c| (c, t)))
            .filter(|(c, _)| *c >= b.created_at - 10)
            .min_by_key(|(c, _)| *c);
        if let Some((_, t)) = best {
            used.insert(t.id.clone());
            out.push((b.id, t.id.clone()));
        }
    }
    out
}

/// The batch's next status from its thread, or None when nothing changed.
pub fn advance(batch: &Batch, thread: &ThreadState) -> Option<(BatchStatus, String)> {
    if !batch.status.is_live() {
        return None;
    }
    let since = batch.created_at - 5;
    let message = thread.message.as_deref().map(|m| clip(m, MAX_REPORT)).unwrap_or_default();
    let completed = unix(&thread.completed).is_some_and(|t| t >= since);
    let sent = thread.active
        || completed
        || unix(&thread.user_at).is_some_and(|t| t >= since)
        || unix(&thread.created).is_some_and(|t| t >= since);
    let status = thread.status.as_deref().unwrap_or("");
    let next = if thread.needs_you && sent {
        (BatchStatus::NeedsYou, message)
    } else if thread.active {
        (BatchStatus::Working, String::new())
    } else if completed && matches!(status, "failed" | "interrupted" | "cancelled" | "rolled_back") {
        let why = thread.error.as_deref().map(|e| clip(e, MAX_REPORT)).filter(|e| !e.is_empty());
        (BatchStatus::Failed, why.unwrap_or(message))
    } else if completed || (sent && batch.status != BatchStatus::Sending && matches!(status, "idle" | "completed")) {
        (BatchStatus::Done, message)
    } else if sent && batch.status == BatchStatus::Sending {
        (BatchStatus::Working, String::new())
    } else {
        return None;
    };
    (next.0 != batch.status || next.1 != batch.report).then_some(next)
}

/// The T3 prompt for a page's comments, with the workspace context after it.
pub fn handoff(comments: &[Comment], url: &str, title: &str) -> Handoff {
    let mut note = String::from(if comments.len() == 1 {
        "Feedback on this page — please fix:\n"
    } else {
        "Feedback on this page — please fix each point:\n"
    });
    for (i, c) in comments.iter().enumerate() {
        note.push_str(&format!("\n{}. {}", i + 1, c.text.trim()));
        if !c.label.is_empty() || !c.selector.is_empty() {
            note.push_str(&format!("\n   On: {} `{}`", c.label, c.selector));
        }
    }
    note.push_str(
        "\n\nThe person left these comments while looking at the page, so a point is done when it looks right there, \
         not only in the code. If a point is unclear or conflicts with another, make the reasonable call and say which. \
         When you finish, list what you changed per point: Velox then reloads the page and shows the person a before and after.",
    );
    Handoff { note, url: url.to_string(), title: title.to_string(), ..Handoff::default() }
}

pub(crate) fn init_schema(conn: &rusqlite::Connection) -> Result<(), String> {
    conn.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS page_comments (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            workspace TEXT NOT NULL,
            page TEXT NOT NULL,
            selector TEXT NOT NULL DEFAULT '',
            label TEXT NOT NULL DEFAULT '',
            text TEXT NOT NULL,
            batch INTEGER,
            created_at INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_page_comments_page ON page_comments(workspace, page);
        CREATE TABLE IF NOT EXISTS comment_batches (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            workspace TEXT NOT NULL,
            page TEXT NOT NULL,
            title TEXT NOT NULL DEFAULT '',
            thread_id TEXT,
            status TEXT NOT NULL,
            report TEXT NOT NULL DEFAULT '',
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL,
            before_png TEXT,
            after_png TEXT
        );
        "#,
    )
    .map_err(|e| e.to_string())
}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

fn comment_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Comment> {
    Ok(Comment {
        id: r.get(0)?,
        workspace: r.get(1)?,
        page: r.get(2)?,
        selector: r.get(3)?,
        label: r.get(4)?,
        text: r.get(5)?,
        batch: r.get(6)?,
        created_at: r.get(7)?,
    })
}

fn batch_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Batch> {
    Ok(Batch {
        id: r.get(0)?,
        workspace: r.get(1)?,
        page: r.get(2)?,
        title: r.get(3)?,
        thread_id: r.get(4)?,
        status: BatchStatus::parse(&r.get::<_, String>(5)?),
        report: r.get(6)?,
        created_at: r.get(7)?,
        updated_at: r.get(8)?,
        before: r.get(9)?,
        after: r.get(10)?,
    })
}

const COMMENT_COLS: &str = "id, workspace, page, selector, label, text, batch, created_at";
const BATCH_COLS: &str =
    "id, workspace, page, title, thread_id, status, report, created_at, updated_at, before_png, after_png";

impl BrowserStorage {
    pub fn add_comment(&self, workspace: &str, page: &str, selector: &str, label: &str, text: &str) -> Result<i64, String> {
        let text = clip(text, MAX_TEXT);
        if text.is_empty() {
            return Err("Write a comment first".into());
        }
        self.conn
            .execute(
                "INSERT INTO page_comments (workspace, page, selector, label, text, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![workspace, page_key(page), clip(selector, MAX_SELECTOR), clip(label, MAX_LABEL), text, now()],
            )
            .map_err(|e| e.to_string())?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Only drafts can be edited or removed; sent comments belong to their batch.
    pub fn edit_comment(&self, workspace: &str, id: i64, text: &str) -> Result<bool, String> {
        let text = clip(text, MAX_TEXT);
        if text.is_empty() {
            return self.remove_comment(workspace, id);
        }
        self.conn
            .execute(
                "UPDATE page_comments SET text = ?3 WHERE id = ?1 AND workspace = ?2 AND batch IS NULL",
                params![id, workspace, text],
            )
            .map(|n| n > 0)
            .map_err(|e| e.to_string())
    }

    pub fn remove_comment(&self, workspace: &str, id: i64) -> Result<bool, String> {
        self.conn
            .execute("DELETE FROM page_comments WHERE id = ?1 AND workspace = ?2 AND batch IS NULL", params![id, workspace])
            .map(|n| n > 0)
            .map_err(|e| e.to_string())
    }

    /// Drafts plus comments of batches still followed, for one page.
    pub fn page_comments(&self, workspace: &str, page: &str) -> Vec<Comment> {
        let sql = format!(
            "SELECT {COMMENT_COLS} FROM page_comments c WHERE workspace = ?1 AND page = ?2 AND (batch IS NULL OR EXISTS \
             (SELECT 1 FROM comment_batches b WHERE b.id = c.batch AND b.status NOT IN ('closed', 'unsent'))) ORDER BY id"
        );
        let Ok(mut st) = self.conn.prepare(&sql) else { return Vec::new() };
        st.query_map(params![workspace, page_key(page)], comment_row)
            .map(|rows| rows.flatten().collect())
            .unwrap_or_default()
    }

    pub fn draft_count(&self, workspace: &str) -> usize {
        self.conn
            .query_row("SELECT COUNT(*) FROM page_comments WHERE workspace = ?1 AND batch IS NULL", params![workspace], |r| r.get::<_, i64>(0))
            .map(|n| n as usize)
            .unwrap_or(0)
    }

    /// Pages in a workspace with draft comments, newest first: (page, count).
    pub fn draft_pages(&self, workspace: &str) -> Vec<(String, usize)> {
        let Ok(mut st) = self.conn.prepare(
            "SELECT page, COUNT(*), MAX(created_at) m FROM page_comments WHERE workspace = ?1 AND batch IS NULL GROUP BY page ORDER BY m DESC",
        ) else {
            return Vec::new();
        };
        st.query_map(params![workspace], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)? as usize)))
            .map(|rows| rows.flatten().collect())
            .unwrap_or_default()
    }

    /// Turns a page's drafts into a batch. Returns the batch and its comments.
    pub fn start_batch(&self, workspace: &str, page: &str, title: &str, thread_id: Option<&str>) -> Result<(Batch, Vec<Comment>), String> {
        let page = page_key(page);
        let drafts: Vec<Comment> = self
            .page_comments(workspace, &page)
            .into_iter()
            .filter(|c| c.batch.is_none())
            .collect();
        if drafts.is_empty() {
            return Err("No comments on this page yet".into());
        }
        let t = now();
        self.conn
            .execute(
                "INSERT INTO comment_batches (workspace, page, title, thread_id, status, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, 'sending', ?5, ?5)",
                params![workspace, page, clip(title, 200), thread_id, t],
            )
            .map_err(|e| e.to_string())?;
        let id = self.conn.last_insert_rowid();
        for c in &drafts {
            self.conn
                .execute("UPDATE page_comments SET batch = ?1 WHERE id = ?2", params![id, c.id])
                .map_err(|e| e.to_string())?;
        }
        let batch = self.batch(id).ok_or("Batch vanished")?;
        let comments = drafts.into_iter().map(|c| Comment { batch: Some(id), ..c }).collect();
        Ok((batch, comments))
    }

    pub fn batch(&self, id: i64) -> Option<Batch> {
        self.conn
            .query_row(&format!("SELECT {BATCH_COLS} FROM comment_batches WHERE id = ?1"), params![id], batch_row)
            .optional()
            .ok()
            .flatten()
    }

    pub fn batch_comments(&self, id: i64) -> Vec<Comment> {
        let Ok(mut st) = self.conn.prepare(&format!("SELECT {COMMENT_COLS} FROM page_comments WHERE batch = ?1 ORDER BY id")) else {
            return Vec::new();
        };
        st.query_map(params![id], comment_row).map(|rows| rows.flatten().collect()).unwrap_or_default()
    }

    /// Batches still followed in T3, in every workspace.
    pub fn live_batches(&self) -> Vec<Batch> {
        let Ok(mut st) = self.conn.prepare(&format!(
            "SELECT {BATCH_COLS} FROM comment_batches WHERE status IN ('sending', 'working', 'needs-you') ORDER BY id"
        )) else {
            return Vec::new();
        };
        st.query_map([], batch_row).map(|rows| rows.flatten().collect()).unwrap_or_default()
    }

    /// A workspace's batches you haven't closed, newest first.
    pub fn open_batches(&self, workspace: &str) -> Vec<Batch> {
        let Ok(mut st) = self.conn.prepare(&format!(
            "SELECT {BATCH_COLS} FROM comment_batches WHERE workspace = ?1 AND status NOT IN ('closed', 'unsent') ORDER BY id DESC LIMIT 30"
        )) else {
            return Vec::new();
        };
        st.query_map(params![workspace], batch_row).map(|rows| rows.flatten().collect()).unwrap_or_default()
    }

    pub fn bind_batch(&self, id: i64, thread_id: &str) -> Result<(), String> {
        self.conn
            .execute(
                "UPDATE comment_batches SET thread_id = ?2, updated_at = ?3 WHERE id = ?1 AND thread_id IS NULL",
                params![id, thread_id, now()],
            )
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    pub fn set_batch_status(&self, id: i64, status: BatchStatus, report: &str) -> Result<(), String> {
        self.conn
            .execute(
                "UPDATE comment_batches SET status = ?2, report = ?3, updated_at = ?4 WHERE id = ?1",
                params![id, status.as_str(), clip(report, MAX_REPORT), now()],
            )
            .map_err(|e| e.to_string())?;
        if status == BatchStatus::Unsent {
            // Its comments go back on the page as drafts
            self.conn
                .execute("UPDATE page_comments SET batch = NULL WHERE batch = ?1", params![id])
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    pub fn set_batch_snapshot(&self, id: i64, after: bool, path: &str) -> Result<(), String> {
        let sql = if after {
            "UPDATE comment_batches SET after_png = ?2 WHERE id = ?1"
        } else {
            "UPDATE comment_batches SET before_png = ?2 WHERE id = ?1"
        };
        self.conn.execute(sql, params![id, path]).map(|_| ()).map_err(|e| e.to_string())
    }

    /// "Looks good" (keep = false) closes it. "Not yet" (keep = true) puts its comments back as drafts.
    pub fn close_batch(&self, workspace: &str, id: i64, reopen: bool) -> Result<bool, String> {
        let Some(b) = self.batch(id).filter(|b| b.workspace == workspace) else {
            return Ok(false);
        };
        if reopen {
            self.conn
                .execute("UPDATE page_comments SET batch = NULL WHERE batch = ?1", params![b.id])
                .map_err(|e| e.to_string())?;
        } else {
            self.conn.execute("DELETE FROM page_comments WHERE batch = ?1", params![b.id]).map_err(|e| e.to_string())?;
        }
        self.set_batch_status(b.id, BatchStatus::Closed, &b.report)?;
        Ok(true)
    }

    pub fn remove_workspace_comments(&self, workspace: &str) {
        let _ = self.conn.execute("DELETE FROM page_comments WHERE workspace = ?1", params![workspace]);
        let _ = self.conn.execute("DELETE FROM comment_batches WHERE workspace = ?1", params![workspace]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> BrowserStorage {
        BrowserStorage::open_in_memory().unwrap()
    }

    fn thread(id: &str, created: &str) -> ThreadState {
        ThreadState { id: id.into(), created: Some(created.into()), status: Some("idle".into()), ..Default::default() }
    }

    fn at(rfc: &str) -> i64 {
        chrono::DateTime::parse_from_rfc3339(rfc).unwrap().timestamp()
    }

    #[test]
    fn drafts_become_a_batch_and_come_back_when_unsent() {
        let s = store();
        s.add_comment("w", "http://localhost:3000/a#top", "main > h1", "h1 \"Hi\"", "Make it bigger").unwrap();
        s.add_comment("w", "http://localhost:3000/a", "nav", "nav", "Too tall").unwrap();
        s.add_comment("other", "http://localhost:3000/a", "nav", "nav", "Not mine").unwrap();
        assert!(s.add_comment("w", "http://localhost:3000/a", "nav", "nav", "   ").is_err());
        assert_eq!(s.draft_count("w"), 2);
        assert_eq!(s.draft_pages("w"), vec![("http://localhost:3000/a".to_string(), 2)]);
        let (b, cs) = s.start_batch("w", "http://localhost:3000/a", "A", None).unwrap();
        assert_eq!(cs.len(), 2);
        assert_eq!(b.status, BatchStatus::Sending);
        assert_eq!(s.draft_count("w"), 0);
        // Sent comments can't be edited
        assert!(!s.remove_comment("w", cs[0].id).unwrap());
        assert_eq!(s.page_comments("w", "http://localhost:3000/a").len(), 2);
        s.set_batch_status(b.id, BatchStatus::Unsent, "").unwrap();
        assert_eq!(s.draft_count("w"), 2);
        assert!(s.live_batches().is_empty());
    }

    #[test]
    fn closing_keeps_or_returns_comments() {
        let s = store();
        s.add_comment("w", "http://x/", "a", "a", "one").unwrap();
        let (b, _) = s.start_batch("w", "http://x/", "X", None).unwrap();
        assert!(!s.close_batch("other", b.id, false).unwrap());
        assert!(s.close_batch("w", b.id, true).unwrap());
        assert_eq!(s.draft_count("w"), 1);
        let (b, _) = s.start_batch("w", "http://x/", "X", None).unwrap();
        assert!(s.close_batch("w", b.id, false).unwrap());
        assert_eq!(s.draft_count("w"), 0);
        assert!(s.page_comments("w", "http://x/").is_empty());
        assert!(s.open_batches("w").is_empty());
    }

    #[test]
    fn binds_the_first_new_thread_in_the_project() {
        let b = |id, created_at| Batch {
            id,
            workspace: "w".into(),
            page: String::new(),
            title: String::new(),
            thread_id: None,
            status: BatchStatus::Sending,
            report: String::new(),
            created_at,
            updated_at: created_at,
            before: None,
            after: None,
        };
        let t0 = at("2026-12-06T10:00:00Z");
        let mut old = thread("old", "2026-12-06T09:00:00Z");
        old.project = Some("findelbil".into());
        let mut other = thread("other", "2026-12-06T10:00:30Z");
        other.project = Some("velox".into());
        let mut mine = thread("mine", "2026-12-06T10:01:00Z");
        mine.project = Some("Findelbil".into());
        let mut later = thread("later", "2026-12-06T10:02:00Z");
        later.project = Some("findelbil".into());
        let threads = [old, other, mine, later];
        let hint = project_hint("acme/findelbil", "");
        assert_eq!(hint.as_deref(), Some("findelbil"));
        let got = bind(&[b(1, t0), b(2, t0 + 5)], &threads, hint.as_deref());
        assert_eq!(got, vec![(1, "mine".to_string()), (2, "later".to_string())]);
        // Unknown project: any new thread will do
        assert_eq!(bind(&[b(1, t0)], &threads, Some("nope"))[0].1, "other");
    }

    #[test]
    fn follows_a_thread_to_done() {
        let t0 = at("2026-12-06T10:00:00Z");
        let mut batch = Batch {
            id: 1,
            workspace: "w".into(),
            page: String::new(),
            title: String::new(),
            thread_id: Some("t".into()),
            status: BatchStatus::Sending,
            report: String::new(),
            created_at: t0,
            updated_at: t0,
            before: None,
            after: None,
        };
        // A pinned thread from before: nothing sent yet
        let mut t = thread("t", "2026-12-01T10:00:00Z");
        t.completed = Some("2026-12-05T10:00:00Z".into());
        assert_eq!(advance(&batch, &t), None);
        t.active = true;
        t.status = Some("running".into());
        assert_eq!(advance(&batch, &t), Some((BatchStatus::Working, String::new())));
        batch.status = BatchStatus::Working;
        t.needs_you = true;
        t.message = Some("Should VAT be included?".into());
        assert_eq!(advance(&batch, &t).unwrap().0, BatchStatus::NeedsYou);
        t.needs_you = false;
        t.active = false;
        t.status = Some("idle".into());
        t.message = Some("Fixed the header.".into());
        t.completed = Some("2026-12-06T10:05:00Z".into());
        assert_eq!(advance(&batch, &t), Some((BatchStatus::Done, "Fixed the header.".into())));
        t.status = Some("failed".into());
        t.error = Some("Usage limit".into());
        assert_eq!(advance(&batch, &t), Some((BatchStatus::Failed, "Usage limit".into())));
        batch.status = BatchStatus::Closed;
        assert_eq!(advance(&batch, &t), None);
    }

    #[test]
    fn prompt_lists_each_comment() {
        let c = |text: &str, sel: &str| Comment {
            id: 1,
            workspace: "w".into(),
            page: String::new(),
            selector: sel.into(),
            label: "button \"Buy\"".into(),
            text: text.into(),
            batch: None,
            created_at: 0,
        };
        let h = handoff(&[c("Make it green", "#buy"), c("Align left", ".row")], "http://localhost:3000/", "Shop");
        assert!(h.note.contains("1. Make it green\n   On: button \"Buy\" `#buy`"));
        assert!(h.note.contains("2. Align left"));
        assert_eq!(h.url, "http://localhost:3000/");
    }
}
