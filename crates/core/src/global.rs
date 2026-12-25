//! 把全域或專案中現有的 Skill 與 MCP 收進庫中，並接手管理。

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::Path;

use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use serde_json::{Map, Value};

use crate::agent::{self, Agent, SHARED};
use crate::apply::{self, Key, Slot};
use crate::config::{self, ConfigFile};
use crate::files::{self, SKILL_LIMITS};
use crate::import::{self, ImportOutcome, ImportStatus};
use crate::model::*;
use crate::store::{self, App};
use crate::{IoContext, Result, invalid};

/// 待匯入的項目與庫中內容的關係。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemStatus {
    New,
    /// 庫中已有相同內容。
    Same,
    /// 庫中有同名但內容不同的項目。
    Differs,
    Invalid,
}

#[derive(Debug, Clone, Serialize)]
pub struct GlobalItem {
    /// 含內容雜湊，選取後若內容改變就不再相符。
    pub key: String,
    pub kind: &'static str,
    pub name: String,
    pub description: String,
    /// 所在位置，相對於專案或使用者資料夾。
    pub location: String,
    pub status: ItemStatus,
    /// 相同代表內容相同，可以一起收進庫中。
    pub content: String,
    /// 收進庫中後由 SkillScope 管理原位置；否則只複製，原位置不動。
    pub takeover: bool,
    pub message: Option<String>,
}

struct Found {
    item: GlobalItem,
    key: Option<Key>,
    /// 接手後要開啟的 Agent；共用同一個位置的都會開啟。
    agents: Vec<String>,
    /// 設定，以及 SkillScope 不管理的其他欄位。
    mcp: Option<(McpInput, Map<String, Value>)>,
}

impl App {
    /// 列出全域或專案中尚未由 SkillScope 管理的項目，只包含有顯示的 Agent。
    pub fn scan_unmanaged(&self, project_id: i64) -> Result<Vec<GlobalItem>> {
        let conn = self.conn();
        let found = self.find_unmanaged(&conn, &store::find_project(&conn, project_id)?)?;
        Ok(found.into_iter().map(|found| found.item).collect())
    }

    /// 收進庫中；選取即代表同意覆蓋庫中同名的項目。
    pub fn collect(&self, project_id: i64, keys: &[String]) -> Result<Vec<ImportOutcome>> {
        let conn = self.conn();
        let project = store::find_project(&conn, project_id)?;
        let mut found: HashMap<String, Found> = self
            .find_unmanaged(&conn, &project)?
            .into_iter()
            .filter(|found| found.item.status != ItemStatus::Invalid)
            .map(|found| (found.item.key.clone(), found))
            .collect();
        let mut chosen = Vec::new();
        let mut contents = BTreeMap::new();
        for key in keys {
            let Some(found) = found.remove(key) else {
                return invalid("這些項目已經改變，請重新整理後再選");
            };
            let item = &found.item;
            let name = (item.kind, item.name.to_lowercase());
            if *contents.entry(name).or_insert(item.content.clone()) != item.content {
                return invalid(format!("「{}」有多個不同版本，只能選一個", item.name));
            }
            chosen.push(found);
        }
        let outcomes = chosen
            .into_iter()
            .map(|found| {
                let name = found.item.name.clone();
                let (status, message) = match self.collect_one(&conn, &project, found) {
                    Ok(status) => (status, None),
                    Err(error) => (ImportStatus::Failed, Some(error.to_string())),
                };
                ImportOutcome {
                    name,
                    status,
                    message,
                }
            })
            .collect();
        self.collect_garbage(&conn);
        Ok(outcomes)
    }

    fn collect_one(
        &self,
        conn: &Connection,
        project: &Project,
        found: Found,
    ) -> Result<ImportStatus> {
        let Found {
            item,
            key,
            agents,
            mcp,
        } = found;
        let status = match item.status {
            ItemStatus::New => ImportStatus::Added,
            ItemStatus::Differs => ImportStatus::Updated,
            _ => ImportStatus::Unchanged,
        };
        let Some((input, extra)) = mcp else {
            let staging = self.staging()?;
            let source = Path::new(&project.path).join(&item.location);
            import::stage(&source, staging.path(), SKILL_LIMITS)?;
            self.import_skill(conn, staging.path(), true)?;
            for agent in agents {
                conn.execute(
                    "INSERT OR IGNORE INTO project_skills (project_id, skill_id, agent)
                     SELECT ?1, id, ?3 FROM skills WHERE name = ?2",
                    params![project.id, item.name, agent],
                )?;
            }
            return self.take_over(conn, project, key, &item, status);
        };
        // 同一批中內容相同的項目，前一個可能已經寫入。
        let existing: Option<i64> = conn
            .query_row("SELECT id FROM mcps WHERE name = ?1", [&item.name], |row| {
                row.get(0)
            })
            .optional()?;
        let id = match existing {
            Some(id) if item.status == ItemStatus::Same => id,
            existing => store::write_mcp(conn, existing, input)?,
        };
        let extra = match extra.is_empty() {
            true => None,
            false => Some(serde_json::to_string(&extra)?),
        };
        for agent in agents {
            conn.execute(
                "INSERT OR REPLACE INTO project_mcps (project_id, mcp_id, agent, extra)
                 VALUES (?1, ?2, ?3, ?4)",
                params![project.id, id, agent, extra],
            )?;
        }
        self.take_over(conn, project, key, &item, status)
    }

    /// 以現況作為上次寫入的紀錄，之後就能比對差異。
    fn take_over(
        &self,
        conn: &Connection,
        project: &Project,
        key: Option<Key>,
        item: &GlobalItem,
        status: ImportStatus,
    ) -> Result<ImportStatus> {
        if let Some(key) = key {
            let hash = item.key.rsplit(':').next().unwrap_or("");
            apply::insert_record(conn, project.id, &key, hash, None)?;
        }
        Ok(status)
    }

    fn find_unmanaged(&self, conn: &Connection, project: &Project) -> Result<Vec<Found>> {
        let records = apply::read_records(conn, project.id)?;
        let mut found = Vec::new();
        let mut agents = agent::read_agents(conn, self.home())?;
        agents.retain(|agent| agent.visible);
        // 沒有 Agent 會寫入共用資料夾時，其中的內容只提供複製進庫。
        let mut dirs = BTreeMap::from([(SHARED, Vec::new())]);
        for agent in &agents {
            if let Some(dir) = agent.dir(project.global) {
                dirs.entry(dir).or_default().push(agent.key.clone());
            }
        }
        for (dir, owners) in dirs {
            self.find_skills(conn, project, dir, &owners, &records, &mut found)?;
        }
        let mut configs: BTreeMap<&McpFile, Vec<&Agent>> = BTreeMap::new();
        for agent in &agents {
            if let Some(file) = agent.mcp_file(project.global) {
                configs.entry(file).or_default().push(agent);
            }
        }
        for (file, owners) in configs {
            self.find_mcps(conn, project, file, &owners, &mut found)?;
        }
        found.retain(|found| {
            found
                .key
                .as_ref()
                .is_none_or(|key| !records.contains_key(key))
        });
        Ok(found)
    }

    fn find_skills(
        &self,
        conn: &Connection,
        project: &Project,
        dir: &str,
        owners: &[String],
        records: &BTreeMap<Key, String>,
        found: &mut Vec<Found>,
    ) -> Result<()> {
        let mut folders: Vec<_> = fs::read_dir(Path::new(&project.path).join(dir))
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            // `.system` 等是工具自己的內容。
            .filter(|name| !name.starts_with('.'))
            .collect();
        folders.sort();
        for folder in folders {
            let location = format!("{dir}/{folder}");
            let path = Path::new(&project.path).join(&location);
            let link = fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_symlink());
            let key = (Slot::Skill(dir.to_owned()), folder.clone());
            if !path.join("SKILL.md").is_file()
                || records.contains_key(&key)
                || self.linked_skill(&path).is_some()
            {
                continue;
            }
            let detail = import::read_skill_meta(&path).and_then(|meta| {
                let real = dunce::canonicalize(&path).at(&path)?;
                Ok((meta, files::hash_dir(&real)?.unwrap_or_default()))
            });
            let (meta, hash) = match detail {
                Ok(detail) => detail,
                Err(error) => {
                    found.push(unusable("skill", folder, location, error.to_string()));
                    continue;
                }
            };
            let old: Option<String> = conn
                .query_row(
                    "SELECT content_hash FROM skills WHERE name = ?1",
                    [&meta.name],
                    |row| row.get(0),
                )
                .optional()?;
            let renamed = meta.name != folder;
            // 連結多半由其他程式管理，接手會讓兩邊互相覆蓋。
            let takeover = !renamed && !link && !owners.is_empty();
            let message = if link {
                Some("這是連結，可能由其他程式管理，只複製進庫")
            } else if renamed {
                Some("資料夾名稱與 Skill 名稱不同，只複製進庫")
            } else {
                None
            };
            found.push(Found {
                item: GlobalItem {
                    key: format!("skill:{location}:{hash}"),
                    kind: "skill",
                    name: meta.name,
                    description: meta.description,
                    location,
                    status: match old {
                        None => ItemStatus::New,
                        Some(old) if old == hash => ItemStatus::Same,
                        Some(_) => ItemStatus::Differs,
                    },
                    content: hash,
                    takeover,
                    message: message.map(str::to_owned),
                },
                key: takeover.then_some(key),
                agents: owners.iter().filter(|_| takeover).cloned().collect(),
                mcp: None,
            });
        }
        Ok(())
    }

    fn find_mcps(
        &self,
        conn: &Connection,
        project: &Project,
        source: &McpFile,
        owners: &[&Agent],
        found: &mut Vec<Found>,
    ) -> Result<()> {
        let tool = source.format;
        let location = source.path.as_str();
        let parsed = files::read_optional(&Path::new(&project.path).join(location))
            .and_then(|text| ConfigFile::parse(tool, text.as_deref().unwrap_or("")));
        let file = match parsed {
            Ok(file) => file,
            Err(error) => {
                let names: Vec<_> = owners.iter().map(|agent| agent.name.as_str()).collect();
                let name = names.join("、");
                found.push(unusable(
                    "mcp",
                    name,
                    location.to_owned(),
                    error.to_string(),
                ));
                return Ok(());
            }
        };
        for name in file.names() {
            let Some(entry) = file.get(&name) else {
                continue;
            };
            let (input, extra) = match read_entry(tool, &name, &entry) {
                Ok(detail) => detail,
                Err(error) => {
                    found.push(unusable(
                        "mcp",
                        name,
                        location.to_owned(),
                        error.to_string(),
                    ));
                    continue;
                }
            };
            let hash = config::hash_value(&entry);
            let old: Option<i64> = conn
                .query_row(
                    "SELECT id FROM mcps WHERE name = ?1",
                    [&input.name],
                    |row| row.get(0),
                )
                .optional()?;
            let status = match old {
                None => ItemStatus::New,
                Some(id) => {
                    let (old, asset) = store::find_mcp(conn, id)?;
                    let dir = asset.map(|asset| self.asset_dir(id, &asset));
                    let dir = dir.as_ref().and_then(|dir| dir.to_str());
                    let rendered =
                        config::render(tool, &old, dir).map(|old| config::hash_value(&old));
                    if old.name == input.name
                        && (content_of(&old)? == content_of(&input)?
                            || rendered.is_ok_and(|old| old == hash))
                    {
                        ItemStatus::Same
                    } else {
                        ItemStatus::Differs
                    }
                }
            };
            let description = if input.transport == Transport::Stdio {
                input.command.clone()
            } else {
                // 查詢字串可能含有權杖。
                input.url.split('?').next().unwrap_or("").to_owned()
            };
            found.push(Found {
                item: GlobalItem {
                    key: format!("mcp:{source}:{name}:{hash}"),
                    kind: "mcp",
                    name: input.name.clone(),
                    description,
                    location: location.to_owned(),
                    status,
                    content: content_of(&input)?,
                    takeover: true,
                    message: (!extra.is_empty()).then(|| {
                        let names: Vec<_> = extra.keys().map(String::as_str).collect();
                        format!("會原樣保留的其他欄位：{}", names.join("、"))
                    }),
                },
                key: Some((Slot::Mcp(source.clone()), input.name.clone())),
                agents: owners.iter().map(|agent| agent.key.clone()).collect(),
                mcp: Some((input, extra)),
            });
        }
        Ok(())
    }
}

fn unusable(kind: &'static str, name: String, location: String, message: String) -> Found {
    Found {
        item: GlobalItem {
            key: format!("invalid:{kind}:{location}:{name}"),
            kind,
            name,
            description: String::new(),
            location,
            status: ItemStatus::Invalid,
            content: String::new(),
            takeover: false,
            message: Some(message),
        },
        key: None,
        agents: Vec::new(),
        mcp: None,
    }
}

/// 比較內容時不看「機密」標記，那是 SkillScope 自己的註記。
fn content_of(input: &McpInput) -> Result<String> {
    let mut input = input.clone();
    for pair in input.env.iter_mut().chain(&mut input.headers) {
        pair.secret = false;
    }
    Ok(config::hash_value(&serde_json::to_value(input)?))
}

/// 把工具的設定轉成庫中的格式，並回傳要另外保留的欄位。
fn read_entry(tool: Tool, name: &str, entry: &Value) -> Result<(McpInput, Map<String, Value>)> {
    let Some(map) = entry.as_object() else {
        return invalid("格式不正確");
    };
    let flag = |key: &str| map.get(key).and_then(Value::as_bool);
    if flag("disabled") == Some(true) || flag("enabled") == Some(false) {
        return invalid("已在工具中停用，不處理");
    }
    // Vibe 會依空白切開字串，無法確定原意。
    let command = map.get("command").and_then(Value::as_str).unwrap_or("");
    if tool == Tool::Vibe && command.contains(char::is_whitespace) {
        return invalid("command 是含空白的字串，請改用「MCP 庫」手動新增");
    }
    let input = import::parse_server(name, map)?;
    if input.name != name {
        return invalid("名稱含有不支援的字元");
    }
    let input = input.normalized()?;
    let rendered = config::render(tool, &input, None)?;
    if map
        .get("auth")
        .is_some_and(|auth| rendered.get("auth") != Some(auth))
    {
        return invalid("使用了 SkillScope 不支援的驗證方式");
    }
    let mut extra = extra_fields(map, &rendered);
    // 與預設相同的不必另外保留。
    for (key, value) in config::default_fields(tool) {
        if extra.get(&key) == Some(&value) {
            extra.shift_remove(&key);
        }
    }
    Ok((input, extra))
}

/// 由 SkillScope 管理的欄位，含各工具的別名。
const MANAGED: &[&str] = &[
    "name",
    "type",
    "transport",
    "command",
    "args",
    "env",
    "url",
    "serverUrl",
    "httpUrl",
    "headers",
    "http_headers",
    "auth",
];

/// 工具支援、但 SkillScope 不管理的欄位，寫入時要原樣保留。
fn extra_fields(map: &Map<String, Value>, rendered: &Value) -> Map<String, Value> {
    map.iter()
        .filter(|(key, _)| !MANAGED.contains(&key.as_str()) && rendered.get(key.as_str()).is_none())
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect()
}
