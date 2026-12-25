//! 整個庫的備份：打包成一個壓縮檔，以及用它取代目前的內容。

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};
use zip::write::SimpleFileOptions;
use zip::{ZipArchive, ZipWriter};

use crate::files::{self, ASSET_LIMITS};
use crate::model::McpInput;
use crate::store::{App, LINK, find_global, move_into};
use crate::{IoContext, Result, agent, invalid, model};

/// 內容的格式。增加欄位時給預設值即可；意義改變才提高，舊程式會拒絕讀取。
const FORMAT: u32 = 1;
const DATA: &str = "data.json";
/// 打包與解開都在記憶體中進行，所以要有上限。
pub(crate) const MAX_PACKAGE: u64 = 200 << 20;

/// 表格的內容。改了資料庫的表格就要一起改這裡，否則備份會少資料而沒有任何警告。
#[derive(Debug, Default, Serialize, Deserialize)]
struct Data {
    skills: Vec<SkillRow>,
    mcps: Vec<McpRow>,
    presets: Vec<PresetRow>,
    agents: Vec<AgentRow>,
    projects: Vec<ProjectRow>,
    settings: Vec<(String, i64)>,
}

#[derive(Debug, Serialize, Deserialize)]
struct SkillRow {
    id: i64,
    name: String,
    description: String,
    hash: String,
    updated_at: i64,
}

#[derive(Debug, Serialize, Deserialize)]
struct McpRow {
    id: i64,
    name: String,
    config: String,
    asset: Option<String>,
    updated_at: i64,
}

#[derive(Debug, Serialize, Deserialize)]
struct PresetRow {
    name: String,
    skills: Vec<i64>,
}

#[derive(Debug, Serialize, Deserialize)]
struct AgentRow {
    key: String,
    name: Option<String>,
    global_dir: Option<String>,
    project_dir: Option<String>,
    visible: Option<bool>,
    custom: bool,
    mcp_format: Option<String>,
    global_mcp: Option<String>,
    project_mcp: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
struct ProjectRow {
    name: String,
    path: String,
    git_exclude: bool,
    global: bool,
    skills: Vec<(i64, String)>,
    mcps: Vec<(i64, String, Option<String>)>,
    /// 只在本機的還原點才有：別台電腦的部署紀錄，不能代表這裡的檔案是誰寫的。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    deployments: Vec<Deployment>,
}

#[derive(Debug, Serialize, Deserialize)]
struct Deployment {
    kind: String,
    slot: String,
    name: String,
    hash: String,
    asset: Option<String>,
    applied_at: i64,
}

#[derive(Serialize, Deserialize)]
struct Header {
    format: u32,
    app: String,
    created_at: i64,
    data: Data,
}

/// 還原前給使用者確認的內容。
#[derive(Debug, Clone, Serialize)]
pub struct LibraryPreview {
    pub id: u64,
    pub created_at: i64,
    pub app: String,
    pub skills: Vec<String>,
    pub mcps: Vec<String>,
    pub presets: Vec<String>,
    pub projects: Vec<PreviewProject>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PreviewProject {
    pub name: String,
    pub path: String,
    /// 這台電腦上有這個資料夾。
    pub exists: bool,
}

/// 已讀入記憶體、等待使用者確認的備份。
pub(crate) struct Package {
    header: Header,
    zip: ZipArchive<Cursor<Vec<u8>>>,
}

fn rows<T>(
    conn: &Connection,
    sql: &str,
    id: Option<i64>,
    read: impl FnMut(&Row<'_>) -> rusqlite::Result<T>,
) -> Result<Vec<T>> {
    let mut statement = conn.prepare(sql)?;
    let rows = statement.query_map(rusqlite::params_from_iter(id), read)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

impl Data {
    fn read(conn: &Connection, deployments: bool) -> Result<Self> {
        let skills = rows(
            conn,
            "SELECT id, name, description, content_hash, updated_at FROM skills ORDER BY id",
            None,
            |row| {
                Ok(SkillRow {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    description: row.get(2)?,
                    hash: row.get(3)?,
                    updated_at: row.get(4)?,
                })
            },
        )?;
        let mcps = rows(
            conn,
            "SELECT id, name, config, asset_hash, updated_at FROM mcps ORDER BY id",
            None,
            |row| {
                Ok(McpRow {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    config: row.get(2)?,
                    asset: row.get(3)?,
                    updated_at: row.get(4)?,
                })
            },
        )?;
        let presets = rows(
            conn,
            "SELECT id, name FROM presets ORDER BY id",
            None,
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?
        .into_iter()
        .map(|(id, name)| {
            let sql = "SELECT skill_id FROM preset_skills WHERE preset_id = ?1 ORDER BY skill_id";
            let skills = rows(conn, sql, Some(id), |row| row.get(0))?;
            Ok(PresetRow { name, skills })
        })
        .collect::<Result<_>>()?;
        let agents = rows(
            conn,
            "SELECT key, name, global_dir, project_dir, visible, custom,
                    mcp_format, global_mcp, project_mcp FROM agents ORDER BY key",
            None,
            |row| {
                Ok(AgentRow {
                    key: row.get(0)?,
                    name: row.get(1)?,
                    global_dir: row.get(2)?,
                    project_dir: row.get(3)?,
                    visible: row.get(4)?,
                    custom: row.get(5)?,
                    mcp_format: row.get(6)?,
                    global_mcp: row.get(7)?,
                    project_mcp: row.get(8)?,
                })
            },
        )?;
        let projects = rows(
            conn,
            "SELECT id, name, path, git_exclude, is_global FROM projects ORDER BY id",
            None,
            |row| {
                Ok((
                    row.get(0)?,
                    ProjectRow {
                        name: row.get(1)?,
                        path: row.get(2)?,
                        git_exclude: row.get(3)?,
                        global: row.get(4)?,
                        skills: Vec::new(),
                        mcps: Vec::new(),
                        deployments: Vec::new(),
                    },
                ))
            },
        )?
        .into_iter()
        .map(|(id, mut project)| {
            project.skills = rows(
                conn,
                "SELECT skill_id, agent FROM project_skills WHERE project_id = ?1
                 ORDER BY skill_id, agent",
                Some(id),
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?;
            project.mcps = rows(
                conn,
                "SELECT mcp_id, agent, extra FROM project_mcps WHERE project_id = ?1
                 ORDER BY mcp_id, agent",
                Some(id),
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )?;
            if deployments {
                project.deployments = rows(
                    conn,
                    "SELECT kind, slot, name, hash, asset, applied_at FROM deployments
                     WHERE project_id = ?1 ORDER BY kind, slot, name",
                    Some(id),
                    |row| {
                        Ok(Deployment {
                            kind: row.get(0)?,
                            slot: row.get(1)?,
                            name: row.get(2)?,
                            hash: row.get(3)?,
                            asset: row.get(4)?,
                            applied_at: row.get(5)?,
                        })
                    },
                )?;
            }
            Ok(project)
        })
        .collect::<Result<_>>()?;
        let settings = rows(
            conn,
            "SELECT key, value FROM settings ORDER BY key",
            None,
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        Ok(Self {
            skills,
            mcps,
            presets,
            agents,
            projects,
            settings,
        })
    }
}

/// 內容的雜湊，用來判斷上次備份之後有沒有變更。
pub(crate) fn fingerprint(conn: &Connection) -> Result<String> {
    let data = Data::read(conn, false)?;
    Ok(files::hash_bytes(&serde_json::to_vec(&data)?))
}

impl App {
    /// 打包目前的庫；`local` 代表只留在這台電腦的還原點。
    pub(crate) fn pack(&self, conn: &Connection, local: bool, now: i64) -> Result<Vec<u8>> {
        // 以連結使用時的修改先收進庫中，雜湊才與內容相符。
        self.adopt_edits(conn)?;
        let data = Data::read(conn, local)?;
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        let mut left = MAX_PACKAGE;
        for skill in &data.skills {
            let dir = self.skill_dir(skill.id, &skill.hash);
            add_dir(&mut zip, &format!("skills/{}", skill.id), &dir, &mut left)?;
        }
        for mcp in &data.mcps {
            if let Some(hash) = &mcp.asset {
                let dir = self.asset_dir(mcp.id, hash);
                add_dir(&mut zip, &format!("assets/{}", mcp.id), &dir, &mut left)?;
            }
        }
        let header = Header {
            format: FORMAT,
            app: env!("CARGO_PKG_VERSION").into(),
            created_at: now,
            data,
        };
        zip.start_file(DATA, SimpleFileOptions::default())?;
        zip.write_all(&serde_json::to_vec(&header)?)
            .at(Path::new(DATA))?;
        Ok(zip.finish()?.into_inner())
    }

    /// 以備份取代庫、設定與專案清單。不動任何 Agent 的檔案，差異由「待套用」處理。
    pub(crate) fn replace(&self, conn: &Connection, package: &mut Package) -> Result<()> {
        self.adopt_edits(conn)?;
        let data = std::mem::take(&mut package.header.data);
        // 名稱相同的沿用這裡的編號：編號出現在連結與附檔的路徑中，換掉會讓已放入的失效。
        let skills = map_ids(
            conn,
            "skills",
            // 仍有專案連著已刪除的 Skill 時，它的編號也不可重用。
            "SELECT COALESCE(MAX(CAST(substr(hash, 6) AS INTEGER)), 0) FROM deployments
             WHERE kind = 'skill' AND hash LIKE 'link:%'",
            data.skills.iter().map(|row| (row.id, row.name.as_str())),
        )?;
        let mcps = map_ids(
            conn,
            "mcps",
            "SELECT COALESCE(MAX(CAST(asset AS INTEGER)), 0) FROM deployments",
            data.mcps.iter().map(|row| (row.id, row.name.as_str())),
        )?;

        // 檔案先全部放好再改資料庫；中途失敗時，多出來的內容會由清理收走。
        for row in &data.skills {
            model::check_skill_name(&row.name)?;
            let target = self.skill_dir(skills[&row.id], &row.hash);
            self.unpack(package, &format!("skills/{}/", row.id), &row.hash, &target)?;
        }
        for row in &data.mcps {
            serde_json::from_str::<McpInput>(&row.config)?.normalized()?;
            if let Some(hash) = &row.asset {
                let target = self.asset_dir(mcps[&row.id], hash);
                self.unpack(package, &format!("assets/{}/", row.id), hash, &target)?;
            }
        }

        let transaction = conn.unchecked_transaction()?;
        let conn = &*transaction;
        conn.execute_batch(
            "DELETE FROM project_skills; DELETE FROM project_mcps; DELETE FROM presets;
             DELETE FROM agents; DELETE FROM settings;",
        )?;
        delete_others(conn, "skills", skills.values().copied())?;
        delete_others(conn, "mcps", mcps.values().copied())?;
        for row in &data.skills {
            conn.execute(
                "INSERT INTO skills (id, name, description, content_hash, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT (id) DO UPDATE SET name = excluded.name,
                    description = excluded.description, content_hash = excluded.content_hash,
                    updated_at = excluded.updated_at",
                params![
                    skills[&row.id],
                    row.name,
                    row.description,
                    row.hash,
                    row.updated_at
                ],
            )?;
        }
        for row in &data.mcps {
            conn.execute(
                "INSERT INTO mcps (id, name, config, asset_hash, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT (id) DO UPDATE SET name = excluded.name, config = excluded.config,
                    asset_hash = excluded.asset_hash, updated_at = excluded.updated_at",
                params![
                    mcps[&row.id],
                    row.name,
                    row.config,
                    row.asset,
                    row.updated_at
                ],
            )?;
        }
        for row in &data.presets {
            conn.execute("INSERT INTO presets (name) VALUES (?1)", [&row.name])?;
            let id = conn.last_insert_rowid();
            for skill in row.skills.iter().filter_map(|id| skills.get(id)) {
                conn.execute(
                    "INSERT INTO preset_skills (preset_id, skill_id) VALUES (?1, ?2)",
                    [id, *skill],
                )?;
            }
        }
        for row in &data.agents {
            conn.execute(
                "INSERT INTO agents (key, name, global_dir, project_dir, visible, custom,
                    mcp_format, global_mcp, project_mcp)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    row.key,
                    row.name,
                    row.global_dir,
                    row.project_dir,
                    row.visible,
                    row.custom,
                    row.mcp_format,
                    row.global_mcp,
                    row.project_mcp
                ],
            )?;
        }
        for (key, value) in &data.settings {
            conn.execute(
                "INSERT INTO settings (key, value) VALUES (?1, ?2)",
                params![key, value],
            )?;
        }
        // 讀得出來才算數，否則整批取消。
        agent::read_agents(conn, self.home())?;
        self.replace_projects(conn, &data.projects, &skills, &mcps)?;
        transaction.commit()?;

        for row in &data.skills {
            let id = skills[&row.id];
            if files::exists(&self.current_link(id)) {
                self.point_current(id, &row.hash)?;
            }
        }
        Ok(())
    }

    fn replace_projects(
        &self,
        conn: &Connection,
        projects: &[ProjectRow],
        skills: &HashMap<i64, i64>,
        mcps: &HashMap<i64, i64>,
    ) -> Result<()> {
        let mut kept = Vec::new();
        for row in projects {
            let existing: Option<i64> = if row.global {
                find_global(conn)?
            } else {
                conn.query_row(
                    "SELECT id FROM projects WHERE path = ?1 AND is_global = 0",
                    [&row.path],
                    |row| row.get(0),
                )
                .optional()?
            };
            let id = match existing {
                // 部署紀錄跟著專案留下，才知道哪些檔案是這裡寫的。
                Some(id) => {
                    conn.execute(
                        "UPDATE projects SET name = ?2, git_exclude = ?3 WHERE id = ?1",
                        params![id, row.name, row.git_exclude],
                    )?;
                    id
                }
                None if row.global => continue,
                None => {
                    let id = self.insert_project(conn, &row.name, &row.path, row.git_exclude)?;
                    for item in &row.deployments {
                        restore_deployment(conn, id, item, skills, mcps)?;
                    }
                    id
                }
            };
            kept.push(id);
            for (skill, agent) in &row.skills {
                if let Some(skill) = skills.get(skill) {
                    conn.execute(
                        "INSERT INTO project_skills (project_id, skill_id, agent)
                         VALUES (?1, ?2, ?3)",
                        params![id, skill, agent],
                    )?;
                }
            }
            for (mcp, agent, extra) in &row.mcps {
                if let Some(mcp) = mcps.get(mcp) {
                    conn.execute(
                        "INSERT INTO project_mcps (project_id, mcp_id, agent, extra)
                         VALUES (?1, ?2, ?3, ?4)",
                        params![id, mcp, agent, extra],
                    )?;
                }
            }
        }
        kept.extend(find_global(conn)?);
        delete_others(conn, "projects", kept)
    }

    /// 新增專案。編號不重用，否則會看到前一個專案留下的備份。
    pub(crate) fn insert_project(
        &self,
        conn: &Connection,
        name: &str,
        path: &str,
        git_exclude: bool,
    ) -> Result<i64> {
        let largest: i64 =
            conn.query_row("SELECT COALESCE(MAX(id), 0) FROM projects", [], |row| {
                row.get(0)
            })?;
        let backups = fs::read_dir(self.backup_dir()).into_iter().flatten();
        let id = backups
            .flatten()
            .filter_map(|entry| entry.file_name().to_str()?.parse().ok())
            .fold(largest, i64::max)
            + 1;
        conn.execute(
            "INSERT INTO projects (id, name, path, git_exclude) VALUES (?1, ?2, ?3, ?4)",
            params![id, name, path, git_exclude],
        )?;
        Ok(id)
    }

    /// 把備份中的一個資料夾放進庫；庫中已有相同內容時不寫入。
    fn unpack(&self, package: &mut Package, prefix: &str, hash: &str, to: &Path) -> Result<()> {
        // 雜湊會成為資料夾名稱。
        if hash.len() != 64 || !hash.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return invalid("備份的內容不正確");
        }
        if files::hash_dir(to)?.as_deref() == Some(hash) {
            return Ok(());
        }
        let staging = self.staging()?;
        package.extract(prefix, staging.path())?;
        if files::hash_dir(staging.path())?.as_deref() != Some(hash) {
            return invalid("備份中的檔案與紀錄不符，沒有做任何變更");
        }
        move_into(staging.path(), to)
    }

    pub(crate) fn snapshot_dir(&self) -> PathBuf {
        self.data_dir().join("snapshots")
    }
}

fn add_dir(
    zip: &mut ZipWriter<Cursor<Vec<u8>>>,
    prefix: &str,
    dir: &Path,
    left: &mut u64,
) -> Result<()> {
    for file in files::list_files(dir)? {
        let path = dir.join(&file.path);
        let meta = fs::symlink_metadata(&path).at(&path)?;
        if meta.is_symlink() {
            return invalid(format!("含有連結，無法備份：{}", path.display()));
        }
        let bytes = fs::read(&path).at(&path)?;
        let Some(rest) = left.checked_sub(bytes.len() as u64) else {
            return invalid(format!("庫的內容超過 {} MB，無法備份", MAX_PACKAGE >> 20));
        };
        *left = rest;
        #[cfg(unix)]
        let mode = std::os::unix::fs::PermissionsExt::mode(&meta.permissions()) & 0o777;
        #[cfg(not(unix))]
        let mode = 0o644;
        let options = SimpleFileOptions::default().unix_permissions(mode);
        zip.start_file(format!("{prefix}/{}", file.path), options)?;
        zip.write_all(&bytes).at(&path)?;
    }
    Ok(())
}

/// 備份中的編號對應到這裡的編號。
fn map_ids<'a>(
    conn: &Connection,
    table: &str,
    reserved: &str,
    items: impl Iterator<Item = (i64, &'a str)>,
) -> Result<HashMap<i64, i64>> {
    let number = |sql: &str| conn.query_row(sql, [], |row| row.get::<_, i64>(0));
    let largest = number(&format!("SELECT COALESCE(MAX(id), 0) FROM {table}"))?;
    let mut last = largest.max(number(reserved)?);
    let mut map = HashMap::new();
    for (old, name) in items {
        let existing = conn
            .query_row(
                &format!("SELECT id FROM {table} WHERE name = ?1"),
                [name],
                |row| row.get(0),
            )
            .optional()?;
        let id = existing.unwrap_or_else(|| {
            last += 1;
            last
        });
        map.insert(old, id);
    }
    Ok(map)
}

fn delete_others(
    conn: &Connection,
    table: &str,
    keep: impl IntoIterator<Item = i64>,
) -> Result<()> {
    let keep: HashSet<i64> = keep.into_iter().collect();
    for id in rows(conn, &format!("SELECT id FROM {table}"), None, |row| {
        row.get::<_, i64>(0)
    })? {
        if !keep.contains(&id) {
            conn.execute(&format!("DELETE FROM {table} WHERE id = ?1"), [id])?;
        }
    }
    Ok(())
}

fn restore_deployment(
    conn: &Connection,
    project: i64,
    item: &Deployment,
    skills: &HashMap<i64, i64>,
    mcps: &HashMap<i64, i64>,
) -> Result<()> {
    let hash = match item.hash.strip_prefix(LINK) {
        // 連著已刪除 Skill 的紀錄沒有對應的編號，不還原；檔案會列為衝突，由使用者決定。
        Some(id) => match id.parse().ok().and_then(|id: i64| skills.get(&id)) {
            Some(id) => format!("{LINK}{id}"),
            None => return Ok(()),
        },
        None => item.hash.clone(),
    };
    let asset = item.asset.as_ref().and_then(|asset| {
        let (id, hash) = asset.split_once('/')?;
        let id = mcps.get(&id.parse().ok()?)?;
        Some(App::asset_key(*id, hash))
    });
    conn.execute(
        "INSERT INTO deployments (project_id, kind, slot, name, hash, asset, applied_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            project,
            item.kind,
            item.slot,
            item.name,
            hash,
            asset,
            item.applied_at
        ],
    )?;
    Ok(())
}

impl Package {
    pub fn open(bytes: Vec<u8>) -> Result<Self> {
        let mut zip = ZipArchive::new(Cursor::new(bytes))?;
        let mut text = Vec::new();
        zip.by_name(DATA)?
            .take(MAX_PACKAGE)
            .read_to_end(&mut text)
            .at(Path::new(DATA))?;
        #[derive(Deserialize)]
        struct Version {
            format: u32,
        }
        // 先看版本：較新的格式可能讀不出其他欄位。
        if serde_json::from_slice::<Version>(&text).is_ok_and(|found| found.format > FORMAT) {
            return invalid("備份由較新版本的 SkillScope 建立，請更新程式");
        }
        // 解析錯誤可能引用原文，其中有金鑰。
        let Ok(header) = serde_json::from_slice::<Header>(&text) else {
            return invalid("無法讀取備份的內容");
        };
        Ok(Self { header, zip })
    }

    pub fn preview(&self, id: u64) -> LibraryPreview {
        let data = &self.header.data;
        LibraryPreview {
            id,
            created_at: self.header.created_at,
            app: self.header.app.clone(),
            skills: data.skills.iter().map(|row| row.name.clone()).collect(),
            mcps: data.mcps.iter().map(|row| row.name.clone()).collect(),
            presets: data.presets.iter().map(|row| row.name.clone()).collect(),
            projects: data
                .projects
                .iter()
                .filter(|row| !row.global)
                .map(|row| PreviewProject {
                    name: row.name.clone(),
                    exists: Path::new(&row.path).is_dir(),
                    path: row.path.clone(),
                })
                .collect(),
        }
    }

    fn extract(&mut self, prefix: &str, target: &Path) -> Result<()> {
        let mut left = ASSET_LIMITS.bytes.min(MAX_PACKAGE);
        for index in 0..self.zip.len() {
            let mut entry = self.zip.by_index(index)?;
            let name = entry.name()?.into_owned();
            let Some(relative) = name.strip_prefix(prefix) else {
                continue;
            };
            if entry.enclosed_name().is_none() || entry.is_symlink() {
                return invalid("備份含有不安全的路徑");
            }
            let path = target.join(relative);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).at(parent)?;
            }
            let mut file = fs::File::create_new(&path).at(&path)?;
            let written = std::io::copy(&mut (&mut entry).take(left + 1), &mut file).at(&path)?;
            let Some(rest) = left.checked_sub(written) else {
                return invalid("備份的內容過大");
            };
            left = rest;
            #[cfg(unix)]
            if let Some(mode) = entry.unix_mode() {
                use std::os::unix::fs::PermissionsExt;
                let mode = fs::Permissions::from_mode((mode & 0o755) | 0o600);
                fs::set_permissions(&path, mode).at(&path)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 表格改了，這個測試就會失敗：先把新的表格或欄位加進 `Data`，再更新這裡。
    #[test]
    fn covers_every_table() {
        let temp = tempfile::tempdir().unwrap();
        let app = App::open(temp.path(), None).unwrap();
        let columns = rows(
            &app.conn(),
            "SELECT m.name || '.' || c.name FROM sqlite_schema m, pragma_table_info(m.name) c
             WHERE m.type = 'table' AND m.name <> 'webdav' ORDER BY m.rowid, c.cid",
            None,
            |row| row.get::<_, String>(0),
        )
        .unwrap();
        let known = "
            skills.id skills.name skills.description skills.content_hash skills.updated_at
            mcps.id mcps.name mcps.config mcps.asset_hash mcps.updated_at
            projects.id projects.name projects.path projects.git_exclude projects.is_global
            agents.key agents.name agents.global_dir agents.project_dir agents.visible
            agents.custom agents.mcp_format agents.global_mcp agents.project_mcp
            project_skills.project_id project_skills.skill_id project_skills.agent
            presets.id presets.name preset_skills.preset_id preset_skills.skill_id
            project_mcps.project_id project_mcps.mcp_id project_mcps.agent project_mcps.extra
            deployments.project_id deployments.kind deployments.slot deployments.name
            deployments.hash deployments.asset deployments.applied_at
            settings.key settings.value";
        assert_eq!(columns, known.split_whitespace().collect::<Vec<_>>());
    }
}
