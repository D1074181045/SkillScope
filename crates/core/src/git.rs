//! Git 整合：維護 `.git/info/exclude`，以及檢查檔案是否已被追蹤。

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::{IoContext, Result, files};

pub struct Repo {
    root: PathBuf,
    exclude: PathBuf,
}

impl Repo {
    /// 從專案往上找 Git 儲存庫；支援 worktree 與 submodule。
    pub fn find(project: &Path) -> Option<Self> {
        let root = project.ancestors().find(|dir| dir.join(".git").exists())?;
        let dot_git = root.join(".git");
        let git_dir = if dot_git.is_dir() {
            dot_git
        } else {
            let text = fs::read_to_string(&dot_git).ok()?;
            root.join(text.strip_prefix("gitdir:")?.trim())
        };
        let common = match fs::read_to_string(git_dir.join("commondir")) {
            Ok(text) => git_dir.join(text.trim()),
            Err(_) => git_dir,
        };
        Some(Self {
            root: root.to_path_buf(),
            exclude: common.join("info/exclude"),
        })
    }

    /// 重寫此專案的區塊；`paths` 為專案內的相對路徑，空的代表移除區塊。
    pub fn write_exclude(&self, project: &Path, project_id: i64, paths: &[String]) -> Result<()> {
        let begin = format!("# >>> SkillScope {project_id}");
        let end = format!("# <<< SkillScope {project_id}");
        let old = files::read_optional(&self.exclude)?.unwrap_or_default();

        let mut lines: Vec<String> = old.lines().map(str::to_owned).collect();
        // 只有頭尾標記都在時才移除，避免標記缺損時刪到使用者的內容。
        if let Some(from) = lines.iter().position(|line| *line == begin)
            && let Some(length) = lines[from..].iter().position(|line| *line == end)
        {
            lines.drain(from..=from + length);
        }
        if !paths.is_empty() {
            let prefix = project
                .strip_prefix(&self.root)
                .unwrap_or(Path::new(""))
                .components()
                .map(|part| format!("/{}", part.as_os_str().to_string_lossy()))
                .collect::<String>();
            lines.push(begin);
            lines.extend(paths.iter().map(|path| escape(&format!("{prefix}/{path}"))));
            lines.push(end);
        }
        let mut new = lines.join("\n");
        if !new.is_empty() {
            new.push('\n');
        }
        if new != old.replace("\r\n", "\n") {
            files::write_atomic(&self.exclude, &new)?;
        }
        Ok(())
    }
}

/// 讓路徑在 gitignore 語法中只代表自己。
fn escape(path: &str) -> String {
    let mut out = String::new();
    for c in path.chars() {
        if matches!(c, '\\' | '*' | '?' | '[' | ']') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// 回傳已被 Git 追蹤的檔案；無法執行 git 時為 `None`。
pub fn tracked(project: &Path, paths: &[String]) -> Option<Vec<String>> {
    if paths.is_empty() {
        return Some(Vec::new());
    }
    let mut command = Command::new("git");
    command
        .arg("--literal-pathspecs")
        .arg("-C")
        .arg(project)
        .args(["ls-files", "-z", "--"])
        .args(paths);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let output = command.output().ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    Some(
        text.split('\0')
            .filter(|path| !path.is_empty())
            .map(str::to_owned)
            .collect(),
    )
}

/// 確認資料夾可讀，錯誤訊息帶上路徑。
pub fn check_dir(path: &Path) -> Result<()> {
    fs::read_dir(path).at(path).map(|_| ())
}
