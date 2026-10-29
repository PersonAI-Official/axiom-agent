//! 已存在库的系统配置补全（迁移兼容）

use super::AgentInitContext;

/// 为缺少默认配置的系统补全配置（迁移兼容，system_config 按 key 幂等补齐）
pub async fn ensure_existing_agent_default_configs(ctx: &AgentInitContext, now: &str) {
    let _ = now;

    // JSON 格式的渠道配置
    let json_configs: Vec<(&str, serde_json::Value, &str)> = vec![
        ("wecomConfig", serde_json::json!({"enabled":"false","agentId":"","secret":""}), "企业微信渠道配置"),
        ("feishuConfig", serde_json::json!({"enabled":"false","appId":"","appSecret":"","verificationToken":"","encryptKey":"","receiveIdType":"chat_id","receiveId":""}), "飞书渠道配置"),
        ("weixinConfig", serde_json::json!({"enabled":"false","baseUrl":"https://ilinkai.weixin.qq.com","botToken":"","accountId":"","userId":"","cursor":""}), "微信渠道配置"),
        // 工具权限默认值：远程脚本（remoteRunCommand）/本地脚本（localRunCommand）默认「每次询问」+ 确认门槛「高」
        // （仅 toolPermissions 为空时回填，用户已配置的不动）
        ("toolPermissions", serde_json::json!({
            "remoteRunCommand": {"permission": "ask", "confirmLevel": "high"},
            "localRunCommand": {"permission": "ask", "confirmLevel": "high"}
        }), "工具权限配置(JSON，远程/本地脚本默认每次询问+高门槛)"),
    ];

    for (key, default_json, desc) in &json_configs {
        let exists = ctx
            .get_system_config(key)
            .await
            .map(|v| !v.trim().is_empty())
            .unwrap_or(false);
        if !exists {
            ctx.upsert_system_config(key, &default_json.to_string(), desc).await;
            tracing::info!("[init] 补全缺失配置: {} = {}", key, desc);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    use crab_storage::{
        AppMetadataMapperImpl, DbPool, KgEntitiesMapperImpl, KgEntityContentMapperImpl,
        KgRelationsMapperImpl, SkillMapperImpl, SkillResourceMapperImpl, SystemConfigMapperImpl,
    };

    const SYSTEM_CONFIG_DDL: &str = r#"
        CREATE TABLE `system_config` (
            `id` VARCHAR(60) PRIMARY KEY,
            `config_key` VARCHAR(300) NOT NULL UNIQUE,
            `config_value` TEXT,
            `config_desc` VARCHAR(500),
            `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
            `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP
        );
    "#;

    /// 构造仅含 system_config 表的初始化上下文（回填只读写该表，其余 mapper 不触库）
    async fn test_ctx() -> AgentInitContext {
        let db = Arc::new(DbPool::open_in_memory().unwrap());
        db.query(|conn| {
            conn.execute_batch(SYSTEM_CONFIG_DDL)?;
            Ok(())
        })
        .await
        .unwrap();
        // task-62：每个测试实例一个**唯一** temp 根（`data`/`resources` 为其子目录），
        // 避免跨用例 / 跨进程共享同一 temp 根——将来有人在本模块加文件读写时会踩成
        // 共享状态（正是 task-59 排查的那类 flaky 根源）。风格与仓库既有测试一致
        // （如 `ops-handlers-{uuid}`、`crab-storage-{tag}-{uuid}.db`）。
        // 本模块测试当前无任何文件 I/O，故**只构造路径、不创建目录**（不为隔离引入 I/O）。
        let temp_root =
            std::env::temp_dir().join(format!("agent-init-migration-{}", uuid::Uuid::new_v4()));
        AgentInitContext {
            app_metadata_mapper: Arc::new(AppMetadataMapperImpl::new(db.clone())),
            system_config_mapper: Arc::new(SystemConfigMapperImpl::new(db.clone())),
            kg_entities_mapper: Arc::new(KgEntitiesMapperImpl::new(db.clone())),
            kg_entity_content_mapper: Arc::new(KgEntityContentMapperImpl::new(db.clone())),
            kg_relations_mapper: Arc::new(KgRelationsMapperImpl::new(db.clone())),
            skill_mapper: Arc::new(SkillMapperImpl::new(db.clone())),
            skill_resource_mapper: Arc::new(SkillResourceMapperImpl::new(db)),
            data_dir: temp_root.join("data"),
            resource_dir: temp_root.join("resources"),
        }
    }

    /// task-62：两个测试实例的 temp 根必须互不相同（防止回退成共享 `std::env::temp_dir()`）
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn test_ctx_temp_roots_are_unique_per_instance() {
        let a = test_ctx().await;
        let b = test_ctx().await;
        assert_ne!(a.data_dir, b.data_dir, "两个实例的 data_dir 不得共享同一 temp 根");
        assert_ne!(
            a.resource_dir, b.resource_dir,
            "两个实例的 resource_dir 不得共享同一 temp 根"
        );
        // data 与 resource 也必须彼此分离（同一实例内不得指向同一目录）
        assert_ne!(a.data_dir, a.resource_dir, "data_dir 与 resource_dir 必须分离");
        // 且不得就是系统 temp 根本身
        assert_ne!(a.data_dir, std::env::temp_dir(), "data_dir 不得为系统 temp 根");
    }

    /// 未配置 / 旧默认空串 → 回填远程/本地脚本「每次询问+高门槛」默认；用户已配置 → 不覆盖
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn backfill_tool_permissions_default_and_preserve_user_config() {
        let ctx = test_ctx().await;

        // 1. 完全未配置 → 回填默认
        ensure_existing_agent_default_configs(&ctx, "").await;
        let v = ctx.get_system_config("toolPermissions").await.unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&v).unwrap();
        assert_eq!(parsed["remoteRunCommand"]["permission"], "ask");
        assert_eq!(parsed["remoteRunCommand"]["confirmLevel"], "high");
        assert_eq!(parsed["localRunCommand"]["permission"], "ask");
        assert_eq!(parsed["localRunCommand"]["confirmLevel"], "high");

        // 2. 用户已自定义（非空）→ 保持不动
        ctx.upsert_system_config("toolPermissions", r#"{"execSql":"no"}"#, "用户配置")
            .await;
        ensure_existing_agent_default_configs(&ctx, "").await;
        assert_eq!(
            ctx.get_system_config("toolPermissions").await.unwrap(),
            r#"{"execSql":"no"}"#
        );

        // 3. 旧版本种子空串（存量库）→ 同样回填默认
        ctx.upsert_system_config("toolPermissions", "", "工具权限配置(JSON)")
            .await;
        ensure_existing_agent_default_configs(&ctx, "").await;
        let v = ctx.get_system_config("toolPermissions").await.unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&v).unwrap();
        assert_eq!(parsed["localRunCommand"]["confirmLevel"], "high");
    }
}
