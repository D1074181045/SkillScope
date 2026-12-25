//! Agent 清單：每個 Agent 的 Skill 資料夾與 MCP 設定檔、還會讀哪些位置，以及使用者的自訂。

use std::collections::BTreeSet;
use std::path::{Component, Path};

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::config::{self, PROJECT_MCP};
use crate::model::{McpFile, Tool, Transport};
use crate::store::App;
use crate::{Result, invalid};

/// 多個 Agent 都會讀的共用資料夾。
pub(crate) const SHARED: &str = ".agents/skills";

struct Builtin {
    key: &'static str,
    name: &'static str,
    global: &'static str,
    project: &'static str,
    /// 除了自己的資料夾，還會讀的位置（全域、專案）。
    also: [&'static [&'static str]; 2],
    /// 除了自己的設定檔，還會從專案的這些檔案讀 MCP。
    also_mcp: &'static [&'static str],
    /// 任一存在即視為已安裝，相對於使用者資料夾。
    detect: &'static [&'static str],
}

const CLAUDE_DIR: &str = ".claude/skills";
const CODEX_DIR: &str = ".codex/skills";

/// 位置以實測為準，見 SPEC 的「查證狀態」。
const BUILTINS: &[Builtin] = &[
    Builtin {
        key: "claude",
        name: "Claude Code",
        global: CLAUDE_DIR,
        project: CLAUDE_DIR,
        also: [&[], &[]],
        also_mcp: &[],
        detect: &[".claude"],
    },
    Builtin {
        key: "codex",
        name: "Codex",
        global: CODEX_DIR,
        project: CODEX_DIR,
        also: [&[SHARED], &[SHARED]],
        also_mcp: &[],
        detect: &[".codex"],
    },
    Builtin {
        key: ANTIGRAVITY,
        name: "Antigravity",
        global: ".gemini/config/skills",
        project: SHARED,
        also: [&[], &[]],
        also_mcp: &[],
        detect: &[".gemini/antigravity", ".gemini/antigravity-cli"],
    },
    Builtin {
        key: "vibe",
        name: "Vibe",
        global: ".vibe/skills",
        project: ".vibe/skills",
        also: [&[SHARED], &[SHARED]],
        also_mcp: &[],
        detect: &[".vibe"],
    },
    Builtin {
        key: "copilot",
        name: "GitHub Copilot",
        global: ".copilot/skills",
        // Copilot 不讀專案的 `.copilot/skills`。
        project: ".github/skills",
        also: [&[SHARED], &[SHARED, CLAUDE_DIR]],
        also_mcp: &[],
        detect: &[".copilot"],
    },
    Builtin {
        key: "gemini",
        name: "Gemini CLI",
        global: ".gemini/skills",
        project: ".gemini/skills",
        also: [&[SHARED], &[SHARED]],
        also_mcp: &[],
        // `.gemini` 也屬於 Antigravity，不能只看它。
        detect: &[".gemini/settings.json", ".gemini/skills"],
    },
    Builtin {
        key: "omp",
        name: "OMP",
        global: ".omp/agent/skills",
        project: ".omp/skills",
        also: [
            &[SHARED, CLAUDE_DIR, CODEX_DIR],
            &[SHARED, CLAUDE_DIR, CODEX_DIR],
        ],
        also_mcp: &[PROJECT_MCP, ".codex/config.toml"],
        detect: &[".omp"],
    },
];

const ANTIGRAVITY: &str = "antigravity";

#[derive(Debug, Clone, Serialize)]
pub struct Agent {
    pub key: String,
    pub name: String,
    /// 相對於使用者資料夾；沒有就不能用在全域。
    pub global_dir: Option<String>,
    /// 相對於專案；沒有就不能用在專案。
    pub project_dir: Option<String>,
    pub custom: bool,
    /// 內建 Agent 的資料夾被使用者改過。
    pub overridden: bool,
    pub detected: bool,
    /// 是否出現在側邊欄，也決定要偵測哪些位置。不影響已放入的內容。
    pub visible: bool,
    /// 沒有就不能在那裡管理 MCP。
    pub global_mcp: Option<McpFile>,
    pub project_mcp: Option<McpFile>,
    /// 會從專案的哪些設定檔讀 MCP，含自己的。全域只讀自己的。
    pub project_mcp_reads: Vec<String>,
    /// 能否使用 SSE 類型的 MCP。
    pub sse: bool,
    /// 會讀的所有資料夾，含自己的。
    pub global_reads: Vec<String>,
    pub project_reads: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct AgentInput {
    pub name: String,
    #[serde(default)]
    pub global_dir: String,
    #[serde(default)]
    pub project_dir: String,
    /// 自訂 Agent 的 MCP 設定檔與哪個工具的格式相同；內建的不能改。
    #[serde(default)]
    pub mcp_format: Option<Tool>,
    #[serde(default)]
    pub global_mcp: String,
    #[serde(default)]
    pub project_mcp: String,
}

impl Agent {
    pub fn dir(&self, global: bool) -> Option<&str> {
        let dir = if global {
            &self.global_dir
        } else {
            &self.project_dir
        };
        dir.as_deref()
    }

    pub fn mcp_file(&self, global: bool) -> Option<&McpFile> {
        if global {
            self.global_mcp.as_ref()
        } else {
            self.project_mcp.as_ref()
        }
    }

    pub(crate) fn reads(&self, global: bool) -> &[String] {
        if global {
            &self.global_reads
        } else {
            &self.project_reads
        }
    }
}

fn reads(own: Option<&String>, also: &[&str]) -> Vec<String> {
    let also = also.iter().map(|dir| (*dir).to_owned());
    let mut dirs: Vec<String> = own.cloned().into_iter().chain(also).collect();
    dirs.sort();
    dirs.dedup();
    dirs
}

/// 選用這些 Agent 時要寫入的資料夾。
/// 內容已放進共用資料夾時，讀得到它的 Agent 不再另放一份；Codex 會把同名的兩份都列出來。
pub(crate) fn target_dirs<'a>(
    agents: impl Iterator<Item = &'a Agent> + Clone,
    global: bool,
) -> BTreeSet<String> {
    let shared = agents
        .clone()
        .any(|agent| agent.dir(global) == Some(SHARED));
    agents
        .filter_map(|agent| {
            if shared && agent.reads(global).iter().any(|dir| dir == SHARED) {
                return Some(SHARED);
            }
            agent.dir(global)
        })
        .map(str::to_owned)
        .collect()
}

/// 放在這個資料夾時只能用複製：Antigravity 不讀連結。
pub(crate) fn copy_only(agents: &[Agent], dir: &str, global: bool) -> bool {
    dir == SHARED
        || agents
            .iter()
            .any(|agent| agent.key == ANTIGRAVITY && agent.dir(global) == Some(dir))
}

pub(crate) fn read_agents(conn: &Connection, home: Option<&Path>) -> Result<Vec<Agent>> {
    struct Row {
        key: String,
        name: Option<String>,
        global_dir: Option<String>,
        project_dir: Option<String>,
        visible: Option<bool>,
        custom: bool,
        mcp_format: Option<String>,
        global_mcp: Option<String>,
        project_mcp: Option<String>,
    }
    let mut statement = conn.prepare(
        "SELECT key, name, global_dir, project_dir, visible, custom,
                mcp_format, global_mcp, project_mcp FROM agents
         ORDER BY name COLLATE NOCASE",
    )?;
    let rows = statement.query_map([], |row| {
        Ok(Row {
            key: row.get(0)?,
            name: row.get(1)?,
            global_dir: row.get(2)?,
            project_dir: row.get(3)?,
            visible: row.get(4)?,
            custom: row.get(5)?,
            mcp_format: row.get(6)?,
            global_mcp: row.get(7)?,
            project_mcp: row.get(8)?,
        })
    })?;
    let mut rows = rows.collect::<rusqlite::Result<Vec<_>>>()?;
    let mut statement =
        conn.prepare("SELECT agent FROM project_skills UNION SELECT agent FROM project_mcps")?;
    let used = statement
        .query_map([], |row| row.get(0))?
        .collect::<rusqlite::Result<BTreeSet<String>>>()?;

    let mut agents = Vec::new();
    for item in BUILTINS {
        let row = rows
            .iter()
            .position(|row| row.key == item.key)
            .map(|index| rows.remove(index));
        let (global, project, visible) = match row {
            Some(row) => (row.global_dir, row.project_dir, row.visible),
            None => (None, None, None),
        };
        let detected = home.is_some_and(|home| {
            let mut paths = item.detect.iter();
            paths.any(|path| home.join(path).exists())
        });
        let overridden = global.is_some() || project.is_some();
        let global_dir = Some(global.unwrap_or_else(|| item.global.into()));
        let project_dir = Some(project.unwrap_or_else(|| item.project.into()));
        let tool: Tool = item.key.parse()?;
        let project_mcp = config::builtin_file(tool, false);
        agents.push(Agent {
            key: item.key.into(),
            name: item.name.into(),
            overridden,
            global_reads: reads(global_dir.as_ref(), item.also[0]),
            project_reads: reads(project_dir.as_ref(), item.also[1]),
            global_dir,
            project_dir,
            custom: false,
            detected,
            // 沒偵測到但已在使用的，仍要看得到才能管理。
            visible: visible.unwrap_or(detected || used.contains(item.key)),
            global_mcp: Some(config::builtin_file(tool, true)),
            project_mcp_reads: reads(Some(&project_mcp.path), item.also_mcp),
            project_mcp: Some(project_mcp),
            sse: tool.supports(Transport::Sse),
        });
    }
    for row in rows.into_iter().filter(|row| row.custom) {
        let format = row.mcp_format.map(|format| format.parse()).transpose()?;
        let file = |path: Option<String>| {
            Some(McpFile {
                format: format?,
                path: path?,
            })
        };
        let project_mcp = file(row.project_mcp);
        agents.push(Agent {
            name: row.name.unwrap_or_else(|| row.key.clone()),
            key: row.key,
            global_reads: reads(row.global_dir.as_ref(), &[]),
            project_reads: reads(row.project_dir.as_ref(), &[]),
            global_dir: row.global_dir,
            project_dir: row.project_dir,
            custom: true,
            overridden: false,
            detected: true,
            visible: row.visible.unwrap_or(true),
            global_mcp: file(row.global_mcp),
            project_mcp_reads: reads(project_mcp.as_ref().map(|file| &file.path), &[]),
            project_mcp,
            sse: format.is_some_and(|format| format.supports(Transport::Sse)),
        });
    }
    Ok(agents)
}

pub(crate) fn find_agent<'a>(agents: &'a [Agent], key: &str) -> Result<&'a Agent> {
    match agents.iter().find(|agent| agent.key == key) {
        Some(agent) => Ok(agent),
        None => invalid(format!("找不到 Agent：{key}")),
    }
}

/// 整理使用者輸入的位置；只接受 `base` 之內的，備份與還原才能沿用同一個相對路徑。
/// `kind` 與 `example` 只用在錯誤訊息。
fn clean_path<'a>(
    input: &str,
    base: Option<&Path>,
    known: impl IntoIterator<Item = &'a str>,
    [kind, example]: [&str; 2],
) -> Result<Option<String>> {
    let text = input.trim();
    if text.is_empty() {
        return Ok(None);
    }
    let outside = || {
        invalid(match base {
            Some(_) => format!("全域的{kind}必須在使用者資料夾之內，例如 ~/{example}"),
            None => format!("專案的{kind}必須是專案內的相對路徑，例如 {example}"),
        })
    };
    let path = Path::new(text);
    let relative = if let Some(base) = base {
        match (
            text.strip_prefix("~/").or(text.strip_prefix("~\\")),
            path.is_absolute(),
        ) {
            (Some(rest), _) => Path::new(rest).to_path_buf(),
            (None, true) => match path.strip_prefix(base) {
                Ok(rest) => rest.to_path_buf(),
                Err(_) => return outside(),
            },
            (None, false) => path.to_path_buf(),
        }
    } else {
        path.to_path_buf()
    };
    let mut parts = Vec::new();
    // macOS 上反斜線是合法字元，但這裡一律當成分隔符號，避免同一份設定在兩個平台意義不同。
    let relative = relative.to_string_lossy().replace('\\', "/");
    for part in Path::new(&relative).components() {
        match part {
            Component::Normal(part) => parts.push(part.to_string_lossy().into_owned()),
            Component::CurDir => {}
            _ => return outside(),
        }
    }
    if parts
        .iter()
        .any(|part| part == "~" || part.eq_ignore_ascii_case(".git") || part.contains(':'))
    {
        return outside();
    }
    if parts.is_empty() {
        return invalid(format!("不能直接使用最上層的資料夾，請指定{kind}"));
    }
    let dir = parts.join("/");
    // Windows 與 macOS 不分大小寫；沿用已知的寫法，才不會把同一個位置當成兩個。
    let same = known
        .into_iter()
        .find(|item| item.eq_ignore_ascii_case(&dir))
        .map(str::to_owned);
    Ok(Some(same.unwrap_or(dir)))
}

const SKILL_DIR: [&str; 2] = ["Skill 資料夾", ".my-agent/skills"];

fn clean_dir(input: &str, base: Option<&Path>, known: &[Agent]) -> Result<Option<String>> {
    let known = known
        .iter()
        .flat_map(|agent| [&agent.global_dir, &agent.project_dir])
        .flatten()
        .map(String::as_str);
    clean_path(input, base, known.chain([SHARED]), SKILL_DIR)
}

/// 自訂 Agent 的 MCP 設定檔。同一個檔案可以共用，但格式必須相同。
fn clean_mcp(
    conn: &Connection,
    input: &str,
    base: Option<&Path>,
    format: Tool,
    others: &[&Agent],
) -> Result<Option<String>> {
    let global = base.is_some();
    // 換了位置或刪掉 Agent 之後，舊檔中可能還有等著移除的項目。
    let mut statement = conn.prepare(
        "SELECT DISTINCT d.slot FROM deployments d JOIN projects p ON p.id = d.project_id
         WHERE d.kind = 'mcp' AND p.is_global = ?1",
    )?;
    let written = statement
        .query_map([global], |row| row.get::<_, String>(0))?
        .map(|slot| slot?.parse())
        .collect::<Result<Vec<McpFile>>>()?;
    let owned = others.iter().filter_map(|agent| agent.mcp_file(global));
    let known: Vec<&McpFile> = owned.chain(&written).collect();
    let extension = if format.is_toml() { "toml" } else { "json" };
    let path = clean_path(
        input,
        base,
        known.iter().map(|file| file.path.as_str()),
        ["MCP 設定檔", &format!(".my-agent/mcp.{extension}")],
    )?;
    let Some(path) = path else {
        return Ok(None);
    };
    if Path::new(&path)
        .extension()
        .is_none_or(|text| !text.eq_ignore_ascii_case(extension))
    {
        return invalid(format!(
            "{} 格式的 MCP 設定檔必須是 .{extension} 檔案",
            format.label()
        ));
    }
    if let Some(file) = known
        .iter()
        .find(|file| file.path == path && file.format != format)
    {
        return invalid(format!(
            "{path} 已經以 {} 的格式使用，請選擇相同的格式",
            file.format.label()
        ));
    }
    Ok(Some(path))
}

impl App {
    pub fn agents(&self) -> Result<Vec<Agent>> {
        read_agents(&self.conn(), self.home())
    }

    /// 新增自訂 Agent，或修改資料夾；`key` 為 `None` 代表新增。內建的只能改資料夾，留空代表用預設值。
    pub fn save_agent(&self, key: Option<&str>, input: &AgentInput) -> Result<String> {
        let conn = self.conn();
        let agents = read_agents(&conn, self.home())?;
        let global = clean_dir(
            &input.global_dir,
            self.home().or(Some(Path::new(""))),
            &agents,
        )?;
        let project = clean_dir(&input.project_dir, None, &agents)?;
        if let Some(item) = BUILTINS.iter().find(|item| Some(item.key) == key) {
            // 與預設相同就不另外記錄，日後預設值更新時才會跟著變。
            let global = global.filter(|dir| dir != item.global);
            let project = project.filter(|dir| dir != item.project);
            conn.execute(
                "INSERT INTO agents (key, global_dir, project_dir) VALUES (?1, ?2, ?3)
                 ON CONFLICT (key) DO UPDATE SET
                 global_dir = excluded.global_dir, project_dir = excluded.project_dir",
                params![item.key, global, project],
            )?;
            return Ok(item.key.into());
        }
        let name = input.name.trim();
        if name.is_empty() || name.chars().count() > 40 {
            return invalid("Agent 名稱必須是 1 到 40 個字");
        }
        if agents.iter().any(|agent| {
            Some(agent.key.as_str()) != key && agent.name.to_lowercase() == name.to_lowercase()
        }) {
            return invalid(format!("Agent 名稱「{name}」已存在"));
        }
        let others: Vec<_> = agents
            .iter()
            .filter(|agent| Some(agent.key.as_str()) != key)
            .collect();
        let (global_mcp, project_mcp) = match input.mcp_format {
            Some(format) => (
                clean_mcp(
                    &conn,
                    &input.global_mcp,
                    self.home().or(Some(Path::new(""))),
                    format,
                    &others,
                )?,
                clean_mcp(&conn, &input.project_mcp, None, format, &others)?,
            ),
            None if input.global_mcp.trim().is_empty() && input.project_mcp.trim().is_empty() => {
                (None, None)
            }
            None => return invalid("請選擇 MCP 設定檔的格式"),
        };
        if [&global, &project, &global_mcp, &project_mcp]
            .iter()
            .all(|path| path.is_none())
        {
            return invalid("Skill 資料夾與 MCP 設定檔至少要填一個");
        }
        let format = input
            .mcp_format
            .filter(|_| global_mcp.is_some() || project_mcp.is_some())
            .map(Tool::as_str);
        let key = match key {
            Some(key) => find_agent(&agents, key)?.key.clone(),
            None => {
                let number: i64 = conn
                    .query_row(
                        "SELECT MAX(CAST(substr(key, 8) AS INTEGER)) FROM agents WHERE custom = 1",
                        [],
                        |row| row.get::<_, Option<i64>>(0),
                    )
                    .optional()?
                    .flatten()
                    .unwrap_or(0);
                format!("custom-{}", number + 1)
            }
        };
        conn.execute(
            "INSERT INTO agents (key, name, global_dir, project_dir, custom,
                                 mcp_format, global_mcp, project_mcp)
             VALUES (?1, ?2, ?3, ?4, 1, ?5, ?6, ?7)
             ON CONFLICT (key) DO UPDATE SET name = excluded.name,
             global_dir = excluded.global_dir, project_dir = excluded.project_dir,
             mcp_format = excluded.mcp_format, global_mcp = excluded.global_mcp,
             project_mcp = excluded.project_mcp",
            params![key, name, global, project, format, global_mcp, project_mcp],
        )?;
        Ok(key)
    }

    pub fn show_agent(&self, key: &str, visible: bool) -> Result<()> {
        let conn = self.conn();
        find_agent(&read_agents(&conn, self.home())?, key)?;
        conn.execute(
            "INSERT INTO agents (key, visible) VALUES (?1, ?2)
             ON CONFLICT (key) DO UPDATE SET visible = excluded.visible",
            params![key, visible],
        )?;
        Ok(())
    }

    /// 只能刪除自訂的 Agent；仍有啟用的 Skill 或 MCP 時拒絕，以免留下沒人管理的內容。
    pub fn delete_agent(&self, key: &str) -> Result<()> {
        let conn = self.conn();
        let agents = read_agents(&conn, self.home())?;
        if !find_agent(&agents, key)?.custom {
            return invalid("內建的 Agent 不能刪除，可以改為不顯示");
        }
        let mut statement = conn.prepare(
            "SELECT name FROM projects WHERE id IN (
                SELECT project_id FROM project_skills WHERE agent = ?1
                UNION SELECT project_id FROM project_mcps WHERE agent = ?1
             ) ORDER BY is_global DESC, name",
        )?;
        let used = statement
            .query_map([key], |row| row.get(0))?
            .collect::<rusqlite::Result<Vec<String>>>()?;
        if !used.is_empty() {
            return invalid(format!(
                "還有 Skill 或 MCP 啟用給這個 Agent，請先在這些地方移除：{}",
                used.join("、")
            ));
        }
        conn.execute("DELETE FROM agents WHERE key = ?1", [key])?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleans_directories() {
        let home = std::env::temp_dir();
        let global = |text: &str| clean_dir(text, Some(&home), &[]);
        assert_eq!(
            global("~/.x/skills/").unwrap().as_deref(),
            Some(".x/skills")
        );
        assert_eq!(global(".x\\skills").unwrap().as_deref(), Some(".x/skills"));
        let absolute = home.join(".x").join("skills");
        assert_eq!(
            global(absolute.to_str().unwrap()).unwrap().as_deref(),
            Some(".x/skills")
        );
        assert_eq!(global(".Agents/Skills").unwrap().as_deref(), Some(SHARED));
        assert_eq!(global(" ").unwrap(), None);
        for bad in ["~", "~/", ".", "../x", "~/../x", "a/.git/x", "/"] {
            assert!(global(bad).is_err(), "{bad}");
            assert!(clean_dir(bad, None, &[]).is_err(), "{bad}");
        }
        assert!(clean_dir(absolute.to_str().unwrap(), None, &[]).is_err());
        assert!(clean_dir("~/x", None, &[]).is_err());
    }
}
