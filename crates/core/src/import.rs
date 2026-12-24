//! 匯入：從資料夾、壓縮檔或 `SKILL.md` 取得 Skill，以及解析 MCP 的 JSON。

use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::{Map, Value};

use crate::files::{self, Limits};
use crate::model::{KeyValue, McpInput, Transport, check_skill_name};
use crate::{IoContext, Result, invalid};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportStatus {
    Added,
    Updated,
    Unchanged,
    /// 同名但內容不同，需使用者同意才覆蓋。
    Exists,
    Failed,
}

#[derive(Debug, Clone, Serialize)]
pub struct ImportOutcome {
    pub name: String,
    pub status: ImportStatus,
    pub message: Option<String>,
}

pub struct SkillMeta {
    pub name: String,
    pub description: String,
}

/// 把來源（資料夾、`.zip`／`.skill`、單一檔案）放進暫存資料夾。
pub fn stage(source: &Path, staging: &Path, limits: Limits) -> Result<()> {
    if source.is_dir() {
        return files::copy_dir(source, staging, limits);
    }
    let extension = source
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or("");
    if extension.eq_ignore_ascii_case("zip") || extension.eq_ignore_ascii_case("skill") {
        return files::unzip(source, staging, limits);
    }
    let size = fs::metadata(source).at(source)?.len();
    if size > limits.bytes {
        return invalid(format!("檔案過大：上限為 {} MB", limits.bytes >> 20));
    }
    let Some(name) = source.file_name() else {
        return invalid("無法辨識檔名");
    };
    fs::copy(source, staging.join(name)).at(source)?;
    Ok(())
}

/// 找出所有含 `SKILL.md` 的資料夾；找到後不再往下找。
pub fn find_skills(dir: &Path, depth: usize, found: &mut Vec<PathBuf>) -> Result<()> {
    if dir.join("SKILL.md").is_file() {
        found.push(dir.to_path_buf());
        return Ok(());
    }
    if depth == 0 {
        return Ok(());
    }
    let mut children: Vec<_> = fs::read_dir(dir)
        .at(dir)?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.is_dir())
        .collect();
    children.sort();
    for child in children {
        find_skills(&child, depth - 1, found)?;
    }
    Ok(())
}

pub fn read_skill_meta(dir: &Path) -> Result<SkillMeta> {
    let path = dir.join("SKILL.md");
    let text = fs::read_to_string(&path).at(&path)?;
    parse_skill_meta(&text)
}

pub fn parse_skill_meta(text: &str) -> Result<SkillMeta> {
    let meta = parse_frontmatter(text)?;
    check_skill_name(&meta.name)?;
    Ok(meta)
}

fn parse_frontmatter(text: &str) -> Result<SkillMeta> {
    let text = text
        .strip_prefix('\u{feff}')
        .unwrap_or(text)
        .replace("\r\n", "\n");
    let Some(block) = text
        .strip_prefix("---\n")
        .and_then(|rest| rest.split_once("\n---").map(|(block, _)| block))
    else {
        return invalid("SKILL.md 開頭缺少 --- 包住的 frontmatter");
    };
    let yaml = serde_yaml_ng::from_str::<serde_yaml_ng::Value>(block).ok();
    let field = |key: &str| -> Option<String> {
        let value = match &yaml {
            Some(yaml) => match yaml.get(key)? {
                serde_yaml_ng::Value::String(text) => text.clone(),
                serde_yaml_ng::Value::Number(number) => number.to_string(),
                _ => return None,
            },
            // 描述中未加引號的冒號會讓 YAML 解析失敗，但各工具多半仍接受。
            None => block
                .lines()
                .find_map(|line| line.strip_prefix(key)?.strip_prefix(':'))?
                .trim()
                .trim_matches(['"', '\''])
                .to_owned(),
        };
        let value = value.trim().to_owned();
        (!value.is_empty()).then_some(value)
    };
    let Some(name) = field("name") else {
        return invalid("SKILL.md 的 frontmatter 缺少 name");
    };
    let Some(description) = field("description") else {
        return invalid("SKILL.md 的 frontmatter 缺少 description");
    };
    Ok(SkillMeta { name, description })
}

/// 解析各工具常見的 MCP JSON；接受 `mcpServers`、`servers`、名稱對照表或單一項目。
pub fn parse_mcp_json(text: &str) -> Result<Vec<McpInput>> {
    let value: Value = match serde_json::from_str(text.trim()) {
        Ok(value) => value,
        Err(error) => return invalid(format!("無法解析 JSON：{error}")),
    };
    let Value::Object(root) = value else {
        return invalid("最外層必須是 JSON 物件");
    };
    let is_server = |map: &Map<String, Value>| {
        ["command", "url", "serverUrl", "httpUrl"]
            .iter()
            .any(|key| {
                map.get(*key)
                    .is_some_and(|value| value.is_string() || value.is_array())
            })
    };
    if is_server(&root) {
        return Ok(vec![parse_server("", &root)?]);
    }
    let servers = ["mcpServers", "servers", "mcp_servers"]
        .iter()
        .find_map(|key| root.get(*key)?.as_object())
        .unwrap_or(&root);
    let mut result = Vec::new();
    for (name, server) in servers {
        match server.as_object() {
            Some(map) if is_server(map) => result.push(parse_server(name, map)?),
            _ => return invalid(format!("「{name}」缺少 command 或 url")),
        }
    }
    if result.is_empty() {
        return invalid("找不到任何 MCP 設定");
    }
    Ok(result)
}

pub(crate) fn parse_server(name: &str, map: &Map<String, Value>) -> Result<McpInput> {
    let text = |value: &Value| match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    };
    let get = |key: &str| map.get(key).map(&text).unwrap_or_default();
    let list = |key: &str| -> Vec<String> {
        map.get(key)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(&text)
            .collect()
    };
    let pairs = |value: Option<&Value>| -> Vec<KeyValue> {
        value
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .map(|(key, value)| KeyValue {
                key: key.clone(),
                value: text(value),
                secret: looks_secret(key),
            })
            .collect()
    };

    let mut args = list("args");
    let command = match map.get("command") {
        Some(Value::Array(_)) => {
            let mut parts = list("command");
            if parts.is_empty() {
                return invalid(format!("「{name}」的 command 是空的"));
            }
            let command = parts.remove(0);
            parts.append(&mut args);
            args = parts;
            command
        }
        _ => get("command"),
    };
    let url = ["url", "serverUrl", "httpUrl"]
        .into_iter()
        .map(get)
        .find(|url| !url.is_empty())
        .unwrap_or_default();
    let kind = if map.contains_key("type") {
        get("type")
    } else {
        get("transport")
    };
    let transport = match kind.as_str() {
        _ if !command.is_empty() => Transport::Stdio,
        "sse" => Transport::Sse,
        _ => Transport::Http,
    };
    Ok(McpInput {
        name: clean_name(name),
        transport,
        command,
        args,
        env: pairs(map.get("env")),
        cwd: get("cwd"),
        url,
        // Codex 用 `http_headers`，Vibe 放在 `auth.headers`。
        headers: pairs(
            map.get("headers")
                .or_else(|| map.get("http_headers"))
                .or_else(|| map.get("auth")?.get("headers")),
        ),
    })
}

fn clean_name(name: &str) -> String {
    let replaced: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .take(64)
        .collect();
    replaced.trim_matches(['-', '_']).to_owned()
}

fn looks_secret(key: &str) -> bool {
    let key = key.to_ascii_uppercase();
    [
        "KEY",
        "TOKEN",
        "SECRET",
        "PASSWORD",
        "PASSWD",
        "CREDENTIAL",
        "AUTH",
        "COOKIE",
    ]
    .iter()
    .any(|word| key.contains(word))
}
