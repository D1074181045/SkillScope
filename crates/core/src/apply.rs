//! 比對「想要的狀態」、「上次寫入的紀錄」與「專案內的現況」，並套用差異。
//! 原則：只動自己寫入且未被改過的項目，其餘一律列為衝突，由使用者決定。

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::config::{self, ConfigFile};
use crate::files;
use crate::model::*;
use crate::store::{self, App};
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

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Slot {
    Skill(SkillGroup),
    Mcp(Tool),
}

impl Slot {
    fn parts(&self) -> (&'static str, &'static str) {
        match self {
            Self::Skill(group) => ("skill", group.as_str()),
            Self::Mcp(tool) => ("mcp", tool.as_str()),
        }
    }

    fn target(&self, name: &str, global: bool) -> String {
        match self {
            Self::Skill(group) => format!("{}/{name}", group.dir()),
            Self::Mcp(tool) => config::config_path(*tool, global).to_owned(),
        }
    }
}

pub(crate) type Key = (Slot, String);

enum Source {
    Skill(PathBuf),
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

/// 單一設定檔的現況；無法解析時整個檔案都不處理。
type Configs = BTreeMap<Tool, std::result::Result<ConfigFile, String>>;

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
        Ok(self.prepare(&conn, &project, false)?.plan)
    }

    pub fn apply(&self, project_id: i64, options: &ApplyOptions) -> Result<ApplyReport> {
        let conn = self.conn();
        let project = store::find_project(&conn, project_id)?;
        self.execute(&conn, &project, options, false)
    }

    /// 移除所有由 SkillScope 寫入的內容；啟用設定保留不變。
    pub fn uninstall(&self, project_id: i64, options: &ApplyOptions) -> Result<ApplyReport> {
        let conn = self.conn();
        let project = store::find_project(&conn, project_id)?;
        self.execute(&conn, &project, options, true)
    }

    fn desired(
        &self,
        conn: &Connection,
        project: &Project,
        errors: &mut Vec<FileError>,
    ) -> Result<(BTreeMap<Key, Desired>, BTreeSet<Key>)> {
        let mut desired = BTreeMap::new();
        // 算不出內容的項目保持現狀，不可當成「要移除」。
        let mut broken = BTreeSet::new();
        for choice in &project.skills {
            let used = project
                .tools
                .iter()
                .any(|tool| tool.skill_group(project.global) == choice.group);
            if used {
                let (name, hash) = store::find_skill(conn, choice.skill_id)?;
                let source = Source::Skill(self.skill_dir(choice.skill_id, &hash));
                desired.insert(
                    (Slot::Skill(choice.group), name),
                    Desired {
                        hash,
                        source,
                        note: None,
                    },
                );
            }
        }
        for choice in &project.mcps {
            if !project.tools.contains(&choice.tool) {
                continue;
            }
            let (input, asset) = store::find_mcp(conn, choice.mcp_id)?;
            let dir = asset
                .as_ref()
                .map(|hash| self.asset_dir(choice.mcp_id, hash));
            let dir = dir.as_ref().and_then(|dir| dir.to_str());
            let key = (Slot::Mcp(choice.tool), input.name.clone());
            match config::render(choice.tool, &input, dir) {
                Ok(mut entry) => {
                    if let Some(entry) = entry.as_object_mut() {
                        for (key, value) in store::find_extra(conn, project.id, *choice)? {
                            entry.entry(key).or_insert(value);
                        }
                    }
                    let note = (choice.tool == Tool::Claude && !input.cwd.is_empty())
                        .then(|| "Claude Code 沒有工作目錄（cwd）設定，已略過該欄位".to_owned());
                    let source = Source::Mcp {
                        asset: asset.map(|hash| Self::asset_key(choice.mcp_id, &hash)),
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
                        target: format!("{}（{}）", input.name, choice.tool.label()),
                        message: error.to_string(),
                    });
                    broken.insert(key);
                }
            }
        }
        Ok((desired, broken))
    }

    fn prepare(&self, conn: &Connection, project: &Project, uninstall: bool) -> Result<Work> {
        let root = Path::new(&project.path);
        if !root.is_dir() {
            return invalid(format!("資料夾不存在：{}", project.path));
        }
        let mut plan = Plan::default();
        let (mut desired, broken) = if uninstall {
            Default::default()
        } else {
            self.desired(conn, project, &mut plan.errors)?
        };
        let records = read_records(conn, project.id)?;
        let keys: BTreeSet<Key> = desired.keys().chain(records.keys()).cloned().collect();

        let mut configs = Configs::new();
        for (slot, _) in &keys {
            if let Slot::Mcp(tool) = slot
                && !configs.contains_key(tool)
            {
                let target = config::config_path(*tool, project.global);
                let parsed = files::read_optional(&root.join(target))
                    .and_then(|text| ConfigFile::parse(*tool, text.as_deref().unwrap_or("")))
                    .map_err(|error| error.to_string());
                if let Err(message) = &parsed {
                    plan.errors.push(FileError {
                        target: target.to_owned(),
                        message: message.clone(),
                    });
                }
                configs.insert(*tool, parsed);
            }
        }

        let mut steps = Vec::new();
        let mut secret_files = BTreeSet::new();
        for key in keys {
            if broken.contains(&key) {
                continue;
            }
            let (slot, name) = &key;
            let target = slot.target(name, project.global);
            let actual = match slot {
                Slot::Skill(_) => files::hash_dir(&root.join(&target))?,
                Slot::Mcp(tool) => match &configs[tool] {
                    Ok(file) => file.get(name).as_ref().map(config::hash_value),
                    Err(_) => continue,
                },
            };
            let wanted = desired.remove(&key);
            let record = records.get(&key);
            let (action, conflict) = match (&wanted, record, &actual) {
                (Some(_), _, None) => (Action::Add, None),
                (Some(_), None, Some(_)) => (Action::Conflict, Some(Conflict::Foreign)),
                (Some(want), Some(_), Some(now)) if want.hash == *now => (Action::Unchanged, None),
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
                slot: slot_name.to_owned(),
                name: name.clone(),
                target,
                action,
                conflict,
                note: match &wanted {
                    Some(wanted) => wanted
                        .note
                        .clone()
                        .or_else(|| duplicate_note(project, &key)),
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
        uninstall: bool,
    ) -> Result<ApplyReport> {
        let root = Path::new(&project.path);
        let Work { steps, plan } = self.prepare(conn, project, uninstall)?;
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
        let mut config_steps: BTreeMap<Tool, Vec<Step>> = BTreeMap::new();

        for step in steps {
            let resolution = options.resolutions.get(&step.item.key).copied();
            let (_, name) = &step.key;
            match (step.item.action, step.item.conflict, resolution) {
                (Action::Unchanged, ..) => {
                    match &step.desired {
                        Some(desired) => write_record(conn, project.id, &step.key, desired)?,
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
                Slot::Mcp(tool) => config_steps.entry(*tool).or_default().push(step),
                Slot::Skill(_) => {
                    let target = root.join(&step.item.target);
                    let result = deploy_skill(
                        &target,
                        step.desired.as_ref(),
                        &mut backup,
                        &step.item.target,
                    );
                    match result {
                        Ok(()) => {
                            finish(conn, project.id, &step)?;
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

        for (tool, steps) in config_steps {
            let target = config::config_path(tool, project.global);
            match save_config(project, tool, &steps, &mut backup) {
                Ok(()) => {
                    for step in &steps {
                        finish(conn, project.id, step)?;
                    }
                    report.changed += steps.len();
                }
                Err(error) => report.errors.push(FileError {
                    target: target.to_owned(),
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

/// 先在旁邊準備好完整內容再換上，避免專案內出現不完整的 Skill。
fn deploy_skill(
    target: &Path,
    desired: Option<&Desired>,
    backup: &mut Backup,
    relative: &str,
) -> Result<()> {
    let Some(Desired {
        source: Source::Skill(source),
        ..
    }) = desired
    else {
        return match files::exists(target) {
            true => backup.take(target, relative).map(|_| ()),
            false => Ok(()),
        };
    };
    let parent = target.parent().unwrap_or(target);
    fs::create_dir_all(parent).at(parent)?;
    let staging = tempfile::Builder::new()
        .prefix(".skillscope-")
        .tempdir_in(parent)
        .at(parent)?;
    let new = staging.path().join("new");
    // 庫中的內容匯入時已檢查過大小；從備份還原的可能是使用者自己的大型資料夾。
    files::copy_dir(source, &new, files::ASSET_LIMITS)?;
    let old = match files::exists(target) {
        true => Some(backup.take(target, relative)?),
        false => None,
    };
    if let Err(error) = fs::rename(&new, target) {
        if let Some(old) = old {
            let _ = fs::rename(&old, target)
                .or_else(|_| files::copy_dir(&old, target, files::ASSET_LIMITS));
        }
        return Err(error).at(target);
    }
    Ok(())
}

/// 重新讀取設定檔後只改指定的項目。全域設定檔可能同時被工具改寫，因此寫入前後都要核對。
fn save_config(project: &Project, tool: Tool, steps: &[Step], backup: &mut Backup) -> Result<()> {
    let root = Path::new(&project.path);
    let target = config::config_path(tool, project.global);
    let path = root.join(target);
    let read =
        |file: &ConfigFile, step: &Step| file.get(&step.key.1).as_ref().map(config::hash_value);
    let mut saved = false;
    for _ in 0..WRITE_ATTEMPTS {
        let text = files::read_optional(&path)?;
        let mut file = ConfigFile::parse(tool, text.as_deref().unwrap_or(""))?;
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
                }
            } else {
                backup.keep(&path, target)?;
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
        if project.global && tool == Tool::Claude {
            std::thread::sleep(Duration::from_millis(500));
            let text = files::read_optional(&path)?;
            let file = ConfigFile::parse(tool, text.as_deref().unwrap_or(""))?;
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

/// 全域的 `.agents/skills` 之外，Codex 與 Vibe 還會讀自己的資料夾。
fn duplicate_note(project: &Project, (slot, name): &Key) -> Option<String> {
    if !project.global || *slot != Slot::Skill(SkillGroup::Agents) {
        return None;
    }
    let also = |tool: Tool, dir: &str| {
        project.tools.contains(&tool)
            && files::exists(&Path::new(&project.path).join(dir).join(name))
    };
    let mut notes = Vec::new();
    if also(Tool::Codex, ".codex/skills") {
        notes.push("~/.codex/skills 也有同名 Skill，Codex 可能會讀到兩份");
    }
    if also(Tool::Vibe, ".vibe/skills") {
        notes.push("~/.vibe/skills 也有同名 Skill，Vibe 會優先使用那一份");
    }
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
        for (slot, name) in read_records(conn, project.id)?.into_keys() {
            let slash = if matches!(slot, Slot::Skill(_)) {
                "/"
            } else {
                ""
            };
            paths.insert(slot.target(&name, false) + slash);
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
            "skill" => Slot::Skill(slot.parse()?),
            _ => Slot::Mcp(slot.parse()?),
        };
        records.insert((slot, name), hash);
    }
    Ok(records)
}

fn finish(conn: &Connection, project_id: i64, step: &Step) -> Result<()> {
    match &step.desired {
        Some(desired) => write_record(conn, project_id, &step.key, desired),
        None => delete_record(conn, project_id, &step.key),
    }
}

fn write_record(conn: &Connection, project_id: i64, key: &Key, desired: &Desired) -> Result<()> {
    let asset = match &desired.source {
        Source::Mcp { asset, .. } => asset.as_deref(),
        Source::Skill(_) => None,
    };
    insert_record(conn, project_id, key, &desired.hash, asset)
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

/// 每次套用一個資料夾，第一次需要時才建立。
struct Backup {
    root: PathBuf,
    kept: usize,
    current: Option<PathBuf>,
    /// 正在還原的備份；清理時不可刪掉。
    source: Option<PathBuf>,
}

impl Backup {
    fn new(root: PathBuf, kept: usize) -> Self {
        Self {
            root,
            kept,
            current: None,
            source: None,
        }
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
