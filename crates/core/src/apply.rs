//! 比對「想要的狀態」、「上次寫入的紀錄」與「專案內的現況」，並套用差異。
//! 原則：只動自己寫入且未被改過的項目，其餘一律列為衝突，由使用者決定。

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::agent::{self, Agent, SHARED};
use crate::config::{self, CLAUDE_STATE, ConfigFile, PROJECT_MCP};
use crate::files;
use crate::model::*;
use crate::store::{self, App, LINK};
use crate::{IoContext, Result, git, invalid};

mod restore;

pub use restore::{BackupDetail, BackupInfo, BackupItem, BackupStatus};

/// 調低保留次數後分次清理，避免一次大量刪檔被防毒當成勒索軟體。
const PRUNED_PER_APPLY: usize = 2;
const WRITE_ATTEMPTS: usize = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Add,
    Update,
    Remove,
    Unchanged,
    Conflict,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Conflict {
    /// 已有同名項目，但不是 SkillScope 寫入的。
    Foreign,
    /// SkillScope 寫入後被改過，現在要更新。
    Modified,
    /// SkillScope 寫入後被改過，現在要移除。
    ModifiedRemoval,
}

#[derive(Debug, Clone, Serialize)]
pub struct PlanItem {
    pub key: String,
    pub kind: &'static str,
    pub slot: String,
    pub name: String,
    pub target: String,
    pub action: Action,
    pub conflict: Option<Conflict>,
    /// 目前是指向庫中的連結，而不是複製。
    pub linked: bool,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct FileError {
    pub target: String,
    pub message: String,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Plan {
    pub items: Vec<PlanItem>,
    /// 無法處理的項目；同一次套用的其他項目不受影響。
    pub errors: Vec<FileError>,
    /// 將寫入機密值、但已被 Git 追蹤的設定檔。
    pub tracked_secrets: Vec<String>,
    /// 專案在 Git 中，但無法執行 git 來確認追蹤狀態。
    pub git_unknown: bool,
    /// 將寫入機密值的設定檔。
    pub secret_files: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Resolution {
    /// 以 SkillScope 的狀態為準（覆蓋或刪除），先備份。
    Overwrite,
    /// 保留檔案，並停止管理。只適用於要移除的項目。
    Release,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct ApplyOptions {
    pub resolutions: HashMap<String, Resolution>,
    pub allow_tracked_secrets: bool,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct ApplyReport {
    pub changed: usize,
    pub skipped: usize,
    pub errors: Vec<FileError>,
}

/// 對一批 Skill 開啟或關閉一批 Agent，立即寫入。
#[derive(Debug, Clone, Deserialize)]
pub struct SkillChange {
    pub skills: Vec<i64>,
    pub agents: Vec<String>,
    pub enabled: bool,
    #[serde(default)]
    pub resolutions: HashMap<String, Resolution>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct SkillChangeReport {
    /// 需要使用者決定的項目；有任何一項時，這次沒有做任何變更。
    pub conflicts: Vec<PlanItem>,
    pub report: ApplyReport,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Slot {
    /// Skill 所在的資料夾，相對於專案或使用者資料夾。
    Skill(String),
    Mcp(McpFile),
}

impl Slot {
    fn parts(&self) -> (&'static str, String) {
        match self {
            Self::Skill(dir) => ("skill", dir.clone()),
            Self::Mcp(file) => ("mcp", file.to_string()),
        }
    }

    fn target(&self, name: &str) -> String {
        match self {
            Self::Skill(dir) => format!("{dir}/{name}"),
            Self::Mcp(file) => file.path.clone(),
        }
    }
}

pub(crate) type Key = (Slot, String);

enum Source {
    Skill {
        dir: PathBuf,
        /// 庫中的編號；從備份還原時沒有。
        id: Option<i64>,
        link: bool,
    },
    Mcp {
        entry: Value,
        asset: Option<String>,
        secret: bool,
    },
}

struct Desired {
    hash: String,
    source: Source,
    note: Option<String>,
}

impl Desired {
    /// 內容相同，或已是指向同一個 Skill 的連結。
    fn matches(&self, actual: &str) -> bool {
        let linked = match &self.source {
            Source::Skill { id: Some(id), .. } => actual == link_key(*id),
            _ => false,
        };
        linked || self.hash == actual
    }
}

fn link_key(id: i64) -> String {
    format!("{LINK}{id}")
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scope {
    All,
    Skills,
    /// 移除全部寫入的內容。
    Nothing,
}

/// 單一設定檔的現況；無法解析時整個檔案都不處理。
type Configs = BTreeMap<McpFile, std::result::Result<ConfigFile, String>>;

struct Step {
    key: Key,
    desired: Option<Desired>,
    /// 規劃當時的內容雜湊；寫入設定檔前再次核對。
    actual: Option<String>,
    item: PlanItem,
}

struct Work {
    steps: Vec<Step>,
    plan: Plan,
}

impl App {
    pub fn plan(&self, project_id: i64) -> Result<Plan> {
        let conn = self.conn();
        let project = store::find_project(&conn, project_id)?;
        Ok(self.prepare(&conn, &project, Scope::All)?.plan)
    }

    pub fn apply(&self, project_id: i64, options: &ApplyOptions) -> Result<ApplyReport> {
        let conn = self.conn();
        let project = store::find_project(&conn, project_id)?;
        let work = self.prepare(&conn, &project, Scope::All)?;
        self.execute(&conn, &project, options, work)
    }

    /// 開關 Skill 並立即寫入，只處理這次改變的位置。
    pub fn set_skills(&self, project_id: i64, change: &SkillChange) -> Result<SkillChangeReport> {
        let conn = self.conn();
        let agents = agent::read_agents(&conn, self.home())?;
        let old = store::find_project(&conn, project_id)?;
        for key in &change.agents {
            let agent = agent::find_agent(&agents, key)?;
            if change.enabled && agent.dir(old.global).is_none() {
                return invalid(format!("{} 沒有設定這裡要用的 Skill 資料夾", agent.name));
            }
        }
        let transaction = conn.unchecked_transaction()?;
        let sql = if change.enabled {
            "INSERT OR IGNORE INTO project_skills (project_id, skill_id, agent)
             VALUES (?1, ?2, ?3)"
        } else {
            "DELETE FROM project_skills WHERE project_id = ?1 AND skill_id = ?2 AND agent = ?3"
        };
        for skill in &change.skills {
            for key in &change.agents {
                transaction.execute(sql, params![project_id, skill, key])?;
            }
        }
        let project = store::find_project(&conn, project_id)?;
        let (before, after) = (skill_dirs(&old, &agents), skill_dirs(&project, &agents));
        let mut touched = BTreeMap::new();
        for id in &change.skills {
            let none = BTreeSet::new();
            let old = before.get(id).unwrap_or(&none);
            let new = after.get(id).unwrap_or(&none);
            let dirs: BTreeSet<String> = old.symmetric_difference(new).cloned().collect();
            touched.insert(store::find_skill(&conn, *id)?.0, dirs);
        }
        let mut work = self.prepare(&conn, &project, Scope::Skills)?;
        // 其他位置若有舊版本或手動修改，與這次的操作無關，不在這裡處理。
        work.steps.retain(|step| {
            let (Slot::Skill(dir), name) = &step.key else {
                return false;
            };
            let missing = step.item.action == Action::Add;
            touched
                .get(name)
                .is_some_and(|dirs| missing || dirs.contains(dir))
        });
        let conflicts: Vec<_> = work
            .steps
            .iter()
            .map(|step| &step.item)
            .filter(|item| item.conflict.is_some() && !change.resolutions.contains_key(&item.key))
            .cloned()
            .collect();
        if !conflicts.is_empty() {
            // 交易沒有提交，開關維持原狀。
            return Ok(SkillChangeReport {
                conflicts,
                ..Default::default()
            });
        }
        transaction.commit()?;
        let options = ApplyOptions {
            resolutions: change.resolutions.clone(),
            ..Default::default()
        };
        let report = self.execute(&conn, &project, &options, work)?;
        Ok(SkillChangeReport {
            report,
            ..Default::default()
        })
    }

    /// 移除所有由 SkillScope 寫入的內容；啟用設定保留不變。
    pub fn uninstall(&self, project_id: i64, options: &ApplyOptions) -> Result<ApplyReport> {
        let conn = self.conn();
        let project = store::find_project(&conn, project_id)?;
        let work = self.prepare(&conn, &project, Scope::Nothing)?;
        self.execute(&conn, &project, options, work)
    }

    fn desired(
        &self,
        conn: &Connection,
        project: &Project,
        agents: &[Agent],
        scope: Scope,
        errors: &mut Vec<FileError>,
    ) -> Result<(BTreeMap<Key, Desired>, BTreeSet<Key>)> {
        let mut desired = BTreeMap::new();
        // 算不出內容的項目保持現狀，不可當成「要移除」。
        let mut broken = BTreeSet::new();
        if scope == Scope::Nothing {
            return Ok((desired, broken));
        }
        let link = store::read_link_skills(conn)?;
        for (id, dirs) in skill_dirs(project, agents) {
            let (name, hash) = store::find_skill(conn, id)?;
            for dir in dirs {
                let source = Source::Skill {
                    dir: self.skill_dir(id, &hash),
                    id: Some(id),
                    link: link && !agent::copy_only(agents, &dir, project.global),
                };
                desired.insert(
                    (Slot::Skill(dir), name.clone()),
                    Desired {
                        hash: hash.clone(),
                        source,
                        note: None,
                    },
                );
            }
        }
        if scope == Scope::Skills {
            return Ok((desired, broken));
        }
        // 共用同一個設定檔的 Agent 只寫一份，各自保留的欄位合併在一起。
        let mut chosen: BTreeMap<(McpFile, i64), Map<String, Value>> = BTreeMap::new();
        for choice in &project.mcps {
            let agent = agents.iter().find(|agent| agent.key == choice.agent);
            let Some(file) = agent.and_then(|agent| agent.mcp_file(project.global)) else {
                continue;
            };
            let extra = chosen.entry((file.clone(), choice.mcp_id)).or_default();
            for (key, value) in store::find_extra(conn, project.id, choice)? {
                extra.entry(key).or_insert(value);
            }
        }
        for ((file, id), mut extra) in chosen {
            let (input, asset) = store::find_mcp(conn, id)?;
            let dir = asset.as_ref().map(|hash| self.asset_dir(id, hash));
            let dir = dir.as_ref().and_then(|dir| dir.to_str());
            let format = file.format;
            let target = format!("{}（{}）", input.name, file.path);
            let key = (Slot::Mcp(file), input.name.clone());
            match config::render(format, &input, dir) {
                Ok(mut entry) => {
                    if let Some(entry) = entry.as_object_mut() {
                        for (key, value) in config::default_fields(format) {
                            extra.entry(key).or_insert(value);
                        }
                        for (key, value) in extra {
                            entry.entry(key).or_insert(value);
                        }
                    }
                    let note = if format == Tool::Claude && !input.cwd.is_empty() {
                        Some("這個設定檔不支援工作目錄（cwd），已略過該欄位")
                    } else if format == Tool::Gemini && input.name.contains('_') {
                        Some("名稱含有底線，Gemini CLI 的工具權限規則可能無法正確比對")
                    } else {
                        None
                    };
                    let note = note.map(str::to_owned);
                    let source = Source::Mcp {
                        asset: asset.map(|hash| Self::asset_key(id, &hash)),
                        secret: input.has_secret(),
                        entry,
                    };
                    let Source::Mcp { entry, .. } = &source else {
                        unreachable!()
                    };
                    let hash = config::hash_value(entry);
                    desired.insert(key, Desired { hash, source, note });
                }
                Err(error) => {
                    errors.push(FileError {
                        target,
                        message: error.to_string(),
                    });
                    broken.insert(key);
                }
            }
        }
        Ok((desired, broken))
    }

    fn prepare(&self, conn: &Connection, project: &Project, scope: Scope) -> Result<Work> {
        let root = Path::new(&project.path);
        if !root.is_dir() {
            return invalid(format!("資料夾不存在：{}", project.path));
        }
        let mut plan = Plan::default();
        let agents = agent::read_agents(conn, self.home())?;
        let (mut desired, broken) =
            self.desired(conn, project, &agents, scope, &mut plan.errors)?;
        let mut records = read_records(conn, project.id)?;
        if scope == Scope::Skills {
            records.retain(|(slot, _), _| matches!(slot, Slot::Skill(_)));
        }
        let keys: BTreeSet<Key> = desired.keys().chain(records.keys()).cloned().collect();

        let mut configs = Configs::new();
        for (slot, _) in &keys {
            if let Slot::Mcp(file) = slot
                && !configs.contains_key(file)
            {
                let parsed = read_config(root, file).map_err(|error| error.to_string());
                if let Err(message) = &parsed {
                    plan.errors.push(FileError {
                        target: file.path.clone(),
                        message: message.clone(),
                    });
                }
                configs.insert(file.clone(), parsed);
            }
        }

        let shared: BTreeSet<String> = desired
            .keys()
            .filter(|(slot, _)| *slot == Slot::Skill(SHARED.into()))
            .map(|(_, name)| name.clone())
            .collect();
        // 這次會一併移除的舊位置，不必提醒重複。
        let leaving: BTreeSet<Key> = records
            .keys()
            .filter(|key| !desired.contains_key(key) && !broken.contains(key))
            .cloned()
            .collect();
        let hides_github = !files::exists(&root.join(PROJECT_MCP))
            && files::exists(&root.join(".github/mcp.json"));
        let mut steps = Vec::new();
        let mut secret_files = BTreeSet::new();
        for key in keys {
            if broken.contains(&key) {
                continue;
            }
            let (slot, name) = &key;
            let target = slot.target(name);
            let actual = match slot {
                Slot::Skill(_) => self.hash_skill(&root.join(&target))?,
                Slot::Mcp(file) => match &configs[file] {
                    Ok(file) => file.get(name).as_ref().map(config::hash_value),
                    Err(_) => continue,
                },
            };
            let wanted = desired.remove(&key);
            let record = records.get(&key);
            let (action, conflict) = match (&wanted, record, &actual) {
                (Some(_), _, None) => (Action::Add, None),
                (Some(_), None, Some(_)) => (Action::Conflict, Some(Conflict::Foreign)),
                (Some(want), Some(_), Some(now)) if want.matches(now) => (Action::Unchanged, None),
                (Some(_), Some(old), Some(now)) if old == now => (Action::Update, None),
                (Some(_), Some(_), Some(_)) => (Action::Conflict, Some(Conflict::Modified)),
                (None, Some(old), Some(now)) if old == now => (Action::Remove, None),
                (None, Some(_), Some(_)) => (Action::Conflict, Some(Conflict::ModifiedRemoval)),
                // 已經不在專案裡，只需清掉紀錄。
                (None, _, None) | (None, None, _) => (Action::Unchanged, None),
            };
            if let Some(Desired {
                source: Source::Mcp { secret: true, .. },
                ..
            }) = &wanted
                && action != Action::Unchanged
            {
                secret_files.insert(target.clone());
            }
            let (kind, slot_name) = slot.parts();
            let item = PlanItem {
                key: format!("{kind}:{slot_name}:{name}"),
                kind,
                slot: slot_name,
                name: name.clone(),
                target: target.clone(),
                action,
                conflict,
                linked: actual.as_ref().is_some_and(|now| now.starts_with(LINK)),
                note: match &wanted {
                    Some(_) if hides_github && !project.global && target == PROJECT_MCP => Some(
                        "專案有了 .mcp.json 之後，GitHub Copilot 就不再讀 .github/mcp.json".into(),
                    ),
                    Some(wanted) => wanted
                        .note
                        .clone()
                        .or_else(|| duplicate_note(project, &agents, &leaving, &key)),
                    None if kind == "skill" && shared.contains(name) => {
                        Some(format!("改由 {SHARED} 讀取，避免同一個 Skill 出現兩次"))
                    }
                    None => None,
                },
            };
            if wanted.is_some() || actual.is_some() {
                plan.items.push(item.clone());
            }
            steps.push(Step {
                key,
                desired: wanted,
                actual,
                item,
            });
        }

        plan.secret_files = secret_files.into_iter().collect();
        (plan.tracked_secrets, plan.git_unknown) = check_tracked(root, plan.secret_files.clone());
        Ok(Work { steps, plan })
    }

    fn execute(
        &self,
        conn: &Connection,
        project: &Project,
        options: &ApplyOptions,
        Work { steps, plan }: Work,
    ) -> Result<ApplyReport> {
        let root = Path::new(&project.path);
        if !options.allow_tracked_secrets && (plan.git_unknown || !plan.tracked_secrets.is_empty())
        {
            return invalid("設定檔可能已被 Git 追蹤，寫入機密值前需要確認");
        }
        let mut report = ApplyReport {
            errors: plan.errors,
            ..Default::default()
        };
        let mut backup = Backup::new(
            self.backup_dir().join(project.id.to_string()),
            store::read_backups_kept(conn)? as usize,
        );
        let mut config_steps: BTreeMap<McpFile, Vec<Step>> = BTreeMap::new();

        for step in steps {
            let resolution = options.resolutions.get(&step.item.key).copied();
            let (_, name) = &step.key;
            match (step.item.action, step.item.conflict, resolution) {
                (Action::Unchanged, ..) => {
                    match &step.desired {
                        Some(desired) => {
                            let hash = step.actual.as_deref().unwrap_or(&desired.hash);
                            write_record(conn, project.id, &step.key, desired, hash)?;
                        }
                        None => delete_record(conn, project.id, &step.key)?,
                    }
                    continue;
                }
                (_, Some(Conflict::ModifiedRemoval), Some(Resolution::Release)) => {
                    delete_record(conn, project.id, &step.key)?;
                    report.changed += 1;
                    continue;
                }
                (Action::Conflict, _, choice) if choice != Some(Resolution::Overwrite) => {
                    report.skipped += 1;
                    continue;
                }
                _ => {}
            }
            match &step.key.0 {
                Slot::Mcp(file) => config_steps.entry(file.clone()).or_default().push(step),
                Slot::Skill(_) => {
                    let target = root.join(&step.item.target);
                    match self.deploy_skill(&target, &step, &mut backup) {
                        Ok(hash) => {
                            finish(conn, project.id, &step, hash.as_deref())?;
                            report.changed += 1;
                        }
                        Err(error) => report.errors.push(FileError {
                            target: format!("{name}（{}）", step.item.target),
                            message: error.to_string(),
                        }),
                    }
                    if step.desired.is_none() && !project.global {
                        remove_empty_parents(root, &target);
                    }
                }
            }
        }

        for (file, steps) in config_steps {
            match save_config(project, &file, &steps, &mut backup) {
                Ok(()) => {
                    for step in &steps {
                        finish(conn, project.id, step, None)?;
                    }
                    report.changed += steps.len();
                }
                Err(error) => report.errors.push(FileError {
                    target: file.path,
                    message: error.to_string(),
                }),
            }
        }

        if let Err(error) = update_exclude(conn, project) {
            report.errors.push(FileError {
                target: ".git/info/exclude".into(),
                message: error.to_string(),
            });
        }
        self.collect_garbage(conn);
        Ok(report)
    }

    /// 內容的雜湊；指向庫中 Skill 的連結則以編號表示。
    fn hash_skill(&self, path: &Path) -> Result<Option<String>> {
        match self.linked_skill(path) {
            Some(id) => Ok(Some(link_key(id))),
            None => files::hash_dir(path),
        }
    }

    /// 先在旁邊準備好完整內容再換上，避免專案內出現不完整的 Skill。回傳要記錄的雜湊。
    fn deploy_skill(
        &self,
        target: &Path,
        step: &Step,
        backup: &mut Backup,
    ) -> Result<Option<String>> {
        let relative = &step.item.target;
        // 指向庫中的連結沒有自己的內容，不需要備份。
        let ours = self.linked_skill(target).is_some();
        let Some(Desired {
            source: Source::Skill { dir, id, link },
            hash,
            ..
        }) = &step.desired
        else {
            if ours {
                files::remove(target)?;
            } else if files::exists(target) {
                backup.take(target, relative)?;
            }
            return Ok(None);
        };
        let parent = target.parent().unwrap_or(target);
        fs::create_dir_all(parent).at(parent)?;
        let staging = tempfile::Builder::new()
            .prefix(".skillscope-")
            .tempdir_in(parent)
            .at(parent)?;
        let new = staging.path().join("new");
        // 網路磁碟等位置無法建立連結，此時改用複製。
        let linked = match id.filter(|_| *link) {
            Some(id) => {
                let current = self.point_current(id, hash)?;
                files::link_dir(&current, &new)
                    .is_ok_and(|()| self.linked_skill(&new) == Some(id))
                    .then(|| link_key(id))
            }
            None => None,
        };
        if linked.is_none() {
            files::remove(&new)?;
            // 庫中的內容匯入時已檢查過大小；從備份還原的可能是使用者自己的大型資料夾。
            files::copy_dir(dir, &new, files::ASSET_LIMITS)?;
        }
        let old = if ours {
            let aside = staging.path().join("old");
            fs::rename(target, &aside).at(target)?;
            Some(aside)
        } else if files::exists(target) {
            Some(backup.take(target, relative)?)
        } else {
            None
        };
        if let Err(error) = fs::rename(&new, target) {
            if let Some(old) = old {
                let _ = fs::rename(&old, target)
                    .or_else(|_| files::copy_dir(&old, target, files::ASSET_LIMITS));
            }
            return Err(error).at(target);
        }
        Ok(Some(linked.unwrap_or_else(|| hash.clone())))
    }
}

/// 每個啟用中的 Skill 要放進哪些資料夾。
fn skill_dirs(project: &Project, agents: &[Agent]) -> BTreeMap<i64, BTreeSet<String>> {
    let mut chosen: BTreeMap<i64, Vec<&Agent>> = BTreeMap::new();
    for choice in &project.skills {
        let agent = agents.iter().find(|agent| agent.key == choice.agent);
        chosen.entry(choice.skill_id).or_default().extend(agent);
    }
    chosen
        .into_iter()
        .map(|(id, list)| (id, agent::target_dirs(list.into_iter(), project.global)))
        .collect()
}

/// 已被 Git 追蹤的檔案，以及是否無法確認。
fn check_tracked(root: &Path, mut paths: Vec<String>) -> (Vec<String>, bool) {
    paths.sort();
    paths.dedup();
    if paths.is_empty() || git::Repo::find(root).is_none() {
        return (Vec::new(), false);
    }
    match git::tracked(root, &paths) {
        Some(tracked) => (tracked, false),
        None => (Vec::new(), true),
    }
}

fn read_config(root: &Path, file: &McpFile) -> Result<ConfigFile> {
    let text = files::read_optional(&root.join(&file.path))?;
    ConfigFile::parse(file.format, text.as_deref().unwrap_or(""))
}

/// 重新讀取設定檔後只改指定的項目。全域設定檔可能同時被工具改寫，因此寫入前後都要核對。
fn save_config(
    project: &Project,
    McpFile { format, path }: &McpFile,
    steps: &[Step],
    backup: &mut Backup,
) -> Result<()> {
    let root = Path::new(&project.path);
    let (format, target) = (*format, path.as_str());
    let path = root.join(target);
    let read =
        |file: &ConfigFile, step: &Step| file.get(&step.key.1).as_ref().map(config::hash_value);
    let mut saved = false;
    for _ in 0..WRITE_ATTEMPTS {
        let text = files::read_optional(&path)?;
        let mut file = ConfigFile::parse(format, text.as_deref().unwrap_or(""))?;
        if steps.iter().any(|step| read(&file, step) != step.actual) {
            return invalid("設定檔剛被其他程式修改，這次沒有寫入，請重新預覽");
        }
        if !saved && text.is_some() {
            if project.global {
                // 全域設定檔含有工具自己的狀態與帳號資料，只備份被取代的項目。
                let old: Map<String, Value> = steps
                    .iter()
                    .filter_map(|step| Some((step.key.1.clone(), file.get(&step.key.1)?)))
                    .collect();
                if !old.is_empty() {
                    let text = serde_json::to_string_pretty(&old)?;
                    backup.write(&format!("{target}.entries.json"), &text)?;
                    backup.note_config(format, target)?;
                }
            } else {
                backup.keep(&path, target)?;
                backup.note_config(format, target)?;
            }
            saved = true;
        }
        for step in steps {
            match &step.desired {
                Some(Desired {
                    source: Source::Mcp { entry, .. },
                    ..
                }) => file.set(&step.key.1, entry),
                _ => file.remove(&step.key.1),
            }
        }
        let content = match file.to_text()? {
            Some(content) => content,
            None if !project.global => {
                files::remove(&path)?;
                remove_empty_parents(root, &path);
                return Ok(());
            }
            // 全域設定檔屬於工具本身，清空後仍保留檔案。
            None if matches!(file, ConfigFile::Json(_)) => "{}\n".into(),
            None => String::new(),
        };
        if !files::write_if_unchanged(&path, &content, text.as_deref())? {
            continue;
        }
        // 執行中的 Claude Code 可能隨即以自己記憶中的內容蓋掉。
        if project.global && target == CLAUDE_STATE {
            std::thread::sleep(Duration::from_millis(500));
            let text = files::read_optional(&path)?;
            let file = ConfigFile::parse(format, text.as_deref().unwrap_or(""))?;
            let kept = |step: &Step| {
                read(&file, step) == step.desired.as_ref().map(|item| item.hash.clone())
            };
            if !steps.iter().all(kept) {
                return invalid("寫入後隨即被其他程式蓋掉，請關閉 Claude Code 後重新套用");
            }
        }
        return Ok(());
    }
    invalid("設定檔持續被其他程式改寫，請關閉該工具後重新套用")
}

/// 提醒使用者：Agent 還會從別的資料夾讀到同名的 Skill。
fn duplicate_note(
    project: &Project,
    agents: &[Agent],
    leaving: &BTreeSet<Key>,
    (slot, name): &Key,
) -> Option<String> {
    let Slot::Skill(dir) = slot else {
        return None;
    };
    let mut others: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    let owners = agents
        .iter()
        .filter(|agent| agent.visible && agent.dir(project.global) == Some(dir));
    for agent in owners {
        for other in agent.reads(project.global) {
            let stays = !leaving.contains(&(Slot::Skill(other.clone()), name.clone()));
            if stays
                && other != dir
                && files::exists(&Path::new(&project.path).join(other).join(name))
            {
                others.entry(other).or_default().push(&agent.name);
            }
        }
    }
    let notes: Vec<_> = others
        .into_iter()
        .map(|(dir, names)| format!("{dir} 也有同名 Skill，{} 也會讀到", names.join("、")))
        .collect();
    (!notes.is_empty()).then(|| notes.join("；"))
}

/// 往上移除空資料夾，直到專案根目錄為止。
fn remove_empty_parents(root: &Path, path: &Path) {
    for parent in path.ancestors().skip(1).take_while(|dir| *dir != root) {
        if fs::remove_dir(parent).is_err() {
            break;
        }
    }
}

fn update_exclude(conn: &Connection, project: &Project) -> Result<()> {
    if project.global {
        return Ok(());
    }
    let root = Path::new(&project.path);
    let Some(repo) = git::Repo::find(root) else {
        return Ok(());
    };
    let mut paths = BTreeSet::new();
    if project.git_exclude {
        for ((slot, name), hash) in read_records(conn, project.id)? {
            // 結尾的斜線只比對資料夾，不含 macOS 的連結。
            let slash = if matches!(slot, Slot::Skill(_)) && !hash.starts_with(LINK) {
                "/"
            } else {
                ""
            };
            paths.insert(slot.target(&name) + slash);
        }
    }
    repo.write_exclude(root, project.id, &paths.into_iter().collect::<Vec<_>>())
}

// ---- 部署紀錄 ----

pub(crate) fn read_records(conn: &Connection, project_id: i64) -> Result<BTreeMap<Key, String>> {
    let mut statement =
        conn.prepare("SELECT kind, slot, name, hash FROM deployments WHERE project_id = ?1")?;
    let rows = statement.query_map([project_id], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get(2)?,
            row.get(3)?,
        ))
    })?;
    let mut records = BTreeMap::new();
    for row in rows {
        let (kind, slot, name, hash) = row?;
        let slot = match kind.as_str() {
            "skill" => Slot::Skill(slot),
            _ => Slot::Mcp(slot.parse()?),
        };
        records.insert((slot, name), hash);
    }
    Ok(records)
}

fn finish(conn: &Connection, project_id: i64, step: &Step, hash: Option<&str>) -> Result<()> {
    match &step.desired {
        Some(desired) => {
            let hash = hash.unwrap_or(&desired.hash);
            write_record(conn, project_id, &step.key, desired, hash)
        }
        None => delete_record(conn, project_id, &step.key),
    }
}

fn write_record(
    conn: &Connection,
    project_id: i64,
    key: &Key,
    desired: &Desired,
    hash: &str,
) -> Result<()> {
    let asset = match &desired.source {
        Source::Mcp { asset, .. } => asset.as_deref(),
        Source::Skill { .. } => None,
    };
    insert_record(conn, project_id, key, hash, asset)
}

pub(crate) fn insert_record(
    conn: &Connection,
    project_id: i64,
    key: &Key,
    hash: &str,
    asset: Option<&str>,
) -> Result<()> {
    let (kind, slot) = key.0.parts();
    conn.execute(
        "INSERT OR REPLACE INTO deployments (project_id, kind, slot, name, hash, asset, applied_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![project_id, kind, slot, key.1, hash, asset, store::now()],
    )?;
    Ok(())
}

fn delete_record(conn: &Connection, project_id: i64, key: &Key) -> Result<()> {
    let (kind, slot) = key.0.parts();
    conn.execute(
        "DELETE FROM deployments WHERE project_id = ?1 AND kind = ?2 AND slot = ?3 AND name = ?4",
        params![project_id, kind, slot, key.1],
    )?;
    Ok(())
}

// ---- 備份 ----

/// 記錄備份中有哪些設定檔。自訂 Agent 的位置可能在備份之後改過，只看目前的設定會找不到。
const BACKUP_CONFIGS: &str = ".skillscope-mcp.json";

/// 每次套用一個資料夾，第一次需要時才建立。
struct Backup {
    root: PathBuf,
    kept: usize,
    current: Option<PathBuf>,
    /// 正在還原的備份；清理時不可刪掉。
    source: Option<PathBuf>,
    configs: BTreeSet<String>,
}

impl Backup {
    fn new(root: PathBuf, kept: usize) -> Self {
        Self {
            root,
            kept,
            current: None,
            source: None,
            configs: BTreeSet::new(),
        }
    }

    fn note_config(&mut self, format: Tool, path: &str) -> Result<()> {
        let path = path.to_owned();
        self.configs.insert(McpFile { format, path }.to_string());
        let text = serde_json::to_string(&self.configs)?;
        self.write(BACKUP_CONFIGS, &text)
    }

    /// 備份檔的位置；資料夾在第一次需要時才建立。
    fn target(&mut self, relative: &str) -> Result<PathBuf> {
        let dir = match &self.current {
            Some(dir) => dir.clone(),
            None => {
                self.prune();
                fs::create_dir_all(&self.root).at(&self.root)?;
                let dir = tempfile::Builder::new()
                    .prefix(&format!("{}-", store::now()))
                    .disable_cleanup(true)
                    .tempdir_in(&self.root)
                    .at(&self.root)?
                    .keep();
                self.current.insert(dir).clone()
            }
        };
        let target = dir.join(relative);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).at(parent)?;
        }
        Ok(target)
    }

    fn write(&mut self, relative: &str, text: &str) -> Result<()> {
        let target = self.target(relative)?;
        fs::write(&target, text).at(&target)
    }

    /// 把 Skill 整個搬進備份，並回傳新位置。
    /// 逐檔刪除若中途被打斷，會留下不完整的 Skill，而且無法復原。
    fn take(&mut self, path: &Path, relative: &str) -> Result<PathBuf> {
        let target = self.target(relative)?;
        match fs::rename(path, &target) {
            Ok(()) => Ok(target),
            Err(error) if error.kind() == std::io::ErrorKind::CrossesDevices => {
                self.keep(path, relative)?;
                // 備份在別的磁碟時只能刪除；先整個移開，原位置才不會出現半套內容。
                let parent = path.parent().unwrap_or(path);
                let aside = tempfile::Builder::new()
                    .prefix(".skillscope-")
                    .tempdir_in(parent)
                    .at(parent)?;
                let old = aside.path().join("old");
                fs::rename(path, &old).at(path)?;
                // 若是連結，只移除連結，不可讓暫存資料夾的清理跟進去。
                let _ = files::remove(&old);
                Ok(target)
            }
            Err(error) => Err(error).at(path),
        }
    }

    fn keep(&mut self, path: &Path, relative: &str) -> Result<()> {
        let target = self.target(relative)?;
        // 專案內的 Skill 若是連結，連結指向的內容不會被動到，不需備份。
        if fs::symlink_metadata(path).at(path)?.is_dir() {
            files::copy_dir(path, &target, files::ASSET_LIMITS)
        } else if path.is_file() {
            fs::copy(path, &target).at(path).map(|_| ())
        } else {
            Ok(())
        }
    }

    fn prune(&self) {
        let mut all: Vec<_> = fs::read_dir(&self.root)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .collect();
        all.sort();
        // 先扣掉即將建立的這一份。
        let excess = (all.len() + 1).saturating_sub(self.kept);
        let removable = all.iter().filter(|path| self.source.as_ref() != Some(path));
        for old in removable.take(excess.min(PRUNED_PER_APPLY)) {
            let _ = files::remove(old);
        }
    }
}
