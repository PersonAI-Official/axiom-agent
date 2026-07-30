//! 智能体关系 Mapper

use std::sync::Arc;

use async_trait::async_trait;

use crate::db::DbPool;
use crate::entity::{AiAgentPo, AiAgentRelationPo};
use crate::error::{Result, StorageError};

/// 智能体关系 Mapper trait
#[async_trait]
pub trait AiAgentRelationMapper: Send + Sync {
    async fn list_all(&self) -> Result<Vec<AiAgentRelationPo>>;
    async fn select_children(&self, source_agent_id: &str) -> Result<Vec<String>>;
    /// 查询下级智能体完整信息（local 子智能体数据源，JOIN ai_agent 实时查询）
    async fn select_children_agents(&self, source_agent_id: &str) -> Result<Vec<AiAgentPo>>;
    async fn insert_batch(&self, list: &[AiAgentRelationPo]) -> Result<()>;
    async fn delete_all(&self) -> Result<()>;
}

/// 智能体关系 Mapper 实现
pub struct AiAgentRelationMapperImpl {
    db: Arc<DbPool>,
}

impl AiAgentRelationMapperImpl {
    pub fn new(db: Arc<DbPool>) -> Self {
        Self { db }
    }
}

#[async_trait]
impl AiAgentRelationMapper for AiAgentRelationMapperImpl {
    async fn list_all(&self) -> Result<Vec<AiAgentRelationPo>> {
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, source_agent_id, target_agent_id, create_time \
                     FROM ai_agent_relation ORDER BY create_time ASC",
                )?;
                let rows = stmt.query_map([], |row| {
                    Ok(AiAgentRelationPo {
                        id: row.get(0)?,
                        source_agent_id: row.get(1)?,
                        target_agent_id: row.get(2)?,
                        create_time: row.get(3)?,
                    })
                })?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn select_children(&self, source_agent_id: &str) -> Result<Vec<String>> {
        let source_agent_id = source_agent_id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT target_agent_id FROM ai_agent_relation \
                     WHERE source_agent_id = ? ORDER BY create_time ASC",
                )?;
                let rows = stmt.query_map(rusqlite::params![source_agent_id], |row| row.get(0))?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn select_children_agents(&self, source_agent_id: &str) -> Result<Vec<AiAgentPo>> {
        let source_agent_id = source_agent_id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT a.id, a.name, a.role_name, a.description, a.create_time, a.update_time \
                     FROM ai_agent_relation r \
                     JOIN ai_agent a ON a.id = r.target_agent_id \
                     WHERE r.source_agent_id = ? ORDER BY r.create_time ASC",
                )?;
                let rows = stmt.query_map(rusqlite::params![source_agent_id], |row| {
                    Ok(AiAgentPo {
                        id: row.get(0)?,
                        name: row.get(1)?,
                        role_name: row.get(2)?,
                        description: row.get(3)?,
                        create_time: row.get(4)?,
                        update_time: row.get(5)?,
                    })
                })?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn insert_batch(&self, list: &[AiAgentRelationPo]) -> Result<()> {
        let list = list.to_vec();
        self.db
            .query(move |conn| {
                let tx = conn.unchecked_transaction()?;
                for po in &list {
                    tx.execute(
                        "INSERT INTO ai_agent_relation (id, source_agent_id, target_agent_id, \
                         create_time) VALUES (?, ?, ?, ?)",
                        rusqlite::params![
                            po.id,
                            po.source_agent_id,
                            po.target_agent_id,
                            po.create_time,
                        ],
                    )?;
                }
                tx.commit()?;
                Ok(())
            })
            .await
    }

    async fn delete_all(&self) -> Result<()> {
        self.db
            .query(move |conn| {
                conn.execute("DELETE FROM ai_agent_relation", [])?;
                Ok(())
            })
            .await
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    async fn test_mapper() -> AiAgentRelationMapperImpl {
        let db = Arc::new(DbPool::open_in_memory().unwrap());
        db.query(|conn| {
            conn.execute_batch(
                "CREATE TABLE ai_agent_relation (
                    id VARCHAR(60) PRIMARY KEY,
                    source_agent_id VARCHAR(60) NOT NULL,
                    target_agent_id VARCHAR(60) NOT NULL,
                    create_time DATETIME DEFAULT CURRENT_TIMESTAMP
                )",
            )?;
            Ok(())
        })
        .await
        .unwrap();
        AiAgentRelationMapperImpl::new(db)
    }

    fn sample_po(id: &str, source: &str, target: &str) -> AiAgentRelationPo {
        AiAgentRelationPo {
            id: id.to_string(),
            source_agent_id: source.to_string(),
            target_agent_id: target.to_string(),
            create_time: None,
        }
    }

    #[tokio::test]
    async fn test_select_children_returns_targets_of_source() {
        let mapper = test_mapper().await;

        mapper
            .insert_batch(&[
                sample_po("r1", "main", "sub-a"),
                sample_po("r2", "main", "sub-b"),
                sample_po("r3", "sub-a", "sub-c"),
            ])
            .await
            .unwrap();

        let children = mapper.select_children("main").await.unwrap();
        assert_eq!(children, vec!["sub-a".to_string(), "sub-b".to_string()]);

        let children = mapper.select_children("sub-a").await.unwrap();
        assert_eq!(children, vec!["sub-c".to_string()]);

        let children = mapper.select_children("sub-c").await.unwrap();
        assert!(children.is_empty(), "无配置下级时应返回空列表");
    }

    #[tokio::test]
    async fn test_select_children_agents_returns_joined_agent_info() {
        let db = Arc::new(DbPool::open_in_memory().unwrap());
        db.query(|conn| {
            conn.execute_batch(
                "CREATE TABLE ai_agent (
                    id VARCHAR(60) PRIMARY KEY,
                    name VARCHAR(100),
                    role_name VARCHAR(100),
                    description TEXT,
                    create_time DATETIME DEFAULT CURRENT_TIMESTAMP,
                    update_time DATETIME DEFAULT CURRENT_TIMESTAMP
                );
                CREATE TABLE ai_agent_relation (
                    id VARCHAR(60) PRIMARY KEY,
                    source_agent_id VARCHAR(60) NOT NULL,
                    target_agent_id VARCHAR(60) NOT NULL,
                    create_time DATETIME DEFAULT CURRENT_TIMESTAMP
                );
                INSERT INTO ai_agent (id, name, role_name, description) VALUES
                    ('sub-a', '子代理A', '角色A', '描述A'),
                    ('sub-b', '子代理B', '角色B', '描述B');
                INSERT INTO ai_agent_relation (id, source_agent_id, target_agent_id) VALUES
                    ('r1', 'main', 'sub-a'),
                    ('r2', 'main', 'sub-b'),
                    ('r3', 'main', 'ghost')",
            )?;
            Ok(())
        })
        .await
        .unwrap();
        let mapper = AiAgentRelationMapperImpl::new(db);

        let agents = mapper.select_children_agents("main").await.unwrap();
        assert_eq!(agents.len(), 2, "关系指向不存在的智能体时不应出现在结果中");
        assert_eq!(agents[0].id, "sub-a");
        assert_eq!(agents[0].name, "子代理A");
        assert_eq!(agents[0].role_name, "角色A");
        assert_eq!(agents[1].id, "sub-b");

        let agents = mapper.select_children_agents("sub-a").await.unwrap();
        assert!(agents.is_empty(), "无配置下级时应返回空列表");
    }
}
