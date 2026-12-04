//! The SQLite file: the same tables the TS server migrated, so one file serves both apps.
//!
//! One local user (`local`). Writes to a design compare-and-swap on `revision`, so two
//! writers (the editor and an agent) never silently overwrite each other.

#![forbid(unsafe_code)]

pub mod b64;
pub mod branches;

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension, params};
use sheet_model::Document;

pub const LOCAL_USER: &str = "local";

#[derive(Debug)]
pub enum DbError {
    Open { path: PathBuf, source: rusqlite::Error },
    Sql { op: &'static str, source: rusqlite::Error },
    NotFound { design: String },
    NoDocument { design: String },
    Document { design: String, source: sheet_model::ParseError },
    Conflict { design: String, expected: i64, actual: i64 },
    NotArchived { design: String },
    Apply { design: String, source: sheet_model::ApplyError },
    Branch { design: String, detail: String },
    /// Input refused before anything was written; the message says why.
    Invalid(String),
}

impl std::fmt::Display for DbError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DbError::Open { path, source } => write!(f, "could not open the database at {} ({source}). Check the folder exists and is writable", path.display()),
            DbError::Sql { op, source } => write!(f, "{op} failed in SQLite ({source}); nothing was written"),
            DbError::NotFound { design } => write!(f, "design `{design}` does not exist (it may have been deleted)"),
            DbError::NoDocument { design } => write!(f, "design `{design}` has no canvas document; it is a legacy design this app cannot open"),
            DbError::Document { design, source } => write!(f, "design `{design}`: {source}"),
            DbError::Conflict { design, expected, actual } => write!(f, "design `{design}` changed elsewhere (revision {actual}, expected {expected}); your change was not saved. Reload and apply it again"),
            DbError::NotArchived { design } => write!(f, "design `{design}` is not archived; archive it before deleting it for good"),
            DbError::Apply { design, source } => write!(f, "design `{design}`: {source}"),
            DbError::Branch { design, detail } => write!(f, "design `{design}`: {detail}. Nothing was changed"),
            DbError::Invalid(msg) => f.write_str(msg),
        }
    }
}

impl std::error::Error for DbError {}

fn sql(op: &'static str) -> impl FnOnce(rusqlite::Error) -> DbError {
    move |source| DbError::Sql { op, source }
}

pub fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

#[derive(Clone, Debug, PartialEq)]
pub struct DesignSummary {
    pub id: String,
    pub name: String,
    pub revision: i64,
    pub archived_at: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
    pub node_count: usize,
}

#[derive(Clone, Debug)]
pub struct DesignRecord {
    pub summary: DesignSummary,
    pub document: Document,
}

#[derive(Clone, Debug, PartialEq)]
pub struct VersionSummary {
    pub id: String,
    pub message: String,
    pub created_at: i64,
    pub added: i64,
    pub removed: i64,
    pub changed: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Comment {
    pub id: String,
    pub node_id: String,
    pub node_label: String,
    pub body: String,
    pub author: String,
    pub resolved_at: Option<i64>,
    pub created_at: i64,
}

/// What a stored-document transaction did.
#[derive(Debug)]
pub enum Applied {
    Applied { revision: i64, changed: Vec<String>, document: Document, inverse: sheet_model::Transaction },
    /// The design moved past the expected revision; nothing was written.
    Stale { revision: i64 },
    /// The same transaction id already landed; nothing was written again.
    Duplicate { revision: i64 },
}

/// The design, branch, page and selection open in the editor, for agents' `getSelection`.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct EditorFocus {
    pub design_id: String,
    pub draft_id: Option<String>,
    pub page_id: Option<String>,
    pub selection: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Listing {
    Active,
    Archived,
}

pub struct Db {
    conn: Connection,
}

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS `user` (`id` text PRIMARY KEY NOT NULL, `name` text NOT NULL, `email` text NOT NULL, `created_at` integer NOT NULL, `updated_at` integer NOT NULL);
CREATE TABLE IF NOT EXISTS `design` (`id` text NOT NULL, `user_id` text NOT NULL, `name` text NOT NULL, `shapes` text NOT NULL, `pages` text NOT NULL, `canvas_version` integer DEFAULT 1 NOT NULL, `canvas_document` text, `revision` integer DEFAULT 0 NOT NULL, `archived_at` integer, `created_at` integer NOT NULL, `updated_at` integer NOT NULL, PRIMARY KEY(`id`, `user_id`), FOREIGN KEY (`user_id`) REFERENCES `user`(`id`) ON UPDATE no action ON DELETE cascade);
CREATE INDEX IF NOT EXISTS `design_user_id_idx` ON `design` (`user_id`);
CREATE TABLE IF NOT EXISTS `design_draft` (`id` text NOT NULL, `design_id` text NOT NULL, `user_id` text NOT NULL, `name` text NOT NULL, `description` text DEFAULT '' NOT NULL, `status` text DEFAULT 'active' NOT NULL, `base_shapes` text NOT NULL, `shapes` text NOT NULL, `base_pages` text NOT NULL, `pages` text NOT NULL, `canvas_version` integer DEFAULT 1 NOT NULL, `base_canvas_version` integer DEFAULT 1 NOT NULL, `base_canvas_document` text, `canvas_document` text, `base_revision` integer NOT NULL, `revision` integer DEFAULT 0 NOT NULL, `applied_version_id` text, `proposed_at` integer, `applied_at` integer, `closed_at` integer, `created_at` integer NOT NULL, `updated_at` integer NOT NULL, PRIMARY KEY(`id`, `user_id`), FOREIGN KEY (`design_id`,`user_id`) REFERENCES `design`(`id`,`user_id`) ON UPDATE no action ON DELETE cascade);
CREATE INDEX IF NOT EXISTS `design_draft_design_idx` ON `design_draft` (`user_id`,`design_id`,`status`,`updated_at`);
CREATE TABLE IF NOT EXISTS `design_version` (`id` text NOT NULL, `design_id` text NOT NULL, `draft_id` text, `user_id` text NOT NULL, `message` text NOT NULL, `shapes` text NOT NULL, `pages` text NOT NULL, `canvas_version` integer DEFAULT 1 NOT NULL, `canvas_document` text, `added` integer NOT NULL, `removed` integer NOT NULL, `changed` integer NOT NULL, `created_at` integer NOT NULL, PRIMARY KEY(`id`, `user_id`), FOREIGN KEY (`design_id`,`user_id`) REFERENCES `design`(`id`,`user_id`) ON UPDATE no action ON DELETE cascade, FOREIGN KEY (`draft_id`,`user_id`) REFERENCES `design_draft`(`id`,`user_id`) ON UPDATE no action ON DELETE cascade);
CREATE INDEX IF NOT EXISTS `design_version_design_idx` ON `design_version` (`user_id`,`design_id`,`draft_id`,`created_at`);
CREATE TABLE IF NOT EXISTS `canvas_transaction` (`design_id` text NOT NULL, `user_id` text NOT NULL, `author_user_id` text, `target_key` text NOT NULL, `transaction_id` text NOT NULL, `base_revision` integer NOT NULL, `revision` integer NOT NULL, `transaction` text NOT NULL, `created_at` integer NOT NULL, PRIMARY KEY(`user_id`, `design_id`, `target_key`, `transaction_id`), FOREIGN KEY (`design_id`,`user_id`) REFERENCES `design`(`id`,`user_id`) ON UPDATE no action ON DELETE cascade);
CREATE INDEX IF NOT EXISTS `canvas_transaction_target_revision_idx` ON `canvas_transaction` (`user_id`,`design_id`,`target_key`,`revision`);
CREATE TABLE IF NOT EXISTS `asset` (`id` text PRIMARY KEY NOT NULL, `user_id` text NOT NULL, `name` text NOT NULL, `media_type` text NOT NULL, `size` integer NOT NULL, `storage_key` text, `data` text, `created_at` integer NOT NULL, FOREIGN KEY (`user_id`) REFERENCES `user`(`id`) ON UPDATE no action ON DELETE cascade);
CREATE TABLE IF NOT EXISTS `user_preferences` (`user_id` text PRIMARY KEY NOT NULL, `shortcuts` text NOT NULL, `updated_at` integer NOT NULL, FOREIGN KEY (`user_id`) REFERENCES `user`(`id`) ON UPDATE no action ON DELETE cascade);
CREATE TABLE IF NOT EXISTS `design_comment` (`id` text NOT NULL, `design_id` text NOT NULL, `user_id` text NOT NULL, `node_id` text NOT NULL, `node_label` text NOT NULL, `body` text NOT NULL, `author` text DEFAULT 'user' NOT NULL, `resolved_at` integer, `created_at` integer NOT NULL, `updated_at` integer NOT NULL, PRIMARY KEY(`id`, `user_id`), FOREIGN KEY (`design_id`,`user_id`) REFERENCES `design`(`id`,`user_id`) ON UPDATE no action ON DELETE cascade);
CREATE TABLE IF NOT EXISTS `design_layer_state` (`design_id` text NOT NULL, `user_id` text NOT NULL, `collapsed` text NOT NULL, `updated_at` integer NOT NULL, PRIMARY KEY(`design_id`, `user_id`), FOREIGN KEY (`design_id`,`user_id`) REFERENCES `design`(`id`,`user_id`) ON UPDATE no action ON DELETE cascade);
CREATE TABLE IF NOT EXISTS `editor_focus` (`user_id` text PRIMARY KEY NOT NULL, `design_id` text NOT NULL, `draft_id` text, `page_id` text, `selection` text NOT NULL, `updated_at` integer NOT NULL);
"#;

/// Where the desktop app keeps its file: `SHEET_DATA_DIR`, else the OS app-data folder.
pub fn default_path() -> PathBuf {
    if let Some(dir) = std::env::var_os("SHEET_DATA_DIR") {
        return PathBuf::from(dir).join("sheet.db");
    }
    if let Some(p) = std::env::var_os("SHEET_SQLITE_PATH") {
        return PathBuf::from(p);
    }
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    if cfg!(target_os = "macos") {
        home.join("Library/Application Support/Sheet/sheet.db")
    } else if cfg!(target_os = "windows") {
        std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or(home).join("Sheet/sheet.db")
    } else {
        std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".local/share")).join("sheet/sheet.db")
    }
}

impl Db {
    pub fn open(path: &Path) -> Result<Db, DbError> {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let conn = Connection::open(path).map_err(|source| DbError::Open { path: path.into(), source })?;
        Db::init(conn)
    }

    pub fn in_memory() -> Result<Db, DbError> {
        Db::init(Connection::open_in_memory().map_err(sql("open in-memory database"))?)
    }

    fn init(conn: Connection) -> Result<Db, DbError> {
        conn.pragma_update(None, "journal_mode", "WAL").map_err(sql("enable WAL"))?;
        conn.pragma_update(None, "foreign_keys", "ON").map_err(sql("enable foreign keys"))?;
        conn.busy_timeout(std::time::Duration::from_secs(5)).map_err(sql("set busy timeout"))?;
        conn.execute_batch(SCHEMA).map_err(sql("create schema"))?;
        let now = now_ms();
        conn.execute(
            "INSERT OR IGNORE INTO user (id, name, email, created_at, updated_at) VALUES (?1, 'Local', 'local@sheet.local', ?2, ?2)",
            params![LOCAL_USER, now],
        )
        .map_err(sql("create the local user"))?;
        Ok(Db { conn })
    }

    pub fn list(&self, listing: Listing) -> Result<Vec<DesignSummary>, DbError> {
        let filter = match listing {
            Listing::Active => "archived_at IS NULL",
            Listing::Archived => "archived_at IS NOT NULL",
        };
        let q = format!(
            "SELECT id, name, revision, archived_at, created_at, updated_at, canvas_document FROM design WHERE user_id = ?1 AND {filter} ORDER BY updated_at DESC"
        );
        let mut stmt = self.conn.prepare(&q).map_err(sql("list designs"))?;
        let rows = stmt
            .query_map(params![LOCAL_USER], |r| {
                let doc: Option<String> = r.get(6)?;
                Ok(DesignSummary {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    revision: r.get(2)?,
                    archived_at: r.get(3)?,
                    created_at: r.get(4)?,
                    updated_at: r.get(5)?,
                    // Counting `"kind":` is cheap and close enough for a card's subtitle.
                    node_count: doc.map(|d| d.matches("\"kind\":").count()).unwrap_or(0),
                })
            })
            .map_err(sql("list designs"))?;
        rows.collect::<Result<Vec<_>, _>>().map_err(sql("read design rows"))
    }

    /// Revisions across both listings, without loading canvas documents.
    pub fn design_revisions(&self) -> Result<std::collections::HashMap<String, i64>, DbError> {
        let mut stmt = self.conn.prepare("SELECT id, revision FROM design WHERE user_id = ?1").map_err(sql("list design revisions"))?;
        let rows = stmt.query_map(params![LOCAL_USER], |r| Ok((r.get(0)?, r.get(1)?))).map_err(sql("list design revisions"))?;
        rows.collect::<Result<_, _>>().map_err(sql("read design revisions"))
    }

    pub fn get(&self, id: &str) -> Result<DesignRecord, DbError> {
        let row: Option<(String, i64, Option<i64>, i64, i64, Option<String>)> = self
            .conn
            .query_row(
                "SELECT name, revision, archived_at, created_at, updated_at, canvas_document FROM design WHERE id = ?1 AND user_id = ?2",
                params![id, LOCAL_USER],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
            )
            .optional()
            .map_err(sql("read design"))?;
        let Some((name, revision, archived_at, created_at, updated_at, doc)) = row else {
            return Err(DbError::NotFound { design: id.into() });
        };
        let json = doc.ok_or_else(|| DbError::NoDocument { design: id.into() })?;
        let document = Document::parse(&json).map_err(|source| DbError::Document { design: id.into(), source })?;
        let node_count = document.node_count();
        Ok(DesignRecord {
            summary: DesignSummary { id: id.into(), name, revision, archived_at, created_at, updated_at, node_count },
            document,
        })
    }

    pub fn create(&self, name: &str) -> Result<DesignSummary, DbError> {
        let id = sheet_model::new_id("design");
        let now = now_ms();
        let doc = Document::empty(id.clone(), name, now as f64);
        self.conn
            .execute(
                "INSERT INTO design (id, user_id, name, shapes, pages, canvas_version, canvas_document, revision, created_at, updated_at) VALUES (?1, ?2, ?3, '[]', '[]', 3, ?4, 0, ?5, ?5)",
                params![id, LOCAL_USER, name, doc.to_json(), now],
            )
            .map_err(sql("create design"))?;
        Ok(DesignSummary { id, name: name.into(), revision: 0, archived_at: None, created_at: now, updated_at: now, node_count: 0 })
    }

    /// Saves `doc` if the stored revision is still `expected`; returns the new revision.
    pub fn save(&self, id: &str, doc: &Document, expected: i64) -> Result<i64, DbError> {
        let now = now_ms();
        let changed = self
            .conn
            .execute(
                "UPDATE design SET canvas_document = ?1, canvas_version = 3, revision = revision + 1, updated_at = ?2 WHERE id = ?3 AND user_id = ?4 AND revision = ?5",
                params![doc.to_json(), now, id, LOCAL_USER, expected],
            )
            .map_err(sql("save design"))?;
        if changed == 1 {
            return Ok(expected + 1);
        }
        let actual: Option<i64> = self
            .conn
            .query_row("SELECT revision FROM design WHERE id = ?1 AND user_id = ?2", params![id, LOCAL_USER], |r| r.get(0))
            .optional()
            .map_err(sql("read revision"))?;
        match actual {
            None => Err(DbError::NotFound { design: id.into() }),
            Some(actual) => Err(DbError::Conflict { design: id.into(), expected, actual }),
        }
    }

    pub fn rename(&self, id: &str, name: &str) -> Result<(), DbError> {
        let n = self
            .conn
            .execute("UPDATE design SET name = ?1, updated_at = ?2 WHERE id = ?3 AND user_id = ?4", params![name, now_ms(), id, LOCAL_USER])
            .map_err(sql("rename design"))?;
        if n == 0 { Err(DbError::NotFound { design: id.into() }) } else { Ok(()) }
    }

    pub fn set_archived(&self, id: &str, archived: bool) -> Result<(), DbError> {
        let at = archived.then(now_ms);
        let n = self
            .conn
            .execute("UPDATE design SET archived_at = ?1 WHERE id = ?2 AND user_id = ?3", params![at, id, LOCAL_USER])
            .map_err(sql("archive design"))?;
        if n == 0 { Err(DbError::NotFound { design: id.into() }) } else { Ok(()) }
    }

    /// The only hard delete, and only for an archived design.
    pub fn delete(&self, id: &str) -> Result<(), DbError> {
        let archived: Option<Option<i64>> = self
            .conn
            .query_row("SELECT archived_at FROM design WHERE id = ?1 AND user_id = ?2", params![id, LOCAL_USER], |r| r.get(0))
            .optional()
            .map_err(sql("read design"))?;
        match archived {
            None => Err(DbError::NotFound { design: id.into() }),
            Some(None) => Err(DbError::NotArchived { design: id.into() }),
            Some(Some(_)) => {
                self.conn.execute("DELETE FROM design WHERE id = ?1 AND user_id = ?2", params![id, LOCAL_USER]).map_err(sql("delete design"))?;
                Ok(())
            }
        }
    }

    pub fn duplicate(&self, id: &str) -> Result<DesignSummary, DbError> {
        let rec = self.get(id)?;
        let copy = self.create(&format!("{} copy", rec.summary.name))?;
        let mut doc = rec.document;
        doc.id = copy.id.clone();
        doc.name = copy.name.clone();
        self.save(&copy.id, &doc, 0)?;
        Ok(DesignSummary { revision: 1, node_count: doc.node_count(), ..copy })
    }

    /// Main's versions, newest first.
    pub fn versions(&self, design: &str) -> Result<Vec<VersionSummary>, DbError> {
        self.commits(design, None)
    }

    /// The versions (commits) of Main (`draft` = None) or of one branch, newest first.
    pub fn commits(&self, design: &str, draft: Option<&str>) -> Result<Vec<VersionSummary>, DbError> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, message, created_at, added, removed, changed FROM design_version WHERE design_id = ?1 AND user_id = ?2 AND draft_id IS ?3 ORDER BY created_at DESC, rowid DESC")
            .map_err(sql("list versions"))?;
        let rows = stmt
            .query_map(params![design, LOCAL_USER, draft], |r| {
                Ok(VersionSummary { id: r.get(0)?, message: r.get(1)?, created_at: r.get(2)?, added: r.get(3)?, removed: r.get(4)?, changed: r.get(5)? })
            })
            .map_err(sql("list versions"))?;
        rows.collect::<Result<Vec<_>, _>>().map_err(sql("read versions"))
    }

    pub fn save_version(&self, design: &str, message: &str, doc: &Document) -> Result<String, DbError> {
        let id = sheet_model::new_id("version");
        self.conn
            .execute(
                "INSERT INTO design_version (id, design_id, draft_id, user_id, message, shapes, pages, canvas_version, canvas_document, added, removed, changed, created_at) VALUES (?1, ?2, NULL, ?3, ?4, '[]', '[]', 3, ?5, 0, 0, 0, ?6)",
                params![id, design, LOCAL_USER, message, doc.to_json(), now_ms()],
            )
            .map_err(sql("save version"))?;
        Ok(id)
    }

    /// Saves `doc` as a named version of Main, counting what changed since the last one.
    /// Returns `None` when nothing changed and `skip_unchanged` asks to skip it.
    pub fn commit_version(&self, design: &str, message: &str, doc: &Document, skip_unchanged: bool) -> Result<Option<VersionSummary>, DbError> {
        self.commit(design, None, message, doc, skip_unchanged)
    }

    /// Commits `doc` to Main (`draft` = None) or to a branch: a named version counted against
    /// that target's last commit (a branch's first commit counts from where it branched).
    /// Returns `None` when nothing changed and `skip_unchanged` asks to skip it.
    pub fn commit(&self, design: &str, draft: Option<&str>, message: &str, doc: &Document, skip_unchanged: bool) -> Result<Option<VersionSummary>, DbError> {
        let message = message.trim();
        if message.is_empty() || message.chars().count() > 200 {
            return Err(DbError::Invalid("A commit needs a message of 1 to 200 characters. Nothing was saved.".into()));
        }
        let previous = self.head(design, draft, doc)?;
        let diff = previous.diff(doc);
        if skip_unchanged && diff.is_empty() {
            return Ok(None);
        }
        let id = sheet_model::new_id("version");
        let at = now_ms();
        self.conn
            .execute(
                "INSERT INTO design_version (id, design_id, draft_id, user_id, message, shapes, pages, canvas_version, canvas_document, added, removed, changed, created_at) VALUES (?1, ?2, ?3, ?4, ?5, '[]', '[]', 3, ?6, ?7, ?8, ?9, ?10)",
                params![id, design, draft, LOCAL_USER, message, doc.to_json(), diff.added, diff.removed, diff.changed, at],
            )
            .map_err(sql("save version"))?;
        Ok(Some(VersionSummary { id, message: message.to_owned(), created_at: at, added: diff.added, removed: diff.removed, changed: diff.changed }))
    }

    /// What a commit to Main (`draft` = None) or a branch is counted against: its last commit,
    /// else where the branch began, else (Main with no commits) an empty document like `doc`.
    pub fn head(&self, design: &str, draft: Option<&str>, doc: &Document) -> Result<Document, DbError> {
        let latest: Option<String> = self
            .conn
            .query_row(
                "SELECT canvas_document FROM design_version WHERE design_id = ?1 AND user_id = ?2 AND draft_id IS ?3 AND canvas_document IS NOT NULL ORDER BY created_at DESC, rowid DESC LIMIT 1",
                params![design, LOCAL_USER, draft],
                |r| r.get(0),
            )
            .optional()
            .map_err(sql("read latest version"))?;
        Ok(match (latest, draft) {
            (Some(json), _) => Document::parse(&json).map_err(|source| DbError::Document { design: design.into(), source })?,
            (None, Some(b)) => self.draft(design, b)?.1,
            (None, None) => Document::empty(doc.id.clone(), doc.name.clone(), 0.0),
        })
    }

    /// Puts version `version`'s document back on Main, if Main is still at `expected`.
    pub fn restore_version(&self, design: &str, version: &str, expected: i64) -> Result<(i64, Document), DbError> {
        let doc = self.version_document(version)?;
        let revision = self.save(design, &doc, expected)?;
        Ok((revision, doc))
    }

    pub fn create_comment(&self, design: &str, node_id: &str, node_label: &str, body: &str) -> Result<Comment, DbError> {
        let body = body.trim();
        if body.is_empty() || body.chars().count() > 2000 {
            return Err(DbError::Invalid("A comment needs 1 to 2000 characters. Nothing was saved.".into()));
        }
        let c = Comment { id: sheet_model::new_id("comment"), node_id: node_id.into(), node_label: node_label.into(), body: body.into(), author: "user".into(), resolved_at: None, created_at: now_ms() };
        self.conn
            .execute(
                "INSERT INTO design_comment (id, design_id, user_id, node_id, node_label, body, author, resolved_at, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, NULL, ?8, ?8)",
                params![c.id, design, LOCAL_USER, c.node_id, c.node_label, c.body, c.author, c.created_at],
            )
            .map_err(sql("save comment"))?;
        Ok(c)
    }

    pub fn delete_comment(&self, design: &str, comment: &str) -> Result<(), DbError> {
        self.conn.execute("DELETE FROM design_comment WHERE id = ?1 AND design_id = ?2 AND user_id = ?3", params![comment, design, LOCAL_USER]).map_err(sql("delete comment"))?;
        Ok(())
    }

    /// The layers folded shut in the editor's layers panel for `design`; empty when none were saved.
    pub fn collapsed_layers(&self, design: &str) -> Result<Vec<String>, DbError> {
        let json: Option<String> = self
            .conn
            .query_row("SELECT collapsed FROM design_layer_state WHERE design_id = ?1 AND user_id = ?2", params![design, LOCAL_USER], |r| r.get(0))
            .optional()
            .map_err(sql("read collapsed layers"))?;
        // A row that no longer parses is treated as nothing folded; the next save rewrites it.
        Ok(json.and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default())
    }

    /// Remembers which layers are folded shut for `design`, replacing what was saved before.
    pub fn set_collapsed_layers(&self, design: &str, ids: &[String]) -> Result<(), DbError> {
        let json = serde_json::to_string(ids).map_err(|e| DbError::Invalid(format!("The folded layers could not be encoded ({e}); the layers panel keeps them until the design closes.")))?;
        self.conn
            .execute(
                "INSERT INTO design_layer_state (design_id, user_id, collapsed, updated_at) VALUES (?1, ?2, ?3, ?4) ON CONFLICT(design_id, user_id) DO UPDATE SET collapsed = excluded.collapsed, updated_at = excluded.updated_at",
                params![design, LOCAL_USER, json, now_ms()],
            )
            .map_err(sql("save collapsed layers"))?;
        Ok(())
    }

    /// Tells agents what the person has selected: the open design, its branch and page, and
    /// the selected node ids. One row; the latest editor to write wins.
    pub fn set_editor_focus(&self, focus: &EditorFocus) -> Result<(), DbError> {
        let json = serde_json::to_string(&focus.selection).map_err(|e| DbError::Invalid(format!("The selection could not be encoded ({e}); agents keep the previous one.")))?;
        self.conn
            .execute(
                "INSERT INTO editor_focus (user_id, design_id, draft_id, page_id, selection, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6) ON CONFLICT(user_id) DO UPDATE SET design_id = excluded.design_id, draft_id = excluded.draft_id, page_id = excluded.page_id, selection = excluded.selection, updated_at = excluded.updated_at",
                params![LOCAL_USER, focus.design_id, focus.draft_id, focus.page_id, json, now_ms()],
            )
            .map_err(sql("save the editor selection"))?;
        Ok(())
    }

    /// What the person last had open and selected, if an editor has said.
    pub fn editor_focus(&self) -> Result<Option<(EditorFocus, i64)>, DbError> {
        let row: Option<(String, Option<String>, Option<String>, String, i64)> = self
            .conn
            .query_row("SELECT design_id, draft_id, page_id, selection, updated_at FROM editor_focus WHERE user_id = ?1", params![LOCAL_USER], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))
            .optional()
            .map_err(sql("read the editor selection"))?;
        Ok(row.map(|(design_id, draft_id, page_id, sel, at)| (EditorFocus { design_id, draft_id, page_id, selection: serde_json::from_str(&sel).unwrap_or_default() }, at)))
    }

    pub fn version_document(&self, version: &str) -> Result<Document, DbError> {
        let json: Option<Option<String>> = self
            .conn
            .query_row("SELECT canvas_document FROM design_version WHERE id = ?1 AND user_id = ?2", params![version, LOCAL_USER], |r| r.get(0))
            .optional()
            .map_err(sql("read version"))?;
        let json = json.ok_or_else(|| DbError::NotFound { design: version.into() })?.ok_or_else(|| DbError::NoDocument { design: version.into() })?;
        Document::parse(&json).map_err(|source| DbError::Document { design: version.into(), source })
    }

    pub fn comments(&self, design: &str) -> Result<Vec<Comment>, DbError> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, node_id, node_label, body, author, resolved_at, created_at FROM design_comment WHERE design_id = ?1 AND user_id = ?2 ORDER BY created_at")
            .map_err(sql("list comments"))?;
        let rows = stmt
            .query_map(params![design, LOCAL_USER], |r| {
                Ok(Comment { id: r.get(0)?, node_id: r.get(1)?, node_label: r.get(2)?, body: r.get(3)?, author: r.get(4)?, resolved_at: r.get(5)?, created_at: r.get(6)? })
            })
            .map_err(sql("list comments"))?;
        rows.collect::<Result<Vec<_>, _>>().map_err(sql("read comments"))
    }

    /// Applies `tx` to the stored document if it is still at `expected`, logging it for
    /// idempotency: a retry with the same transaction id reports the revision it made.
    pub fn apply(&self, design: &str, expected: i64, tx: &sheet_model::Transaction, author: &str) -> Result<Applied, DbError> {
        let logged: Option<i64> = self
            .conn
            .query_row(
                "SELECT revision FROM canvas_transaction WHERE user_id = ?1 AND design_id = ?2 AND target_key = 'main' AND transaction_id = ?3",
                params![LOCAL_USER, design, tx.id],
                |r| r.get(0),
            )
            .optional()
            .map_err(sql("read transaction log"))?;
        if let Some(revision) = logged {
            return Ok(Applied::Duplicate { revision });
        }
        let rec = self.get(design)?;
        if rec.summary.revision != expected {
            return Ok(Applied::Stale { revision: rec.summary.revision });
        }
        let result = rec.document.apply(tx).map_err(|source| DbError::Apply { design: design.into(), source })?;
        let mut doc = result.document;
        doc.metadata.updated_at = now_ms() as f64;
        let revision = self.save(design, &doc, expected)?;
        self.conn
            .execute(
                "INSERT OR IGNORE INTO canvas_transaction (design_id, user_id, author_user_id, target_key, transaction_id, base_revision, revision, \"transaction\", created_at) VALUES (?1, ?2, ?3, 'main', ?4, ?5, ?6, ?7, ?8)",
                params![design, LOCAL_USER, author, tx.id, expected, revision, serde_json::to_string(tx).unwrap_or_default(), now_ms()],
            )
            .map_err(sql("log transaction"))?;
        let mut changed: Vec<String> = result.changed.into_iter().collect();
        changed.sort();
        Ok(Applied::Applied { revision, changed, document: doc, inverse: result.inverse })
    }

    pub fn set_comment_resolved(&self, design: &str, comment: &str, resolved: bool) -> Result<(), DbError> {
        let at = resolved.then(now_ms);
        let n = self
            .conn
            .execute(
                "UPDATE design_comment SET resolved_at = ?1, updated_at = ?2 WHERE id = ?3 AND design_id = ?4 AND user_id = ?5",
                params![at, now_ms(), comment, design, LOCAL_USER],
            )
            .map_err(sql("resolve comment"))?;
        if n == 0 { Err(DbError::NotFound { design: format!("{design} comment {comment}") }) } else { Ok(()) }
    }

    pub fn assets(&self) -> Result<Vec<(String, String, String, i64)>, DbError> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, name, media_type, size FROM asset WHERE user_id = ?1 ORDER BY created_at DESC")
            .map_err(sql("list assets"))?;
        let rows = stmt.query_map(params![LOCAL_USER], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).map_err(sql("list assets"))?;
        rows.collect::<Result<Vec<_>, _>>().map_err(sql("read assets"))
    }

    /// The current revision alone, cheap enough to poll.
    pub fn revision(&self, design: &str) -> Result<Option<i64>, DbError> {
        self.conn
            .query_row("SELECT revision FROM design WHERE id = ?1 AND user_id = ?2", params![design, LOCAL_USER], |r| r.get(0))
            .optional()
            .map_err(sql("read revision"))
    }

    /// The largest asset the TS app accepted, kept so both open the same files.
    pub const MAX_ASSET_BYTES: usize = 5 * 1024 * 1024;

    /// Stores image bytes as an asset; returns its id, served at `/api/asset/<id>`.
    pub fn create_asset(&self, name: &str, media_type: &str, bytes: &[u8]) -> Result<String, DbError> {
        if bytes.len() > Self::MAX_ASSET_BYTES {
            return Err(DbError::Invalid(format!("\"{name}\" is {:.1} MB; assets are limited to 5 MB. Nothing was saved.", bytes.len() as f64 / 1_048_576.0)));
        }
        if !media_type.starts_with("image/") {
            return Err(DbError::Invalid(format!("\"{name}\" is {media_type}, not an image. Nothing was saved.")));
        }
        let id = sheet_model::new_id("asset");
        self.conn
            .execute(
                "INSERT INTO asset (id, user_id, name, media_type, size, storage_key, data, created_at) VALUES (?1, ?2, ?3, ?4, ?5, NULL, ?6, ?7)",
                params![id, LOCAL_USER, name, media_type, bytes.len() as i64, b64::encode(bytes), now_ms()],
            )
            .map_err(sql("save asset"))?;
        Ok(id)
    }

    pub fn delete_asset(&self, id: &str) -> Result<(), DbError> {
        self.conn.execute("DELETE FROM asset WHERE id = ?1 AND user_id = ?2", params![id, LOCAL_USER]).map_err(sql("delete asset"))?;
        Ok(())
    }

    /// An asset's media type and decoded bytes.
    pub fn asset_bytes(&self, id: &str) -> Result<Option<(String, Vec<u8>)>, DbError> {
        Ok(self.asset(id)?.and_then(|(media, data)| {
            let body = data.split_once(',').map(|(_, b)| b).unwrap_or(&data);
            b64::decode(body).map(|bytes| (media, bytes))
        }))
    }

    pub fn asset(&self, id: &str) -> Result<Option<(String, String)>, DbError> {
        self.conn
            .query_row("SELECT media_type, data FROM asset WHERE id = ?1 AND user_id = ?2", params![id, LOCAL_USER], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)))
            .optional()
            .map(|o| o.and_then(|(t, d)| d.map(|d| (t, d))))
            .map_err(sql("read asset"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collapsed_layers_are_remembered_per_design() {
        let Ok(db) = Db::in_memory() else { panic!("db opens") };
        let Ok(d) = db.create("Card") else { panic!("create") };
        assert_eq!(db.collapsed_layers(&d.id).ok(), Some(Vec::new()));
        assert!(db.set_collapsed_layers(&d.id, &["a".into(), "b".into()]).is_ok());
        assert!(db.set_collapsed_layers(&d.id, &["b".into()]).is_ok());
        assert_eq!(db.collapsed_layers(&d.id).ok(), Some(vec!["b".to_owned()]));
    }

    #[test]
    fn create_save_conflict_archive_delete() {
        let Ok(db) = Db::in_memory() else { panic!("db opens") };
        let Ok(d) = db.create("Card") else { panic!("create") };
        let Ok(rec) = db.get(&d.id) else { panic!("get") };
        assert_eq!(rec.document.name, "Card");
        assert_eq!(db.save(&d.id, &rec.document, 0).ok(), Some(1));
        assert!(matches!(db.save(&d.id, &rec.document, 0), Err(DbError::Conflict { actual: 1, .. })));
        assert!(matches!(db.delete(&d.id), Err(DbError::NotArchived { .. })));
        assert!(db.set_archived(&d.id, true).is_ok());
        assert_eq!(db.list(Listing::Active).map(|l| l.len()).ok(), Some(0));
        assert_eq!(db.list(Listing::Archived).map(|l| l.len()).ok(), Some(1));
        assert!(db.delete(&d.id).is_ok());
    }

    #[test]
    fn versions_count_changes_skip_repeats_and_restore() {
        let Ok(db) = Db::in_memory() else { panic!("db opens") };
        let Ok(d) = db.create("Card") else { panic!("create") };
        let Ok(rec) = db.get(&d.id) else { panic!("get") };
        let mut doc = rec.document.clone();
        let node = sheet_model::Node::Element(sheet_model::ElementNode { id: "a".into(), parent_id: None, order: 1.0, namespace: sheet_model::Namespace::Html, tag: "div".into(), attributes: Default::default(), styles: Default::default() });
        doc.nodes.insert("a".into(), node);
        doc.sync_orders();
        let Ok(rev) = db.save(&d.id, &doc, rec.summary.revision) else { panic!("save") };
        let Ok(Some(v)) = db.commit_version(&d.id, "First", &doc, true) else { panic!("commit") };
        assert_eq!((v.added, v.removed, v.changed), (1, 0, 0));
        assert!(matches!(db.commit_version(&d.id, "Again", &doc, true), Ok(None)), "unchanged is skipped");
        assert!(db.commit_version(&d.id, "  ", &doc, false).is_err());
        let Ok(rev2) = db.save(&d.id, &rec.document, rev) else { panic!("save") };
        let Ok((rev3, back)) = db.restore_version(&d.id, &v.id, rev2) else { panic!("restore") };
        assert_eq!(rev3, rev2 + 1);
        assert!(back.nodes.contains_key("a"));
        assert!(db.restore_version(&d.id, &v.id, rev2).is_err(), "a stale revision is refused");
    }

    #[test]
    fn comments_create_resolve_delete() {
        let Ok(db) = Db::in_memory() else { panic!("db opens") };
        let Ok(d) = db.create("Card") else { panic!("create") };
        let Ok(c) = db.create_comment(&d.id, "n1", "Button", "Make it bigger") else { panic!("comment") };
        assert!(db.create_comment(&d.id, "n1", "Button", "").is_err());
        assert!(db.set_comment_resolved(&d.id, &c.id, true).is_ok());
        assert!(db.comments(&d.id).is_ok_and(|l| l.len() == 1 && l[0].resolved_at.is_some()));
        assert!(db.delete_comment(&d.id, &c.id).is_ok());
        assert!(db.comments(&d.id).is_ok_and(|l| l.is_empty()));
    }
}
