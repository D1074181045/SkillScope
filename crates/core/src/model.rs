use serde::{Deserialize, Serialize};

use crate::{Error, Result, invalid};

macro_rules! text_enum {
    ($name:ident { $($variant:ident = $text:literal),+ $(,)? }) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        pub enum $name { $(#[serde(rename = $text)] $variant),+ }

        impl $name {
            pub const ALL: &'static [Self] = &[$(Self::$variant),+];

            pub fn as_str(self) -> &'static str {
                match self { $(Self::$variant => $text),+ }
            }
        }

        impl std::str::FromStr for $name {
            type Err = Error;

            fn from_str(text: &str) -> Result<Self> {
                match text {
                    $($text => Ok(Self::$variant),)+
                    other => invalid(format!("未知的值：{other}")),
                }
            }
        }
    };
}

text_enum!(Tool {
    Claude = "claude",
    Codex = "codex",
    Antigravity = "antigravity",
    Vibe = "vibe",
});

// 專案內 Codex、Antigravity、Vibe 讀同一個 `.agents/skills`，所以 Skill 只能分兩組；
// 全域的 Antigravity 使用自己的資料夾，因此多一組。
text_enum!(SkillGroup {
    Claude = "claude",
    Agents = "agents",
    Antigravity = "antigravity",
});

text_enum!(Transport {
    Stdio = "stdio",
    Http = "http",
    Sse = "sse",
});

impl Tool {
    pub fn label(self) -> &'static str {
        match self {
            Self::Claude => "Claude Code",
            Self::Codex => "Codex",
            Self::Antigravity => "Antigravity",
            Self::Vibe => "Vibe",
        }
    }

    pub fn skill_group(self, global: bool) -> SkillGroup {
        match self {
            Self::Claude => SkillGroup::Claude,
            Self::Antigravity if global => SkillGroup::Antigravity,
            Self::Codex | Self::Antigravity | Self::Vibe => SkillGroup::Agents,
        }
    }

    pub fn supports(self, transport: Transport) -> bool {
        transport != Transport::Sse || self == Self::Claude
    }
}

impl SkillGroup {
    /// Skill 資料夾，相對於專案或使用者資料夾，以 `/` 分隔。
    pub fn dir(self) -> &'static str {
        match self {
            Self::Claude => ".claude/skills",
            Self::Agents => ".agents/skills",
            Self::Antigravity => ".gemini/config/skills",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyValue {
    pub key: String,
    pub value: String,
    #[serde(default)]
    pub secret: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpInput {
    pub name: String,
    pub transport: Transport,
    #[serde(default)]
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: Vec<KeyValue>,
    #[serde(default)]
    pub cwd: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub headers: Vec<KeyValue>,
}

impl McpInput {
    /// 去除空白並檢查必填欄位；同時清掉不屬於該類型的欄位。
    pub fn normalized(mut self) -> Result<Self> {
        self.name = self.name.trim().to_owned();
        check_mcp_name(&self.name)?;
        self.command = self.command.trim().to_owned();
        self.cwd = self.cwd.trim().to_owned();
        self.url = self.url.trim().to_owned();
        match self.transport {
            Transport::Stdio => {
                if self.command.is_empty() {
                    return invalid("stdio 類型必須填寫 command");
                }
                self.url.clear();
                self.headers.clear();
            }
            Transport::Http | Transport::Sse => {
                if !self.url.starts_with("http://") && !self.url.starts_with("https://") {
                    return invalid("URL 必須以 http:// 或 https:// 開頭");
                }
                self.command.clear();
                self.args.clear();
                self.env.clear();
                self.cwd.clear();
            }
        }
        for list in [&mut self.env, &mut self.headers] {
            let mut seen = std::collections::HashSet::new();
            for pair in list.iter_mut() {
                pair.key = pair.key.trim().to_owned();
                if pair.key.is_empty() {
                    return invalid("環境變數與標頭的名稱不可空白");
                }
                if !seen.insert(pair.key.to_lowercase()) {
                    return invalid(format!("名稱重複：{}", pair.key));
                }
            }
        }
        Ok(self)
    }

    pub fn has_secret(&self) -> bool {
        self.env.iter().chain(&self.headers).any(|pair| pair.secret)
    }
}

/// 四種工具都能接受的 MCP 名稱：英數字、`-`、`_`，頭尾為英數字。
fn check_mcp_name(name: &str) -> Result<()> {
    let edge = |c: Option<char>| c.is_some_and(|c| c.is_ascii_alphanumeric());
    let valid = name.len() <= 64
        && edge(name.chars().next())
        && edge(name.chars().last())
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if valid {
        Ok(())
    } else {
        invalid(format!(
            "MCP 名稱「{name}」不合規則：限 64 字以內的英文、數字、- 與 _，且頭尾須為英數字"
        ))
    }
}

/// Skill 名稱會成為資料夾名稱，因此要在 Windows 與 macOS 都合法。
pub(crate) fn check_skill_name(name: &str) -> Result<()> {
    let stem = name.split('.').next().unwrap_or("").to_ascii_lowercase();
    let reserved = matches!(stem.as_str(), "con" | "prn" | "aux" | "nul")
        || (stem.len() == 4
            && (stem.starts_with("com") || stem.starts_with("lpt"))
            && stem.ends_with(|c: char| c.is_ascii_digit()));
    let valid = name.chars().count() <= 64
        && name.chars().next().is_some_and(char::is_alphanumeric)
        && !name.ends_with('.')
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.'));
    if valid && !reserved {
        Ok(())
    } else {
        invalid(format!(
            "Skill 名稱「{name}」不合規則：限 64 字以內的文字、數字、-、_ 與 .，且不可為系統保留名稱"
        ))
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Skill {
    pub id: i64,
    pub name: String,
    pub description: String,
    pub content_hash: String,
    pub updated_at: i64,
    /// 正在使用的專案名稱。
    pub used_by: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SkillFile {
    pub path: String,
    pub size: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Mcp {
    pub id: i64,
    #[serde(flatten)]
    pub input: McpInput,
    pub asset_hash: Option<String>,
    pub asset_files: Vec<SkillFile>,
    pub updated_at: i64,
    pub used_by: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Project {
    pub id: i64,
    /// 代表使用者資料夾的全域設定，而不是一個專案。
    pub global: bool,
    pub name: String,
    pub path: String,
    pub exists: bool,
    pub git_exclude: bool,
    pub tools: Vec<Tool>,
    pub skills: Vec<SkillChoice>,
    pub mcps: Vec<McpChoice>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillChoice {
    pub skill_id: i64,
    pub group: SkillGroup,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpChoice {
    pub mcp_id: i64,
    pub tool: Tool,
}
