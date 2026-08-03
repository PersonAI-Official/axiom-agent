//! 应用状态（依赖注入容器）
//!
//! 对应 Java Spring Boot 的 IoC 容器，集中管理所有 Mapper 实例和运行时状态。
//! 通过 `app.manage(app_state)` 托管到 Tauri，command 中通过 `State<'_, AppState>` 获取。

use crab_storage::*;
use crab_chatagent::schedule::ScheduleEngine;
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::Mutex;

use super::chat_agent_registry::ChatAgentRegistry;
use super::notify::NotifyDispatcher;
use super::ops_alert_analyzer::OpsAlertAnalyzer;
use super::ops_metric_aggregator::OpsMetricAggregator;
use super::ops_metric_collector::OpsMetricCollector;
use super::ops_prediction_engine::OpsPredictionEngine;
use super::ops_report_engine::OpsReportEngine;
use super::relay_runtime::RelayRuntime;
use super::ssh_connection_pool::SshConnectionPool;

/// 从 AppState 中提取的运行时数据
///
/// 用于在 `tokio::spawn` 后台任务中持有所有需要的 mapper 和运行时引用，
/// 避免在异步任务中借用 `State<'_, AppState>`。
#[derive(Clone)]
pub struct AgentRunData {
    pub app_metadata_mapper: Arc<dyn AppMetadataMapper>,
    pub system_config_mapper: Arc<dyn SystemConfigMapper>,
    pub kg_entities_mapper: Arc<dyn KgEntitiesMapper>,
    pub kg_entity_content_mapper: Arc<dyn KgEntityContentMapper>,
    pub kg_relations_mapper: Arc<dyn KgRelationsMapper>,
    pub entities_vec_mapper: Arc<dyn EntitiesVecMapper>,
    pub raw_memory_mapper: Arc<dyn RawMemoryMapper>,
    pub event_record_mapper: Arc<dyn EventRecordMapper>,
    pub short_term_memory_mapper: Arc<dyn ShortTermMemoryMapper>,
    pub schedule_task_mapper: Arc<dyn ScheduleTaskMapper>,
    pub sub_agent_mapper: Arc<dyn SubAgentMapper>,
    pub skill_mapper: Arc<dyn SkillMapper>,
    pub skill_resource_mapper: Arc<dyn SkillResourceMapper>,
    pub skill_vec_mapper: Arc<dyn SkillVecMapper>,
    pub quest_info_mapper: Arc<dyn QuestInfoMapper>,
    pub skin_manager: Arc<crab_skin::SkinManager>,
    pub chat_stop_flags: Arc<Mutex<HashMap<String, Arc<std::sync::atomic::AtomicBool>>>>,
    pub chat_agent_registry: Arc<ChatAgentRegistry>,
    /// 运维模式 6 个 Handler 集合体（ToolBuildContext 按 agent role 注入）
    pub ops_handlers: Arc<super::handler_context::ops_handlers::OpsHandlers>,
    /// 运维会话 Mapper（系统提示词注入绑定服务器清单用）
    pub ops_chat_session_mapper: Arc<dyn OpsChatSessionMapper>,
    pub data_dir: std::path::PathBuf,
    pub resource_dir: std::path::PathBuf,
}

/// 应用全局状态
#[allow(dead_code)]
pub struct AppState {
    /// 数据库连接池
    pub db: Arc<DbPool>,

    // ==================== Mapper 实例 ====================
    pub app_metadata_mapper: Arc<dyn AppMetadataMapper>,
    pub entities_vec_mapper: Arc<dyn EntitiesVecMapper>,
    pub event_record_mapper: Arc<dyn EventRecordMapper>,
    pub kg_entities_mapper: Arc<dyn KgEntitiesMapper>,
    pub kg_entity_content_mapper: Arc<dyn KgEntityContentMapper>,
    pub kg_relations_mapper: Arc<dyn KgRelationsMapper>,
    pub quest_info_mapper: Arc<dyn QuestInfoMapper>,
    pub raw_memory_mapper: Arc<dyn RawMemoryMapper>,
    pub schedule_task_mapper: Arc<dyn ScheduleTaskMapper>,
    pub short_term_memory_mapper: Arc<dyn ShortTermMemoryMapper>,
    pub sub_agent_mapper: Arc<dyn SubAgentMapper>,
    pub skill_mapper: Arc<dyn SkillMapper>,
    pub skill_resource_mapper: Arc<dyn SkillResourceMapper>,
    pub skill_vec_mapper: Arc<dyn SkillVecMapper>,
    pub system_config_mapper: Arc<dyn SystemConfigMapper>,

    // ==================== 运维模式 Mapper ====================
    pub ops_server_mapper: Arc<dyn OpsServerMapper>,
    pub ops_server_metric_mapper: Arc<dyn OpsServerMetricMapper>,
    pub ops_alert_mapper: Arc<dyn OpsAlertMapper>,
    pub ops_chat_session_mapper: Arc<dyn OpsChatSessionMapper>,
    pub ops_audit_log_mapper: Arc<dyn OpsAuditLogMapper>,

    // ==================== 运维增强 Mapper（Sprint 1~3）====================
    pub ops_notify_channel_mapper: Arc<dyn OpsNotifyChannelMapper>,
    pub ops_notify_log_mapper: Arc<dyn OpsNotifyLogMapper>,
    pub ops_metric_hourly_mapper: Arc<dyn OpsMetricHourlyMapper>,
    pub ops_metric_daily_mapper: Arc<dyn OpsMetricDailyMapper>,
    pub ops_prediction_result_mapper: Arc<dyn OpsPredictionResultMapper>,
    pub ops_report_mapper: Arc<dyn OpsReportMapper>,
    pub ops_server_group_mapper: Arc<dyn OpsServerGroupMapper>,
    pub ops_dynamic_group_rule_mapper: Arc<dyn OpsDynamicGroupRuleMapper>,
    pub ops_file_version_mapper: Arc<dyn OpsFileVersionMapper>,
    pub ops_file_snapshot_mapper: Arc<dyn OpsFileSnapshotMapper>,
    pub ops_server_status_log_mapper: Arc<dyn OpsServerStatusLogMapper>,

    // ==================== 运行时状态 ====================

    /// 应用数据根目录 (data/)
    pub data_dir: std::path::PathBuf,

    /// 资源根目录 (resources/)
    pub resource_dir: std::path::PathBuf,

    /// 正在运行的对话停止标志 (agentId -> stop_flag)
    pub chat_stop_flags: Arc<Mutex<HashMap<String, Arc<std::sync::atomic::AtomicBool>>>>,

    /// 系统配置缓存 (config_key -> config_value)
    pub system_config_cache: Arc<Mutex<HashMap<String, String>>>,

    /// SSH 连接池 (serverId -> SshSessionHolder)
    pub ssh_connection_pool: Arc<SshConnectionPool>,

    /// 运维指标采集器（定时采样 + 阈值告警）
    pub ops_metric_collector: Arc<OpsMetricCollector>,

    /// 告警联动排查器（§4.3：超阈值告警自动驱动运维智能体排查并回写结论）
    pub ops_alert_analyzer: Arc<OpsAlertAnalyzer>,

    /// 通知调度器（告警多渠道推送：桌面 / Webhook / 邮件 / 中继）
    pub notify_dispatcher: Arc<NotifyDispatcher>,
    /// 指标聚合器（小时级 / 日级聚合，预测与报表的数据源）
    pub ops_metric_aggregator: Arc<OpsMetricAggregator>,
    /// 预测引擎（趋势预测 + 异常检测 + 预测告警联动）
    pub ops_prediction_engine: Arc<OpsPredictionEngine>,
    /// 报表引擎（日报 / 周报 / 月报 + SLA + 操作热度）
    pub ops_report_engine: Arc<OpsReportEngine>,

    /// 运维命令人工确认管理器（messageId -> 待确认命令，5 分钟超时自动取消）
    pub ops_confirm_manager: Arc<super::ops_confirm::OpsConfirmManager>,

    /// 运维后台执行注册表（executorId -> 执行状态/输出，execCommand 转后台用）
    pub ops_executor_registry: Arc<super::handler_context::ops_handlers::OpsExecutorRegistry>,

    /// 运维模式 6 个 Handler 实现集合体（4b2 注入 ToolBuildContext 与 AGUI 事件 sink）
    pub ops_handlers: Arc<super::handler_context::ops_handlers::OpsHandlers>,

    /// ChatAgent 运行时注册表 (agentId -> ChatAgentHolder)
    pub chat_agent_registry: Arc<ChatAgentRegistry>,

    /// 定时任务引擎
    pub schedule_engine: Arc<ScheduleEngine>,

    /// 皮肤管理器 (data/skin/)
    pub skin_manager: Arc<crab_skin::SkinManager>,

    /// 移动端中继运行时（WebSocket 连接手机端远程对话）
    pub relay_runtime: Arc<RelayRuntime>,

    /// 应用更新状态机（检查更新/下载进度）
    pub update_status: Arc<Mutex<crate::updater::UpdateStatus>>,
}

fn read_i64_config(
    mapper: &Arc<dyn SystemConfigMapper>,
    key: &str,
    min: i64,
    max: i64,
    default: i64,
) -> i64 {
    tauri::async_runtime::block_on(mapper.select_by_key(key))
        .ok()
        .flatten()
        .and_then(|po| po.config_value)
        .and_then(|v| v.trim().parse::<i64>().ok())
        .filter(|&v| (min..=max).contains(&v))
        .unwrap_or(default)
}

fn read_usize_config(
    mapper: &Arc<dyn SystemConfigMapper>,
    key: &str,
    min: usize,
    max: usize,
    default: usize,
) -> usize {
    tauri::async_runtime::block_on(mapper.select_by_key(key))
        .ok()
        .flatten()
        .and_then(|po| po.config_value)
        .and_then(|v| v.trim().parse::<usize>().ok())
        .filter(|&v| (min..=max).contains(&v))
        .unwrap_or(default)
}

impl AppState {
    /// 构建 AppState
    pub fn new(db: DbPool, data_dir: std::path::PathBuf, resource_dir: std::path::PathBuf) -> Self {
        let db = Arc::new(db);
        let skin_manager = Arc::new(crab_skin::SkinManager::new(data_dir.join("skin")));

        // 运维模式 mapper 提前构造，供 SshConnectionPool 解析 server_id → 连接信息 + 凭证
        let ops_server_mapper: Arc<dyn OpsServerMapper> =
            Arc::new(OpsServerMapperImpl::new(db.clone()));
        let ssh_connection_pool = Arc::new(SshConnectionPool::new(
            ops_server_mapper.clone(),
            data_dir.join("known_hosts"),
        ));
        let ops_server_metric_mapper: Arc<dyn OpsServerMetricMapper> =
            Arc::new(OpsServerMetricMapperImpl::new(db.clone()));
        let ops_alert_mapper: Arc<dyn OpsAlertMapper> =
            Arc::new(OpsAlertMapperImpl::new(db.clone()));
        let system_config_mapper: Arc<dyn SystemConfigMapper> =
            Arc::new(SystemConfigMapperImpl::new(db.clone()));
        let event_record_mapper: Arc<dyn EventRecordMapper> =
            Arc::new(EventRecordMapperImpl::new(db.clone()));
        let chat_stop_flags = Arc::new(Mutex::new(HashMap::new()));
        let chat_agent_registry = Arc::new(ChatAgentRegistry::new());
        let ops_alert_analyzer = Arc::new(OpsAlertAnalyzer::new(
            ops_alert_mapper.clone(),
            ops_server_mapper.clone(),
            ops_server_metric_mapper.clone(),
            event_record_mapper.clone(),
            chat_stop_flags.clone(),
            chat_agent_registry.clone(),
            read_usize_config(&system_config_mapper, "opsAnalyzeConcurrency", 1, 50, 2),
            read_i64_config(&system_config_mapper, "opsAnalyzeDebounceMin", 1, 10080, 30),
        ));
        let ops_metric_collector = Arc::new(OpsMetricCollector::new(
            ssh_connection_pool.clone(),
            ops_server_mapper.clone(),
            ops_server_metric_mapper.clone(),
            ops_alert_mapper.clone(),
            system_config_mapper.clone(),
            ops_alert_analyzer.clone(),
        ));

        // 运维模式：确认管理器 / 后台执行注册表 / 6 个 Handler 实现（阶段 4b1）
        let ops_audit_log_mapper: Arc<dyn OpsAuditLogMapper> =
            Arc::new(OpsAuditLogMapperImpl::new(db.clone()));
        let ops_confirm_manager =
            Arc::new(super::ops_confirm::OpsConfirmManager::new());
        let ops_executor_registry =
            Arc::new(super::handler_context::ops_handlers::OpsExecutorRegistry::new());
        let ops_shared_deps =
            Arc::new(super::handler_context::ops_handlers::OpsSharedDeps::new(
                ssh_connection_pool.clone(),
                ops_server_mapper.clone(),
                ops_server_metric_mapper.clone(),
                ops_alert_mapper.clone(),
                ops_audit_log_mapper.clone(),
                system_config_mapper.clone(),
                ops_confirm_manager.clone(),
                ops_executor_registry.clone(),
                data_dir.clone(),
                resource_dir.clone(),
                event_record_mapper.clone(),
            ));
        // reportAlert 插告警后触发 §4.3 联动排查
        ops_shared_deps.set_alert_analyzer(ops_alert_analyzer.clone());
        let ops_handlers = Arc::new(super::handler_context::ops_handlers::OpsHandlers::new(
            ops_shared_deps,
        ));

        // ─── Sprint 1~3 运维增强 mapper / 引擎 ───
        let ops_notify_channel_mapper: Arc<dyn OpsNotifyChannelMapper> =
            Arc::new(OpsNotifyChannelMapperImpl::new(db.clone()));
        let ops_notify_log_mapper: Arc<dyn OpsNotifyLogMapper> =
            Arc::new(OpsNotifyLogMapperImpl::new(db.clone()));
        let ops_metric_hourly_mapper: Arc<dyn OpsMetricHourlyMapper> =
            Arc::new(OpsMetricHourlyMapperImpl::new(db.clone()));
        let ops_metric_daily_mapper: Arc<dyn OpsMetricDailyMapper> =
            Arc::new(OpsMetricDailyMapperImpl::new(db.clone()));
        let ops_prediction_result_mapper: Arc<dyn OpsPredictionResultMapper> =
            Arc::new(OpsPredictionResultMapperImpl::new(db.clone()));
        let ops_report_mapper: Arc<dyn OpsReportMapper> =
            Arc::new(OpsReportMapperImpl::new(db.clone()));
        let ops_server_group_mapper: Arc<dyn OpsServerGroupMapper> =
            Arc::new(OpsServerGroupMapperImpl::new(db.clone()));
        let ops_dynamic_group_rule_mapper: Arc<dyn OpsDynamicGroupRuleMapper> =
            Arc::new(OpsDynamicGroupRuleMapperImpl::new(db.clone()));
        let ops_file_version_mapper: Arc<dyn OpsFileVersionMapper> =
            Arc::new(OpsFileVersionMapperImpl::new(db.clone()));
        let ops_file_snapshot_mapper: Arc<dyn OpsFileSnapshotMapper> =
            Arc::new(OpsFileSnapshotMapperImpl::new(db.clone()));
        let ops_server_status_log_mapper: Arc<dyn OpsServerStatusLogMapper> =
            Arc::new(OpsServerStatusLogMapperImpl::new(db.clone()));

        let notify_dispatcher = Arc::new(NotifyDispatcher::new(
            ops_notify_channel_mapper.clone(),
            ops_notify_log_mapper.clone(),
            ops_server_mapper.clone(),
            system_config_mapper.clone(),
        ));
        // 回填通知调度器到指标采集器（告警产生时触发 dispatch_alert）
        ops_metric_collector.set_notify_dispatcher(notify_dispatcher.clone());
        let ops_metric_aggregator = Arc::new(OpsMetricAggregator::new(
            ops_server_metric_mapper.clone(),
            ops_metric_hourly_mapper.clone(),
            ops_metric_daily_mapper.clone(),
        ));
        let ops_prediction_engine = Arc::new(OpsPredictionEngine::new(
            ops_server_mapper.clone(),
            ops_metric_daily_mapper.clone(),
            ops_metric_hourly_mapper.clone(),
            ops_prediction_result_mapper.clone(),
            ops_alert_mapper.clone(),
            system_config_mapper.clone(),
        ));
        let ops_report_engine = Arc::new(OpsReportEngine::new(
            ops_server_mapper.clone(),
            ops_alert_mapper.clone(),
            ops_audit_log_mapper.clone(),
            ops_server_status_log_mapper.clone(),
            ops_metric_daily_mapper.clone(),
            ops_report_mapper.clone(),
        ));

        Self {
            app_metadata_mapper: Arc::new(AppMetadataMapperImpl::new(db.clone())),
            entities_vec_mapper: Arc::new(EntitiesVecMapperImpl::new(db.clone())),
            event_record_mapper,
            kg_entities_mapper: Arc::new(KgEntitiesMapperImpl::new(db.clone())),
            kg_entity_content_mapper: Arc::new(KgEntityContentMapperImpl::new(db.clone())),
            kg_relations_mapper: Arc::new(KgRelationsMapperImpl::new(db.clone())),
            quest_info_mapper: Arc::new(QuestInfoMapperImpl::new(db.clone())),
            raw_memory_mapper: Arc::new(RawMemoryMapperImpl::new(db.clone())),
            schedule_task_mapper: Arc::new(ScheduleTaskMapperImpl::new(db.clone())),
            short_term_memory_mapper: Arc::new(ShortTermMemoryMapperImpl::new(db.clone())),
            sub_agent_mapper: Arc::new(SubAgentMapperImpl::new(db.clone())),
            skill_mapper: Arc::new(SkillMapperImpl::new(db.clone())),
            skill_resource_mapper: Arc::new(SkillResourceMapperImpl::new(db.clone())),
            skill_vec_mapper: Arc::new(SkillVecMapperImpl::new(db.clone())),
            system_config_mapper,

            ops_server_mapper,
            ops_server_metric_mapper,
            ops_alert_mapper,
            ops_chat_session_mapper: Arc::new(OpsChatSessionMapperImpl::new(db.clone())),
            ops_audit_log_mapper,
            ops_notify_channel_mapper,
            ops_notify_log_mapper,
            ops_metric_hourly_mapper,
            ops_metric_daily_mapper,
            ops_prediction_result_mapper,
            ops_report_mapper,
            ops_server_group_mapper,
            ops_dynamic_group_rule_mapper,
            ops_file_version_mapper,
            ops_file_snapshot_mapper,
            ops_server_status_log_mapper,
            ops_confirm_manager,
            ops_executor_registry,
            ops_handlers,
            notify_dispatcher,
            ops_metric_aggregator,
            ops_prediction_engine,
            ops_report_engine,

            db,
            data_dir: data_dir.clone(),
            resource_dir,
            chat_stop_flags,
            system_config_cache: Arc::new(Mutex::new(HashMap::new())),
            ssh_connection_pool,
            ops_metric_collector,
            ops_alert_analyzer,
            chat_agent_registry,
            schedule_engine: Arc::new(ScheduleEngine::new()),
            skin_manager,
            relay_runtime: Arc::new(RelayRuntime::new()),
            update_status: Arc::new(Mutex::new(crate::updater::UpdateStatus::Idle)),
        }
    }

    /// 获取系统配置值（优先缓存）
    pub async fn get_config_value(&self, key: &str) -> Option<String> {
        // 先查缓存
        {
            let cache = self.system_config_cache.lock().await;
            if let Some(val) = cache.get(key) {
                return Some(val.clone());
            }
        }
        // 缓存未命中，查数据库
        if let Ok(Some(po)) = self.system_config_mapper.select_by_key(key).await {
            let val = po.config_value.unwrap_or_default();
            let mut cache = self.system_config_cache.lock().await;
            cache.insert(key.to_string(), val.clone());
            Some(val)
        } else {
            None
        }
    }

    /// 刷新系统配置缓存
    pub async fn refresh_config_cache(&self) {
        if let Ok(configs) = self.system_config_mapper.select_all().await {
            let mut cache = self.system_config_cache.lock().await;
            cache.clear();
            for po in configs {
                cache.insert(po.config_key.clone(), po.config_value.unwrap_or_default());
            }
        }
    }

    /// 提取运行时数据（供 `tokio::spawn` 后台任务使用）
    ///
    /// 克隆所有 mapper 和运行时引用到 `AgentRunData`，供 `handle_stream_chat`
    /// 和 `answer_ask_user` 在后台任务中复用，避免借用 `State<'_, AppState>`。
    pub fn extract_run_data(&self) -> AgentRunData {
        AgentRunData {
            app_metadata_mapper: self.app_metadata_mapper.clone(),
            system_config_mapper: self.system_config_mapper.clone(),
            kg_entities_mapper: self.kg_entities_mapper.clone(),
            kg_entity_content_mapper: self.kg_entity_content_mapper.clone(),
            kg_relations_mapper: self.kg_relations_mapper.clone(),
            entities_vec_mapper: self.entities_vec_mapper.clone(),
            raw_memory_mapper: self.raw_memory_mapper.clone(),
            event_record_mapper: self.event_record_mapper.clone(),
            short_term_memory_mapper: self.short_term_memory_mapper.clone(),
            schedule_task_mapper: self.schedule_task_mapper.clone(),
            sub_agent_mapper: self.sub_agent_mapper.clone(),
            skill_mapper: self.skill_mapper.clone(),
            skill_resource_mapper: self.skill_resource_mapper.clone(),
            skill_vec_mapper: self.skill_vec_mapper.clone(),
            quest_info_mapper: self.quest_info_mapper.clone(),
            skin_manager: self.skin_manager.clone(),
            chat_stop_flags: self.chat_stop_flags.clone(),
            chat_agent_registry: self.chat_agent_registry.clone(),
            ops_handlers: self.ops_handlers.clone(),
            ops_chat_session_mapper: self.ops_chat_session_mapper.clone(),
            data_dir: self.data_dir.clone(),
            resource_dir: self.resource_dir.clone(),
        }
    }
}

