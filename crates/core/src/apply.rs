//! 比對「想要的狀態」、「上次寫入的紀錄」與「專案內的現況」，並套用差異。
//! 原則：只動自己寫入且未被改過的項目，其餘一律列為衝突，由使用者決定。

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::config::{self, ConfigFile};
use crate::files::{self, SKILL_LIMITS};
use crate::model::*;
use crate::store::{self, App};
use crate::{IoContext, Result, git, invalid};

const BACKUPS_KEPT: usize = 20;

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
enum Slot {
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

    fn target(&self, name: &str) -> String {
        match self {
            Self::Skill(group) => format!("{}/{name}", group.dir()),
            Self::Mcp(tool) => config::config_path(*tool).to_owned(),
        }
    }
}

type Key = (Slot, String);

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
    item: PlanItem,
}

struct Work {
    steps: Vec<Step>,
    configs: Configs,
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
                .any(|tool| tool.skill_group() == choice.group);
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
                Ok(entry) => {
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
            return invalid(format!("專案資料夾不存在：{}", project.path));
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
                let target = config::config_path(*tool);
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
            let target = slot.target(name);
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
                note: wanted.as_ref().and_then(|wanted| wanted.note.clone()),
            };
            if wanted.is_some() || actual.is_some() {
                plan.items.push(item.clone());
            }
            steps.push(Step {
                key,
                desired: wanted,
                item,
            });
        }

        if !secret_files.is_empty() && git::Repo::find(root).is_some() {
            let paths: Vec<_> = secret_files.into_iter().collect();
            match git::tracked(root, &paths) {
                Some(tracked) => plan.tracked_secrets = tracked,
                None => plan.git_unknown = true,
            }
        }
        Ok(Work {
            steps,
            configs,
            plan,
        })
    }

    fn execute(
        &self,
        conn: &Connection,
        project: &Project,
        options: &ApplyOptions,
        uninstall: bool,
    ) -> Result<ApplyReport> {
        let root = Path::new(&project.path);
        let Work {
            steps,
            mut configs,
            plan,
        } = self.prepare(conn, project, uninstall)?;
        if !options.allow_tracked_secrets && (plan.git_unknown || !plan.tracked_secrets.is_empty())
        {
            return invalid("設定檔可能已被 Git 追蹤，寫入機密值前需要確認");
        }
        let mut report = ApplyReport {
            errors: plan.errors,
            ..Default::default()
        };
        let mut backup = Backup::new(self.backup_dir().join(project.id.to_string()));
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
                    let conflict = step.item.conflict.is_some();
                    let result = deploy_skill(
                        &target,
                        step.desired.as_ref(),
                        conflict,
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
                    if step.desired.is_none() {
                        remove_empty_parents(root, &target);
                    }
                }
            }
        }

        for (tool, steps) in config_steps {
            let Some(Ok(file)) = configs.get_mut(&tool) else {
                continue;
            };
            for step in &steps {
                match &step.desired {
                    Some(Desired {
                        source: Source::Mcp { entry, .. },
                        ..
                    }) => {
                        file.set(&step.key.1, entry);
                    }
                    _ => file.remove(&step.key.1),
                }
            }
            let target = config::config_path(tool);
            match save_config(root, target, file, &mut backup) {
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

/// 先在旁邊準備好完整內容再換上，避免專案內出現不完整的 Skill。
fn deploy_skill(
    target: &Path,
    desired: Option<&Desired>,
    conflict: bool,
    backup: &mut Backup,
    relative: &str,
) -> Result<()> {
    if conflict {
        backup.keep(target, relative)?;
    }
    let Some(Desired {
        source: Source::Skill(source),
        ..
    }) = desired
    else {
        return files::remove(target);
    };
    let parent = target.parent().unwrap_or(target);
    fs::create_dir_all(parent).at(parent)?;
    let staging = tempfile::Builder::new()
        .prefix(".skillscope-")
        .tempdir_in(parent)
        .at(parent)?;
    let new = staging.path().join("new");
    files::copy_dir(source, &new, SKILL_LIMITS)?;
    let old = staging.path().join("old");
    let replaced = files::exists(target);
    if replaced {
        fs::rename(target, &old).at(target)?;
    }
    if let Err(error) = fs::rename(&new, target) {
        if replaced {
            let _ = fs::rename(&old, target);
        }
        return Err(error).at(target);
    }
    // 若舊的是連結，只移除連結，不可讓暫存資料夾的清理跟進去。
    let _ = files::remove(&old);
    Ok(())
}

fn save_config(root: &Path, target: &str, file: &ConfigFile, backup: &mut Backup) -> Result<()> {
    let path = root.join(target);
    if path.exists() {
        backup.keep(&path, target)?;
    }
    match file.to_text()? {
        Some(text) => files::write_atomic(&path, &text),
        None => {
            files::remove(&path)?;
            remove_empty_parents(root, &path);
            Ok(())
        }
    }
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
            paths.insert(slot.target(&name) + slash);
        }
    }
    repo.write_exclude(root, project.id, &paths.into_iter().collect::<Vec<_>>())
}

// ---- 部署紀錄 ----

fn read_records(conn: &Connection, project_id: i64) -> Result<BTreeMap<Key, String>> {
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
    let (kind, slot) = key.0.parts();
    let asset = match &desired.source {
        Source::Mcp { asset, .. } => asset.as_deref(),
        Source::Skill(_) => None,
    };
    conn.execute(
        "INSERT OR REPLACE INTO deployments (project_id, kind, slot, name, hash, asset, applied_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            project_id,
            kind,
            slot,
            key.1,
            desired.hash,
            asset,
            store::now()
        ],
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
    current: Option<PathBuf>,
}

impl Backup {
    fn new(root: PathBuf) -> Self {
        Self {
            root,
            current: None,
        }
    }

    fn keep(&mut self, path: &Path, relative: &str) -> Result<()> {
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
        for old in all.iter().rev().skip(BACKUPS_KEPT - 1) {
            let _ = files::remove(old);
        }
    }
}
