//! 看板组件 Mapper
//!
//! 对应表 `ops_widget`：AI 对话生成的自包含 HTML 组件，
//! 保存于看板（`pinned=0`）或固定到桌面独立窗口（`pinned=1`）。

use std::sync::Arc;

use async_trait::async_trait;

use crate::db::DbPool;
use crate::entity::OpsWidgetPo;
use crate::error::{Result, StorageError};

/// 看板组件 Mapper trait
#[async_trait]
pub trait OpsWidgetMapper: Send + Sync {
    /// 全量列表（看板排列顺序：sort_order 升序，其余按创建时间倒序）
    async fn select_all(&self) -> Result<Vec<OpsWidgetPo>>;
    async fn get_by_id(&self, id: &str) -> Result<Option<OpsWidgetPo>>;
    async fn insert(&self, po: &OpsWidgetPo) -> Result<()>;
    /// 更新名称/描述/HTML（id、创建时间保持不变）
    async fn update(&self, po: &OpsWidgetPo) -> Result<()>;
    async fn delete(&self, id: &str) -> Result<()>;
    /// 重命名看板
    async fn set_name(&self, id: &str, name: &str) -> Result<()>;
    /// 固定/取消固定到桌面
    async fn set_pinned(&self, id: &str, pinned: bool) -> Result<()>;
    /// 桌面窗口置顶开关
    async fn set_always_on_top(&self, id: &str, always_on_top: bool) -> Result<()>;
    /// 持久化固定窗口位置与尺寸
    async fn set_window(&self, id: &str, x: i64, y: i64, w: i64, h: i64) -> Result<()>;
    /// 调整看板排列顺序
    async fn set_sort_order(&self, id: &str, sort_order: i64) -> Result<()>;
}

/// 看板组件 Mapper 实现
pub struct OpsWidgetMapperImpl {
    db: Arc<DbPool>,
}

impl OpsWidgetMapperImpl {
    pub fn new(db: Arc<DbPool>) -> Self {
        Self { db }
    }
}

const COLUMNS: &str = "id, name, description, html, pinned, always_on_top, win_x, win_y, win_w, win_h, \
                       sort_order, quest_id, create_time, update_time";

#[async_trait]
impl OpsWidgetMapper for OpsWidgetMapperImpl {
    async fn select_all(&self) -> Result<Vec<OpsWidgetPo>> {
        self.db
            .query(move |conn| {
                let sql = format!(
                    "SELECT {COLUMNS} FROM ops_widget \
                     ORDER BY pinned DESC, sort_order ASC, create_time DESC"
                );
                let mut stmt = conn.prepare(&sql)?;
                let rows = stmt.query_map(rusqlite::params![], |row| {
                    Ok(OpsWidgetPo {
                        id: row.get(0)?,
                        name: row.get(1)?,
                        description: row.get(2)?,
                        html: row.get(3)?,
                        pinned: row.get(4)?,
                        always_on_top: row.get(5)?,
                        win_x: row.get(6)?,
                        win_y: row.get(7)?,
                        win_w: row.get(8)?,
                        win_h: row.get(9)?,
                        sort_order: row.get(10)?,
                        quest_id: row.get(11)?,
                        create_time: row.get(12)?,
                        update_time: row.get(13)?,
                    })
                })?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn get_by_id(&self, id: &str) -> Result<Option<OpsWidgetPo>> {
        let id = id.to_string();
        self.db
            .query(move |conn| {
                let sql = format!("SELECT {COLUMNS} FROM ops_widget WHERE id = ?");
                let mut stmt = conn.prepare(&sql)?;
                let mut rows = stmt.query_map(rusqlite::params![id], |row| {
                    Ok(OpsWidgetPo {
                        id: row.get(0)?,
                        name: row.get(1)?,
                        description: row.get(2)?,
                        html: row.get(3)?,
                        pinned: row.get(4)?,
                        always_on_top: row.get(5)?,
                        win_x: row.get(6)?,
                        win_y: row.get(7)?,
                        win_w: row.get(8)?,
                        win_h: row.get(9)?,
                        sort_order: row.get(10)?,
                        quest_id: row.get(11)?,
                        create_time: row.get(12)?,
                        update_time: row.get(13)?,
                    })
                })?;
                match rows.next() {
                    Some(row) => Ok(Some(row?)),
                    None => Ok(None),
                }
            })
            .await
    }

    async fn insert(&self, po: &OpsWidgetPo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "INSERT INTO ops_widget (id, name, description, html, pinned, always_on_top, \
                     win_x, win_y, win_w, win_h, sort_order, quest_id, create_time, update_time) \
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)",
                    rusqlite::params![
                        po.id,
                        po.name,
                        po.description,
                        po.html,
                        po.pinned,
                        po.always_on_top,
                        po.win_x,
                        po.win_y,
                        po.win_w,
                        po.win_h,
                        po.sort_order,
                        po.quest_id,
                    ],
                )?;
                Ok(())
            })
            .await
    }

    async fn update(&self, po: &OpsWidgetPo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "UPDATE ops_widget SET name = ?, description = ?, html = ?, \
                     update_time = CURRENT_TIMESTAMP WHERE id = ?",
                    rusqlite::params![po.name, po.description, po.html, po.id],
                )?;
                Ok(())
            })
            .await
    }

    async fn delete(&self, id: &str) -> Result<()> {
        let id = id.to_string();
        self.db
            .query(move |conn| {
                conn.execute("DELETE FROM ops_widget WHERE id = ?", rusqlite::params![id])?;
                Ok(())
            })
            .await
    }

    async fn set_name(&self, id: &str, name: &str) -> Result<()> {
        let id = id.to_string();
        let name = name.to_string();
        self.db
            .query(move |conn| {
                conn.execute(
                    "UPDATE ops_widget SET name = ?, update_time = CURRENT_TIMESTAMP WHERE id = ?",
                    rusqlite::params![name, id],
                )?;
                Ok(())
            })
            .await
    }

    async fn set_pinned(&self, id: &str, pinned: bool) -> Result<()> {
        let id = id.to_string();
        self.db
            .query(move |conn| {
                conn.execute(
                    "UPDATE ops_widget SET pinned = ?, update_time = CURRENT_TIMESTAMP WHERE id = ?",
                    rusqlite::params![pinned as i64, id],
                )?;
                Ok(())
            })
            .await
    }

    async fn set_window(&self, id: &str, x: i64, y: i64, w: i64, h: i64) -> Result<()> {
        let id = id.to_string();
        self.db
            .query(move |conn| {
                conn.execute(
                    "UPDATE ops_widget SET win_x = ?, win_y = ?, win_w = ?, win_h = ?, \
                     update_time = CURRENT_TIMESTAMP WHERE id = ?",
                    rusqlite::params![x, y, w, h, id],
                )?;
                Ok(())
            })
            .await
    }

    async fn set_always_on_top(&self, id: &str, always_on_top: bool) -> Result<()> {
        let id = id.to_string();
        self.db
            .query(move |conn| {
                conn.execute(
                    "UPDATE ops_widget SET always_on_top = ?, update_time = CURRENT_TIMESTAMP WHERE id = ?",
                    rusqlite::params![always_on_top as i64, id],
                )?;
                Ok(())
            })
            .await
    }

    async fn set_sort_order(&self, id: &str, sort_order: i64) -> Result<()> {
        let id = id.to_string();
        self.db
            .query(move |conn| {
                conn.execute(
                    "UPDATE ops_widget SET sort_order = ?, update_time = CURRENT_TIMESTAMP WHERE id = ?",
                    rusqlite::params![sort_order, id],
                )?;
                Ok(())
            })
            .await
    }
}
