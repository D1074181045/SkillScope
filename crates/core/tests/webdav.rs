//! 以只聽本機的小型 WebDAV 伺服器測試備份與還原，不會連到外部網路。

use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use skillscope_core::*;
use tempfile::TempDir;

const LOGIN: &str = "Basic dXNlcjpwYXNz"; // user:pass
const PASSPHRASE: &str = "備份用的一組長密碼";

#[derive(Default)]
struct Remote {
    /// `SkillScope` 資料夾；還沒建立時為 `None`。
    files: Option<BTreeMap<String, Vec<u8>>>,
    log: Vec<String>,
    /// 模擬上傳到一半中斷，只存下前半段。
    truncate: bool,
}

struct Server {
    url: String,
    state: Arc<Mutex<Remote>>,
}

impl Server {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/dav", listener.local_addr().unwrap());
        let state = Arc::new(Mutex::new(Remote::default()));
        let shared = state.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                serve(stream, &shared);
            }
        });
        Self { url, state }
    }

    fn names(&self) -> Vec<String> {
        let state = self.state.lock().unwrap();
        state
            .files
            .iter()
            .flat_map(BTreeMap::keys)
            .cloned()
            .collect()
    }

    fn put(&self, name: &str, bytes: &[u8]) {
        let mut state = self.state.lock().unwrap();
        let files = state.files.get_or_insert_default();
        files.insert(name.into(), bytes.into());
    }

    fn take_log(&self) -> Vec<String> {
        std::mem::take(&mut self.state.lock().unwrap().log)
    }
}

fn serve(stream: TcpStream, state: &Mutex<Remote>) {
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    let mut parts = line.split(' ');
    let (method, path) = (parts.next().unwrap(), parts.next().unwrap_or(""));
    let (mut length, mut login) = (0, String::new());
    loop {
        let mut header = String::new();
        reader.read_line(&mut header).unwrap();
        let Some((key, value)) = header.trim_end().split_once(": ") else {
            break;
        };
        match key.to_ascii_lowercase().as_str() {
            "content-length" => length = value.parse().unwrap(),
            "authorization" => login = value.into(),
            _ => {}
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).unwrap();

    let mut state = state.lock().unwrap();
    state.log.push(format!("{method} {path}"));
    let name = path
        .strip_prefix("/dav/SkillScope/")
        .unwrap_or("?")
        .to_owned();
    let truncate = state.truncate;
    let (status, reply) = if login != LOGIN {
        (401, Vec::new())
    } else {
        match (method, &mut state.files) {
            ("MKCOL", files @ None) if name.is_empty() => {
                *files = Some(BTreeMap::new());
                (201, Vec::new())
            }
            ("PROPFIND", Some(files)) if name.is_empty() => {
                let mut xml = String::from(
                    r#"<?xml version="1.0"?><d:multistatus xmlns:d="DAV:"><d:response><d:href>/dav/SkillScope/</d:href></d:response>"#,
                );
                for (name, bytes) in files {
                    xml += &format!(
                        "<d:response><d:href>/dav/SkillScope/{name}</d:href><d:propstat><d:prop>\
                         <d:getcontentlength>{}</d:getcontentlength></d:prop></d:propstat></d:response>",
                        bytes.len()
                    );
                }
                (207, (xml + "</d:multistatus>").into_bytes())
            }
            ("PUT", Some(files)) => {
                if truncate {
                    body.truncate(body.len() / 2);
                }
                files.insert(name, body);
                (201, Vec::new())
            }
            ("GET", Some(files)) => match files.get(&name) {
                Some(bytes) => (200, bytes.clone()),
                None => (404, Vec::new()),
            },
            ("DELETE", Some(files)) => (files.remove(&name).map_or(404, |_| 204), Vec::new()),
            _ => (404, Vec::new()),
        }
    };
    let mut stream = reader.into_inner();
    let head = format!(
        "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        reply.len()
    );
    let _ = stream.write_all(&[head.as_bytes(), &reply].concat());
}

struct Env {
    _temp: TempDir,
    root: PathBuf,
    app: App,
}

fn open(root: &Path) -> App {
    // 務必使用假的使用者資料夾，不可碰到真正的全域設定。
    App::open(&root.join("data"), Some(&root.join("home"))).unwrap()
}

impl Env {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let root = dunce::canonicalize(temp.path()).unwrap();
        fs::create_dir(root.join("home")).unwrap();
        let app = open(&root);
        Self {
            _temp: temp,
            root,
            app,
        }
    }

    fn configure(&self, server: &Server, keep: u32, auto: bool) {
        self.app.save_webdav(input(server, keep, auto)).unwrap();
    }

    fn skill(&self, name: &str, body: &str) -> i64 {
        let dir = self.root.join("src").join(name);
        fs::create_dir_all(dir.join("scripts")).unwrap();
        let text = format!("---\nname: {name}\ndescription: 測試\n---\n{body}");
        fs::write(dir.join("SKILL.md"), text).unwrap();
        fs::write(dir.join("scripts/run.py"), "print(1)").unwrap();
        self.app.import_skills(&dir, true).unwrap();
        self.id(name)
    }

    fn id(&self, name: &str) -> i64 {
        let skills = self.app.skills().unwrap();
        skills.iter().find(|skill| skill.name == name).unwrap().id
    }

    fn project(&self, name: &str) -> i64 {
        let dir = self.root.join(name);
        fs::create_dir_all(&dir).unwrap();
        self.app.add_project(&dir).unwrap()
    }

    fn enable(&self, project: i64, skill: i64) {
        let change = SkillChange {
            skills: vec![skill],
            agents: vec!["claude".into()],
            enabled: true,
            resolutions: Default::default(),
        };
        let report = self.app.set_skills(project, &change).unwrap();
        assert!(report.conflicts.is_empty() && report.report.errors.is_empty());
    }

    fn restore(&self, local: bool) {
        let id = self.app.library_backups(local).unwrap()[0].id.clone();
        let preview = self.app.open_library_backup(local, &id, None);
        let preview = preview.unwrap().unwrap();
        self.app.restore_library(preview.id).unwrap();
    }

    fn actions(&self, project: i64) -> Vec<(String, Action)> {
        let plan = self.app.plan(project).unwrap();
        assert!(plan.errors.is_empty(), "{:?}", plan.errors);
        plan.items
            .into_iter()
            .map(|item| (item.name, item.action))
            .collect()
    }
}

fn input(server: &Server, keep: u32, auto: bool) -> WebdavInput {
    WebdavInput {
        url: server.url.clone(),
        username: "user".into(),
        password: Some("pass".into()),
        passphrase: Some(PASSPHRASE.into()),
        keep,
        auto,
    }
}

fn mcp(name: &str, token: &str) -> McpInput {
    let text = serde_json::json!({ name: { "command": "npx", "env": { "API_TOKEN": token } } });
    parse_mcp_json(&text.to_string()).unwrap().remove(0)
}

#[test]
fn moves_the_library_to_another_computer() {
    let server = Server::start();
    let old = Env::new();
    old.configure(&server, 10, false);
    let review = old.skill("review", "v1");
    let asset = old.root.join("asset");
    fs::create_dir(&asset).unwrap();
    fs::write(asset.join("server.js"), "run()").unwrap();
    let github = old
        .app
        .save_mcp(None, mcp("github", "secret-token"))
        .unwrap();
    old.app.set_mcp_asset(github, &asset).unwrap();
    let project = old.project("work");
    old.enable(project, review);
    let choice = McpChoice {
        mcp_id: github,
        agent: "claude".into(),
    };
    old.app.set_mcp(project, &choice, true).unwrap();
    old.app.save_preset(None, "常用", &[review]).unwrap();
    old.app
        .save_agent(
            None,
            &AgentInput {
                name: "內部".into(),
                global_dir: "~/.inner/skills".into(),
                ..Default::default()
            },
        )
        .unwrap();
    old.app.set_backups_kept(7).unwrap();
    old.app.backup_webdav().unwrap();
    let info = old.app.webdav().unwrap().unwrap();
    assert!(info.last_at.is_some() && info.last_error.is_none());

    // 上傳的內容看不到名稱與金鑰。
    let sent = server.state.lock().unwrap().files.clone().unwrap();
    let sent = String::from_utf8_lossy(sent.values().next().unwrap()).into_owned();
    for text in ["secret-token", "review", "github", PASSPHRASE, "data.json"] {
        assert!(!sent.contains(text), "{text}");
    }

    let new = Env::new();
    // 先讓編號錯開，確認會重新對應。
    new.skill("other", "x");
    new.skill("extra", "x");
    new.configure(&server, 10, false);
    let backup = new.app.library_backups(false).unwrap().remove(0);
    let opened = |key| new.app.open_library_backup(false, &backup.id, key).unwrap();
    assert!(opened(Some("猜錯的密碼")).is_none());
    let preview = opened(None).unwrap();
    assert_eq!(preview.skills, ["review"]);
    assert_eq!(preview.mcps, ["github"]);
    assert_eq!(preview.presets, ["常用"]);
    assert_eq!(preview.projects.len(), 1);
    new.app.restore_library(preview.id).unwrap();
    assert!(new.app.restore_library(preview.id).is_err());

    let skills = new.app.skills().unwrap();
    assert_eq!(skills.len(), 1);
    let files = new.app.skill_files(skills[0].id).unwrap();
    assert_eq!(files.len(), 2);
    let mcps = new.app.mcps().unwrap();
    assert_eq!(mcps[0].input.env[0].value, "secret-token");
    let presets = new.app.presets().unwrap();
    assert_eq!(presets[0].skills, [skills[0].id]);
    let agents = new.app.agents().unwrap();
    assert!(agents.iter().any(|agent| agent.name == "內部"));
    assert_eq!(new.app.backups_kept().unwrap(), 7);
    // WebDAV 的設定屬於這台電腦，不會被備份蓋掉。
    assert_eq!(
        new.app.webdav().unwrap().unwrap().url,
        format!("{}/", server.url)
    );
    let projects = new.app.projects().unwrap();
    assert_eq!(projects.len(), 2);
    assert!(projects[0].global && projects[0].path.starts_with(new.root.to_str().unwrap()));
    assert_eq!(projects[1].skills[0].skill_id, skills[0].id);

    // 沒有直接寫入任何 Agent；附檔也在新電腦的位置。
    assert!(!new.root.join("home/.claude").exists());
    assert!(new.root.join("data/library/mcp").exists());
}

#[test]
fn restoring_keeps_deployments_and_can_be_undone() {
    let server = Server::start();
    let env = Env::new();
    env.configure(&server, 10, false);
    let first = env.skill("first", "v1");
    let work = env.project("work");
    env.enable(work, first);
    env.app.backup_webdav().unwrap();

    env.skill("first", "v2");
    let second = env.skill("second", "x");
    let later = env.project("later");
    env.enable(later, second);
    env.app.apply(work, &ApplyOptions::default()).unwrap();

    env.restore(false);
    assert_eq!(env.id("first"), first);
    // 已放入的是 v2，庫已回到 v1：列為更新，而不是衝突。
    assert_eq!(env.actions(work), [("first".into(), Action::Update)]);
    let text = |dir: &str| fs::read_to_string(env.root.join(dir)).unwrap();
    assert!(text("work/.claude/skills/first/SKILL.md").ends_with("v2"));
    assert!(text("later/.claude/skills/second/SKILL.md").ends_with('x'));
    assert_eq!(env.app.projects().unwrap().len(), 2);

    // 用還原前自動留下的還原點復原，連部署紀錄都回來。
    env.restore(true);
    assert_eq!(env.actions(work), [("first".into(), Action::Unchanged)]);
    let projects = env.app.projects().unwrap();
    let again = projects.iter().find(|item| item.name == "later").unwrap();
    assert_eq!(
        env.actions(again.id),
        [("second".into(), Action::Unchanged)]
    );
}

#[test]
fn restoring_updates_links_to_the_same_skill() {
    let server = Server::start();
    let env = Env::new();
    env.configure(&server, 10, false);
    env.app.set_link_skills(true).unwrap();
    let skill = env.skill("linked", "v1");
    let work = env.project("work");
    env.enable(work, skill);
    env.app.backup_webdav().unwrap();
    env.skill("linked", "v2");
    env.restore(false);
    let path = env.root.join("work/.claude/skills/linked/SKILL.md");
    assert!(fs::read_to_string(path).unwrap().ends_with("v1"));
    assert_eq!(env.actions(work), [("linked".into(), Action::Unchanged)]);
}

#[test]
fn prunes_old_backups_but_never_other_files() {
    let server = Server::start();
    let env = Env::new();
    env.configure(&server, 2, false);
    server.put("photo.jpg", b"x");
    for time in 1..=5 {
        server.put(&format!("skillscope-{time:010}-00000{time}.bak"), b"old");
    }
    env.app.backup_webdav().unwrap();
    // 每次最多清兩份，由最舊的開始。
    let names = server.names();
    assert_eq!(names.len(), 5, "{names:?}");
    assert!(names.contains(&"photo.jpg".into()));
    assert!(
        !names
            .iter()
            .any(|name| name.contains("-000001") || name.contains("-000002"))
    );
    env.app.backup_webdav().unwrap();
    env.app.backup_webdav().unwrap();
    assert_eq!(server.names().len(), 3);
}

#[test]
fn incomplete_upload_keeps_old_backups() {
    let server = Server::start();
    let env = Env::new();
    env.configure(&server, 1, false);
    env.app.backup_webdav().unwrap();
    let before = server.names();
    server.state.lock().unwrap().truncate = true;
    let error = env.app.backup_webdav().unwrap_err().to_string();
    assert!(error.contains("完整"), "{error}");
    assert!(server.names().contains(&before[0]));
    assert_eq!(env.app.webdav().unwrap().unwrap().last_error, Some(error));

    // 不完整的那份解不開，也不會動到目前的庫。
    let broken = server.names().into_iter().find(|name| *name != before[0]);
    let opened = env.app.open_library_backup(false, &broken.unwrap(), None);
    assert!(opened.unwrap().is_none());
}

#[test]
fn backs_up_automatically_only_when_needed() {
    let server = Server::start();
    let env = Env::new();
    assert!(!env.app.auto_webdav().unwrap());
    env.configure(&server, 10, false);
    assert!(!env.app.auto_webdav().unwrap());
    assert!(server.take_log().is_empty());

    env.configure(&server, 10, true);
    assert!(env.app.auto_webdav().unwrap());
    server.take_log();
    // 一天之內有變更也不再備份。
    env.skill("new", "x");
    assert!(!env.app.auto_webdav().unwrap());
    let age = |days: i64| {
        let db = rusqlite::Connection::open(env.root.join("data/skillscope.db")).unwrap();
        db.execute("UPDATE webdav SET last_at = last_at - ?1", [days * 86400])
            .unwrap();
    };
    age(2);
    assert!(env.app.auto_webdav().unwrap());
    server.take_log();
    // 超過一天但沒有變更，連線都不需要。
    age(2);
    assert!(!env.app.auto_webdav().unwrap());
    assert!(server.take_log().is_empty());
}

#[test]
fn checks_settings() {
    let server = Server::start();
    let env = Env::new();
    assert!(env.app.backup_webdav().is_err());
    let save = |change: &dyn Fn(&mut WebdavInput)| {
        let mut value = input(&server, 10, true);
        change(&mut value);
        env.app.save_webdav(value)
    };
    assert!(save(&|value| value.passphrase = Some("short".into())).is_err());
    assert!(save(&|value| value.passphrase = None).is_err());
    assert!(save(&|value| value.keep = 0).is_err());
    save(&|_| ()).unwrap();
    env.app.test_webdav().unwrap();
    // 不改密碼時沿用，但換了主機就要重新輸入，才不會把密碼送到別的地方。
    save(&|value| (value.password, value.passphrase) = (None, None)).unwrap();
    env.app.test_webdav().unwrap();
    let moved = save(&|value| {
        value.password = None;
        value.url = "https://dav.example.com/".into();
    });
    assert!(moved.is_err());
    save(&|value| value.password = Some("wrong".into())).unwrap();
    let error = env.app.test_webdav().unwrap_err().to_string();
    assert!(error.contains("401") && !error.contains("wrong"), "{error}");
    env.app.clear_webdav().unwrap();
    assert!(env.app.webdav().unwrap().is_none());
}

#[test]
fn new_projects_do_not_see_old_backups() {
    let env = Env::new();
    let first = env.project("one");
    fs::create_dir_all(env.root.join(format!("data/backups/{first}/1-abc"))).unwrap();
    env.app.delete_project(first).unwrap();
    assert!(env.project("two") > first);
}
