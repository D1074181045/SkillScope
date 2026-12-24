//! 儲存庫：SQLite 存中繼資料與啟用關係，檔案本體放在 `library/`。

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension, Row, params};
use serde_json::{Map, Value};

use crate::files::{self, ASSET_LIMITS, SKILL_LIMITS};
use crate::global::ItemStatus;
use crate::import::{self, ImportOutcome, ImportStatus};
use crate::model::*;
use crate::remote::{self, RepoScan, RepoSkill};
use crate::{IoContext, Result, git, invalid};

const SCHEMA: &str = "
CREATE TABLE skills (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL UNIQUE COLLATE NOCASE,
    description TEXT NOT NULL,
    content_hash TEXT NOT NULL,
    updated_at INTEGER NOT NULL
);
CREATE TABLE mcps (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL UNIQUE COLLATE NOCASE,
    config TEXT NOT NULL,
    asset_hash TEXT,
    updated_at INTEGER NOT NULL
);
CREATE TABLE projects (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL,
    path TEXT NOT NULL UNIQUE,
    git_exclude INTEGER NOT NULL DEFAULT 1,
    is_global INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE project_tools (
    project_id INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    tool TEXT NOT NULL,
    PRIMARY KEY (project_id, tool)
);
CREATE TABLE project_skills (
    project_id INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    skill_id INTEGER NOT NULL REFERENCES skills(id) ON DELETE CASCADE,
    skill_group TEXT NOT NULL,
    PRIMARY KEY (project_id, skill_id, skill_group)
);
CREATE TABLE project_mcps (
    project_id INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    mcp_id INTEGER NOT NULL REFERENCES mcps(id) ON DELETE CASCADE,
    tool TEXT NOT NULL,
    extra TEXT,
    PRIMARY KEY (project_id, mcp_id, tool)
);
-- 已寫入專案的項目。kind 為 skill 或 mcp；slot 為 Skill 群組或工具。
CREATE TABLE deployments (
    project_id INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    kind TEXT NOT NULL,
    slot TEXT NOT NULL,
    name TEXT NOT NULL,
    hash TEXT NOT NULL,
    asset TEXT,
    applied_at INTEGER NOT NULL,
    PRIMARY KEY (project_id, kind, slot, name)
);
CREATE TABLE settings (
    key TEXT PRIMARY KEY,
    value INTEGER NOT NULL
);
PRAGMA user_version = 3;
";

const UPGRADE_1: &str = "
ALTER TABLE projects ADD COLUMN is_global INTEGER NOT NULL DEFAULT 0;
ALTER TABLE project_mcps ADD COLUMN extra TEXT;
PRAGMA user_version = 2;
";

const UPGRADE_2: &str = "
CREATE TABLE settings (
    key TEXT PRIMARY KEY,
    value INTEGER NOT NULL
);
PRAGMA user_version = 3;
";

const BACKUPS_KEPT: &str = "backups_kept";
const DEFAULT_BACKUPS_KEPT: u32 = 20;
/// 移除 Skill 時備份是唯一的一份，所以至少要留一次。
const BACKUPS_RANGE: std::ops::RangeInclusive<u32> = 1..=100;

pub struct App {
    data_dir: PathBuf,
    home: Option<PathBuf>,
    conn: Mutex<Connection>,
    /// 最近一次從網址掃描的結果，等使用者選擇後匯入。
    scan: Mutex<Option<Scan>>,
}

struct Scan {
    id: u64,
    paths: Vec<String>,
    archive: remote::Archive,
}

pub(crate) fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_secs() as i64)
}

impl App {
    /// 預設資料夾；可用 `SKILLSCOPE_DATA_DIR` 覆寫。
    pub fn default_dir() -> Result<PathBuf> {
        if let Some(dir) = std::env::var_os("SKILLSCOPE_DATA_DIR") {
            return Ok(dir.into());
        }
        match dirs::data_dir() {
            Some(dir) => Ok(dir.join("SkillScope")),
            None => invalid("找不到使用者資料夾"),
        }
    }

    /// 全域設定所在的使用者資料夾；可用 `SKILLSCOPE_HOME_DIR` 覆寫，供測試使用。
    pub fn default_home() -> Option<PathBuf> {
        match std::env::var_os("SKILLSCOPE_HOME_DIR") {
            Some(dir) => Some(dir.into()),
            None => dirs::home_dir(),
        }
    }

    pub fn open(data_dir: &Path, home: Option<&Path>) -> Result<Self> {
        fs::create_dir_all(data_dir).at(data_dir)?;
        let data_dir = dunce::canonicalize(data_dir).at(data_dir)?;
        #[cfg(unix)]
        {
            // 資料庫含明文金鑰，只允許本人存取。
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&data_dir, fs::Permissions::from_mode(0o700)).at(&data_dir)?;
        }
        let conn = Connection::open(data_dir.join("skillscope.db"))?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        conn.execute_batch("PRAGMA foreign_keys = ON; PRAGMA secure_delete = ON;")?;
        match conn.query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))? {
            0 => conn.execute_batch(&format!("BEGIN;{SCHEMA}COMMIT;"))?,
            1 => conn.execute_batch(&format!("BEGIN;{UPGRADE_1}{UPGRADE_2}COMMIT;"))?,
            2 => conn.execute_batch(&format!("BEGIN;{UPGRADE_2}COMMIT;"))?,
            3 => {}
            _ => return invalid("資料庫由較新版本的 SkillScope 建立，請更新程式"),
        }
        let app = Self {
            data_dir,
            home: home.and_then(|home| dunce::canonicalize(home).ok()),
            conn: Mutex::new(conn),
            scan: Mutex::new(None),
        };
        {
            let conn = app.conn();
            app.ensure_global(&conn)?;
            app.collect_garbage(&conn);
        }
        Ok(app)
    }

    pub(crate) fn conn(&self) -> MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// 建立代表全域設定的項目；使用者資料夾搬移後更新路徑。
    fn ensure_global(&self, conn: &Connection) -> Result<()> {
        let Some(home) = self.home.as_ref().and_then(|home| home.to_str()) else {
            return Ok(());
        };
        if find_global(conn)?.is_some() {
            conn.execute("UPDATE projects SET path = ?1 WHERE is_global = 1", [home])?;
            return Ok(());
        }
        let transaction = conn.unchecked_transaction()?;
        transaction.execute(
            "INSERT INTO projects (name, path, git_exclude, is_global) VALUES ('全域', ?1, 0, 1)",
            [home],
        )?;
        write_tools(&transaction, transaction.last_insert_rowid(), Tool::ALL)?;
        transaction.commit()?;
        Ok(())
    }

    pub(crate) fn backup_dir(&self) -> PathBuf {
        self.data_dir.join("backups")
    }

    /// 每個專案保留的備份次數。
    pub fn backups_kept(&self) -> Result<u32> {
        read_backups_kept(&self.conn())
    }

    pub fn set_backups_kept(&self, count: u32) -> Result<()> {
        if !BACKUPS_RANGE.contains(&count) {
            return invalid("備份保留次數必須是 1 到 100");
        }
        self.conn().execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2)
             ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            params![BACKUPS_KEPT, count],
        )?;
        Ok(())
    }

    fn skill_root(&self, id: i64) -> PathBuf {
        self.data_dir
            .join("library")
            .join("skills")
            .join(id.to_string())
    }

    pub(crate) fn asset_library(&self) -> PathBuf {
        self.data_dir.join("library").join("mcp")
    }

    fn asset_root(&self, id: i64) -> PathBuf {
        self.asset_library().join(id.to_string())
    }

    pub(crate) fn skill_dir(&self, id: i64, hash: &str) -> PathBuf {
        self.skill_root(id).join(hash)
    }

    /// 資料庫中以相對名稱記錄附檔，供清理時比對。
    pub(crate) fn asset_key(id: i64, hash: &str) -> String {
        format!("{id}/{hash}")
    }

    pub(crate) fn asset_dir(&self, id: i64, hash: &str) -> PathBuf {
        self.asset_root(id).join(hash)
    }

    pub(crate) fn staging(&self) -> Result<tempfile::TempDir> {
        let dir = self.data_dir.join("tmp");
        fs::create_dir_all(&dir).at(&dir)?;
        tempfile::tempdir_in(&dir).at(&dir)
    }

    /// 移除沒有任何地方使用的檔案；被鎖住的留待下次。
    pub(crate) fn collect_garbage(&self, conn: &Connection) {
        let collect = |sql: &str| -> Result<Vec<String>> {
            let mut statement = conn.prepare(sql)?;
            let rows = statement.query_map([], |row| row.get(0))?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        };
        let sweep = |root: PathBuf, keep: Vec<String>| {
            for owner in fs::read_dir(&root).into_iter().flatten().flatten() {
                for version in fs::read_dir(owner.path()).into_iter().flatten().flatten() {
                    let key = format!(
                        "{}/{}",
                        owner.file_name().to_string_lossy(),
                        version.file_name().to_string_lossy()
                    );
                    if !keep.contains(&key) {
                        let _ = files::remove(&version.path());
                    }
                }
                // 只有空資料夾才會成功。
                let _ = fs::remove_dir(owner.path());
            }
        };
        if let Ok(keep) = collect("SELECT id || '/' || content_hash FROM skills") {
            sweep(self.data_dir.join("library").join("skills"), keep);
        }
        if let Ok(keep) = collect(
            "SELECT id || '/' || asset_hash FROM mcps WHERE asset_hash IS NOT NULL
             UNION SELECT asset FROM deployments WHERE asset IS NOT NULL",
        ) {
            sweep(self.data_dir.join("library").join("mcp"), keep);
        }
    }

    // ---- Skill ----

    pub fn skills(&self) -> Result<Vec<Skill>> {
        let conn = self.conn();
        let mut statement = conn.prepare(
            "SELECT id, name, description, content_hash, updated_at FROM skills
             ORDER BY name COLLATE NOCASE",
        )?;
        let rows = statement.query_map([], |row| {
            Ok(Skill {
                id: row.get(0)?,
                name: row.get(1)?,
                description: row.get(2)?,
                content_hash: row.get(3)?,
                updated_at: row.get(4)?,
                used_by: Vec::new(),
            })
        })?;
        let mut skills = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        for skill in &mut skills {
            skill.used_by = used_by(&conn, "project_skills", "skill_id", skill.id)?;
        }
        Ok(skills)
    }

    /// 匯入來源中的所有 Skill；個別失敗不影響其他項目。
    pub fn import_skills(&self, source: &Path, overwrite: bool) -> Result<Vec<ImportOutcome>> {
        let staging = self.staging()?;
        import::stage(source, staging.path(), SKILL_LIMITS)?;
        let mut found = Vec::new();
        import::find_skills(staging.path(), 4, &mut found)?;
        if found.is_empty() {
            return invalid("找不到 SKILL.md");
        }
        let conn = self.conn();
        let outcomes = found
            .iter()
            .map(|dir| {
                let label = dir.file_name().map_or_else(String::new, |name| {
                    if dir == staging.path() {
                        source
                            .file_name()
                            .unwrap_or(name)
                            .to_string_lossy()
                            .into_owned()
                    } else {
                        name.to_string_lossy().into_owned()
                    }
                });
                match self.import_skill(&conn, dir, overwrite) {
                    Ok((name, status)) => ImportOutcome {
                        name,
                        status,
                        message: None,
                    },
                    Err(error) => ImportOutcome {
                        name: label,
                        status: ImportStatus::Failed,
                        message: Some(error.to_string()),
                    },
                }
            })
            .collect();
        self.collect_garbage(&conn);
        Ok(outcomes)
    }

    /// 取得儲存庫並列出其中的 Skill。內容只留在記憶體，直到下次掃描或 `close_repo`。
    pub fn scan_repo(&self, input: &str) -> Result<RepoScan> {
        let source = remote::parse_url(input)?;
        self.close_repo();
        let (archive, folder) = source.download()?;
        self.keep_scan(source.url, archive, &folder)
    }

    fn keep_scan(
        &self,
        url: String,
        mut archive: remote::Archive,
        folder: &str,
    ) -> Result<RepoScan> {
        let candidates = archive.scan(folder);
        if candidates.is_empty() {
            return invalid("這個位置找不到任何 SKILL.md");
        }
        let skills = {
            let conn = self.conn();
            candidates
                .iter()
                .map(|item| describe(&conn, item))
                .collect::<Result<_>>()?
        };
        let time = SystemTime::now().duration_since(UNIX_EPOCH);
        let id = time.map_or(0, |time| time.as_millis() as u64);
        let paths = candidates.into_iter().map(|item| item.path).collect();
        *self.scan_slot() = Some(Scan { id, paths, archive });
        Ok(RepoScan { id, url, skills })
    }

    /// 匯入掃描結果中選取的項目；選取即代表同意覆蓋庫中同名的 Skill。
    pub fn import_repo(&self, scan_id: u64, paths: &[String]) -> Result<Vec<ImportOutcome>> {
        let mut slot = self.scan_slot();
        let Some(scan) = slot.as_mut().filter(|scan| scan.id == scan_id) else {
            return invalid("掃描結果已失效，請重新掃描");
        };
        if let Some(unknown) = paths.iter().find(|path| !scan.paths.contains(path)) {
            return invalid(format!("掃描結果中沒有這個項目：{unknown}"));
        }
        let conn = self.conn();
        let mut outcomes = Vec::new();
        for path in paths {
            let result = self.staging().and_then(|staging| {
                scan.archive.extract(path, staging.path())?;
                self.import_skill(&conn, staging.path(), true)
            });
            outcomes.push(match result {
                Ok((name, status)) => ImportOutcome {
                    name,
                    status,
                    message: None,
                },
                Err(error) => ImportOutcome {
                    name: path.clone(),
                    status: ImportStatus::Failed,
                    message: Some(error.to_string()),
                },
            });
        }
        self.collect_garbage(&conn);
        Ok(outcomes)
    }

    /// 捨棄掃描結果，釋放記憶體。
    pub fn close_repo(&self) {
        *self.scan_slot() = None;
    }

    fn scan_slot(&self) -> MutexGuard<'_, Option<Scan>> {
        self.scan.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn import_skill(
        &self,
        conn: &Connection,
        dir: &Path,
        overwrite: bool,
    ) -> Result<(String, ImportStatus)> {
        let meta = import::read_skill_meta(dir)?;
        let hash = files::hash_dir(dir)?.unwrap_or_default();
        let existing: Option<(i64, String)> = conn
            .query_row(
                "SELECT id, content_hash FROM skills WHERE name = ?1",
                [&meta.name],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let status = match &existing {
            Some((_, old)) if *old == hash => return Ok((meta.name, ImportStatus::Unchanged)),
            Some(_) if !overwrite => return Ok((meta.name, ImportStatus::Exists)),
            Some(_) => ImportStatus::Updated,
            None => ImportStatus::Added,
        };
        let transaction = conn.unchecked_transaction()?;
        let id = match existing {
            Some((id, _)) => {
                transaction.execute(
                    "UPDATE skills SET name = ?2, description = ?3, content_hash = ?4,
                     updated_at = ?5 WHERE id = ?1",
                    params![id, meta.name, meta.description, hash, now()],
                )?;
                id
            }
            None => {
                transaction.execute(
                    "INSERT INTO skills (name, description, content_hash, updated_at)
                     VALUES (?1, ?2, ?3, ?4)",
                    params![meta.name, meta.description, hash, now()],
                )?;
                transaction.last_insert_rowid()
            }
        };
        move_into(dir, &self.skill_dir(id, &hash))?;
        transaction.commit()?;
        Ok((meta.name, status))
    }

    pub fn skill_files(&self, id: i64) -> Result<Vec<SkillFile>> {
        files::list_files(&self.current_skill_dir(id)?)
    }

    /// 讀取 Skill 內的文字檔；只接受 `skill_files` 列出的路徑。
    pub fn read_skill_file(&self, id: i64, path: &str) -> Result<String> {
        const MAX: u64 = 512 << 10;
        let dir = self.current_skill_dir(id)?;
        let Some(file) = files::list_files(&dir)?
            .into_iter()
            .find(|file| file.path == path)
        else {
            return invalid("找不到檔案");
        };
        if file.size > MAX {
            return invalid("檔案過大，無法預覽");
        }
        let full = dir.join(path);
        match String::from_utf8(fs::read(&full).at(&full)?) {
            Ok(text) => Ok(text),
            Err(_) => invalid("不是文字檔，無法預覽"),
        }
    }

    fn current_skill_dir(&self, id: i64) -> Result<PathBuf> {
        let hash: Option<String> = self
            .conn()
            .query_row(
                "SELECT content_hash FROM skills WHERE id = ?1",
                [id],
                |row| row.get(0),
            )
            .optional()?;
        match hash {
            Some(hash) => Ok(self.skill_dir(id, &hash)),
            None => invalid("找不到 Skill"),
        }
    }

    pub fn delete_skill(&self, id: i64) -> Result<()> {
        let conn = self.conn();
        conn.execute("DELETE FROM skills WHERE id = ?1", [id])?;
        self.collect_garbage(&conn);
        Ok(())
    }

    // ---- MCP ----

    pub fn mcps(&self) -> Result<Vec<Mcp>> {
        let conn = self.conn();
        let mut statement = conn.prepare(
            "SELECT id, config, asset_hash, updated_at FROM mcps ORDER BY name COLLATE NOCASE",
        )?;
        let rows = statement
            .query_map([], |row| {
                Ok((
                    row.get(0)?,
                    row.get::<_, String>(1)?,
                    row.get(2)?,
                    row.get(3)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows.into_iter()
            .map(|(id, config, asset_hash, updated_at)| {
                let asset_hash: Option<String> = asset_hash;
                Ok(Mcp {
                    id,
                    input: serde_json::from_str(&config)?,
                    asset_files: self.asset_files(id, asset_hash.as_deref())?,
                    asset_hash,
                    updated_at,
                    used_by: used_by(&conn, "project_mcps", "mcp_id", id)?,
                })
            })
            .collect()
    }

    /// 只列第一層，供填寫 `{{MCP_DIR}}` 路徑時參考。
    fn asset_files(&self, id: i64, hash: Option<&str>) -> Result<Vec<SkillFile>> {
        let Some(hash) = hash else {
            return Ok(Vec::new());
        };
        let mut list: Vec<_> = fs::read_dir(self.asset_dir(id, hash))
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| {
                let meta = entry.metadata();
                let slash = if meta.as_ref().is_ok_and(|meta| meta.is_dir()) {
                    "/"
                } else {
                    ""
                };
                SkillFile {
                    path: format!("{}{slash}", entry.file_name().to_string_lossy()),
                    size: meta.map_or(0, |meta| meta.len()),
                }
            })
            .collect();
        list.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(list)
    }

    pub fn save_mcp(&self, id: Option<i64>, input: McpInput) -> Result<i64> {
        write_mcp(&self.conn(), id, input)
    }

    /// 上傳或更換附檔。壓縮檔與資料夾若只有一層外殼，會去掉外殼。
    pub fn set_mcp_asset(&self, id: i64, source: &Path) -> Result<()> {
        let staging = self.staging()?;
        import::stage(source, staging.path(), ASSET_LIMITS)?;
        let mut dir = staging.path().to_path_buf();
        let entries: Vec<_> = fs::read_dir(&dir)
            .at(&dir)?
            .filter_map(|entry| Some(entry.ok()?.path()))
            .collect();
        match entries.as_slice() {
            [] => return invalid("附檔是空的"),
            [only] if only.is_dir() && source.is_file() => dir = only.clone(),
            _ => {}
        }
        let hash = files::hash_dir(&dir)?.unwrap_or_default();
        let conn = self.conn();
        let transaction = conn.unchecked_transaction()?;
        let changed = transaction.execute(
            "UPDATE mcps SET asset_hash = ?2, updated_at = ?3 WHERE id = ?1",
            params![id, hash, now()],
        )?;
        if changed == 0 {
            return invalid("找不到 MCP");
        }
        move_into(&dir, &self.asset_dir(id, &hash))?;
        transaction.commit()?;
        self.collect_garbage(&conn);
        Ok(())
    }

    pub fn clear_mcp_asset(&self, id: i64) -> Result<()> {
        let conn = self.conn();
        conn.execute(
            "UPDATE mcps SET asset_hash = NULL, updated_at = ?2 WHERE id = ?1",
            params![id, now()],
        )?;
        self.collect_garbage(&conn);
        Ok(())
    }

    pub fn delete_mcp(&self, id: i64) -> Result<()> {
        let conn = self.conn();
        conn.execute("DELETE FROM mcps WHERE id = ?1", [id])?;
        self.collect_garbage(&conn);
        Ok(())
    }

    // ---- 專案 ----

    pub fn projects(&self) -> Result<Vec<Project>> {
        let conn = self.conn();
        let mut statement = conn.prepare(
            "SELECT id, name, path, git_exclude, is_global FROM projects
             ORDER BY is_global DESC, name COLLATE NOCASE",
        )?;
        let rows = statement
            .query_map([], project_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows.into_iter()
            .map(|project| load_choices(&conn, project))
            .collect()
    }

    pub fn project(&self, id: i64) -> Result<Project> {
        let conn = self.conn();
        find_project(&conn, id)
    }

    pub fn add_project(&self, path: &Path, tools: &[Tool]) -> Result<i64> {
        let path = dunce::canonicalize(path).at(path)?;
        git::check_dir(&path)?;
        // 使用者資料夾下的 .claude、.agents 是全域設定，不是專案設定。
        if self
            .home
            .as_ref()
            .is_some_and(|home| home.starts_with(&path))
        {
            return invalid("不能把使用者資料夾或其上層加為專案；請使用「全域」");
        }
        if path.starts_with(&self.data_dir) {
            return invalid("不能把 SkillScope 的資料夾加為專案");
        }
        let (Some(text), Some(name)) = (
            path.to_str(),
            path.file_name().and_then(|name| name.to_str()),
        ) else {
            return invalid("路徑含有無法辨識的字元");
        };
        let conn = self.conn();
        let exists = conn
            .query_row("SELECT 1 FROM projects WHERE path = ?1", [text], |_| Ok(()))
            .optional()?;
        if exists.is_some() {
            return invalid("這個專案已經加入");
        }
        let transaction = conn.unchecked_transaction()?;
        transaction.execute(
            "INSERT INTO projects (name, path) VALUES (?1, ?2)",
            params![name, text],
        )?;
        let id = transaction.last_insert_rowid();
        write_tools(&transaction, id, tools)?;
        transaction.commit()?;
        Ok(id)
    }

    pub fn update_project(
        &self,
        id: i64,
        name: &str,
        tools: &[Tool],
        git_exclude: bool,
    ) -> Result<()> {
        let name = name.trim();
        if name.is_empty() {
            return invalid("專案名稱不可空白");
        }
        let conn = self.conn();
        let transaction = conn.unchecked_transaction()?;
        transaction.execute(
            "UPDATE projects SET name = ?2, git_exclude = ?3 WHERE id = ?1 AND is_global = 0",
            params![id, name, git_exclude],
        )?;
        write_tools(&transaction, id, tools)?;
        transaction.commit()?;
        Ok(())
    }

    /// 只從 SkillScope 移除；已寫入專案的檔案保持原樣。
    pub fn delete_project(&self, id: i64) -> Result<()> {
        let conn = self.conn();
        if find_global(&conn)? == Some(id) {
            return invalid("全域設定不能移除");
        }
        conn.execute("DELETE FROM projects WHERE id = ?1", [id])?;
        self.collect_garbage(&conn);
        Ok(())
    }

    pub fn set_skill(&self, project_id: i64, choice: SkillChoice, enabled: bool) -> Result<()> {
        let conn = self.conn();
        if choice.group == SkillGroup::Antigravity && find_global(&conn)? != Some(project_id) {
            return invalid("專案內的 Antigravity 與 Codex、Vibe 共用同一個開關");
        }
        let sql = if enabled {
            "INSERT OR IGNORE INTO project_skills (project_id, skill_id, skill_group)
             VALUES (?1, ?2, ?3)"
        } else {
            "DELETE FROM project_skills
             WHERE project_id = ?1 AND skill_id = ?2 AND skill_group = ?3"
        };
        conn.execute(
            sql,
            params![project_id, choice.skill_id, choice.group.as_str()],
        )?;
        Ok(())
    }

    pub fn set_mcp(&self, project_id: i64, choice: McpChoice, enabled: bool) -> Result<()> {
        let conn = self.conn();
        if enabled {
            let (input, _) = find_mcp(&conn, choice.mcp_id)?;
            if !choice.tool.supports(input.transport) {
                return invalid(format!("{} 不支援 SSE", choice.tool.label()));
            }
        }
        let sql = if enabled {
            "INSERT OR IGNORE INTO project_mcps (project_id, mcp_id, tool) VALUES (?1, ?2, ?3)"
        } else {
            "DELETE FROM project_mcps WHERE project_id = ?1 AND mcp_id = ?2 AND tool = ?3"
        };
        conn.execute(
            sql,
            params![project_id, choice.mcp_id, choice.tool.as_str()],
        )?;
        Ok(())
    }
}

/// 新增或更新 MCP；`id` 為 `None` 代表新增。
pub(crate) fn write_mcp(conn: &Connection, id: Option<i64>, input: McpInput) -> Result<i64> {
    let input = input.normalized()?;
    let config = serde_json::to_string(&input)?;
    let taken: Option<i64> = conn
        .query_row(
            "SELECT id FROM mcps WHERE name = ?1",
            [&input.name],
            |row| row.get(0),
        )
        .optional()?;
    if taken.is_some() && taken != id {
        return invalid(format!("MCP 名稱「{}」已存在", input.name));
    }
    match id {
        Some(id) => {
            let changed = conn.execute(
                "UPDATE mcps SET name = ?2, config = ?3, updated_at = ?4 WHERE id = ?1",
                params![id, input.name, config, now()],
            )?;
            if changed == 0 {
                return invalid("找不到 MCP");
            }
            if input.transport == Transport::Sse {
                conn.execute(
                    "DELETE FROM project_mcps WHERE mcp_id = ?1 AND tool <> 'claude'",
                    [id],
                )?;
            }
            Ok(id)
        }
        None => {
            conn.execute(
                "INSERT INTO mcps (name, config, updated_at) VALUES (?1, ?2, ?3)",
                params![input.name, config, now()],
            )?;
            Ok(conn.last_insert_rowid())
        }
    }
}

/// 把掃描到的項目與庫中的內容比對。
fn describe(conn: &Connection, item: &remote::Candidate) -> Result<RepoSkill> {
    let path = item.path.clone();
    let (meta, hash) = match &item.detail {
        Ok(detail) => detail,
        Err(message) => {
            return Ok(RepoSkill {
                name: path.rsplit('/').next().unwrap_or("").to_owned(),
                path,
                description: String::new(),
                status: ItemStatus::Invalid,
                message: Some(message.clone()),
            });
        }
    };
    let old: Option<String> = conn
        .query_row(
            "SELECT content_hash FROM skills WHERE name = ?1",
            [&meta.name],
            |row| row.get(0),
        )
        .optional()?;
    Ok(RepoSkill {
        path,
        name: meta.name.clone(),
        description: meta.description.clone(),
        status: match old {
            None => ItemStatus::New,
            Some(old) if old == *hash => ItemStatus::Same,
            Some(_) => ItemStatus::Differs,
        },
        message: None,
    })
}

/// 移到以雜湊命名的位置；已存在代表內容相同，不需重做。
fn move_into(from: &Path, to: &Path) -> Result<()> {
    if files::hash_dir(to)?.as_deref() == to.file_name().and_then(|name| name.to_str()) {
        return Ok(());
    }
    files::remove(to)?;
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent).at(parent)?;
    }
    // 防毒軟體可能短暫鎖住剛寫入的檔案，此時改用複製。
    fs::rename(from, to).or_else(|_| files::copy_dir(from, to, ASSET_LIMITS))
}

fn used_by(conn: &Connection, table: &str, column: &str, id: i64) -> Result<Vec<String>> {
    let mut statement = conn.prepare(&format!(
        "SELECT DISTINCT p.name FROM {table} t JOIN projects p ON p.id = t.project_id
         WHERE t.{column} = ?1 ORDER BY p.name"
    ))?;
    let rows = statement.query_map([id], |row| row.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn write_tools(conn: &Connection, project_id: i64, tools: &[Tool]) -> Result<()> {
    conn.execute(
        "DELETE FROM project_tools WHERE project_id = ?1",
        [project_id],
    )?;
    for tool in tools {
        conn.execute(
            "INSERT OR IGNORE INTO project_tools (project_id, tool) VALUES (?1, ?2)",
            params![project_id, tool.as_str()],
        )?;
    }
    Ok(())
}

fn project_row(row: &Row<'_>) -> rusqlite::Result<Project> {
    let path: String = row.get(2)?;
    Ok(Project {
        id: row.get(0)?,
        name: row.get(1)?,
        exists: Path::new(&path).is_dir(),
        path,
        git_exclude: row.get(3)?,
        global: row.get(4)?,
        tools: Vec::new(),
        skills: Vec::new(),
        mcps: Vec::new(),
    })
}

fn load_choices(conn: &Connection, mut project: Project) -> Result<Project> {
    let pairs = |sql: &str| -> Result<Vec<(i64, String)>> {
        let mut statement = conn.prepare(sql)?;
        let rows = statement.query_map([project.id], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    };
    let mut tools = pairs("SELECT 0, tool FROM project_tools WHERE project_id = ?1")?
        .into_iter()
        .map(|(_, tool)| tool.parse())
        .collect::<Result<Vec<Tool>>>()?;
    tools.sort();
    let skills = pairs("SELECT skill_id, skill_group FROM project_skills WHERE project_id = ?1")?
        .into_iter()
        .map(|(skill_id, group)| {
            Ok(SkillChoice {
                skill_id,
                group: group.parse()?,
            })
        })
        .collect::<Result<_>>()?;
    let mcps = pairs("SELECT mcp_id, tool FROM project_mcps WHERE project_id = ?1")?
        .into_iter()
        .map(|(mcp_id, tool)| {
            Ok(McpChoice {
                mcp_id,
                tool: tool.parse()?,
            })
        })
        .collect::<Result<_>>()?;
    project.tools = tools;
    project.skills = skills;
    project.mcps = mcps;
    Ok(project)
}

pub(crate) fn find_global(conn: &Connection) -> Result<Option<i64>> {
    Ok(conn
        .query_row("SELECT id FROM projects WHERE is_global = 1", [], |row| {
            row.get(0)
        })
        .optional()?)
}

pub(crate) fn find_project(conn: &Connection, id: i64) -> Result<Project> {
    let project = conn
        .query_row(
            "SELECT id, name, path, git_exclude, is_global FROM projects WHERE id = ?1",
            [id],
            project_row,
        )
        .optional()?;
    match project {
        Some(project) => load_choices(conn, project),
        None => invalid("找不到專案"),
    }
}

/// 收進庫中時保留的欄位：工具支援，但 SkillScope 不管理。
pub(crate) fn find_extra(
    conn: &Connection,
    project_id: i64,
    choice: McpChoice,
) -> Result<Map<String, Value>> {
    let extra: Option<String> = conn.query_row(
        "SELECT extra FROM project_mcps WHERE project_id = ?1 AND mcp_id = ?2 AND tool = ?3",
        params![project_id, choice.mcp_id, choice.tool.as_str()],
        |row| row.get(0),
    )?;
    Ok(match extra {
        Some(extra) => serde_json::from_str(&extra)?,
        None => Map::new(),
    })
}

pub(crate) fn find_skill(conn: &Connection, id: i64) -> Result<(String, String)> {
    Ok(conn.query_row(
        "SELECT name, content_hash FROM skills WHERE id = ?1",
        [id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?)
}

pub(crate) fn find_mcp(conn: &Connection, id: i64) -> Result<(McpInput, Option<String>)> {
    let row: Option<(String, Option<String>)> = conn
        .query_row(
            "SELECT config, asset_hash FROM mcps WHERE id = ?1",
            [id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    match row {
        Some((config, asset)) => Ok((serde_json::from_str(&config)?, asset)),
        None => invalid("找不到 MCP"),
    }
}

pub(crate) fn read_backups_kept(conn: &Connection) -> Result<u32> {
    let count = conn
        .query_row(
            "SELECT value FROM settings WHERE key = ?1",
            [BACKUPS_KEPT],
            |row| row.get(0),
        )
        .optional()?;
    Ok(count.unwrap_or(DEFAULT_BACKUPS_KEPT))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remote::tests::{archive, skill};

    #[test]
    fn upgrades_first_version() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().join("home");
        let project = temp.path().join("project");
        fs::create_dir(&home).unwrap();
        fs::create_dir(&project).unwrap();
        let data = temp.path().join("data");
        let app = App::open(&data, None).unwrap();
        app.add_project(&project, Tool::ALL).unwrap();
        app.conn()
            .execute_batch(
                "ALTER TABLE projects DROP COLUMN is_global;
                 ALTER TABLE project_mcps DROP COLUMN extra;
                 DROP TABLE settings; PRAGMA user_version = 1;",
            )
            .unwrap();
        drop(app);

        for _ in 0..2 {
            let app = App::open(&data, Some(&home)).unwrap();
            let projects = app.projects().unwrap();
            let names: Vec<_> = projects
                .iter()
                .map(|item| (item.name.as_str(), item.global))
                .collect();
            assert_eq!(names, [("全域", true), ("project", false)]);
            assert_eq!(projects[0].tools, Tool::ALL);
            assert_eq!(app.backups_kept().unwrap(), 20);
        }
    }

    #[test]
    fn upgrades_second_version() {
        let temp = tempfile::tempdir().unwrap();
        let app = App::open(temp.path(), None).unwrap();
        app.conn()
            .execute_batch("DROP TABLE settings; PRAGMA user_version = 2;")
            .unwrap();
        drop(app);

        let app = App::open(temp.path(), None).unwrap();
        assert_eq!(app.backups_kept().unwrap(), 20);
        app.set_backups_kept(5).unwrap();
        drop(app);
        let app = App::open(temp.path(), None).unwrap();
        assert_eq!(app.backups_kept().unwrap(), 5);
    }

    #[test]
    fn imports_only_selected_skills_from_repository() {
        let temp = tempfile::tempdir().unwrap();
        let app = App::open(temp.path(), None).unwrap();
        let scan = |b: &str| {
            let files = [
                ("skills/a/SKILL.md", skill("a")),
                ("skills/b/SKILL.md", skill("b") + b),
            ];
            let files = files.each_ref().map(|(path, text)| (*path, text.as_str()));
            app.keep_scan("url".into(), archive(&files, &[]).unwrap(), "")
                .unwrap()
        };
        let statuses = |scan: &RepoScan| {
            scan.skills
                .iter()
                .map(|skill| skill.status)
                .collect::<Vec<_>>()
        };

        let first = scan("1");
        assert_eq!(statuses(&first), [ItemStatus::New, ItemStatus::New]);
        assert!(app.import_repo(first.id, &["skills/c".into()]).is_err());
        let outcomes = app.import_repo(first.id, &["skills/b".into()]).unwrap();
        assert_eq!(outcomes[0].status, ImportStatus::Added);
        let names: Vec<_> = app
            .skills()
            .unwrap()
            .into_iter()
            .map(|skill| skill.name)
            .collect();
        assert_eq!(names, ["b"]);

        assert_eq!(statuses(&scan("1")), [ItemStatus::New, ItemStatus::Same]);
        let changed = scan("2");
        assert_eq!(statuses(&changed), [ItemStatus::New, ItemStatus::Differs]);
        let outcomes = app.import_repo(changed.id, &["skills/b".into()]).unwrap();
        assert_eq!(outcomes[0].status, ImportStatus::Updated);

        app.close_repo();
        assert!(app.import_repo(changed.id, &["skills/b".into()]).is_err());
        assert_eq!(fs::read_dir(temp.path().join("tmp")).unwrap().count(), 0);
    }
}
