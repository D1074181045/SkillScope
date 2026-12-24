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
        let app = App::open(&root.join("data")).unwrap();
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
