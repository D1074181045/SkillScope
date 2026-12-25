//! 各工具的 MCP 設定檔：產生項目，以及只動指定項目的讀寫。

use indexmap::IndexMap;
use serde::Serialize;
use serde_json::value::RawValue;
use serde_json::{Map, Value, json};
use toml_edit::{Array, ArrayOfTables, DocumentMut, InlineTable, Item, Table};

use crate::model::{KeyValue, McpFile, McpInput, Tool, Transport};
use crate::{Result, files, invalid};

const MCP_DIR: &str = "{{MCP_DIR}}";

/// Claude Code 存放自己狀態的檔案，執行中也會改寫。
pub const CLAUDE_STATE: &str = ".claude.json";
/// Claude Code 的專案設定檔；Copilot 與 OMP 也會讀。
pub const PROJECT_MCP: &str = ".mcp.json";

/// 內建 Agent 的設定檔。
pub fn builtin_file(agent: Tool, global: bool) -> McpFile {
    let (format, path) = match (agent, global) {
        (Tool::Claude, true) => (agent, CLAUDE_STATE),
        // 同一個資料夾有 `.mcp.json` 時，Copilot 會整個忽略 `.github/mcp.json`，只能共用。
        (Tool::Claude | Tool::Copilot, false) => (Tool::Claude, PROJECT_MCP),
        (Tool::Codex, _) => (agent, ".codex/config.toml"),
        (Tool::Antigravity, true) => (agent, ".gemini/config/mcp_config.json"),
        (Tool::Antigravity, false) => (agent, ".agents/mcp_config.json"),
        (Tool::Vibe, _) => (agent, ".vibe/config.toml"),
        (Tool::Copilot, true) => (agent, ".copilot/mcp-config.json"),
        (Tool::Gemini, _) => (agent, ".gemini/settings.json"),
        (Tool::Omp, true) => (agent, ".omp/agent/mcp.json"),
        (Tool::Omp, false) => (agent, ".omp/mcp.json"),
    };
    McpFile {
        format,
        path: path.to_owned(),
    }
}

/// 工具必填、但 SkillScope 不管理的欄位；使用者自己設定的值優先。
pub fn default_fields(format: Tool) -> Map<String, Value> {
    match format {
        Tool::Copilot => Map::from_iter([("tools".to_owned(), json!(["*"]))]),
        _ => Map::new(),
    }
}

/// 把 `{{MCP_DIR}}` 換成附檔資料夾的絕對路徑。
fn expand(text: &str, asset_dir: Option<&str>) -> Result<String> {
    if !text.contains(MCP_DIR) {
        return Ok(text.to_owned());
    }
    let Some(dir) = asset_dir else {
        return invalid(format!("使用了 {MCP_DIR}，但這個 MCP 沒有附檔"));
    };
    if cfg!(windows)
        && let Some(rest) = text.strip_prefix(MCP_DIR)
    {
        return Ok(format!("{dir}{}", rest.replace('/', "\\")));
    }
    Ok(text.replace(MCP_DIR, dir))
}

/// 產生寫入設定檔的項目。空的欄位一律省略，讀回後才能與原值比對。
pub fn render(tool: Tool, mcp: &McpInput, asset_dir: Option<&str>) -> Result<Value> {
    if !tool.supports(mcp.transport) {
        return invalid(format!("{} 不支援 SSE", tool.label()));
    }
    let pairs = |list: &[KeyValue]| -> Result<Value> {
        let mut map = Map::new();
        for pair in list {
            map.insert(pair.key.clone(), expand(&pair.value, asset_dir)?.into());
        }
        Ok(Value::Object(map))
    };
    let mut entry = Map::new();
    let mut put = |key: &str, value: Value| {
        let empty = match &value {
            Value::String(text) => text.is_empty(),
            Value::Array(list) => list.is_empty(),
            Value::Object(map) => map.is_empty(),
            _ => false,
        };
        if !empty {
            entry.insert(key.to_owned(), value);
        }
    };

    if tool == Tool::Vibe {
        put("name", mcp.name.clone().into());
        let transport = if mcp.transport == Transport::Stdio {
            "stdio"
        } else {
            "streamable-http"
        };
        put("transport", transport.into());
    }
    // Gemini CLI 的 `type` 只用來區分遠端的兩種類型。
    if matches!(tool, Tool::Claude | Tool::Copilot | Tool::Omp)
        || (tool == Tool::Gemini && mcp.transport != Transport::Stdio)
    {
        put("type", mcp.transport.as_str().into());
    }

    if mcp.transport == Transport::Stdio {
        let command = expand(&mcp.command, asset_dir)?;
        // Vibe 會把字串依空白切開，寫成陣列才能保留含空白的路徑。
        put(
            "command",
            if tool == Tool::Vibe {
                json!([command])
            } else {
                command.into()
            },
        );
        let args = mcp
            .args
            .iter()
            .map(|arg| expand(arg, asset_dir))
            .collect::<Result<Vec<_>>>()?;
        put("args", args.into());
        put("env", pairs(&mcp.env)?);
        if tool != Tool::Claude {
            put("cwd", expand(&mcp.cwd, asset_dir)?.into());
        }
        return Ok(Value::Object(entry));
    }

    let headers = pairs(&mcp.headers)?;
    match tool {
        Tool::Claude | Tool::Copilot | Tool::Gemini | Tool::Omp => {
            put("url", mcp.url.clone().into());
            put("headers", headers);
        }
        Tool::Codex => {
            put("url", mcp.url.clone().into());
            put("http_headers", headers);
        }
        Tool::Antigravity => {
            put("serverUrl", mcp.url.clone().into());
            put("headers", headers);
        }
        Tool::Vibe => {
            put("url", mcp.url.clone().into());
            if !mcp.headers.is_empty() {
                put("auth", json!({ "type": "static", "headers": headers }));
            }
        }
    }
    Ok(Value::Object(entry))
}

/// 與鍵的順序無關的雜湊。
pub fn hash_value(value: &Value) -> String {
    fn canonical(value: &Value) -> Value {
        match value {
            Value::Object(map) => {
                let mut keys: Vec<_> = map.iter().collect();
                keys.sort_by_key(|(key, _)| *key);
                keys.into_iter()
                    .map(|(key, value)| (key.clone(), canonical(value)))
                    .collect()
            }
            Value::Array(list) => list.iter().map(canonical).collect(),
            other => other.clone(),
        }
    }
    files::hash_bytes(canonical(value).to_string().as_bytes())
}

/// JSON 設定檔。`mcpServers` 以外的內容保留原文，不重新序列化：
/// `~/.claude.json` 存有工具自己的狀態，數字精度與跳脫寫法都不應改變。
pub struct JsonFile {
    members: IndexMap<String, Box<RawValue>>,
    servers: Map<String, Value>,
    indent: String,
    newline: bool,
}

impl JsonFile {
    fn parse(text: &str) -> Result<Self> {
        if text.trim().is_empty() {
            return Ok(Self {
                members: IndexMap::new(),
                servers: Map::new(),
                indent: "  ".into(),
                newline: true,
            });
        }
        if !text.trim_start().starts_with('{') {
            return invalid("設定檔最外層必須是 JSON 物件");
        }
        let members: IndexMap<String, Box<RawValue>> = match serde_json::from_str(text) {
            Ok(members) => members,
            Err(error) => return invalid(format!("無法解析 JSON：{error}")),
        };
        let servers = match members
            .get("mcpServers")
            .map(|raw| serde_json::from_str(raw.get()))
        {
            None => Map::new(),
            Some(Ok(Value::Object(servers))) => servers,
            Some(_) => return invalid("MCP 區段的格式不正確"),
        };
        // Copilot 也接受最外層直接列出 MCP；加入 `mcpServers` 後，原有的項目就會失效。
        let bare = |raw: &RawValue| {
            serde_json::from_str::<Value>(raw.get())
                .is_ok_and(|value| value.get("command").or(value.get("url")).is_some())
        };
        if !members.is_empty() && members.values().all(|raw| bare(raw)) {
            return invalid("設定檔沒有 mcpServers 這一層，請先手動加上再處理");
        }
        let indent = text
            .split_once('\n')
            .map(|(_, rest)| &rest[..rest.len() - rest.trim_start_matches([' ', '\t']).len()])
            .filter(|indent| !indent.is_empty())
            .unwrap_or("  ");
        Ok(Self {
            servers,
            indent: indent.to_owned(),
            newline: text.ends_with('\n'),
            members,
        })
    }

    fn to_text(&self) -> Result<String> {
        let mut servers = Vec::new();
        let format = serde_json::ser::PrettyFormatter::with_indent(self.indent.as_bytes());
        self.servers
            .serialize(&mut serde_json::Serializer::with_formatter(
                &mut servers,
                format,
            ))?;
        // JSON 字串內不會有換行字元，因此可直接替換來縮排。
        let servers =
            String::from_utf8_lossy(&servers).replace('\n', &format!("\n{}", self.indent));

        let mut lines = Vec::new();
        for (key, raw) in &self.members {
            let value = match key.as_str() {
                "mcpServers" if self.servers.is_empty() => continue,
                "mcpServers" => servers.as_str(),
                _ => raw.get(),
            };
            lines.push(format!(
                "{}{}: {value}",
                self.indent,
                Value::from(key.as_str())
            ));
        }
        if !self.servers.is_empty() && !self.members.contains_key("mcpServers") {
            lines.push(format!("{}\"mcpServers\": {servers}", self.indent));
        }
        if lines.is_empty() {
            return Ok(String::new());
        }
        let end = if self.newline { "\n" } else { "" };
        Ok(format!("{{\n{}\n}}{end}", lines.join(",\n")))
    }
}

/// 已解析的設定檔。未受管理的內容（含 TOML 註解）會原樣保留。
pub enum ConfigFile {
    Json(JsonFile),
    /// `[mcp_servers.<名稱>]`
    TomlTables(DocumentMut),
    /// `[[mcp_servers]]`
    TomlArray(DocumentMut),
}

impl ConfigFile {
    pub fn parse(tool: Tool, text: &str) -> Result<Self> {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let toml = || match text.parse::<DocumentMut>() {
            Ok(doc) => Ok(doc),
            // 只回報位置；錯誤全文會引用原始內容，可能含有金鑰。
            Err(error) => invalid(format!("無法解析 TOML：{}", error.message())),
        };
        let file = match tool {
            Tool::Claude | Tool::Antigravity | Tool::Copilot | Tool::Gemini | Tool::Omp => {
                Self::Json(JsonFile::parse(text)?)
            }
            Tool::Codex => Self::TomlTables(toml()?),
            Tool::Vibe => {
                let mut doc = toml()?;
                // `mcp_servers = []` 是行內陣列，統一轉成 `[[mcp_servers]]` 處理。
                if let Some(item) = doc.remove("mcp_servers") {
                    match item.into_array_of_tables() {
                        Ok(list) => doc.insert("mcp_servers", Item::ArrayOfTables(list)),
                        Err(item) if item.as_array().is_some_and(Array::is_empty) => None,
                        Err(_) => return invalid("mcp_servers 的格式不正確"),
                    };
                }
                Self::TomlArray(doc)
            }
        };
        let valid = match &file {
            Self::TomlTables(doc) => doc.get("mcp_servers").is_none_or(Item::is_table_like),
            Self::Json(_) | Self::TomlArray(_) => true,
        };
        if valid {
            Ok(file)
        } else {
            invalid("MCP 區段的格式不正確")
        }
    }

    pub fn names(&self) -> Vec<String> {
        match self {
            Self::Json(file) => file.servers.keys().cloned().collect(),
            Self::TomlTables(doc) => doc
                .get("mcp_servers")
                .and_then(Item::as_table_like)
                .map(|servers| servers.iter().map(|(name, _)| name.to_owned()).collect())
                .unwrap_or_default(),
            Self::TomlArray(doc) => doc
                .get("mcp_servers")
                .and_then(Item::as_array_of_tables)
                .into_iter()
                .flat_map(ArrayOfTables::iter)
                .filter_map(|table| Some(table.get("name")?.as_str()?.to_owned()))
                .collect(),
        }
    }

    pub fn get(&self, name: &str) -> Option<Value> {
        match self {
            Self::Json(file) => file.servers.get(name).cloned(),
            Self::TomlTables(doc) => doc
                .get("mcp_servers")?
                .as_table_like()?
                .get(name)
                .map(item_to_json),
            Self::TomlArray(doc) => {
                let list = doc.get("mcp_servers")?.as_array_of_tables()?;
                list.iter()
                    .find(|table| is_named(table, name))
                    .map(table_to_json)
            }
        }
    }

    pub fn set(&mut self, name: &str, value: &Value) {
        match self {
            Self::Json(file) => {
                file.servers.insert(name.to_owned(), value.clone());
            }
            Self::TomlTables(doc) => {
                let servers = doc.entry("mcp_servers").or_insert_with(|| {
                    let mut table = Table::new();
                    table.set_implicit(true);
                    Item::Table(table)
                });
                if let Some(servers) = servers.as_table_like_mut() {
                    servers.insert(name, Item::Table(json_to_table(value)));
                }
            }
            Self::TomlArray(doc) => {
                let servers = doc
                    .entry("mcp_servers")
                    .or_insert_with(|| Item::ArrayOfTables(ArrayOfTables::new()));
                if let Some(list) = servers.as_array_of_tables_mut() {
                    let table = json_to_table(value);
                    let index = list.iter().position(|table| is_named(table, name));
                    match index.and_then(|index| list.get_mut(index)) {
                        Some(existing) => {
                            let decor = existing.decor().clone();
                            let position = existing.position();
                            *existing = table;
                            *existing.decor_mut() = decor;
                            existing.set_position(position);
                        }
                        None => list.push(table),
                    }
                }
            }
        }
    }

    pub fn remove(&mut self, name: &str) {
        match self {
            Self::Json(file) => {
                file.servers.shift_remove(name);
            }
            Self::TomlTables(doc) => {
                if let Some(servers) = doc.get_mut("mcp_servers").and_then(Item::as_table_like_mut)
                {
                    servers.remove(name);
                    if servers.is_empty() {
                        doc.remove("mcp_servers");
                    }
                }
            }
            Self::TomlArray(doc) => {
                if let Some(list) = doc
                    .get_mut("mcp_servers")
                    .and_then(Item::as_array_of_tables_mut)
                {
                    list.retain(|table| !is_named(table, name));
                    if list.is_empty() {
                        doc.remove("mcp_servers");
                    }
                }
            }
        }
    }

    /// 序列化；沒有任何內容時為 `None`，代表檔案可以刪除。
    pub fn to_text(&self) -> Result<Option<String>> {
        let text = match self {
            Self::Json(file) => file.to_text()?,
            Self::TomlTables(doc) | Self::TomlArray(doc) => doc.to_string(),
        };
        Ok((!text.trim().is_empty()).then_some(text))
    }
}

fn is_named(table: &Table, name: &str) -> bool {
    table.get("name").and_then(Item::as_str) == Some(name)
}

fn table_to_json(table: &Table) -> Value {
    table
        .iter()
        .map(|(key, item)| (key.to_owned(), item_to_json(item)))
        .collect()
}

fn item_to_json(item: &Item) -> Value {
    match item {
        Item::None => Value::Null,
        Item::Value(value) => toml_to_json(value),
        Item::Table(table) => table_to_json(table),
        Item::ArrayOfTables(list) => list.iter().map(table_to_json).collect(),
    }
}

fn toml_to_json(value: &toml_edit::Value) -> Value {
    use toml_edit::Value as Toml;
    match value {
        Toml::String(text) => text.value().as_str().into(),
        Toml::Integer(number) => (*number.value()).into(),
        Toml::Float(number) => (*number.value()).into(),
        Toml::Boolean(flag) => (*flag.value()).into(),
        Toml::Datetime(time) => time.value().to_string().into(),
        Toml::Array(list) => list.iter().map(toml_to_json).collect(),
        Toml::InlineTable(table) => table
            .iter()
            .map(|(key, value)| (key.to_owned(), toml_to_json(value)))
            .collect(),
    }
}

fn json_to_toml(value: &Value) -> toml_edit::Value {
    match value {
        Value::Array(list) => list.iter().map(json_to_toml).collect::<Array>().into(),
        Value::Object(map) => map
            .iter()
            .map(|(key, value)| (key.as_str(), json_to_toml(value)))
            .collect::<InlineTable>()
            .into(),
        Value::String(text) => text.as_str().into(),
        Value::Bool(flag) => (*flag).into(),
        Value::Number(number) => match (number.as_i64(), number.as_f64()) {
            (Some(number), _) => number.into(),
            (None, Some(number)) => number.into(),
            (None, None) => number.to_string().into(),
        },
        Value::Null => "".into(),
    }
}

fn json_to_table(value: &Value) -> Table {
    let mut table = Table::new();
    for (key, value) in value.as_object().into_iter().flatten() {
        table.insert(key, Item::Value(json_to_toml(value)));
    }
    table
}
