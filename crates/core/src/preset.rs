//! Preset：把常用的 Skill 組成一組，一次加入或移除。

use rusqlite::{OptionalExtension, params};
use serde::Serialize;

use crate::store::App;
use crate::{Result, invalid};

#[derive(Debug, Clone, Serialize)]
pub struct Preset {
    pub id: i64,
    pub name: String,
    pub skills: Vec<i64>,
}

impl App {
    pub fn presets(&self) -> Result<Vec<Preset>> {
        let conn = self.conn();
        let mut statement =
            conn.prepare("SELECT id, name FROM presets ORDER BY name COLLATE NOCASE")?;
        let mut members =
            conn.prepare("SELECT skill_id FROM preset_skills WHERE preset_id = ?1")?;
        let rows = statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<Vec<(i64, String)>>>()?;
        rows.into_iter()
            .map(|(id, name)| {
                let skills = members
                    .query_map([id], |row| row.get(0))?
                    .collect::<rusqlite::Result<_>>()?;
                Ok(Preset { id, name, skills })
            })
            .collect()
    }

    /// 新增或更新；`id` 為 `None` 代表新增。只改組合，不影響已放入專案的 Skill。
    pub fn save_preset(&self, id: Option<i64>, name: &str, skills: &[i64]) -> Result<i64> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 40 {
            return invalid("Preset 名稱必須是 1 到 40 個字");
        }
        let conn = self.conn();
        let taken: Option<i64> = conn
            .query_row("SELECT id FROM presets WHERE name = ?1", [name], |row| {
                row.get(0)
            })
            .optional()?;
        if taken.is_some() && taken != id {
            return invalid(format!("Preset 名稱「{name}」已存在"));
        }
        let transaction = conn.unchecked_transaction()?;
        let id = match id {
            Some(id) => {
                let changed = transaction.execute(
                    "UPDATE presets SET name = ?2 WHERE id = ?1",
                    params![id, name],
                )?;
                if changed == 0 {
                    return invalid("找不到 Preset");
                }
                transaction.execute("DELETE FROM preset_skills WHERE preset_id = ?1", [id])?;
                id
            }
            None => {
                transaction.execute("INSERT INTO presets (name) VALUES (?1)", [name])?;
                transaction.last_insert_rowid()
            }
        };
        for skill in skills {
            transaction.execute(
                "INSERT OR IGNORE INTO preset_skills (preset_id, skill_id) VALUES (?1, ?2)",
                [id, *skill],
            )?;
        }
        transaction.commit()?;
        Ok(id)
    }

    pub fn delete_preset(&self, id: i64) -> Result<()> {
        self.conn()
            .execute("DELETE FROM presets WHERE id = ?1", [id])?;
        Ok(())
    }
}
