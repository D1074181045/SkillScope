//! SkillScope 核心：保管 Skill 與 MCP，並套用到各專案。

mod agent;
mod apply;
mod config;
mod files;
mod git;
mod global;
mod import;
mod model;
mod package;
mod preset;
mod remote;
mod store;
mod update;
mod vault;
mod webdav;

pub use agent::{Agent, AgentInput};
pub use apply::{
    Action, ApplyOptions, ApplyReport, BackupDetail, BackupInfo, BackupItem, BackupStatus,
    Conflict, FileError, Plan, PlanItem, Resolution, SkillChange, SkillChangeReport,
};
pub use global::{GlobalItem, ItemStatus};
pub use import::{ImportOutcome, ImportStatus, parse_mcp_json};
pub use model::*;
pub use package::{LibraryPreview, PreviewProject};
pub use preset::Preset;
pub use remote::{RepoScan, RepoSkill};
pub use store::App;
pub use update::{Update, check_update, release_page};
pub use webdav::{LibraryBackup, WebdavInfo, WebdavInput};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Invalid(String),
    #[error("{path}：{source}")]
    Io {
        path: String,
        source: std::io::Error,
    },
    #[error("資料庫錯誤：{0}")]
    Db(#[from] rusqlite::Error),
    #[error("壓縮檔錯誤：{0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("資料格式錯誤：{0}")]
    Json(#[from] serde_json::Error),
}

pub type Result<T> = std::result::Result<T, Error>;

pub(crate) fn invalid<T>(message: impl Into<String>) -> Result<T> {
    Err(Error::Invalid(message.into()))
}

pub(crate) trait IoContext<T> {
    fn at(self, path: &std::path::Path) -> Result<T>;
}

impl<T> IoContext<T> for std::io::Result<T> {
    fn at(self, path: &std::path::Path) -> Result<T> {
        self.map_err(|source| Error::Io {
            path: path.display().to_string(),
            source,
        })
    }
}
