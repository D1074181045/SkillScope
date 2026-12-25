//! 儲存庫：SQLite 存中繼資料與啟用關係，檔案本體放在 `library/`。

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension, Row, params};
use serde_json::{Map, Value};

use crate::agent;
use crate::files::{self, ASSET_LIMITS, SKILL_LIMITS};
use crate::global::ItemStatus;
use crate::import::{self, ImportOutcome, ImportStatus};
use crate::model::*;
use crate::remote::{self, RepoScan, RepoSkill};
use crate::{IoContext, Result, git, invalid, webdav};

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
-- 自訂的 Agent，以及內建 Agent 被改過的設定；NULL 代表用預設值。
CREATE TABLE agents (
    key TEXT PRIMARY KEY,
    name TEXT,
    global_dir TEXT,
    project_dir TEXT,
    visible INTEGER,
    custom INTEGER NOT NULL DEFAULT 0,
    mcp_format TEXT,
    global_mcp TEXT,
    project_mcp TEXT
);
CREATE TABLE project_skills (
    project_id INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    skill_id INTEGER NOT NULL REFERENCES skills(id) ON DELETE CASCADE,
    agent TEXT NOT NULL,
    PRIMARY KEY (project_id, skill_id, agent)
);
CREATE TABLE presets (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL UNIQUE COLLATE NOCASE
);
CREATE TABLE preset_skills (
    preset_id INTEGER NOT NULL REFERENCES presets(id) ON DELETE CASCADE,
    skill_id INTEGER NOT NULL REFERENCES skills(id) ON DELETE CASCADE,
    PRIMARY KEY (preset_id, skill_id)
);
CREATE TABLE project_mcps (
    project_id INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    mcp_id INTEGER NOT NULL REFERENCES mcps(id) ON DELETE CASCADE,
    agent TEXT NOT NULL,
    extra TEXT,
    PRIMARY KEY (project_id, mcp_id, agent)
);
-- 已寫入專案的項目。kind 為 skill 或 mcp；slot 為 Skill 所在的資料夾，或 MCP 的 <格式>:<設定檔>。
-- 以連結放入的 Skill，hash 為 link:<skill id>。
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
-- WebDAV 備份的設定，最多一列。last_hash 是上次備份時的內容，用來判斷有沒有變更。
CREATE TABLE webdav (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    url TEXT NOT NULL,
    username TEXT NOT NULL,
    password TEXT NOT NULL,
    passphrase TEXT NOT NULL,
    keep INTEGER NOT NULL,
    auto INTEGER NOT NULL,
    last_at INTEGER,
    last_hash TEXT,
    last_error TEXT
);
PRAGMA user_version = 6;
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

/// Skill 的開關從「資料夾群組」改為 Agent。
/// 沒勾選的工具原本就不寫入，所以不轉換；部署紀錄改記實際資料夾，檔案本身不動。
const UPGRADE_3: &str = "
CREATE TABLE agents (
    key TEXT PRIMARY KEY,
    name TEXT,
    global_dir TEXT,
    project_dir TEXT,
    visible INTEGER,
    custom INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE presets (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL UNIQUE COLLATE NOCASE
);
CREATE TABLE preset_skills (
    preset_id INTEGER NOT NULL REFERENCES presets(id) ON DELETE CASCADE,
    skill_id INTEGER NOT NULL REFERENCES skills(id) ON DELETE CASCADE,
    PRIMARY KEY (preset_id, skill_id)
);
CREATE TABLE new_project_skills (
    project_id INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    skill_id INTEGER NOT NULL REFERENCES skills(id) ON DELETE CASCADE,
    agent TEXT NOT NULL,
    PRIMARY KEY (project_id, skill_id, agent)
);
INSERT INTO new_project_skills (project_id, skill_id, agent)
    SELECT s.project_id, s.skill_id, t.tool
    FROM project_skills s
    JOIN projects p ON p.id = s.project_id
    JOIN project_tools t ON t.project_id = s.project_id
    WHERE s.skill_group = CASE
        WHEN t.tool = 'claude' THEN 'claude'
        WHEN t.tool = 'antigravity' AND p.is_global THEN 'antigravity'
        ELSE 'agents'
    END;
DROP TABLE project_skills;
ALTER TABLE new_project_skills RENAME TO project_skills;
DELETE FROM project_mcps WHERE NOT EXISTS (
    SELECT 1 FROM project_tools t
    WHERE t.project_id = project_mcps.project_id AND t.tool = project_mcps.tool
);
DROP TABLE project_tools;
UPDATE deployments SET slot = CASE slot
    WHEN 'claude' THEN '.claude/skills'
    WHEN 'agents' THEN '.agents/skills'
    WHEN 'antigravity' THEN '.gemini/config/skills'
    ELSE slot
END WHERE kind = 'skill';
PRAGMA user_version = 4;
";

/// MCP 也改為依 Agent 開關；部署紀錄加上設定檔的位置，位置改變後才清得掉舊檔中的項目。
const UPGRADE_4: &str = "
ALTER TABLE agents ADD COLUMN mcp_format TEXT;
ALTER TABLE agents ADD COLUMN global_mcp TEXT;
ALTER TABLE agents ADD COLUMN project_mcp TEXT;
ALTER TABLE project_mcps RENAME COLUMN tool TO agent;
UPDATE deployments SET slot = slot || CASE
    WHEN slot = 'codex' THEN ':.codex/config.toml'
    WHEN slot = 'vibe' THEN ':.vibe/config.toml'
    WHEN project_id IN (SELECT id FROM projects WHERE is_global = 1) THEN
        CASE slot WHEN 'claude' THEN ':.claude.json' ELSE ':.gemini/config/mcp_config.json' END
    ELSE CASE slot WHEN 'claude' THEN ':.mcp.json' ELSE ':.agents/mcp_config.json' END
END WHERE kind = 'mcp';
PRAGMA user_version = 5;
";

const UPGRADE_5: &str = "
CREATE TABLE webdav (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    url TEXT NOT NULL,
    username TEXT NOT NULL,
    password TEXT NOT NULL,
    passphrase TEXT NOT NULL,
    keep INTEGER NOT NULL,
    auto INTEGER NOT NULL,
    last_at INTEGER,
    last_hash TEXT,
    last_error TEXT
);
PRAGMA user_version = 6;
";

const LINK_SKILLS: &str = "link_skills";
/// 庫中指向目前版本的連結；專案連到這裡，更新時才不必逐一重建。
const CURRENT: &str = "current";
/// 部署紀錄中代表「以連結放入」的前綴。
pub(crate) const LINK: &str = "link:";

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
    /// 已從備份解開、等使用者確認的內容。
    pub(crate) opened: Mutex<Option<webdav::Opened>>,
    /// 手動與自動備份不可同時進行。
    pub(crate) uploading: Mutex<()>,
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
            old @ 1..6 => {
                let steps = [UPGRADE_1, UPGRADE_2, UPGRADE_3, UPGRADE_4, UPGRADE_5];
                let steps = steps[old as usize - 1..].concat();
                conn.execute_batch(&format!("BEGIN;{steps}COMMIT;"))?;
            }
            6 => {}
            _ => return invalid("資料庫由較新版本的 SkillScope 建立，請更新程式"),
        }
        let app = Self {
            data_dir,
            home: home.and_then(|home| dunce::canonicalize(home).ok()),
            conn: Mutex::new(conn),
            scan: Mutex::new(None),
            opened: Mutex::new(None),
            uploading: Mutex::new(()),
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
        conn.execute(
            "INSERT INTO projects (name, path, git_exclude, is_global) VALUES ('全域', ?1, 0, 1)",
            [home],
        )?;
        Ok(())
    }

    pub(crate) fn home(&self) -> Option<&Path> {
        self.home.as_deref()
    }

    pub(crate) fn data_dir(&self) -> &Path {
        &self.data_dir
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
        write_setting(&self.conn(), BACKUPS_KEPT, count)
    }

    /// 放入 Skill 時是否改用連結；只影響之後放入的。
    pub fn link_skills(&self) -> Result<bool> {
        read_link_skills(&self.conn())
    }

    pub fn set_link_skills(&self, link: bool) -> Result<()> {
        write_setting(&self.conn(), LINK_SKILLS, link.into())
    }

    fn skill_library(&self) -> PathBuf {
        self.data_dir.join("library").join("skills")
    }

    pub(crate) fn current_link(&self, id: i64) -> PathBuf {
        self.skill_root(id).join(CURRENT)
    }

    /// 讓 `current` 指向指定版本，並回傳它的位置。
    pub(crate) fn point_current(&self, id: i64, hash: &str) -> Result<PathBuf> {
        let link = self.current_link(id);
        let target = self.skill_dir(id, hash);
        if files::read_link(&link).as_ref() != Some(&target) {
            files::remove(&link)?;
            files::link_dir(&target, &link)?;
        }
        Ok(link)
    }

    /// 若 `path` 是 SkillScope 建立、指向庫中 Skill 的連結，回傳 Skill 的編號。
    pub(crate) fn linked_skill(&self, path: &Path) -> Option<i64> {
        let target = files::read_link(path)?;
        let id = target.strip_prefix(self.skill_library()).ok()?;
        let id = id.parent()?.to_str()?.parse().ok()?;
        (target == self.current_link(id)).then_some(id)
    }

    /// 以連結使用時，使用者與 Agent 的修改會直接寫進庫中；把它當成新版本，讓雜湊與內容相符。
    pub(crate) fn adopt_edits(&self, conn: &Connection) -> Result<()> {
        let mut statement = conn.prepare(
            "SELECT id, name, description, content_hash FROM skills
             WHERE 'link:' || id IN (SELECT hash FROM deployments WHERE kind = 'skill')",
        )?;
        let linked = statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for (id, name, mut description, old) in linked {
            let dir = self.skill_dir(id, &old);
            let Some(hash) = files::hash_dir(&dir)?.filter(|hash| *hash != old) else {
                continue;
            };
            if let Ok(meta) = import::read_skill_meta(&dir)
                && meta.name == name
            {
                description = meta.description;
            }
            let new = self.skill_dir(id, &hash);
            files::remove(&new)?;
            let transaction = conn.unchecked_transaction()?;
            transaction.execute(
                "UPDATE skills SET description = ?2, content_hash = ?3, updated_at = ?4
                 WHERE id = ?1",
                params![id, description, hash, now()],
            )?;
            // 用搬移而不是複製，期間的修改才不會遺失；檔案被占用時留待下次。
            if fs::rename(&dir, &new).is_err() {
                continue;
            }
            if let Err(error) = transaction.commit() {
                let _ = fs::rename(&new, &dir);
                return Err(error.into());
            }
            self.point_current(id, &hash)?;
        }
        Ok(())
    }

    fn skill_root(&self, id: i64) -> PathBuf {
        self.skill_library().join(id.to_string())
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
    /// 每次只清少量：一次刪掉很多檔案，會被防毒當成勒索軟體。
    pub(crate) fn collect_garbage(&self, conn: &Connection) {
        let collect = |sql: &str| -> Result<Vec<String>> {
            let mut statement = conn.prepare(sql)?;
            let rows = statement.query_map([], |row| row.get(0))?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        };
        let mut left = 2;
        let mut sweep = |root: PathBuf, keep: Vec<String>, linked: &[String]| {
            for owner in fs::read_dir(&root).into_iter().flatten().flatten() {
                if linked.contains(&owner.file_name().to_string_lossy().into_owned()) {
                    continue;
                }
                for version in fs::read_dir(owner.path()).into_iter().flatten().flatten() {
                    let key = format!(
                        "{}/{}",
                        owner.file_name().to_string_lossy(),
                        version.file_name().to_string_lossy()
                    );
                    if keep.contains(&key) {
                        continue;
                    }
                    // 連結沒有內容，不計入。
                    if version.path().is_symlink() {
                        let _ = files::remove(&version.path());
                    } else if left > 0 {
                        left -= 1;
                        let _ = files::remove(&version.path());
                    }
                }
                // 只有空資料夾才會成功。
                let _ = fs::remove_dir(owner.path());
            }
        };
        // 已從庫中刪除、但專案仍連著的 Skill 整個保留，等連結移除後才清。
        if let Ok(keep) = collect(
            "SELECT id || '/' || content_hash FROM skills
             UNION SELECT id || '/current' FROM skills",
        ) && let Ok(linked) = collect(
            "SELECT substr(hash, 6) FROM deployments WHERE kind = 'skill' AND hash LIKE 'link:%'
             AND substr(hash, 6) NOT IN (SELECT CAST(id AS TEXT) FROM skills)",
        ) {
            sweep(self.skill_library(), keep, &linked);
        }
        if let Ok(keep) = collect(
            "SELECT id || '/' || asset_hash FROM mcps WHERE asset_hash IS NOT NULL
             UNION SELECT asset FROM deployments WHERE asset IS NOT NULL",
        ) {
            sweep(self.asset_library(), keep, &[]);
        }
    }

    // ---- Skill ----

    pub fn skills(&self) -> Result<Vec<Skill>> {
        let conn = self.conn();
        // 沒處理到的下次再試，不影響列出清單。
        let _ = self.adopt_edits(&conn);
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
                // SQLite 會重用刪掉的編號；仍有專案連著舊編號時，連結會變成指向別的 Skill。
                transaction.execute(
                    "INSERT INTO skills (id, name, description, content_hash, updated_at)
                     VALUES (1 + MAX(
                        (SELECT COALESCE(MAX(id), 0) FROM skills),
                        (SELECT COALESCE(MAX(CAST(substr(hash, 6) AS INTEGER)), 0)
                         FROM deployments WHERE kind = 'skill' AND hash LIKE 'link:%')
                     ), ?1, ?2, ?3, ?4)",
                    params![meta.name, meta.description, hash, now()],
                )?;
                transaction.last_insert_rowid()
            }
        };
        move_into(dir, &self.skill_dir(id, &hash))?;
        transaction.commit()?;
        if files::exists(&self.current_link(id)) {
            self.point_current(id, &hash)?;
        }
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

    /// 從庫中刪除，整批一起成功或一起取消。
    pub fn delete_skills(&self, ids: &[i64]) -> Result<()> {
        let conn = self.conn();
        let transaction = conn.unchecked_transaction()?;
        for id in ids {
            transaction.execute("DELETE FROM skills WHERE id = ?1", [id])?;
        }
        transaction.commit()?;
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

    pub fn add_project(&self, path: &Path) -> Result<i64> {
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
        self.insert_project(&conn, name, text, true)
    }

    pub fn update_project(&self, id: i64, name: &str, git_exclude: bool) -> Result<()> {
        let name = name.trim();
        if name.is_empty() {
            return invalid("專案名稱不可空白");
        }
        self.conn().execute(
            "UPDATE projects SET name = ?2, git_exclude = ?3 WHERE id = ?1 AND is_global = 0",
            params![id, name, git_exclude],
        )?;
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

    pub fn set_mcp(&self, project_id: i64, choice: &McpChoice, enabled: bool) -> Result<()> {
        let conn = self.conn();
        if enabled {
            let (input, _) = find_mcp(&conn, choice.mcp_id)?;
            let agents = agent::read_agents(&conn, self.home())?;
            let agent = agent::find_agent(&agents, &choice.agent)?;
            let global = find_project(&conn, project_id)?.global;
            let Some(file) = agent.mcp_file(global) else {
                return invalid(format!("{} 沒有設定這裡要用的 MCP 設定檔", agent.name));
            };
            if !file.format.supports(input.transport) {
                return invalid(format!("{} 不支援 SSE", agent.name));
            }
        }
        let sql = if enabled {
            "INSERT OR IGNORE INTO project_mcps (project_id, mcp_id, agent) VALUES (?1, ?2, ?3)"
        } else {
            "DELETE FROM project_mcps WHERE project_id = ?1 AND mcp_id = ?2 AND agent = ?3"
        };
        conn.execute(sql, params![project_id, choice.mcp_id, choice.agent])?;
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
                for agent in agent::read_agents(conn, None)?
                    .iter()
                    .filter(|item| !item.sse)
                {
                    conn.execute(
                        "DELETE FROM project_mcps WHERE mcp_id = ?1 AND agent = ?2",
                        params![id, agent.key],
                    )?;
                }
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
pub(crate) fn move_into(from: &Path, to: &Path) -> Result<()> {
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

fn project_row(row: &Row<'_>) -> rusqlite::Result<Project> {
    let path: String = row.get(2)?;
    Ok(Project {
        id: row.get(0)?,
        name: row.get(1)?,
        exists: Path::new(&path).is_dir(),
        path,
        git_exclude: row.get(3)?,
        global: row.get(4)?,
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
    let skills = pairs("SELECT skill_id, agent FROM project_skills WHERE project_id = ?1")?
        .into_iter()
        .map(|(skill_id, agent)| SkillChoice { skill_id, agent })
        .collect();
    let mcps = pairs("SELECT mcp_id, agent FROM project_mcps WHERE project_id = ?1")?
        .into_iter()
        .map(|(mcp_id, agent)| McpChoice { mcp_id, agent })
        .collect();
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
    choice: &McpChoice,
) -> Result<Map<String, Value>> {
    let extra: Option<String> = conn.query_row(
        "SELECT extra FROM project_mcps WHERE project_id = ?1 AND mcp_id = ?2 AND agent = ?3",
        params![project_id, choice.mcp_id, choice.agent],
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

fn read_setting(conn: &Connection, key: &str) -> Result<Option<u32>> {
    Ok(conn
        .query_row("SELECT value FROM settings WHERE key = ?1", [key], |row| {
            row.get(0)
        })
        .optional()?)
}

fn write_setting(conn: &Connection, key: &str, value: u32) -> Result<()> {
    conn.execute(
        "INSERT INTO settings (key, value) VALUES (?1, ?2)
         ON CONFLICT (key) DO UPDATE SET value = excluded.value",
        params![key, value],
    )?;
    Ok(())
}

pub(crate) fn read_backups_kept(conn: &Connection) -> Result<u32> {
    Ok(read_setting(conn, BACKUPS_KEPT)?.unwrap_or(DEFAULT_BACKUPS_KEPT))
}

pub(crate) fn read_link_skills(conn: &Connection) -> Result<bool> {
    Ok(read_setting(conn, LINK_SKILLS)? == Some(1))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remote::tests::{archive, skill};

    /// 把目前的表格改回第 3 版的樣子。
    const TO_THIRD: &str = "
        DROP TABLE webdav;
        ALTER TABLE project_mcps RENAME COLUMN agent TO tool;
        DROP TABLE agents; DROP TABLE preset_skills; DROP TABLE presets;
        DROP TABLE project_skills;
        CREATE TABLE project_skills (
            project_id INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
            skill_id INTEGER NOT NULL REFERENCES skills(id) ON DELETE CASCADE,
            skill_group TEXT NOT NULL,
            PRIMARY KEY (project_id, skill_id, skill_group)
        );
        CREATE TABLE project_tools (
            project_id INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
            tool TEXT NOT NULL,
            PRIMARY KEY (project_id, tool)
        );
        PRAGMA user_version = 3;";

    #[test]
    fn upgrades_third_version() {
        let temp = tempfile::tempdir().unwrap();
        let root = dunce::canonicalize(temp.path()).unwrap();
        let home = root.join("home");
        let data = root.join("data");
        let write = |path: PathBuf, text: &str| {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        };
        fs::create_dir(&home).unwrap();
        fs::create_dir(root.join("all")).unwrap();
        fs::create_dir(root.join("some")).unwrap();
        let app = App::open(&data, Some(&home)).unwrap();
        let global = find_global(&app.conn()).unwrap().unwrap();
        let all = app.add_project(&root.join("all")).unwrap();
        let some = app.add_project(&root.join("some")).unwrap();
        write(root.join("src/a/SKILL.md"), &skill("a"));
        app.import_skills(&root.join("src/a"), false).unwrap();
        let hash = app.skills().unwrap()[0].content_hash.clone();
        let mcp = r#"{"name":"m","transport":"stdio","command":"x"}"#;
        let mcp = app
            .save_mcp(None, serde_json::from_str(mcp).unwrap())
            .unwrap();
        app.conn()
            .execute_batch(&format!(
                "{TO_THIRD}
                 INSERT INTO project_tools SELECT {all}, value FROM json_each(
                    '[\"claude\",\"codex\",\"antigravity\",\"vibe\"]');
                 INSERT INTO project_tools SELECT {global}, tool FROM project_tools;
                 INSERT INTO project_tools VALUES ({some}, 'codex');
                 INSERT INTO project_skills VALUES
                    ({all}, 1, 'claude'), ({all}, 1, 'agents'),
                    ({some}, 1, 'claude'), ({some}, 1, 'agents'),
                    ({global}, 1, 'agents'), ({global}, 1, 'antigravity');
                 INSERT INTO project_mcps (project_id, mcp_id, tool) VALUES
                    ({some}, {mcp}, 'codex'), ({some}, {mcp}, 'vibe');
                 INSERT INTO deployments (project_id, kind, slot, name, hash, applied_at) VALUES
                    ({all}, 'skill', 'claude', 'a', '{hash}', 0),
                    ({all}, 'skill', 'agents', 'a', '{hash}', 0),
                    ({some}, 'skill', 'agents', 'a', '{hash}', 0),
                    ({global}, 'skill', 'agents', 'a', '{hash}', 0),
                    ({global}, 'skill', 'antigravity', 'a', '{hash}', 0),
                    ({some}, 'mcp', 'codex', 'm', 'x', 0),
                    ({some}, 'mcp', 'claude', 'm', 'x', 0),
                    ({global}, 'mcp', 'claude', 'm', 'x', 0),
                    ({global}, 'mcp', 'antigravity', 'm', 'x', 0);"
            ))
            .unwrap();
        for path in [
            "all/.claude/skills",
            "all/.agents/skills",
            "some/.agents/skills",
            "home/.agents/skills",
            "home/.gemini/config/skills",
        ] {
            write(root.join(path).join("a/SKILL.md"), &skill("a"));
        }
        drop(app);

        let app = App::open(&data, Some(&home)).unwrap();
        let agents = |id| {
            let mut list: Vec<_> = app
                .project(id)
                .unwrap()
                .skills
                .into_iter()
                .map(|choice| choice.agent)
                .collect();
            list.sort();
            list
        };
        assert_eq!(agents(all), ["antigravity", "claude", "codex", "vibe"]);
        assert_eq!(agents(some), ["codex"]);
        assert_eq!(agents(global), ["antigravity", "codex", "vibe"]);
        assert_eq!(app.project(some).unwrap().mcps.len(), 1);
        // 解析不出來會回傳錯誤，所以也確認了每一筆的格式。
        let files = |id| {
            let records = crate::apply::read_records(&app.conn(), id).unwrap();
            let slots = records.into_keys().filter_map(|(slot, _)| match slot {
                crate::apply::Slot::Mcp(file) => Some(file.to_string()),
                _ => None,
            });
            slots.collect::<Vec<_>>()
        };
        assert_eq!(
            files(some),
            ["claude:.mcp.json", "codex:.codex/config.toml"]
        );
        assert_eq!(
            files(global),
            [
                "claude:.claude.json",
                "antigravity:.gemini/config/mcp_config.json"
            ]
        );

        // 有 Antigravity 的專案不必搬動任何檔案；其他的列為待套用，不會自動搬。
        let actions = |id| {
            let plan = app.plan(id).unwrap();
            plan.items
                .into_iter()
                .filter(|item| item.kind == "skill" && item.action != crate::Action::Unchanged)
                .map(|item| (item.target, item.action))
                .collect::<Vec<_>>()
        };
        use crate::Action::{Add, Remove};
        assert!(actions(all).is_empty());
        let moved = |path: &str, action| (path.to_owned(), action);
        assert_eq!(
            actions(some),
            [
                moved(".agents/skills/a", Remove),
                moved(".codex/skills/a", Add)
            ]
        );
        assert_eq!(
            actions(global),
            [
                moved(".agents/skills/a", Remove),
                moved(".codex/skills/a", Add),
                moved(".vibe/skills/a", Add)
            ]
        );
        // 舊位置這次就會移除，不必提醒重複。
        let plan = app.plan(global).unwrap();
        assert!(plan.items.iter().all(|item| item.note.is_none()));
        app.apply(global, &Default::default()).unwrap();
        assert!(home.join(".codex/skills/a").is_dir() && !home.join(".agents/skills/a").exists());
    }

    #[test]
    fn upgrades_first_version() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().join("home");
        let project = temp.path().join("project");
        fs::create_dir(&home).unwrap();
        fs::create_dir(&project).unwrap();
        let data = temp.path().join("data");
        let app = App::open(&data, None).unwrap();
        app.add_project(&project).unwrap();
        app.conn()
            .execute_batch(&format!(
                "{TO_THIRD} ALTER TABLE projects DROP COLUMN is_global;
                 ALTER TABLE project_mcps DROP COLUMN extra;
                 DROP TABLE settings; PRAGMA user_version = 1;"
            ))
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
            assert_eq!(app.backups_kept().unwrap(), 20);
        }
    }

    #[test]
    fn upgrades_second_version() {
        let temp = tempfile::tempdir().unwrap();
        let app = App::open(temp.path(), None).unwrap();
        app.conn()
            .execute_batch(&format!(
                "{TO_THIRD} DROP TABLE settings; PRAGMA user_version = 2;"
            ))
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
