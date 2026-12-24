use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

use skillscope_core::*;
use tempfile::TempDir;

struct Env {
    _temp: TempDir,
    app: App,
    root: PathBuf,
    project: PathBuf,
    id: i64,
}

impl Env {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let root = dunce::canonicalize(temp.path()).unwrap();
        let project = root.join("my project");
        fs::create_dir(&project).unwrap();
        // 務必使用假的使用者資料夾，不可碰到真正的全域設定。
        let home = root.join("home");
        fs::create_dir(&home).unwrap();
        let app = App::open(&root.join("data"), Some(&home)).unwrap();
        let id = app.add_project(&project, Tool::ALL).unwrap();
        Self {
            _temp: temp,
            app,
            root,
            project,
            id,
        }
    }

    fn skill(&self, name: &str, body: &str) -> i64 {
        let dir = self.root.join("src").join(name);
        write(
            &dir.join("SKILL.md"),
            &format!("---\nname: {name}\ndescription: 測試\n---\n{body}"),
        );
        write(&dir.join("scripts/run.py"), "print(1)");
        let outcome = self.app.import_skills(&dir, true).unwrap();
        assert!(outcome[0].status != ImportStatus::Failed, "{outcome:?}");
        self.app
            .skills()
            .unwrap()
            .iter()
            .find(|skill| skill.name == name)
            .unwrap()
            .id
    }

    fn enable_skill(&self, skill_id: i64, group: SkillGroup, on: bool) {
        self.app
            .set_skill(self.id, SkillChoice { skill_id, group }, on)
            .unwrap();
    }

    fn enable_mcp(&self, mcp_id: i64, tools: &[Tool], on: bool) {
        for &tool in tools {
            self.app
                .set_mcp(self.id, McpChoice { mcp_id, tool }, on)
                .unwrap();
        }
    }

    fn apply(&self) -> ApplyReport {
        self.app.apply(self.id, &ApplyOptions::default()).unwrap()
    }

    fn resolve(&self, key: &str, resolution: Resolution) -> ApplyReport {
        let options = ApplyOptions {
            resolutions: [(key.to_owned(), resolution)].into(),
            ..Default::default()
        };
        self.app.apply(self.id, &options).unwrap()
    }

    fn actions(&self) -> Vec<(String, Action, Option<Conflict>)> {
        let plan = self.app.plan(self.id).unwrap();
        plan.items
            .into_iter()
            .map(|item| (item.key, item.action, item.conflict))
            .collect()
    }

    fn read(&self, path: &str) -> String {
        fs::read_to_string(self.project.join(path)).unwrap()
    }

    fn has(&self, path: &str) -> bool {
        self.project.join(path).exists()
    }

    fn git(&self, args: &[&str]) -> String {
        let output = Command::new("git")
            .arg("-C")
            .arg(&self.project)
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    }
}

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn stdio(name: &str) -> McpInput {
    McpInput {
        name: name.into(),
        transport: Transport::Stdio,
        command: "npx".into(),
        args: vec!["-y".into(), "a b".into()],
        env: vec![KeyValue {
            key: "API_KEY".into(),
            value: "s\"e\\c".into(),
            secret: true,
        }],
        cwd: String::new(),
        url: String::new(),
        headers: vec![],
    }
}

fn http(name: &str) -> McpInput {
    McpInput {
        name: name.into(),
        transport: Transport::Http,
        command: String::new(),
        args: vec![],
        env: vec![],
        cwd: String::new(),
        url: "https://example.com/mcp".into(),
        headers: vec![KeyValue {
            key: "Authorization".into(),
            value: "Bearer x".into(),
            secret: true,
        }],
    }
}

#[test]
fn full_cycle_leaves_nothing_behind() {
    let env = Env::new();
    let skill = env.skill("demo", "v1");
    let local = env.app.save_mcp(None, stdio("local")).unwrap();
    let remote = env.app.save_mcp(None, http("remote")).unwrap();
    env.enable_skill(skill, SkillGroup::Claude, true);
    env.enable_skill(skill, SkillGroup::Agents, true);
    env.enable_mcp(local, Tool::ALL, true);
    env.enable_mcp(remote, Tool::ALL, true);

    let report = env.apply();
    assert_eq!(
        (report.changed, report.skipped, report.errors.len()),
        (10, 0, 0)
    );
    assert_eq!(env.read(".claude/skills/demo/scripts/run.py"), "print(1)");
    assert!(env.has(".agents/skills/demo/SKILL.md"));

    let claude: serde_json::Value = serde_json::from_str(&env.read(".mcp.json")).unwrap();
    assert_eq!(claude["mcpServers"]["local"]["type"], "stdio");
    assert_eq!(claude["mcpServers"]["local"]["env"]["API_KEY"], "s\"e\\c");
    assert_eq!(claude["mcpServers"]["remote"]["type"], "http");
    let agy: serde_json::Value =
        serde_json::from_str(&env.read(".agents/mcp_config.json")).unwrap();
    assert_eq!(
        agy["mcpServers"]["remote"]["serverUrl"],
        "https://example.com/mcp"
    );
    let codex: toml_edit::DocumentMut = env.read(".codex/config.toml").parse().unwrap();
    assert_eq!(
        codex["mcp_servers"]["local"]["args"][1].as_str(),
        Some("a b")
    );
    assert_eq!(
        codex["mcp_servers"]["remote"]["http_headers"]["Authorization"].as_str(),
        Some("Bearer x")
    );
    let vibe: toml_edit::DocumentMut = env.read(".vibe/config.toml").parse().unwrap();
    let servers = vibe["mcp_servers"].as_array_of_tables().unwrap();
    assert_eq!(servers.get(0).unwrap()["command"][0].as_str(), Some("npx"));
    assert_eq!(
        servers.get(1).unwrap()["transport"].as_str(),
        Some("streamable-http")
    );

    // 套用後應該穩定，不會一直顯示待同步。
    assert!(
        env.actions()
            .iter()
            .all(|(_, action, _)| *action == Action::Unchanged)
    );
    assert_eq!(env.apply().changed, 0);

    env.app.uninstall(env.id, &ApplyOptions::default()).unwrap();
    assert_eq!(fs::read_dir(&env.project).unwrap().count(), 0);
}

#[test]
fn keeps_unmanaged_config() {
    let env = Env::new();
    let codex = "# 我的設定\nmodel = \"x\" # 註解\n\n[mcp_servers.mine]\ncommand = \"keep\"\n\n[tui]\na = 1\n";
    let vibe = "# 頂端\ntheme = \"dark\"\nmcp_servers = []\n\n[tools.bash]\nb = 2 # 保留\n";
    let json = "{\n  \"other\": 1,\n  \"mcpServers\": {\n    \"mine\": {\n      \"command\": \"keep\"\n    }\n  },\n  \"last\": true\n}\n";
    write(&env.project.join(".codex/config.toml"), codex);
    write(&env.project.join(".vibe/config.toml"), vibe);
    write(&env.project.join(".mcp.json"), json);
    let mcp = env.app.save_mcp(None, stdio("ours")).unwrap();
    env.enable_mcp(mcp, Tool::ALL, true);
    assert_eq!(env.apply().errors.len(), 0);

    let text = env.read(".codex/config.toml");
    assert!(
        text.contains("model = \"x\" # 註解") && text.contains("[mcp_servers.ours]"),
        "{text}"
    );
    let text = env.read(".vibe/config.toml");
    let parsed: toml_edit::DocumentMut = text.parse().unwrap();
    assert_eq!(parsed["theme"].as_str(), Some("dark"), "{text}");
    assert_eq!(parsed["tools"]["bash"]["b"].as_integer(), Some(2), "{text}");
    assert!(
        text.contains("# 頂端") && text.contains("[[mcp_servers]]"),
        "{text}"
    );

    env.enable_mcp(mcp, Tool::ALL, false);
    env.apply();
    assert_eq!(env.read(".codex/config.toml"), codex);
    assert_eq!(env.read(".mcp.json"), json);
    assert_eq!(
        env.read(".vibe/config.toml"),
        vibe.replace("mcp_servers = []\n", "")
    );
}

#[test]
fn foreign_items_need_consent() {
    let env = Env::new();
    write(
        &env.project.join(".claude/skills/demo/SKILL.md"),
        "使用者自己的",
    );
    write(
        &env.project.join(".mcp.json"),
        r#"{"mcpServers":{"local":{"command":"mine"}}}"#,
    );
    let skill = env.skill("demo", "v1");
    let mcp = env.app.save_mcp(None, stdio("local")).unwrap();
    env.enable_skill(skill, SkillGroup::Claude, true);
    env.enable_mcp(mcp, &[Tool::Claude], true);

    assert!(
        env.actions()
            .iter()
            .all(|(_, _, conflict)| *conflict == Some(Conflict::Foreign))
    );
    assert_eq!(env.apply().skipped, 2);
    assert_eq!(env.read(".claude/skills/demo/SKILL.md"), "使用者自己的");
    assert!(env.read(".mcp.json").contains("mine"));

    env.resolve("skill:claude:demo", Resolution::Overwrite);
    assert!(env.read(".claude/skills/demo/SKILL.md").contains("v1"));
    let backups = env.root.join("data/backups").join(env.id.to_string());
    let backup = fs::read_dir(backups)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let kept = fs::read_to_string(backup.join(".claude/skills/demo/SKILL.md")).unwrap();
    assert_eq!(kept, "使用者自己的");
}

#[test]
fn modified_items_need_consent() {
    let env = Env::new();
    let skill = env.skill("demo", "v1");
    env.enable_skill(skill, SkillGroup::Claude, true);
    env.apply();

    // 庫中更新、專案未改：直接更新。
    env.skill("demo", "v2");
    assert_eq!(env.actions()[0].1, Action::Update);
    env.apply();
    assert!(env.read(".claude/skills/demo/SKILL.md").contains("v2"));

    // 兩邊都改：衝突。
    write(
        &env.project.join(".claude/skills/demo/SKILL.md"),
        "手動修改",
    );
    env.skill("demo", "v3");
    assert_eq!(env.actions()[0].2, Some(Conflict::Modified));
    assert_eq!(env.apply().skipped, 1);

    // 取消啟用也不會直接刪掉改過的內容；可選擇保留並停止管理。
    env.enable_skill(skill, SkillGroup::Claude, false);
    assert_eq!(env.actions()[0].2, Some(Conflict::ModifiedRemoval));
    assert_eq!(env.apply().skipped, 1);
    env.resolve("skill:claude:demo", Resolution::Release);
    assert_eq!(env.read(".claude/skills/demo/SKILL.md"), "手動修改");
    assert!(env.actions().is_empty());
}

#[test]
fn removed_skill_is_moved_to_backup() {
    let env = Env::new();
    let skill = env.skill("demo", "v1");
    env.enable_skill(skill, SkillGroup::Claude, true);
    env.apply();
    env.enable_skill(skill, SkillGroup::Claude, false);
    assert_eq!(env.apply().changed, 1);
    assert!(!env.has(".claude"));

    let backups = env.root.join("data/backups").join(env.id.to_string());
    let backup = fs::read_dir(backups).unwrap().next().unwrap().unwrap();
    let kept = backup.path().join(".claude/skills/demo/SKILL.md");
    assert!(fs::read_to_string(kept).unwrap().contains("v1"));
}

#[test]
fn backups_are_pruned_gradually_to_the_chosen_count() {
    let env = Env::new();
    assert!(env.app.set_backups_kept(0).is_err());
    assert!(env.app.set_backups_kept(101).is_err());
    let backups = env.root.join("data/backups").join(env.id.to_string());
    for index in 0..6 {
        write(&backups.join(format!("0{index}-old/file")), "x");
    }
    env.app.set_backups_kept(3).unwrap();
    let skill = env.skill("demo", "v1");
    let mut counts = Vec::new();
    for _ in 0..4 {
        env.enable_skill(skill, SkillGroup::Claude, true);
        env.apply();
        env.enable_skill(skill, SkillGroup::Claude, false);
        env.apply();
        counts.push(fs::read_dir(&backups).unwrap().count());
    }
    assert_eq!(counts, [5, 4, 3, 3]);
    assert!(!backups.join("05-old").exists());
}

fn keys(env: &Env, id: i64, backup: &str) -> Vec<(String, BackupStatus)> {
    let detail = env.app.backup_items(id, backup).unwrap();
    detail
        .items
        .into_iter()
        .map(|item| (item.key, item.status))
        .collect()
}

#[test]
fn restores_selected_items_from_backup() {
    let env = Env::new();
    let skill = "skill:claude:demo".to_owned();
    let mine = "mcp:claude:local".to_owned();
    write(
        &env.project.join(".claude/skills/demo/SKILL.md"),
        "使用者自己的",
    );
    write(
        &env.project.join(".mcp.json"),
        r#"{"other":1,"mcpServers":{"local":{"command":"mine"},"keep":{"command":"k"}}}"#,
    );
    let id = env.skill("demo", "v1");
    let mcp = env.app.save_mcp(None, stdio("local")).unwrap();
    env.enable_skill(id, SkillGroup::Claude, true);
    env.enable_mcp(mcp, &[Tool::Claude], true);
    let options = ApplyOptions {
        resolutions: [
            (skill.clone(), Resolution::Overwrite),
            (mine.clone(), Resolution::Overwrite),
        ]
        .into(),
        ..Default::default()
    };
    assert_eq!(env.app.apply(env.id, &options).unwrap().changed, 2);

    let backups = env.app.backups(env.id).unwrap();
    assert_eq!(backups.len(), 1);
    assert_eq!(backups[0].skills, ["demo"]);
    assert_eq!(backups[0].configs, [".mcp.json"]);
    let backup = &backups[0].id;
    assert_eq!(
        keys(&env, env.id, backup),
        [
            (skill.clone(), BackupStatus::Differs),
            (mine.clone(), BackupStatus::Differs),
            ("mcp:claude:keep".to_owned(), BackupStatus::Same),
        ]
    );
    // 套用後才加入的其他設定不受影響。
    let text = env
        .read(".mcp.json")
        .replace("\"other\": 1", "\"other\": 2");
    write(&env.project.join(".mcp.json"), &text);

    let chosen = [skill.clone(), mine.clone()];
    let report = env.app.restore(env.id, backup, &chosen, false).unwrap();
    assert_eq!((report.changed, report.errors.len()), (2, 0), "{report:?}");
    assert_eq!(env.read(".claude/skills/demo/SKILL.md"), "使用者自己的");
    let text = env.read(".mcp.json");
    assert!(
        text.contains("mine") && text.contains("\"other\": 2"),
        "{text}"
    );

    // 還原前的內容另外備份，原本的備份仍在；之後套用要先經過同意。
    let after = env.app.backups(env.id).unwrap();
    assert_eq!(after.len(), 2);
    assert!(
        keys(&env, env.id, backup)
            .iter()
            .all(|(_, status)| *status == BackupStatus::Same)
    );
    assert!(
        env.actions()
            .iter()
            .all(|(_, _, conflict)| *conflict == Some(Conflict::Modified))
    );
    let undo = &after.iter().find(|item| item.id != *backup).unwrap().id;
    env.app.restore(env.id, undo, &chosen, false).unwrap();
    assert!(
        env.actions()
            .iter()
            .all(|(_, action, _)| *action == Action::Unchanged)
    );
}

#[test]
fn restoring_never_prunes_its_own_source() {
    let env = Env::new();
    for name in ["one", "two"] {
        let id = env.skill(name, "v1");
        env.enable_skill(id, SkillGroup::Claude, true);
    }
    env.apply();
    for name in ["one", "two"] {
        env.skill(name, "v2");
    }
    env.apply();
    env.app.set_backups_kept(1).unwrap();
    let backup = env.app.backups(env.id).unwrap()[0].id.clone();
    let chosen = ["skill:claude:one".to_owned(), "skill:claude:two".to_owned()];
    let report = env.app.restore(env.id, &backup, &chosen, false).unwrap();
    assert_eq!((report.changed, report.errors.len()), (2, 0), "{report:?}");
    for name in ["one", "two"] {
        assert!(
            env.read(&format!(".claude/skills/{name}/SKILL.md"))
                .contains("v1")
        );
    }
    assert!(env.app.backup_items(env.id, "../1").is_err());
}

#[test]
fn restoring_tracked_secrets_needs_consent() {
    let env = Env::new();
    env.git(&["init", "-q"]);
    write(
        &env.project.join(".mcp.json"),
        r#"{"mcpServers":{"local":{"command":"mine","env":{"KEY":"example"}}}}"#,
    );
    env.git(&["add", ".mcp.json"]);
    let mut plain = stdio("local");
    plain.env.clear();
    let mcp = env.app.save_mcp(None, plain).unwrap();
    env.enable_mcp(mcp, &[Tool::Claude], true);
    let key = "mcp:claude:local".to_owned();
    env.resolve(&key, Resolution::Overwrite);
    let backup = env.app.backups(env.id).unwrap()[0].id.clone();
    let detail = env.app.backup_items(env.id, &backup).unwrap();
    assert_eq!(detail.tracked_secrets, [".mcp.json"]);
    let chosen = [key];
    assert!(env.app.restore(env.id, &backup, &chosen, false).is_err());
    assert!(!env.read(".mcp.json").contains("example"));
    env.app.restore(env.id, &backup, &chosen, true).unwrap();
    assert!(env.read(".mcp.json").contains("example"));
}

#[test]
fn restores_global_entries_for_every_tool() {
    let env = Env::new();
    write(&env.home(".claude.json"), CLAUDE_JSON);
    write(&env.home(".codex/config.toml"), "model = \"x\" # 註解\n");
    let global = env.global().id;
    let mcp = env.app.save_mcp(None, stdio("local")).unwrap();
    for &tool in Tool::ALL {
        env.app
            .set_mcp(global, McpChoice { mcp_id: mcp, tool }, true)
            .unwrap();
    }
    env.apply_global();
    let before = env.read_home(".codex/config.toml");
    env.app.delete_mcp(mcp).unwrap();
    assert_eq!(env.apply_global().changed, 4);
    assert!(!env.read_home(".codex/config.toml").contains("local"));

    let backup = env.app.backups(global).unwrap()[0].id.clone();
    let items = keys(&env, global, &backup);
    assert_eq!(items.len(), 4);
    assert!(
        items
            .iter()
            .all(|(_, status)| *status == BackupStatus::Missing)
    );
    let chosen: Vec<_> = items.into_iter().map(|(key, _)| key).collect();
    let report = env.app.restore(global, &backup, &chosen, false).unwrap();
    assert_eq!((report.changed, report.errors.len()), (4, 0), "{report:?}");
    assert_eq!(env.read_home(".codex/config.toml"), before);
    let text = env.read_home(".claude.json");
    assert!(text.contains("\"local\"") && text.contains("0.12345678901234567890"));
    assert!(
        keys(&env, global, &backup)
            .iter()
            .all(|(_, status)| *status == BackupStatus::Same)
    );
    // 已不在庫中的項目還原後就是使用者自己的，不會再被移除。
    assert!(env.app.plan(global).unwrap().items.is_empty());
}

#[cfg(windows)]
fn walk(dir: &Path) -> Vec<PathBuf> {
    fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .flat_map(|path| {
            if path.is_dir() {
                walk(&path)
            } else {
                vec![path]
            }
        })
        .collect()
}

/// 檔案被占用時必須整個保留；逐檔刪除會留下半套內容。
#[cfg(windows)]
#[test]
fn locked_skill_is_left_whole() {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_SHARE_READ: u32 = 1;

    let env = Env::new();
    let skill = env.skill("demo", "v1");
    env.enable_skill(skill, SkillGroup::Claude, true);
    env.apply();
    let dir = env.project.join(".claude/skills/demo");
    let files = || {
        let mut names: Vec<_> = walk(&dir);
        names.sort();
        names
    };
    let before = files();
    assert!(before.len() > 1);
    let lock = fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(dir.join("SKILL.md"))
        .unwrap();
    env.enable_skill(skill, SkillGroup::Claude, false);
    assert_eq!(env.apply().errors.len(), 1);
    assert_eq!(files(), before);

    drop(lock);
    assert_eq!(env.actions()[0].1, Action::Remove);
    assert!(env.apply().errors.is_empty());
    assert!(!env.has(".claude"));
}

#[test]
fn python_cache_is_not_a_modification() {
    let env = Env::new();
    let skill = env.skill("demo", "v1");
    env.enable_skill(skill, SkillGroup::Claude, true);
    env.apply();
    write(
        &env.project
            .join(".claude/skills/demo/scripts/__pycache__/run.pyc"),
        "x",
    );
    assert_eq!(env.actions()[0].1, Action::Unchanged);
}

#[test]
fn deleting_from_library_removes_from_project() {
    let env = Env::new();
    let skill = env.skill("demo", "v1");
    let mcp = env.app.save_mcp(None, stdio("old-name")).unwrap();
    env.enable_skill(skill, SkillGroup::Agents, true);
    env.enable_mcp(mcp, &[Tool::Codex], true);
    env.apply();
    env.app.delete_skill(skill).unwrap();
    env.app.save_mcp(Some(mcp), stdio("new-name")).unwrap();
    env.apply();
    assert!(!env.has(".agents"));
    let text = env.read(".codex/config.toml");
    assert!(text.contains("new-name") && !text.contains("old-name"));
}

#[test]
fn broken_config_is_left_alone() {
    let env = Env::new();
    write(&env.project.join(".mcp.json"), "{ 壞掉");
    let mcp = env.app.save_mcp(None, stdio("local")).unwrap();
    env.enable_mcp(mcp, &[Tool::Claude, Tool::Codex], true);
    let report = env.apply();
    assert_eq!((report.changed, report.errors.len()), (1, 1));
    assert_eq!(env.read(".mcp.json"), "{ 壞掉");
    assert!(env.has(".codex/config.toml"));
}

#[test]
fn asset_path_is_expanded_and_kept_while_in_use() {
    let env = Env::new();
    let mut input = stdio("tool");
    input.command = "node".into();
    input.args = vec!["{{MCP_DIR}}/server.js".into()];
    let mcp = env.app.save_mcp(None, input).unwrap();
    env.enable_mcp(mcp, &[Tool::Claude], true);
    // 沒有附檔時回報錯誤，不寫入。
    let report = env.apply();
    assert_eq!((report.changed, report.errors.len()), (0, 1));

    let source = env.root.join("server.js");
    write(&source, "// v1");
    env.app.set_mcp_asset(mcp, &source).unwrap();
    env.apply();
    let path = || {
        let json: serde_json::Value = serde_json::from_str(&env.read(".mcp.json")).unwrap();
        PathBuf::from(json["mcpServers"]["tool"]["args"][0].as_str().unwrap())
    };
    let first = path();
    assert_eq!(fs::read_to_string(&first).unwrap(), "// v1");

    // 更新附檔後，尚未同步的專案仍指向舊檔，舊檔必須留著。
    write(&source, "// v2");
    env.app.set_mcp_asset(mcp, &source).unwrap();
    assert!(first.exists());
    env.apply();
    assert_eq!(fs::read_to_string(path()).unwrap(), "// v2");
    assert!(!first.exists());

    // 附檔消失時不可把既有設定當成要移除。
    env.app.clear_mcp_asset(mcp).unwrap();
    assert_eq!(env.apply().errors.len(), 1);
    assert!(path().exists());
}

#[test]
fn git_exclude_and_tracked_secrets() {
    let env = Env::new();
    env.git(&["init", "-q"]);
    let exclude = env.project.join(".git/info/exclude");
    write(&exclude, "# 使用者內容\nkeep.txt\n");
    let skill = env.skill("demo", "v1");
    let mcp = env.app.save_mcp(None, stdio("local")).unwrap();
    env.enable_skill(skill, SkillGroup::Claude, true);
    env.enable_mcp(mcp, Tool::ALL, true);
    env.apply();
    assert_eq!(env.git(&["status", "--porcelain"]), "");
    assert!(
        fs::read_to_string(&exclude)
            .unwrap()
            .starts_with("# 使用者內容\nkeep.txt\n")
    );

    env.app
        .update_project(env.id, "p", Tool::ALL, false)
        .unwrap();
    env.apply();
    assert_eq!(
        fs::read_to_string(&exclude).unwrap(),
        "# 使用者內容\nkeep.txt\n"
    );

    // 已被追蹤的設定檔：寫入機密前需要確認。
    env.git(&["add", ".mcp.json"]);
    let mut changed = stdio("local");
    changed.args.clear();
    env.app.save_mcp(Some(mcp), changed).unwrap();
    assert_eq!(env.app.plan(env.id).unwrap().tracked_secrets, [".mcp.json"]);
    assert!(env.app.apply(env.id, &ApplyOptions::default()).is_err());
    let options = ApplyOptions {
        allow_tracked_secrets: true,
        ..Default::default()
    };
    assert_eq!(env.app.apply(env.id, &options).unwrap().changed, 4);
}

#[test]
fn unselected_tool_is_ignored() {
    let env = Env::new();
    let skill = env.skill("demo", "v1");
    env.enable_skill(skill, SkillGroup::Claude, true);
    env.enable_skill(skill, SkillGroup::Agents, true);
    env.app
        .update_project(env.id, "p", &[Tool::Vibe], true)
        .unwrap();
    env.apply();
    assert!(!env.has(".claude") && env.has(".agents/skills/demo"));
}

#[test]
fn import_zip_and_rejects_escape() {
    let env = Env::new();
    let zip = |name: &str, files: &[(&str, &str)]| {
        let path = env.root.join(name);
        let mut writer = zip::ZipWriter::new(fs::File::create(&path).unwrap());
        for (name, text) in files {
            writer
                .start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            writer.write_all(text.as_bytes()).unwrap();
        }
        writer.finish().unwrap();
        path
    };
    let head = |name: &str| format!("---\nname: {name}\ndescription: 使用時機: 有冒號\n---\n");
    let good = zip(
        "good.zip",
        &[
            ("pack/a/SKILL.md", &head("a")),
            ("pack/b/SKILL.md", &head("b")),
            ("pack/c/SKILL.md", "x"),
        ],
    );
    let outcomes = env.app.import_skills(&good, false).unwrap();
    let statuses: Vec<_> = outcomes.iter().map(|outcome| outcome.status).collect();
    assert_eq!(
        statuses,
        [
            ImportStatus::Added,
            ImportStatus::Added,
            ImportStatus::Failed
        ]
    );
    assert_eq!(env.app.skills().unwrap()[0].description, "使用時機: 有冒號");

    let changed = zip("changed.zip", &[("SKILL.md", &(head("a") + "new"))]);
    assert_eq!(
        env.app.import_skills(&changed, false).unwrap()[0].status,
        ImportStatus::Exists
    );
    assert_eq!(
        env.app.import_skills(&changed, true).unwrap()[0].status,
        ImportStatus::Updated
    );

    let evil = zip(
        "evil.zip",
        &[("../../evil.txt", "x"), ("SKILL.md", &head("evil"))],
    );
    assert!(env.app.import_skills(&evil, false).is_err());
    for name in ["../x", "CON", "a/b", "a."] {
        let bad = zip("bad.zip", &[("SKILL.md", &head(name))]);
        assert_eq!(
            env.app.import_skills(&bad, false).unwrap()[0].status,
            ImportStatus::Failed
        );
    }
}

#[test]
fn linked_skill_target_is_not_followed() {
    let env = Env::new();
    let outside = env.root.join("outside");
    write(&outside.join("SKILL.md"), "外部");
    let link = env.project.join(".claude/skills/demo");
    fs::create_dir_all(link.parent().unwrap()).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside, &link).unwrap();
    #[cfg(windows)]
    assert!(
        Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(&link)
            .arg(&outside)
            .output()
            .unwrap()
            .status
            .success()
    );
    let skill = env.skill("demo", "v1");
    env.enable_skill(skill, SkillGroup::Claude, true);
    assert_eq!(env.actions()[0].2, Some(Conflict::Foreign));
    let report = env.resolve("skill:claude:demo", Resolution::Overwrite);
    assert_eq!(report.errors.len(), 0, "{report:?}");
    assert!(env.read(".claude/skills/demo/SKILL.md").contains("v1"));
    assert_eq!(
        fs::read_to_string(outside.join("SKILL.md")).unwrap(),
        "外部"
    );
}

#[test]
fn parses_common_mcp_json() {
    let list = parse_mcp_json(
        r#"{"mcpServers":{"my server":{"command":"npx","args":["-y","x"],"env":{"GITHUB_TOKEN":"t","MODE":"a"}},
            "r":{"serverUrl":"https://e.com"},"s":{"type":"sse","url":"https://e.com/sse"}}}"#,
    )
    .unwrap();
    assert_eq!(list[0].name, "my-server");
    assert!(list[0].env[0].secret && !list[0].env[1].secret);
    assert_eq!(list[1].transport, Transport::Http);
    assert_eq!(list[2].transport, Transport::Sse);
    assert!(parse_mcp_json("[]").is_err());
    assert!(parse_mcp_json(r#"{"a":1}"#).is_err());
}

#[test]
fn sse_only_for_claude() {
    let env = Env::new();
    let mut input = http("s");
    input.transport = Transport::Sse;
    let mcp = env.app.save_mcp(None, input).unwrap();
    env.enable_mcp(mcp, &[Tool::Claude], true);
    let choice = McpChoice {
        mcp_id: mcp,
        tool: Tool::Codex,
    };
    assert!(env.app.set_mcp(env.id, choice, true).is_err());
}

// ---- 全域 ----

impl Env {
    fn global(&self) -> Project {
        self.app
            .projects()
            .unwrap()
            .into_iter()
            .find(|project| project.global)
            .unwrap()
    }

    fn home(&self, path: &str) -> PathBuf {
        self.root.join("home").join(path)
    }

    fn read_home(&self, path: &str) -> String {
        fs::read_to_string(self.home(path)).unwrap()
    }

    fn apply_global(&self) -> ApplyReport {
        self.app
            .apply(self.global().id, &ApplyOptions::default())
            .unwrap()
    }
}

fn skill_text(name: &str, body: &str) -> String {
    format!("---\nname: {name}\ndescription: 測試\n---\n{body}")
}

/// 模擬工具自己的狀態：高精度數字、不成對的跳脫字元與各種縮排都必須保持原樣。
const CLAUDE_JSON: &str = r#"{
  "cost": 0.12345678901234567890,
  "big": 123456789012345678901234567890,
  "history": ["截斷的表情 \ud83d", {"a":1,   "b":[ ]}],
  "mcpServers": {
    "mine": {
      "command": "keep"
    }
  },
  "projects": {
      "C:/x": { "mcpServers": {} }
  }
}"#;

#[test]
fn global_cycle_keeps_other_settings() {
    let env = Env::new();
    write(&env.home(".claude.json"), CLAUDE_JSON);
    write(&env.home(".codex/config.toml"), "model = \"x\" # 註解\n");
    let global = env.global().id;
    let skill = env.skill("demo", "v1");
    let mcp = env.app.save_mcp(None, stdio("local")).unwrap();
    for &group in SkillGroup::ALL {
        env.app
            .set_skill(
                global,
                SkillChoice {
                    skill_id: skill,
                    group,
                },
                true,
            )
            .unwrap();
    }
    for &tool in Tool::ALL {
        env.app
            .set_mcp(global, McpChoice { mcp_id: mcp, tool }, true)
            .unwrap();
    }
    let plan = env.app.plan(global).unwrap();
    assert_eq!(plan.secret_files.len(), 4);
    let report = env.apply_global();
    assert_eq!((report.changed, report.errors.len()), (7, 0), "{report:?}");
    for path in [
        ".claude/skills/demo/SKILL.md",
        ".agents/skills/demo/SKILL.md",
        ".gemini/config/skills/demo/SKILL.md",
    ] {
        assert!(env.read_home(path).contains("v1"));
    }
    let text = env.read_home(".claude.json");
    let added = "    },\n    \"local\": {\n      \"type\": \"stdio\",\n      \"command\": \"npx\",";
    assert!(text.contains(added), "{text}");
    assert!(
        env.read_home(".gemini/config/mcp_config.json")
            .contains("\"local\"")
    );
    assert!(
        env.read_home(".vibe/config.toml")
            .contains("[[mcp_servers]]")
    );
    assert!(
        env.app
            .plan(global)
            .unwrap()
            .items
            .iter()
            .all(|item| item.action == Action::Unchanged)
    );
    // 專案不受影響。
    assert!(env.actions().is_empty());

    for &group in SkillGroup::ALL {
        env.app
            .set_skill(
                global,
                SkillChoice {
                    skill_id: skill,
                    group,
                },
                false,
            )
            .unwrap();
    }
    for &tool in Tool::ALL {
        env.app
            .set_mcp(global, McpChoice { mcp_id: mcp, tool }, false)
            .unwrap();
    }
    assert_eq!(env.apply_global().changed, 7);
    assert_eq!(env.read_home(".claude.json"), CLAUDE_JSON);
    assert_eq!(
        env.read_home(".codex/config.toml"),
        "model = \"x\" # 註解\n"
    );
    assert_eq!(env.read_home(".gemini/config/mcp_config.json"), "{}\n");
    assert!(env.home(".claude/skills").is_dir() && !env.home(".claude/skills/demo").exists());

    // 備份只含被取代的項目，不含工具的其他資料。
    let backups = env.root.join("data/backups").join(global.to_string());
    let backup = fs::read_dir(backups)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let kept = fs::read_to_string(backup.join(".claude.json.entries.json")).unwrap();
    assert!(kept.contains("\"local\"") && !kept.contains("history") && !kept.contains("mine"));
    assert!(!backup.join(".claude.json").exists());
}

#[test]
fn global_scope_is_guarded() {
    let env = Env::new();
    let global = env.global().id;
    let skill = env.skill("demo", "v1");
    let choice = SkillChoice {
        skill_id: skill,
        group: SkillGroup::Antigravity,
    };
    assert!(env.app.set_skill(env.id, choice, true).is_err());
    assert!(env.app.delete_project(global).is_err());
    assert!(env.app.add_project(&env.home(""), Tool::ALL).is_err());
    env.app
        .update_project(global, "改名", &[Tool::Codex, Tool::Vibe], true)
        .unwrap();
    let project = env.global();
    assert_eq!(
        (project.name.as_str(), project.git_exclude),
        ("全域", false)
    );

    // 沒勾選 Antigravity 時不寫入它的資料夾；同名的舊位置會提醒。
    write(&env.home(".codex/skills/demo/SKILL.md"), "舊的");
    env.app.set_skill(global, choice, true).unwrap();
    env.app
        .set_skill(
            global,
            SkillChoice {
                group: SkillGroup::Agents,
                ..choice
            },
            true,
        )
        .unwrap();
    let plan = env.app.plan(global).unwrap();
    assert_eq!(plan.items.len(), 1);
    assert!(
        plan.items[0]
            .note
            .as_ref()
            .unwrap()
            .contains("~/.codex/skills")
    );
    env.apply_global();
    assert!(env.home(".agents/skills/demo").exists() && !env.home(".gemini").exists());
    assert_eq!(env.read_home(".codex/skills/demo/SKILL.md"), "舊的");
}

#[test]
fn collects_existing_global_items() {
    let env = Env::new();
    let (v1, v2) = (skill_text("demo", "v1"), skill_text("demo", "v2"));
    write(&env.home(".claude/skills/demo/SKILL.md"), &v1);
    write(&env.home(".agents/skills/demo/SKILL.md"), &v1);
    write(&env.home(".gemini/config/skills/demo/SKILL.md"), &v2);
    write(
        &env.home(".codex/skills/other/SKILL.md"),
        &skill_text("other", ""),
    );
    write(
        &env.home(".codex/skills/.system/x/SKILL.md"),
        &skill_text("x", ""),
    );
    write(
        &env.home(".claude/skills/folder/SKILL.md"),
        &skill_text("renamed", ""),
    );
    write(&env.home(".claude/skills/bad/SKILL.md"), "x");
    let claude = r#"{"numStartups":3,"mcpServers":{"same":{"type":"stdio","command":"run"},"off":{"command":"x","disabled":true},"bad name":{"command":"x"}}}"#;
    write(&env.home(".claude.json"), claude);
    let codex = "[mcp_servers.same]\ncommand = \"run\"\nstartup_timeout_sec = 9\nenabled = true\nenv_vars = [\"A\"]\n";
    write(&env.home(".codex/config.toml"), codex);
    let vibe = "[[mcp_servers]]\nname = \"web\"\ntransport = \"streamable-http\"\nurl = \"https://e.com/m?key=1\"\nauth = { type = \"static\", headers = { Authorization = \"t\" } }\n";
    write(&env.home(".vibe/config.toml"), vibe);

    let items = env.app.scan_global().unwrap();
    let find = |location: &str, name: &str| {
        items
            .iter()
            .find(|item| item.location == location && item.name == name)
            .unwrap_or_else(|| panic!("{location} {name} {items:#?}"))
    };
    let usable: Vec<_> = items
        .iter()
        .filter(|item| item.status != ItemStatus::Invalid)
        .collect();
    assert_eq!(usable.len(), 8, "{items:#?}");
    assert_eq!(items.len(), 11, "{items:#?}");
    let first = find(".claude/skills/demo", "demo");
    let second = find(".agents/skills/demo", "demo");
    let third = find(".gemini/config/skills/demo", "demo");
    let extra = find(".codex/config.toml", "same");
    assert!(first.takeover && !find(".codex/skills/other", "other").takeover);
    assert!(!find(".claude/skills/folder", "renamed").takeover);
    assert!(
        extra
            .message
            .as_ref()
            .unwrap()
            .contains("startup_timeout_sec")
    );
    assert_eq!(
        find(".vibe/config.toml", "web").description,
        "https://e.com/m"
    );

    // 同名不同內容不能一起選；過期或無法使用的項目會被拒絕。
    let collect = |items: &[&GlobalItem]| {
        env.app.collect_global(
            &items
                .iter()
                .map(|item| item.key.clone())
                .collect::<Vec<_>>(),
        )
    };
    assert!(collect(&[first, third]).is_err());
    assert!(collect(&[find(".claude.json", "off")]).is_err());
    assert!(env.app.collect_global(&["skill:x:1".into()]).is_err());
    assert!(env.app.skills().unwrap().is_empty());

    let same = find(".claude.json", "same");
    let web = find(".vibe/config.toml", "web");
    let other = find(".codex/skills/other", "other");
    let outcomes = collect(&[first, second, same, extra, web, other]).unwrap();
    assert!(
        outcomes
            .iter()
            .all(|item| item.status != ImportStatus::Failed),
        "{outcomes:?}"
    );
    assert_eq!(
        (
            env.app.skills().unwrap().len(),
            env.app.mcps().unwrap().len()
        ),
        (2, 2)
    );

    // 接手後不需任何變更。
    let global = env.global().id;
    let plan = env.app.plan(global).unwrap();
    assert_eq!(plan.items.len(), 5, "{plan:#?}");
    assert!(
        plan.items
            .iter()
            .all(|item| item.action == Action::Unchanged),
        "{plan:#?}"
    );
    assert_eq!(env.read_home(".claude.json"), claude);

    // 之後更新 MCP，工具自己的其他欄位仍原樣保留。
    let mcps = env.app.mcps().unwrap();
    let mcp = mcps.iter().find(|mcp| mcp.input.name == "same").unwrap();
    let input = McpInput {
        command: "run2".into(),
        ..mcp.input.clone()
    };
    env.app.save_mcp(Some(mcp.id), input).unwrap();
    assert_eq!(env.apply_global().changed, 2);
    let config: toml_edit::DocumentMut = env.read_home(".codex/config.toml").parse().unwrap();
    let entry = &config["mcp_servers"]["same"];
    assert_eq!(entry["command"].as_str(), Some("run2"));
    assert_eq!(entry["startup_timeout_sec"].as_integer(), Some(9));
    assert_eq!(
        (entry["enabled"].as_bool(), entry["env_vars"][0].as_str()),
        (Some(true), Some("A"))
    );
    assert_eq!(env.read_home(".vibe/config.toml"), vibe);

    // 已管理的不再列出；剩下的同名版本會標示與庫中不同。
    let items = env.app.scan_global().unwrap();
    assert!(
        !items
            .iter()
            .any(|item| item.location == ".claude/skills/demo")
    );
    let third = items
        .iter()
        .find(|item| item.location == third.location)
        .unwrap();
    assert_eq!(third.status, ItemStatus::Differs);
}
