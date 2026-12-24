//! 從 GitHub 等網站的儲存庫取得 Skill：以 HTTPS 取得壓縮檔，在記憶體中列出內容，
//! 只有使用者選取的項目才會寫到硬碟。

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io::{Cursor, Read};
use std::path::Path;
use std::time::Duration;

use serde::Serialize;
use zip::ZipArchive;

use crate::files::{self, SKILL_LIMITS};
use crate::import::{self, SkillMeta};
use crate::{IoContext, Result, invalid};

const MAX_DOWNLOAD: u64 = 200 << 20;
const MAX_ENTRIES: usize = 100_000;
/// 分支名稱最多嘗試幾段，例如 `feature/x/y` 是三段。
const MAX_REF_PARTS: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RepoSkillStatus {
    New,
    /// 庫中已有相同內容。
    Same,
    /// 庫中有同名但內容不同的 Skill。
    Differs,
    Invalid,
}

#[derive(Debug, Clone, Serialize)]
pub struct RepoSkill {
    /// 儲存庫內的相對路徑；空字串代表根目錄。
    pub path: String,
    pub name: String,
    pub description: String,
    pub status: RepoSkillStatus,
    pub message: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RepoScan {
    pub id: u64,
    pub url: String,
    pub skills: Vec<RepoSkill>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Site {
    GitHub,
    GitLab,
    Gitea,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    pub url: String,
    site: Site,
    /// 網頁網址中分支名稱接著路徑的部分；分支名稱本身可能含 `/`。
    location: Vec<String>,
    /// 網址指向檔案，要取它所在的資料夾。
    is_file: bool,
}

/// 接受 `owner/repo`，以及 GitHub、GitLab、Gitea 的 https 網址（可指向分支或子資料夾）。
pub fn parse_url(input: &str) -> Result<Source> {
    let input = input.trim();
    if input.is_empty() || input.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return invalid("請輸入儲存庫網址，例如 https://github.com/owner/repo");
    }
    let input = input
        .split(['#', '?'])
        .next()
        .unwrap_or(input)
        .trim_end_matches('/');
    let rest = match input.split_once("://") {
        Some(("https", rest)) => rest.to_owned(),
        Some(_) => return invalid("只支援 https 網址"),
        None => match input.split('/').collect::<Vec<_>>().as_slice() {
            [owner, _] if !owner.contains([':', '@']) => format!("github.com/{input}"),
            [host, _, _, ..] if host.contains('.') && !host.contains('@') => input.to_owned(),
            _ => return invalid("看不懂這個網址，請貼上儲存庫的完整 https 網址"),
        },
    };
    let (host, path) = rest.split_once('/').unwrap_or((&rest, ""));
    if host.contains('@') {
        return invalid("請勿在網址中放帳號、密碼或權杖");
    }
    let host = host.to_ascii_lowercase();
    let host = host.strip_prefix("www.").unwrap_or(&host);
    let parts: Vec<&str> = path.split('/').filter(|part| !part.is_empty()).collect();

    // 找出儲存庫路徑的長度，以及 `tree`、`blob` 等檢視方式的位置。
    let is =
        |index: usize, names: &[&str]| parts.get(index).is_some_and(|part| names.contains(part));
    let (site, repo_len, view) = if let Some(dash) = parts.iter().position(|part| *part == "-") {
        (Site::GitLab, dash, dash + 1)
    } else if host == "github.com" || is(2, &["tree", "blob"]) {
        (Site::GitHub, parts.len().min(2), 2)
    } else if is(2, &["src"]) && is(3, &["branch", "tag", "commit"]) {
        (Site::Gitea, 2, 3)
    } else {
        let site = if host == "gitlab.com" {
            Site::GitLab
        } else {
            Site::Unknown
        };
        (site, parts.len(), parts.len())
    };
    if repo_len < 2 || host.is_empty() {
        return invalid("網址中找不到儲存庫，格式應為 https://主機/擁有者/儲存庫");
    }
    let mut location = Vec::new();
    if is(view, &["tree", "blob", "branch", "tag", "commit"]) {
        for part in &parts[view + 1..] {
            let part = decode(part)?;
            if part == "." || part == ".." || part.contains(['/', '\\', ':']) {
                return invalid("網址中的路徑不正確");
            }
            location.push(part);
        }
    }
    let is_file = is(view, &["blob"]) || location.last().is_some_and(|last| last == "SKILL.md");
    let repo = parts[..repo_len].join("/");
    let repo = repo.strip_suffix(".git").unwrap_or(&repo);
    Ok(Source {
        url: format!("https://{host}/{repo}"),
        site,
        location,
        is_file,
    })
}

/// 還原網址中的 `%XX`。
fn decode(text: &str) -> Result<String> {
    let mut bytes = Vec::new();
    let mut rest = text.as_bytes();
    while let [first, tail @ ..] = rest {
        let hex = tail.get(..2).and_then(|hex| std::str::from_utf8(hex).ok());
        match hex.and_then(|hex| u8::from_str_radix(hex, 16).ok()) {
            Some(byte) if *first == b'%' => {
                bytes.push(byte);
                rest = &tail[2..];
            }
            _ => {
                bytes.push(*first);
                rest = tail;
            }
        }
    }
    String::from_utf8(bytes).or_else(|_| invalid("網址中的路徑無法辨識"))
}

fn encode(text: &str) -> String {
    text.bytes()
        .map(|byte| match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => {
                char::from(byte).to_string()
            }
            other => format!("%{other:02X}"),
        })
        .collect()
}

impl Source {
    /// 依序嘗試的壓縮檔網址，以及各自對應的子資料夾。
    fn archives(&self) -> Vec<(String, String)> {
        let name = self.url.rsplit('/').next().unwrap_or("");
        let gitlab = |reference: &str| format!("{}/-/archive/{reference}/{name}.zip", self.url);
        let common = |reference: &str| format!("{}/archive/{reference}.zip", self.url);
        let link = |reference: &str| match self.site {
            Site::GitLab => gitlab(reference),
            _ => common(reference),
        };
        if self.location.is_empty() {
            // HEAD 代表預設分支；Gitea 不一定支援，因此再試常見的名稱。
            let mut urls = vec![link("HEAD")];
            if self.site == Site::Unknown {
                urls.push(gitlab("HEAD"));
            }
            if matches!(self.site, Site::Unknown | Site::Gitea) {
                urls.extend([common("main"), common("master")]);
            }
            return urls.into_iter().map(|url| (url, String::new())).collect();
        }
        let folder_end = self.location.len() - usize::from(self.is_file);
        (1..=folder_end.min(MAX_REF_PARTS))
            .map(|length| {
                let reference = encode(&self.location[..length].join("/"));
                (
                    link(&reference),
                    self.location[length..folder_end].join("/"),
                )
            })
            .collect()
    }

    /// 取得壓縮檔，回傳內容與要掃描的子資料夾。
    pub fn download(&self) -> Result<(Archive, String)> {
        use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
        // 使用作業系統的憑證，公司網路自行安裝的憑證才會生效。
        let tls = TlsConfig::builder()
            .provider(TlsProvider::NativeTls)
            .root_certs(RootCerts::PlatformVerifier)
            .build();
        let agent = ureq::Agent::config_builder()
            .https_only(true)
            .timeout_global(Some(Duration::from_secs(120)))
            .user_agent(concat!("SkillScope/", env!("CARGO_PKG_VERSION")))
            .tls_config(tls)
            .build()
            .new_agent();
        for (url, folder) in self.archives() {
            let body = match agent.get(&url).call() {
                Ok(response) => response
                    .into_body()
                    .into_with_config()
                    .limit(MAX_DOWNLOAD)
                    .read_to_vec(),
                Err(ureq::Error::StatusCode(404)) => continue,
                Err(error) => Err(error),
            };
            return match body {
                Ok(bytes) => Ok((Archive::open(bytes)?, folder)),
                Err(ureq::Error::BodyExceedsLimit(_)) => {
                    invalid(format!("儲存庫過大：上限為 {} MB", MAX_DOWNLOAD >> 20))
                }
                Err(ureq::Error::StatusCode(401 | 403)) => invalid("網站拒絕存取這個儲存庫"),
                Err(ureq::Error::StatusCode(429)) => invalid("網站暫時限制存取，請稍後再試"),
                Err(error) => invalid(format!("無法連線取得儲存庫：{error}")),
            };
        }
        invalid("找不到這個儲存庫、分支或標籤。目前只支援公開的儲存庫")
    }
}

enum Node {
    File { index: usize, executable: bool },
    Link(String),
}

/// 記憶體中的儲存庫內容。
pub struct Archive {
    zip: ZipArchive<Cursor<Vec<u8>>>,
    /// 去掉壓縮檔最外層資料夾後的路徑。
    nodes: BTreeMap<String, Node>,
}

pub struct Candidate {
    pub path: String,
    /// 名稱、描述與內容雜湊；無法使用時為原因。
    pub detail: std::result::Result<(SkillMeta, String), String>,
}

struct Content {
    path: String,
    bytes: Vec<u8>,
    executable: bool,
}

impl Archive {
    fn open(bytes: Vec<u8>) -> Result<Self> {
        let mut zip = ZipArchive::new(Cursor::new(bytes))?;
        if zip.len() > MAX_ENTRIES {
            return invalid("儲存庫的檔案數量過多");
        }
        let mut nodes = BTreeMap::new();
        for index in 0..zip.len() {
            let mut entry = zip.by_index(index)?;
            let name = entry.name()?.into_owned();
            let Some((_, path)) = name.split_once('/') else {
                continue;
            };
            if entry.is_dir() || path.split('/').any(files::is_ignored) {
                continue;
            }
            let unsafe_part = |part: &str| matches!(part, "" | "." | "..");
            if path.split('/').any(unsafe_part) || path.contains(['\\', ':', '\0']) {
                return invalid(format!("儲存庫含有不安全的路徑：{name}"));
            }
            let node = if entry.is_symlink() {
                let mut target = String::new();
                (&mut entry)
                    .take(4096)
                    .read_to_string(&mut target)
                    .at(Path::new(&name))?;
                Node::Link(target)
            } else {
                let executable = entry.unix_mode().is_some_and(|mode| mode & 0o111 != 0);
                Node::File { index, executable }
            };
            nodes.insert(path.to_owned(), node);
        }
        Ok(Self { zip, nodes })
    }

    /// 列出 `folder` 之下的 Skill。內容相同的重複項目只留一份，優先保留非隱藏資料夾中的。
    pub fn scan(&mut self, folder: &str) -> Vec<Candidate> {
        let prefix = if folder.is_empty() {
            String::new()
        } else {
            format!("{folder}/")
        };
        let mut found: Vec<String> = self
            .nodes
            .iter()
            .filter(|(path, node)| path.starts_with(&prefix) && matches!(node, Node::File { .. }))
            .filter_map(|(path, _)| match path.rsplit_once('/') {
                Some((parent, "SKILL.md")) => Some(parent.to_owned()),
                None if path == "SKILL.md" => Some(String::new()),
                _ => None,
            })
            .collect();
        // Skill 裡面的 SKILL.md 屬於外層的 Skill；但起點本身是 Skill 時仍列出底下的項目。
        let all: HashSet<String> = found
            .iter()
            .filter(|path| *path != folder)
            .cloned()
            .collect();
        found.retain(|path| {
            !path
                .match_indices('/')
                .any(|(index, _)| all.contains(&path[..index]))
        });
        let hidden = |path: &str| path.split('/').any(|part| part.starts_with('.'));
        found.sort_by_key(|path| (hidden(path), path.clone()));

        let mut seen = HashSet::new();
        let mut candidates = Vec::new();
        for path in found {
            let detail = self.inspect(&path).map_err(|error| error.to_string());
            if let Ok((meta, hash)) = &detail
                && !seen.insert((meta.name.to_lowercase(), hash.clone()))
            {
                continue;
            }
            candidates.push(Candidate { path, detail });
        }
        candidates
    }

    fn inspect(&mut self, folder: &str) -> Result<(SkillMeta, String)> {
        let mut contents = self.read(folder)?;
        let text = contents
            .iter()
            .find(|content| content.path == "SKILL.md")
            .and_then(|content| std::str::from_utf8(&content.bytes).ok());
        let Some(text) = text else {
            return invalid("SKILL.md 不是 UTF-8 文字檔");
        };
        let meta = import::parse_skill_meta(text)?;
        // 與 `files::hash_dir` 相同的順序：逐層依名稱排列。
        contents.sort_by(|a, b| a.path.split('/').cmp(b.path.split('/')));
        let mut hasher = files::ContentHasher::default();
        for content in &contents {
            hasher.file(&content.path, &files::digest(&content.bytes));
        }
        Ok((meta, hasher.finish()))
    }

    /// 把一個 Skill 寫到 `target`。
    pub fn extract(&mut self, folder: &str, target: &Path) -> Result<()> {
        for content in self.read(folder)? {
            let path = target.join(&content.path);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).at(parent)?;
            }
            fs::write(&path, &content.bytes).at(&path)?;
            #[cfg(unix)]
            if content.executable {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).at(&path)?;
            }
            #[cfg(not(unix))]
            let _ = content.executable;
        }
        Ok(())
    }

    /// 讀出資料夾的所有檔案；指向儲存庫內檔案的連結以其內容取代。
    fn read(&mut self, folder: &str) -> Result<Vec<Content>> {
        let prefix = if folder.is_empty() {
            String::new()
        } else {
            format!("{folder}/")
        };
        let mut wanted = Vec::new();
        for (full, node) in &self.nodes {
            let Some(path) = full.strip_prefix(&prefix) else {
                continue;
            };
            let file = match node {
                Node::Link(target) => {
                    resolve(full, target).and_then(|resolved| self.nodes.get(&resolved))
                }
                file => Some(file),
            };
            let Some(Node::File { index, executable }) = file else {
                return invalid(format!("含有不支援的連結：{path}"));
            };
            wanted.push((path.to_owned(), *index, *executable));
        }
        if wanted.len() > SKILL_LIMITS.files {
            return invalid(format!("檔案過多：上限為 {} 個", SKILL_LIMITS.files));
        }
        let mut remaining = SKILL_LIMITS.bytes;
        let mut contents = Vec::new();
        for (path, index, executable) in wanted {
            let mut bytes = Vec::new();
            // 不採信標頭宣告的大小，避免壓縮炸彈。
            let entry = self.zip.by_index(index)?;
            let read = entry
                .take(remaining + 1)
                .read_to_end(&mut bytes)
                .at(Path::new(&path))?;
            let Some(left) = remaining.checked_sub(read as u64) else {
                return invalid(format!("內容過大：上限為 {} MB", SKILL_LIMITS.bytes >> 20));
            };
            remaining = left;
            contents.push(Content {
                path,
                bytes,
                executable,
            });
        }
        Ok(contents)
    }
}

/// 連結指向的路徑；離開儲存庫時為 `None`。
fn resolve(link: &str, target: &str) -> Option<String> {
    if target.starts_with('/') {
        return None;
    }
    let mut parts: Vec<&str> = link.split('/').collect();
    parts.pop();
    for part in target.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            part => parts.push(part),
        }
    }
    Some(parts.join("/"))
}

#[cfg(test)]
pub(crate) mod tests {
    use std::io::Write;

    use zip::write::SimpleFileOptions;

    use super::*;

    fn archives(input: &str) -> Vec<(String, String)> {
        parse_url(input).unwrap().archives()
    }

    fn pair(url: &str, folder: &str) -> (String, String) {
        (url.to_owned(), folder.to_owned())
    }

    #[test]
    fn understands_repository_urls() {
        for input in [
            "a/b",
            "github.com/a/b",
            " https://github.com/a/b/ ",
            "https://www.GitHub.com/a/b.git?tab=readme#x",
            "https://github.com/a/b/issues/3",
        ] {
            let expected = [pair("https://github.com/a/b/archive/HEAD.zip", "")];
            assert_eq!(archives(input), expected, "{input}");
        }
        assert_eq!(
            archives("https://github.com/a/b/tree/main/skills/%E4%B8%AD"),
            [
                pair("https://github.com/a/b/archive/main.zip", "skills/中"),
                pair("https://github.com/a/b/archive/main/skills.zip", "中"),
                pair(
                    "https://github.com/a/b/archive/main/skills/%E4%B8%AD.zip",
                    ""
                ),
            ]
        );
        assert_eq!(
            archives("https://github.com/a/b/blob/main/x/SKILL.md")[0],
            pair("https://github.com/a/b/archive/main.zip", "x")
        );
        assert_eq!(
            archives("https://gitlab.com/g/sub/p/-/tree/dev/skills")[0],
            pair("https://gitlab.com/g/sub/p/-/archive/dev/p.zip", "skills")
        );
        assert_eq!(
            archives("https://codeberg.org/a/b/src/branch/main/x")[0],
            pair("https://codeberg.org/a/b/archive/main.zip", "x")
        );
    }

    #[test]
    fn rejects_unsupported_urls() {
        for input in [
            "",
            "abc",
            "https://github.com/a",
            "http://github.com/a/b",
            "git@github.com:a/b.git",
            "file:///etc/x",
            "https://user:token@github.com/a/b",
            "https://github.com/a/b/tree/main/%2e%2e/x",
        ] {
            assert!(parse_url(input).is_err(), "{input}");
        }
    }

    pub(crate) fn archive(files: &[(&str, &str)], links: &[(&str, &str)]) -> Result<Archive> {
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (path, text) in files {
            writer
                .start_file(format!("repo-main/{path}"), SimpleFileOptions::default())
                .unwrap();
            writer.write_all(text.as_bytes()).unwrap();
        }
        for (path, target) in links {
            let path = format!("repo-main/{path}");
            writer
                .add_symlink(path, *target, SimpleFileOptions::default())
                .unwrap();
        }
        Archive::open(writer.finish().unwrap().into_inner())
    }

    pub(crate) fn skill(name: &str) -> String {
        format!("---\nname: {name}\ndescription: d\n---\n")
    }

    fn listed(archive: &mut Archive, folder: &str) -> Vec<(String, bool)> {
        archive
            .scan(folder)
            .into_iter()
            .map(|item| (item.path, item.detail.is_ok()))
            .collect()
    }

    #[test]
    fn lists_and_extracts_skills() {
        let (root, a, b) = (skill("root"), skill("a"), skill("b"));
        let mut archive = archive(
            &[
                ("SKILL.md", &root),
                (".claude/skills/a/SKILL.md", &a),
                ("skills/a/SKILL.md", &a),
                ("skills/b/SKILL.md", &b),
                ("skills/b/a-b/x.txt", "1"),
                ("skills/b/a/x.txt", "2"),
                ("skills/b/nested/SKILL.md", &a),
                ("skills/bad/SKILL.md", "x"),
                ("skills/out/SKILL.md", &skill("out")),
                ("shared.md", "共用"),
            ],
            &[
                ("skills/b/shared.md", "../../shared.md"),
                ("skills/out/x", "../../../secret"),
            ],
        )
        .unwrap();
        let expected = [
            // 根目錄包含底下所有內容，因此也受 out 的連結影響。
            ("", false),
            ("skills/a", true),
            ("skills/b", true),
            ("skills/bad", false),
            ("skills/out", false),
        ]
        .map(|(path, ok)| (path.to_owned(), ok));
        assert_eq!(listed(&mut archive, ""), expected);
        assert_eq!(
            listed(&mut archive, "skills/a"),
            [("skills/a".to_owned(), true)]
        );
        assert_eq!(listed(&mut archive, "skill"), []);

        // 寫出後的雜湊必須與掃描時相同，才能正確判斷庫中是否已有。
        let temp = tempfile::tempdir().unwrap();
        archive.extract("skills/b", temp.path()).unwrap();
        assert_eq!(
            fs::read_to_string(temp.path().join("shared.md")).unwrap(),
            "共用"
        );
        let (_, hash) = archive.inspect("skills/b").unwrap();
        assert_eq!(files::hash_dir(temp.path()).unwrap(), Some(hash));
    }

    #[test]
    fn rejects_unsafe_paths() {
        assert!(archive(&[("../x", "1")], &[]).is_err());
        assert!(archive(&[("a/b:c", "1")], &[]).is_err());
    }
}
