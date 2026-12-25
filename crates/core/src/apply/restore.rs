//! 列出套用時留下的備份，並還原選取的項目。
//! 還原不改動部署紀錄：內容若與上次寫入的不同，之後套用時會列為衝突，不會被直接蓋掉。

use super::*;

/// 一次備份的摘要；不比對現況，也不讀取設定檔內容。
#[derive(Debug, Clone, Serialize)]
pub struct BackupInfo {
    pub id: String,
    pub created_at: i64,
    pub skills: Vec<String>,
    pub configs: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BackupStatus {
    /// 目前沒有這個項目。
    Missing,
    /// 目前的內容不同，還原會取代它。
    Differs,
    Same,
    Invalid,
}

#[derive(Debug, Clone, Serialize)]
pub struct BackupItem {
    pub key: String,
    pub kind: &'static str,
    pub slot: String,
    pub name: String,
    pub target: String,
    pub status: BackupStatus,
    /// 可能含有金鑰；只提供有無，不提供內容。
    pub secret: bool,
    pub message: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct BackupDetail {
    pub items: Vec<BackupItem>,
    /// 已被 Git 追蹤的設定檔；還原含金鑰的項目前需要確認。
    pub tracked_secrets: Vec<String>,
    pub git_unknown: bool,
}

struct Found {
    item: BackupItem,
    step: Option<Step>,
}

impl App {
    pub fn backups(&self, project_id: i64) -> Result<Vec<BackupInfo>> {
        let (project, known) = {
            let conn = self.conn();
            (
                store::find_project(&conn, project_id)?,
                self.known_folders(&conn)?,
            )
        };
        let mut backups = Vec::new();
        for (id, dir) in self.backup_dirs(project_id)? {
            let mut skills = BTreeSet::new();
            for folder in skill_folders(&known, &dir)? {
                skills.extend(
                    entries(&dir.join(folder))?
                        .into_iter()
                        .map(|(name, _)| name),
                );
            }
            let configs: Vec<_> = config_files(&dir, project.global)?
                .into_iter()
                .map(|file| file.path)
                .collect();
            if skills.is_empty() && configs.is_empty() {
                continue;
            }
            backups.push(BackupInfo {
                created_at: created_at(&id),
                id,
                skills: skills.into_iter().collect(),
                configs,
            });
        }
        backups.reverse();
        Ok(backups)
    }

    pub fn backup_items(&self, project_id: i64, backup: &str) -> Result<BackupDetail> {
        let conn = self.conn();
        let project = store::find_project(&conn, project_id)?;
        let dir = self.find_backup(project_id, backup)?;
        let items: Vec<_> = self
            .read_backup(&conn, &project, &dir)?
            .into_iter()
            .map(|found| found.item)
            .collect();
        let (tracked_secrets, git_unknown) = tracked_secrets(&project, items.iter());
        Ok(BackupDetail {
            items,
            tracked_secrets,
            git_unknown,
        })
    }

    /// 還原選取的項目；目前的內容會先另外備份，原本的備份保留不動。
    pub fn restore(
        &self,
        project_id: i64,
        backup: &str,
        keys: &[String],
        allow_tracked_secrets: bool,
    ) -> Result<ApplyReport> {
        let conn = self.conn();
        let project = store::find_project(&conn, project_id)?;
        let root = Path::new(&project.path);
        if !root.is_dir() {
            return invalid(format!("資料夾不存在：{}", project.path));
        }
        let source = self.find_backup(project_id, backup)?;
        let steps: Vec<Step> = self
            .read_backup(&conn, &project, &source)?
            .into_iter()
            .filter(|found| keys.contains(&found.item.key))
            .filter_map(|found| found.step)
            .collect();
        let chosen = steps.iter().filter_map(|step| match &step.desired {
            Some(Desired {
                source: Source::Mcp { secret: true, .. },
                ..
            }) => Some(step.item.target.clone()),
            _ => None,
        });
        let (tracked, unknown) = check_tracked(root, chosen.collect());
        if !allow_tracked_secrets && (unknown || !tracked.is_empty()) {
            return invalid("設定檔可能已被 Git 追蹤，寫入機密值前需要確認");
        }

        let mut report = ApplyReport {
            // 選取後才變成相同或無法還原的項目。
            skipped: keys.len().saturating_sub(steps.len()),
            ..Default::default()
        };
        let mut current = Backup::new(
            self.backup_dir().join(project_id.to_string()),
            store::read_backups_kept(&conn)? as usize,
        );
        current.source = Some(source);
        let mut configs: BTreeMap<McpFile, Vec<Step>> = BTreeMap::new();
        for step in steps {
            let target = &step.item.target;
            match &step.key.0 {
                Slot::Mcp(file) => configs.entry(file.clone()).or_default().push(step),
                Slot::Skill(_) => {
                    match self.deploy_skill(&root.join(target), &step, &mut current) {
                        Ok(_) => report.changed += 1,
                        Err(error) => report.errors.push(FileError {
                            target: target.clone(),
                            message: error.to_string(),
                        }),
                    }
                }
            }
        }
        for (file, steps) in configs {
            match save_config(&project, &file, &steps, &mut current) {
                Ok(()) => report.changed += steps.len(),
                Err(error) => report.errors.push(FileError {
                    target: file.path,
                    message: error.to_string(),
                }),
            }
        }
        Ok(report)
    }

    /// 由舊到新；名稱開頭是建立時間。
    fn backup_dirs(&self, project_id: i64) -> Result<Vec<(String, PathBuf)>> {
        let mut dirs = entries(&self.backup_dir().join(project_id.to_string()))?;
        dirs.retain(|(_, path)| path.is_dir());
        dirs.sort_by_key(|(id, _)| created_at(id));
        Ok(dirs)
    }

    /// 只接受實際存在的備份名稱，避免用路徑跳出備份資料夾。
    fn find_backup(&self, project_id: i64, backup: &str) -> Result<PathBuf> {
        let dirs = self.backup_dirs(project_id)?;
        match dirs.into_iter().find(|(id, _)| id == backup) {
            Some((_, path)) => Ok(path),
            None => invalid("找不到這份備份，可能已被清理"),
        }
    }

    fn read_backup(&self, conn: &Connection, project: &Project, dir: &Path) -> Result<Vec<Found>> {
        let root = Path::new(&project.path);
        let mut found = Vec::new();
        for folder in skill_folders(&self.known_folders(conn)?, dir)? {
            for (name, path) in entries(&dir.join(&folder))? {
                let slot = Slot::Skill(folder.clone());
                let target = slot.target(&name);
                // 備份連結時只保留連結本身，不知道原本的內容是否還在。
                let is_dir = fs::symlink_metadata(&path).at(&path)?.is_dir();
                let content = if is_dir {
                    files::hash_dir(&path).and_then(|hash| {
                        let actual = self.hash_skill(&root.join(&target))?;
                        let source = Source::Skill {
                            dir: path,
                            id: None,
                            link: false,
                        };
                        Ok((hash.unwrap_or_default(), source, actual))
                    })
                } else {
                    invalid("這不是資料夾，請到備份資料夾手動處理")
                };
                found.push(describe(slot, name, target, content, None));
            }
        }
        for file in config_files(dir, project.global)? {
            let path = dir.join(backup_path(&file, project.global));
            let target = file.path.as_str();
            let old = files::read_optional(&path).and_then(|text| match text {
                None => Ok(Vec::new()),
                Some(text) if project.global => {
                    // 錯誤全文可能引用原始內容，其中有金鑰。
                    match serde_json::from_str::<Map<String, Value>>(&text) {
                        Ok(entries) => Ok(entries.into_iter().collect()),
                        Err(_) => invalid("備份檔的格式不正確"),
                    }
                }
                Some(text) => {
                    let file = ConfigFile::parse(file.format, &text)?;
                    let names = file.names().into_iter();
                    Ok(names
                        .filter_map(|name| file.get(&name).map(|entry| (name, entry)))
                        .collect())
                }
            });
            let old = match old {
                Ok(old) => old,
                Err(error) => {
                    let name = target.to_owned();
                    let content = Err(error);
                    found.push(describe(
                        Slot::Mcp(file.clone()),
                        name,
                        target.into(),
                        content,
                        None,
                    ));
                    continue;
                }
            };
            if old.is_empty() {
                continue;
            }
            let now = read_config(root, &file).map_err(|error| error.to_string());
            for (name, entry) in old {
                let note = self
                    .has_missing_asset(&entry)
                    .then(|| "使用的附檔已不在庫中，還原後可能無法啟動".to_owned());
                let content = match &now {
                    Ok(now) => Ok((
                        config::hash_value(&entry),
                        Source::Mcp {
                            secret: may_hold_secret(&entry),
                            entry,
                            asset: None,
                        },
                        now.get(&name).as_ref().map(config::hash_value),
                    )),
                    Err(message) => invalid(format!("目前的設定檔無法讀取：{message}")),
                };
                found.push(describe(
                    Slot::Mcp(file.clone()),
                    name,
                    target.into(),
                    content,
                    note,
                ));
            }
        }
        Ok(found)
    }

    fn known_folders(&self, conn: &Connection) -> Result<Vec<String>> {
        let agents = agent::read_agents(conn, self.home())?;
        let dirs = agents
            .into_iter()
            .flat_map(|agent| [agent.global_dir, agent.project_dir])
            .flatten();
        Ok(dirs.chain([SHARED.to_owned()]).collect())
    }

    /// 附檔依雜湊存放，舊版本不再使用後就會清掉。
    fn has_missing_asset(&self, value: &Value) -> bool {
        match value {
            Value::String(text) => {
                let path = Path::new(text);
                path.starts_with(self.asset_library()) && !path.exists()
            }
            Value::Array(list) => list.iter().any(|value| self.has_missing_asset(value)),
            Value::Object(map) => map.values().any(|value| self.has_missing_asset(value)),
            _ => false,
        }
    }
}

fn describe(
    slot: Slot,
    name: String,
    target: String,
    content: Result<(String, Source, Option<String>)>,
    note: Option<String>,
) -> Found {
    let (kind, slot_name) = slot.parts();
    let mut item = BackupItem {
        key: format!("{kind}:{slot_name}:{name}"),
        kind,
        slot: slot_name.clone(),
        name: name.clone(),
        target: target.clone(),
        status: BackupStatus::Invalid,
        secret: false,
        message: note,
    };
    let (hash, source, actual) = match content {
        Ok(content) => content,
        Err(error) => {
            item.message = Some(error.to_string());
            return Found { item, step: None };
        }
    };
    item.secret = matches!(source, Source::Mcp { secret: true, .. });
    let action = match &actual {
        None => Action::Add,
        Some(now) if *now == hash => {
            item.status = BackupStatus::Same;
            return Found { item, step: None };
        }
        Some(_) => Action::Update,
    };
    item.status = match action {
        Action::Add => BackupStatus::Missing,
        _ => BackupStatus::Differs,
    };
    let step = Step {
        item: PlanItem {
            key: item.key.clone(),
            kind,
            slot: slot_name,
            name: name.clone(),
            target,
            action,
            conflict: None,
            linked: false,
            note: None,
        },
        key: (slot, name),
        desired: Some(Desired {
            hash,
            source,
            note: None,
        }),
        actual,
    };
    Found {
        item,
        step: Some(step),
    }
}

fn tracked_secrets<'a>(
    project: &Project,
    items: impl Iterator<Item = &'a BackupItem>,
) -> (Vec<String>, bool) {
    let targets = items
        .filter(|item| item.secret && item.status != BackupStatus::Same)
        .map(|item| item.target.clone())
        .collect();
    check_tracked(Path::new(&project.path), targets)
}

/// 舊設定沒有記錄哪些值是機密，有環境變數或標頭就當成有。
fn may_hold_secret(entry: &Value) -> bool {
    ["env", "headers", "http_headers", "auth"]
        .iter()
        .any(|key| entry.get(key).is_some())
}

/// 備份中的設定檔；全域只備份被取代的項目。
fn backup_path(file: &McpFile, global: bool) -> String {
    if global {
        format!("{}.entries.json", file.path)
    } else {
        file.path.clone()
    }
}

/// 備份中的設定檔。早期的備份沒有記錄，只可能是內建的位置。
fn config_files(dir: &Path, global: bool) -> Result<BTreeSet<McpFile>> {
    let noted = files::read_optional(&dir.join(BACKUP_CONFIGS))?
        .and_then(|text| serde_json::from_str::<Vec<String>>(&text).ok());
    let mut configs: BTreeSet<McpFile> = match noted {
        Some(list) => list.iter().filter_map(|file| file.parse().ok()).collect(),
        None => Tool::ALL
            .iter()
            .map(|tool| config::builtin_file(*tool, global))
            .collect(),
    };
    configs.retain(|file| files::exists(&dir.join(backup_path(file, global))));
    Ok(configs)
}

/// 備份中放 Skill 的資料夾。Agent 的位置可能在備份之後改過，所以也從內容尋找。
fn skill_folders(known: &[String], backup: &Path) -> Result<BTreeSet<String>> {
    let mut folders: BTreeSet<String> = known
        .iter()
        .filter(|dir| backup.join(dir).is_dir())
        .cloned()
        .collect();
    find_folders(backup, "", 6, &mut folders)?;
    Ok(folders)
}

/// 找出直接含有 Skill 的資料夾；不跟隨連結。
fn find_folders(
    dir: &Path,
    relative: &str,
    depth: usize,
    found: &mut BTreeSet<String>,
) -> Result<()> {
    if depth == 0 || found.contains(relative) {
        return Ok(());
    }
    for (name, path) in entries(dir)? {
        if !fs::symlink_metadata(&path).at(&path)?.is_dir() {
            continue;
        }
        if path.join("SKILL.md").is_file() && !relative.is_empty() {
            found.insert(relative.to_owned());
            return Ok(());
        }
        let child = match relative {
            "" => name,
            _ => format!("{relative}/{name}"),
        };
        find_folders(&path, &child, depth - 1, found)?;
    }
    Ok(())
}

fn created_at(id: &str) -> i64 {
    id.split('-')
        .next()
        .and_then(|time| time.parse().ok())
        .unwrap_or(0)
}

/// 依名稱排序的內容；資料夾不存在時為空。
fn entries(dir: &Path) -> Result<Vec<(String, PathBuf)>> {
    let list = match fs::read_dir(dir) {
        Ok(list) => list,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error).at(dir),
    };
    let mut entries = Vec::new();
    for entry in list {
        let entry = entry.at(dir)?;
        if let Ok(name) = entry.file_name().into_string() {
            entries.push((name, entry.path()));
        }
    }
    entries.sort();
    Ok(entries)
}
