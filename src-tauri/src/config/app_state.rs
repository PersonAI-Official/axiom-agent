//! 应用状态（依赖注入容器）
//!
//! 对应 Java Spring Boot 的 IoC 容器，集中管理所有 Mapper 实例和运行时状态。
//! 通过 `app.manage(app_state)` 托管到 Tauri，command 中通过 `State<'_, AppState>` 获取。

use crab_chatagent::schedule::ScheduleEngine;
use crab_storage::*;
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::Mutex;

use super::chat_agent_registry::ChatAgentRegistry;
use super::db_metric_aggregator::DbMetricAggregator;
use super::db_metric_collector::OpsDbMetricCollector;
use super::notify::NotifyDispatcher;
use super::ops_alert_analyzer::OpsAlertAnalyzer;
use super::ops_alert_report::OpsAlertReportEngine;
use super::ops_metric_aggregator::OpsMetricAggregator;
use super::ops_metric_collector::OpsMetricCollector;
use super::ops_prediction_engine::OpsPredictionEngine;
use super::ops_purge::OpsAssetPurge;
use super::ops_report_engine::OpsReportEngine;
use super::ops_scan_engine::OpsScanEngine;
use super::resource_collector::OpsResourceCollector;
use super::ops_k8s_dependency::K8sDependencyInfer;
use super::resource_dependency_infer::ResourceDependencyInfer;
use super::resource_discovery::ResourceAutoDiscover;
use super::resource_topology::ResourceTopology;
use super::shell_session_pool::ShellSessionPool;
use super::ssh_connection_pool::SshConnectionPool;
use super::weixin_qr_login::WeixinQrLoginManager;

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
    pub todo_item_mapper: Arc<dyn TodoItemMapper>,
    pub skill_mapper: Arc<dyn SkillMapper>,
    pub skill_resource_mapper: Arc<dyn SkillResourceMapper>,
    pub skill_vec_mapper: Arc<dyn SkillVecMapper>,
    pub secret_key_mapper: Arc<dyn SecretKeyMapper>,
    pub script_exec_record_mapper: Arc<dyn ScriptExecRecordMapper>,
    pub shell_session_pool: Arc<super::shell_session_pool::ShellSessionPool>,
    pub channel_runtime: Arc<crab_channels::ChannelRuntime>,
    pub mcp_runtime: Arc<crab_mcp::McpRuntime>,
    pub mcp_server_mapper: Arc<dyn McpServerMapper>,
    pub quest_info_mapper: Arc<dyn QuestInfoMapper>,
    pub skin_manager: Arc<crab_skin::SkinManager>,
    /// 看板组件 Mapper（AgentRunData 注入 ToolBuildContext 用）
    pub ops_widget_mapper: Arc<dyn OpsWidgetMapper>,
    pub chat_stop_flags: Arc<Mutex<HashMap<String, Arc<std::sync::atomic::AtomicBool>>>>,
    /// 运行中追加发送的用户消息队列（questId -> 队列；仅在运行存续期间占位，
    /// ReAct 循环每轮请求前排空注入上下文，尾部存量由运行方排空续跑）
    pub chat_pending_messages:
        Arc<Mutex<HashMap<String, crab_reactmodel::PendingUserMessageQueue>>>,
    pub chat_agent_registry: Arc<ChatAgentRegistry>,
    /// 运维模式 5 个 Handler 集合体（ToolBuildContext 注入）
    pub ops_handlers: Arc<super::handler_context::ops_handlers::OpsHandlers>,
    /// 运维会话 Mapper（系统提示词注入绑定服务器清单用）
    pub ops_chat_session_mapper: Arc<dyn OpsChatSessionMapper>,
    pub data_dir: std::path::PathBuf,
    pub resource_dir: std::path::PathBuf,
    /// 定时任务调度引擎（智能体创建/更新/删除任务时同步注册）
    pub schedule_engine: Arc<ScheduleEngine>,
    /// 子智能体共享存储（内存态虚拟子智能体注册表）
    pub sub_agent_store: super::handler_context::SubAgentStore,
    /// 模型上下文窗口缓存（与 AppState 共享同一份）
    pub model_context_windows: super::model_window::SharedModelContextWindowCache,
}

/// 应用全局状态
#[allow(dead_code)]
pub struct AppState {
    /// 数据库连接池
    pub db: Arc<DbPool>,

    // ==================== Mapper 实例 ====================
    pub app_metadata_mapper: Arc<dyn AppMetadataMapper>,
    pub channel_mapper: Arc<dyn ChannelMapper>,
    pub entities_vec_mapper: Arc<dyn EntitiesVecMapper>,
    pub event_record_mapper: Arc<dyn EventRecordMapper>,
    pub kg_entities_mapper: Arc<dyn KgEntitiesMapper>,
    pub kg_entity_content_mapper: Arc<dyn KgEntityContentMapper>,
    pub kg_relations_mapper: Arc<dyn KgRelationsMapper>,
    pub mcp_server_mapper: Arc<dyn McpServerMapper>,
    pub quest_info_mapper: Arc<dyn QuestInfoMapper>,
    pub raw_memory_mapper: Arc<dyn RawMemoryMapper>,
    pub schedule_task_mapper: Arc<dyn ScheduleTaskMapper>,
    pub secret_key_mapper: Arc<dyn SecretKeyMapper>,
    pub script_exec_record_mapper: Arc<dyn ScriptExecRecordMapper>,
    pub short_term_memory_mapper: Arc<dyn ShortTermMemoryMapper>,
    pub skill_mapper: Arc<dyn SkillMapper>,
    pub skill_resource_mapper: Arc<dyn SkillResourceMapper>,
    pub skill_vec_mapper: Arc<dyn SkillVecMapper>,
    pub system_config_mapper: Arc<dyn SystemConfigMapper>,
    pub todo_item_mapper: Arc<dyn TodoItemMapper>,

    // ==================== 运维模式 Mapper ====================
    pub ops_server_mapper: Arc<dyn OpsServerMapper>,
    pub ops_server_metric_mapper: Arc<dyn OpsServerMetricMapper>,
    pub ops_alert_mapper: Arc<dyn OpsAlertMapper>,
    pub ops_chat_session_mapper: Arc<dyn OpsChatSessionMapper>,
    pub ops_audit_log_mapper: Arc<dyn OpsAuditLogMapper>,
    /// 运行软件/服务状态基线（采集器对比监控 + 删除服务器时清理）
    pub ops_server_service_mapper: Arc<dyn OpsServerServiceMapper>,
    /// 可观测数据源清单（指标源 / 链路源；工具与看板按 code 指定源查询，不参与采集）
    pub obs_source_mapper: Arc<dyn crab_storage::ObsSourceMapper>,
    /// 中间件 / 应用资源实例（与服务器、SQL 数据源并列的第三类运维资产）
    pub ops_resource_mapper: Arc<dyn OpsResourceMapper>,
    /// 资源指标明细（通用键值模型：resource_id + metric_key）
    pub ops_resource_metric_mapper: Arc<dyn OpsResourceMetricMapper>,
    /// 资源告警规则（由类型 profile 建议值实例化，页面可改）
    pub ops_resource_alert_rule_mapper: Arc<dyn OpsResourceAlertRuleMapper>,
    /// 资源采集日志（执行了什么 / 耗时 / 失败原因）
    pub ops_resource_collect_log_mapper: Arc<dyn OpsResourceCollectLogMapper>,

    // ==================== 运维增强 Mapper（Sprint 1~3）====================
    pub ops_notify_channel_mapper: Arc<dyn OpsNotifyChannelMapper>,
    pub ops_notify_log_mapper: Arc<dyn OpsNotifyLogMapper>,
    pub ops_metric_hourly_mapper: Arc<dyn OpsMetricHourlyMapper>,
    pub ops_metric_daily_mapper: Arc<dyn OpsMetricDailyMapper>,
    pub ops_prediction_result_mapper: Arc<dyn OpsPredictionResultMapper>,
    pub ops_report_mapper: Arc<dyn OpsReportMapper>,
    /// 告警分析报告与来源告警关联（一份报告汇总多条告警，记录 report_id ↔ alert_id）
    pub ops_alert_report_mapper: Arc<dyn OpsAlertReportMapper>,
    pub ops_server_group_mapper: Arc<dyn OpsServerGroupMapper>,
    pub ops_dynamic_group_rule_mapper: Arc<dyn OpsDynamicGroupRuleMapper>,
    pub ops_server_status_log_mapper: Arc<dyn OpsServerStatusLogMapper>,
    /// 自动扫描任务（§3.2）
    pub ops_scan_task_mapper: Arc<dyn OpsScanTaskMapper>,
    /// 看板组件（AI 对话生成的自包含 HTML 组件）
    pub ops_widget_mapper: Arc<dyn OpsWidgetMapper>,
    /// 统一隐患记录（§3.2）
    pub ops_finding_mapper: Arc<dyn OpsFindingMapper>,

    // ==================== 数据库安全管理 Mapper（02-数据库设计 §3.4.18-3.4.21）====================
    /// 数据源资产
    pub ops_datasource_mapper: Arc<dyn OpsDatasourceMapper>,
    /// SQL 执行记录
    pub ops_sql_exec_record_mapper: Arc<dyn OpsSqlExecRecordMapper>,
    /// 数据源指标采样明细
    pub ops_datasource_metric_mapper: Arc<dyn OpsDatasourceMetricMapper>,
    /// 数据源指标小时聚合
    pub ops_datasource_metric_hourly_mapper: Arc<dyn OpsDatasourceMetricHourlyMapper>,
    /// 数据源指标日聚合
    pub ops_datasource_metric_daily_mapper: Arc<dyn OpsDatasourceMetricDailyMapper>,

    // ==================== 运行时状态 ====================
    /// 应用数据根目录 (data/)
    pub data_dir: std::path::PathBuf,

    /// 资源根目录 (resources/)
    pub resource_dir: std::path::PathBuf,

    /// 正在运行的对话停止标志 (agentId -> stop_flag)
    pub chat_stop_flags: Arc<Mutex<HashMap<String, Arc<std::sync::atomic::AtomicBool>>>>,

    /// 运行中追加发送的用户消息队列 (questId -> 队列)
    pub chat_pending_messages:
        Arc<Mutex<HashMap<String, crab_reactmodel::PendingUserMessageQueue>>>,

    /// 系统配置缓存 (config_key -> config_value)
    pub system_config_cache: Arc<Mutex<HashMap<String, String>>>,

    /// Shell 命令会话池 (executorId -> ShellSessionHolder)
    pub shell_session_pool: Arc<ShellSessionPool>,

    /// 微信扫码登录会话管理器 (agentId -> QrLoginSession)
    pub weixin_qr_login_manager: WeixinQrLoginManager,

    /// 渠道运行时 (agentId:channelType -> Channel 实例)
    pub channel_runtime: Arc<crab_channels::ChannelRuntime>,

    /// ChatAgent 运行时注册表 (agentId -> ChatAgentHolder)
    pub chat_agent_registry: Arc<ChatAgentRegistry>,

    /// 定时任务引擎
    pub schedule_engine: Arc<ScheduleEngine>,

    /// 子智能体共享存储（内存态虚拟子智能体注册表，跨对话共享）
    pub sub_agent_store: super::handler_context::SubAgentStore,

    /// 皮肤管理器 (data/skin/)
    pub skin_manager: Arc<crab_skin::SkinManager>,

    /// MCP 客户端运行时 (serverId -> MCP 连接)
    pub mcp_runtime: Arc<crab_mcp::McpRuntime>,

    /// SSH 连接池 (serverId -> SshSessionHolder)
    pub ssh_connection_pool: Arc<SshConnectionPool>,

    /// 运维指标采集器（定时采样 + 阈值告警）
    pub ops_metric_collector: Arc<OpsMetricCollector>,

    /// 中间件 / 应用采集器（协议 / HTTP / SSH 三通道 + 阈值告警）
    pub ops_resource_collector: Arc<OpsResourceCollector>,

    /// 中间件 / 应用自动发现（服务基线 → 高置信度候选自动纳管；默认开启）
    pub ops_resource_discovery: Arc<ResourceAutoDiscover>,

    /// 运维资产删除的派生数据清理器（服务器 / 资源 → 指标、告警、规则、日志、拓扑）
    pub ops_asset_purge: Arc<OpsAssetPurge>,

    /// 资源依赖拓扑（Grafeo 嵌入式图库 data/topology.grafeo；打开失败时降级为 None，
    /// 页面隐藏「依赖」视图但资源管理其余功能不受影响）
    pub resource_topology: Option<Arc<ResourceTopology>>,

    /// 依赖自动发现（运行期连接观测 → 图库 auto 边；人工登记只兜底）
    pub ops_resource_dependency_infer: Arc<ResourceDependencyInfer>,

    /// K8s 业务负载依赖发现（读 pods/configmaps → 图库 Workload 节点 + k8s 边）
    pub ops_k8s_dependency_infer: Arc<K8sDependencyInfer>,

    /// 告警联动排查器（§4.3：超阈值告警自动驱动运维智能体排查并回写结论）
    pub ops_alert_analyzer: Arc<OpsAlertAnalyzer>,

    /// 通知调度器（告警多渠道推送：桌面 / Webhook / 邮件）
    pub notify_dispatcher: Arc<NotifyDispatcher>,
    /// 指标聚合器（小时级 / 日级聚合，预测与报表的数据源）
    pub ops_metric_aggregator: Arc<OpsMetricAggregator>,
    /// 预测引擎（趋势预测 + 异常检测 + 预测告警联动）
    pub ops_prediction_engine: Arc<OpsPredictionEngine>,
    /// 报表引擎（日报 / 周报 / 月报 + SLA + 操作热度）
    pub ops_report_engine: Arc<OpsReportEngine>,
    /// 告警分析处理报表引擎（定时分析处理未处理告警 → ops_report type='alert'）
    pub ops_alert_report_engine: Arc<OpsAlertReportEngine>,
    /// 自动扫描引擎（§3.2：内置规则库周期扫描 → ops_finding 隐患落库）
    pub ops_scan_engine: Arc<OpsScanEngine>,

    /// 数据库适配器注册表（03-后端模块设计 §4.12，启动时注册全部适配器）
    pub db_adapter_registry: Arc<super::db_adapter::AdapterRegistry>,

    /// 数据源连接池（datasourceId -> DbConnection，空闲超时断开，凭证建连瞬间解密）
    pub datasource_pool: Arc<super::datasource_pool::DatasourceConnectionPool>,

    /// 数据库 SQL 人工确认管理器（messageId -> 待确认 SQL，ops_db_command_* 事件）
    pub db_confirm_manager: Arc<super::db_confirm::DbConfirmManager>,

    /// 数据源指标采集器（§5：周期采样 + 阈值告警，复用 ops_alert 表）
    pub ops_db_metric_collector: Arc<OpsDbMetricCollector>,

    /// 数据源指标聚合器（小时/日两级聚合 + 明细与执行记录保留清理）
    pub db_metric_aggregator: Arc<DbMetricAggregator>,

    /// 运维后台执行注册表（executorId -> 执行状态/输出，remoteRunCommand 转后台用）
    pub ops_executor_registry: Arc<super::handler_context::ops_handlers::OpsExecutorRegistry>,

    /// 运维模式 5 个 Handler 实现集合体（注入 ToolBuildContext 与 AGUI 事件 sink）
    pub ops_handlers: Arc<super::handler_context::ops_handlers::OpsHandlers>,

    /// 应用更新状态机（检查更新/下载进度）
    pub update_status: Arc<Mutex<crate::updater::UpdateStatus>>,

    /// 模型上下文窗口缓存（远程网关 / 本地高档模型的 context_length，
    /// 供压缩预算按真实窗口 × 80% 解析；见 `model_window` 模块）
    pub model_context_windows: super::model_window::SharedModelContextWindowCache,
}

/// 在**同步上下文**里驱动一个 future（config 读取等无法改成 async 的场景）。
///
/// 必须**运行时感知**，否则会出现嵌套 block_on：
/// - CLI：`main.rs` 在 tokio 运行时里驱动整个子命令 future，若这里再调
///   `tauri::async_runtime::block_on`（内部就是 `Runtime::block_on`）→
///   panic「Cannot start a runtime from within a runtime」，CLI 全子命令挂掉；
/// - 桌面：`AppState::new` 由 Tauri setup 在**非运行时上下文**调用，走回原行为。
///
/// `block_in_place` 只在多线程运行时合法：CLI（`tokio::runtime::Runtime::new()` /
/// tauri 全局运行时）与 Tauri 运行时都是多线程；`current_thread` 运行时（如
/// 默认 `#[tokio::test]`）下它会 panic「can call blocking only when running on the
/// multi-threaded runtime」——这与旧实现的嵌套 block_on panic 同属"不该这么调"，
/// 见文件末尾 `block_on_sync_tests` 用 multi_thread flavor 覆盖。
fn block_on_sync<F: std::future::Future>(fut: F) -> F::Output {
    match tokio::runtime::Handle::try_current() {
        // 已在运行时内：让出 worker 后驱动该 future（哨兵 handle 需在闭包外取）
        Ok(handle) => tokio::task::block_in_place(|| handle.block_on(fut)),
        // 不在运行时内（桌面 setup 等）：保持既有行为，复用 tauri 全局运行时
        Err(_) => tauri::async_runtime::block_on(fut),
    }
}

fn read_i64_config(
    mapper: &Arc<dyn SystemConfigMapper>,
    key: &str,
    min: i64,
    max: i64,
    default: i64,
) -> i64 {
    block_on_sync(mapper.select_by_key(key))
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
    block_on_sync(mapper.select_by_key(key))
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
        let channel_runtime = Arc::new(crab_channels::ChannelRuntime::new(db.clone()));
        let skin_manager = Arc::new(crab_skin::SkinManager::new(data_dir.join("skin")));

        // 工具结果二进制落盘目录（data/mcp/content/<serverId>/）文件单调增长，
        // 启动时后台清理修改时间早于 7 天的文件及清空后的 server 目录
        {
            let content_dir = data_dir.join("mcp").join("content");
            tauri::async_runtime::spawn(async move {
                let cutoff =
                    std::time::SystemTime::now() - std::time::Duration::from_secs(7 * 24 * 60 * 60);
                let mut removed = 0usize;
                if let Ok(entries) = std::fs::read_dir(&content_dir) {
                    for server_dir in entries.flatten() {
                        if let Ok(files) = std::fs::read_dir(server_dir.path()) {
                            for file in files.flatten() {
                                let path = file.path();
                                let stale = path
                                    .metadata()
                                    .and_then(|m| m.modified())
                                    .map(|m| m < cutoff)
                                    .unwrap_or(false);
                                if stale && std::fs::remove_file(&path).is_ok() {
                                    removed += 1;
                                }
                            }
                        }
                        let _ = std::fs::remove_dir(server_dir.path());
                    }
                }
                tracing::info!(removed, dir = %content_dir.display(), "MCP 工具内容目录清理完成");
            });
        }

        // 启动时后台自检内置 MCP 运行时：node 存在但 npm 缺失时自动下载安装 npm
        {
            let runtime_dir = resource_dir.join("runtime");
            tauri::async_runtime::spawn(async move {
                let probe_dir = runtime_dir.clone();
                let status =
                    match tokio::task::spawn_blocking(move || crab_mcp::check_runtime(&probe_dir))
                        .await
                    {
                        Ok(status) => status,
                        Err(e) => {
                            tracing::warn!(error = %e, "MCP 运行时状态检测失败");
                            return;
                        }
                    };
                if status.node_version.is_some() && !status.npm_ready {
                    tracing::info!("内置 node 运行时缺少 npm，开始自动安装");
                    match crab_mcp::ensure_npm(&runtime_dir).await {
                        Ok(()) => tracing::info!("MCP npm 运行时自动安装完成"),
                        Err(e) => tracing::warn!(error = %e, "MCP npm 运行时自动安装失败"),
                    }
                }
                if status.uv_version.is_none() {
                    tracing::info!("内置 uv 运行时缺失，开始自动安装");
                    match crab_mcp::ensure_uv(&runtime_dir).await {
                        Ok(()) => tracing::info!("MCP uv 运行时自动安装完成"),
                        Err(e) => tracing::warn!(error = %e, "MCP uv 运行时自动安装失败"),
                    }
                }
            });
        }

        // ─── 运维模式基础设施 ───
        // 运维模式 mapper 提前构造，供 SshConnectionPool 解析 server_id → 连接信息 + 凭证
        let ops_server_mapper: Arc<dyn OpsServerMapper> =
            Arc::new(OpsServerMapperImpl::new(db.clone()));
        let ssh_connection_pool = Arc::new(SshConnectionPool::new(
            ops_server_mapper.clone(),
            data_dir.join("known_hosts"),
            data_dir.clone(),
        ));

        // 迁移旧版明文服务器凭证为密文（一次性，幂等）
        {
            let mapper = ops_server_mapper.clone();
            let data_dir = data_dir.clone();
            tauri::async_runtime::spawn(async move {
                if let Err(e) = migrate_server_credentials_to_encrypted(&mapper, &data_dir).await {
                    tracing::warn!(error = %e, "服务器凭证迁移为密文失败");
                }
            });
        }
        let ops_server_metric_mapper: Arc<dyn OpsServerMetricMapper> =
            Arc::new(OpsServerMetricMapperImpl::new(db.clone()));
        let ops_alert_mapper: Arc<dyn OpsAlertMapper> =
            Arc::new(OpsAlertMapperImpl::new(db.clone()));
        let ops_server_service_mapper: Arc<dyn OpsServerServiceMapper> =
            Arc::new(OpsServerServiceMapperImpl::new(db.clone()));
        let system_config_mapper: Arc<dyn SystemConfigMapper> =
            Arc::new(SystemConfigMapperImpl::new(db.clone()));
        let event_record_mapper: Arc<dyn EventRecordMapper> =
            Arc::new(EventRecordMapperImpl::new(db.clone()));
        let chat_stop_flags = Arc::new(Mutex::new(HashMap::new()));
        let chat_pending_messages = Arc::new(Mutex::new(HashMap::new()));
        let chat_agent_registry = Arc::new(ChatAgentRegistry::new());
        let ops_alert_analyzer = Arc::new(OpsAlertAnalyzer::new(
            ops_alert_mapper.clone(),
            ops_server_mapper.clone(),
            ops_server_metric_mapper.clone(),
            event_record_mapper.clone(),
            system_config_mapper.clone(),
            chat_stop_flags.clone(),
            chat_agent_registry.clone(),
            read_usize_config(&system_config_mapper, "opsAnalyzeConcurrency", 1, 50, 2),
            read_i64_config(&system_config_mapper, "opsAnalyzeDebounceMin", 1, 10080, 120),
        ));
        let ops_metric_collector = Arc::new(OpsMetricCollector::new(
            ssh_connection_pool.clone(),
            ops_server_mapper.clone(),
            ops_server_metric_mapper.clone(),
            ops_alert_mapper.clone(),
            ops_server_service_mapper.clone(),
            system_config_mapper.clone(),
            data_dir.clone(),
        ));

        // 中间件 / 应用资源：mapper 四件套 + 采集器 + 依赖拓扑图
        let ops_resource_mapper: Arc<dyn OpsResourceMapper> =
            Arc::new(OpsResourceMapperImpl::new(db.clone()));
        let ops_resource_metric_mapper: Arc<dyn OpsResourceMetricMapper> =
            Arc::new(OpsResourceMetricMapperImpl::new(db.clone()));
        let ops_resource_alert_rule_mapper: Arc<dyn OpsResourceAlertRuleMapper> =
            Arc::new(OpsResourceAlertRuleMapperImpl::new(db.clone()));
        let ops_resource_collect_log_mapper: Arc<dyn OpsResourceCollectLogMapper> =
            Arc::new(OpsResourceCollectLogMapperImpl::new(db.clone()));
        let ops_resource_collector = Arc::new(OpsResourceCollector::new(
            ops_resource_mapper.clone(),
            ops_resource_metric_mapper.clone(),
            ops_resource_alert_rule_mapper.clone(),
            ops_resource_collect_log_mapper.clone(),
            ops_alert_mapper.clone(),
            system_config_mapper.clone(),
            ssh_connection_pool.clone(),
            data_dir.clone(),
        ));
        // 图库打开失败只降级拓扑视图，不影响资源 CRUD 与采集（不 panic，不阻塞启动）
        let resource_topology = match ResourceTopology::open(data_dir.join("topology.grafeo")) {
            Ok(graph) => Some(Arc::new(graph)),
            Err(e) => {
                tracing::warn!(error = %e, "[ops] 依赖拓扑图打开失败，拓扑视图降级不可用");
                None
            }
        };

        let ops_resource_dependency_infer = Arc::new(ResourceDependencyInfer::new(
            ops_server_mapper.clone(),
            ops_resource_mapper.clone(),
            system_config_mapper.clone(),
            resource_topology.clone(),
            ssh_connection_pool.clone(),
        ));

        let ops_k8s_dependency_infer = Arc::new(K8sDependencyInfer::new(
            ops_server_mapper.clone(),
            ops_resource_mapper.clone(),
            system_config_mapper.clone(),
            resource_topology.clone(),
            ssh_connection_pool.clone(),
        ));

        let ops_resource_discovery = Arc::new(ResourceAutoDiscover::new(
            ops_server_mapper.clone(),
            ops_server_service_mapper.clone(),
            ops_resource_mapper.clone(),
            ops_resource_alert_rule_mapper.clone(),
            system_config_mapper.clone(),
            resource_topology.clone(),
            ssh_connection_pool.clone(),
        ));

        // 运维资产删除的派生数据清理（服务器 / 资源 → 指标、告警、规则、日志、记忆、拓扑）：
        // 页面命令与智能体 handler 共用同一套清理语义；SQLite 侧在单个事务内完成
        let ops_asset_purge = Arc::new(OpsAssetPurge::new(
            db.clone(),
            ops_resource_mapper.clone(),
            ops_resource_discovery.clone(),
            resource_topology.clone(),
        ));

        // 运维模式：后台执行注册表 / 5 个 Handler 实现
        let ops_audit_log_mapper: Arc<dyn OpsAuditLogMapper> =
            Arc::new(OpsAuditLogMapperImpl::new(db.clone()));
        let ops_executor_registry =
            Arc::new(super::handler_context::ops_handlers::OpsExecutorRegistry::new());
        // 可观测数据源清单（指标源 / 链路源）：工具与看板按 code 指定源查询；不参与服务器采集
        let obs_source_mapper: Arc<dyn crab_storage::ObsSourceMapper> =
            Arc::new(ObsSourceMapperImpl::new(db.clone()));
        // 密钥管理（`mutil_work_secret_key`）：可观测源 token 的 `${name}` 占位符在发请求前即时解析
        // （与看板 http 桥接同一份密钥数据、同一套语法）
        let secret_key_mapper: Arc<dyn SecretKeyMapper> =
            Arc::new(SecretKeyMapperImpl::new(db.clone()));

        let ops_shared_deps = Arc::new(super::handler_context::ops_handlers::OpsSharedDeps::new(
            ssh_connection_pool.clone(),
            ops_server_mapper.clone(),
            ops_server_metric_mapper.clone(),
            ops_alert_mapper.clone(),
            ops_audit_log_mapper.clone(),
            system_config_mapper.clone(),
            obs_source_mapper.clone(),
            secret_key_mapper.clone(),
            ops_executor_registry.clone(),
            data_dir.clone(),
            resource_dir.clone(),
            event_record_mapper.clone(),
        ));
        // 删除类工具（removeServer / removeResource）共用同一套派生数据清理
        ops_shared_deps.set_asset_purge(ops_asset_purge.clone());
        let ops_handlers = Arc::new(super::handler_context::ops_handlers::OpsHandlers::new(
            ops_shared_deps.clone(),
        ));
        // 中间件 / 应用 + 依赖拓扑工具（晚绑定资源组件依赖）
        ops_handlers.set_resource_handler(Arc::new(
            super::handler_context::ops_handlers::TauriOpsResourceHandler::new(
                ops_shared_deps.clone(),
                Arc::new(super::handler_context::ops_handlers::OpsResourceToolDeps {
                    db: db.clone(),
                    data_dir: data_dir.clone(),
                    ops_resource_mapper: ops_resource_mapper.clone(),
                    ops_resource_metric_mapper: ops_resource_metric_mapper.clone(),
                    ops_resource_alert_rule_mapper: ops_resource_alert_rule_mapper.clone(),
                    ops_resource_collect_log_mapper: ops_resource_collect_log_mapper.clone(),
                    ops_alert_mapper: ops_alert_mapper.clone(),
                    ops_server_mapper: ops_server_mapper.clone(),
                    ops_resource_collector: ops_resource_collector.clone(),
                    ops_resource_discovery: ops_resource_discovery.clone(),
                    asset_purge: ops_asset_purge.clone(),
                    resource_topology: resource_topology.clone(),
                }),
            ),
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
        let ops_alert_report_mapper: Arc<dyn OpsAlertReportMapper> =
            Arc::new(OpsAlertReportMapperImpl::new(db.clone()));
        let ops_server_group_mapper: Arc<dyn OpsServerGroupMapper> =
            Arc::new(OpsServerGroupMapperImpl::new(db.clone()));
        let ops_dynamic_group_rule_mapper: Arc<dyn OpsDynamicGroupRuleMapper> =
            Arc::new(OpsDynamicGroupRuleMapperImpl::new(db.clone()));
        let ops_server_status_log_mapper: Arc<dyn OpsServerStatusLogMapper> =
            Arc::new(OpsServerStatusLogMapperImpl::new(db.clone()));
        // 自动扫描（§3.2）：任务与隐患 mapper + 扫描引擎
        let ops_scan_task_mapper: Arc<dyn OpsScanTaskMapper> =
            Arc::new(OpsScanTaskMapperImpl::new(db.clone()));
        let ops_finding_mapper: Arc<dyn OpsFindingMapper> =
            Arc::new(OpsFindingMapperImpl::new(db.clone()));
        // 看板组件（AI 对话生成的自包含 HTML 组件）
        let ops_widget_mapper: Arc<dyn OpsWidgetMapper> =
            Arc::new(OpsWidgetMapperImpl::new(db.clone()));

        let notify_dispatcher = Arc::new(NotifyDispatcher::new(
            ops_notify_channel_mapper.clone(),
            ops_notify_log_mapper.clone(),
            ops_server_mapper.clone(),
            system_config_mapper.clone(),
        ));
        // 回填通知调度器到指标采集器（告警产生时触发 dispatch_alert）
        ops_metric_collector.set_notify_dispatcher(notify_dispatcher.clone());
        // 回填通知调度器到中间件/应用采集器（资源告警产生时触发 dispatch_alert）
        ops_resource_collector.set_notify_dispatcher(notify_dispatcher.clone());

        // ─── 数据库安全管理（03-后端模块设计 §4.12 / §4.13）───
        let ops_datasource_mapper: Arc<dyn OpsDatasourceMapper> =
            Arc::new(OpsDatasourceMapperImpl::new(db.clone()));
        let ops_sql_exec_record_mapper: Arc<dyn OpsSqlExecRecordMapper> =
            Arc::new(OpsSqlExecRecordMapperImpl::new(db.clone()));
        let ops_datasource_metric_mapper: Arc<dyn OpsDatasourceMetricMapper> =
            Arc::new(OpsDatasourceMetricMapperImpl::new(db.clone()));
        let ops_datasource_metric_hourly_mapper: Arc<dyn OpsDatasourceMetricHourlyMapper> =
            Arc::new(OpsDatasourceMetricHourlyMapperImpl::new(db.clone()));
        let ops_datasource_metric_daily_mapper: Arc<dyn OpsDatasourceMetricDailyMapper> =
            Arc::new(OpsDatasourceMetricDailyMapperImpl::new(db.clone()));
        let db_adapter_registry = Arc::new(super::db_adapter::build_default_registry(&resource_dir));
        let datasource_pool = Arc::new(super::datasource_pool::DatasourceConnectionPool::new(
            db_adapter_registry.clone(),
            data_dir.clone(),
        ));
        let db_confirm_manager = Arc::new(super::db_confirm::DbConfirmManager::new());
        // 数据库工具链共享依赖注入（04-运维智能体设计 §5.2.5b；仿 set_scan_engine 晚绑定，
        // OpsSharedDeps 构造早于数据源组件）
        ops_shared_deps.set_datasource_deps(Arc::new(
            super::handler_context::ops_handlers::OpsDatasourceDeps {
                datasource_pool: datasource_pool.clone(),
                db_adapter_registry: db_adapter_registry.clone(),
                ops_datasource_mapper: ops_datasource_mapper.clone(),
                ops_datasource_metric_mapper: ops_datasource_metric_mapper.clone(),
                ops_sql_exec_record_mapper: ops_sql_exec_record_mapper.clone(),
                db_confirm_manager: db_confirm_manager.clone(),
            },
        ));
        let ops_db_metric_collector = Arc::new(OpsDbMetricCollector::new(
            datasource_pool.clone(),
            db_adapter_registry.clone(),
            ops_datasource_mapper.clone(),
            ops_datasource_metric_mapper.clone(),
            ops_alert_mapper.clone(),
            system_config_mapper.clone(),
        ));
        // 回填通知调度器到数据源采集器（数据源告警产生时触发 dispatch_alert）
        ops_db_metric_collector.set_notify_dispatcher(notify_dispatcher.clone());
        let db_metric_aggregator = Arc::new(DbMetricAggregator::new(
            ops_datasource_metric_mapper.clone(),
            ops_datasource_metric_hourly_mapper.clone(),
            ops_datasource_metric_daily_mapper.clone(),
            ops_sql_exec_record_mapper.clone(),
            system_config_mapper.clone(),
        ));
        let ops_metric_aggregator = Arc::new(OpsMetricAggregator::new(
            ops_server_metric_mapper.clone(),
            ops_metric_hourly_mapper.clone(),
            ops_metric_daily_mapper.clone(),
            system_config_mapper.clone(),
        ));
        let ops_prediction_engine = Arc::new(OpsPredictionEngine::new(
            ops_server_mapper.clone(),
            ops_metric_daily_mapper.clone(),
            ops_prediction_result_mapper.clone(),
            ops_alert_mapper.clone(),
            system_config_mapper.clone(),
        ));
        let ops_report_engine = Arc::new(OpsReportEngine::new(
            ops_server_mapper.clone(),
            ops_alert_mapper.clone(),
            ops_audit_log_mapper.clone(),
            ops_server_status_log_mapper.clone(),
            ops_report_mapper.clone(),
            system_config_mapper.clone(),
            ops_datasource_mapper.clone(),
            ops_datasource_metric_daily_mapper.clone(),
        ));
        // 告警分析报告引擎：每次告警排查成功（done）即时生成一份报告（正文=智能体最终回答），
        // 报告份数不固定（一天可有多份），不按日聚合
        let ops_alert_report_engine = Arc::new(OpsAlertReportEngine::new(
            ops_alert_mapper.clone(),
            ops_report_mapper.clone(),
            ops_alert_report_mapper.clone(),
        ));
        // 排查完成即时触发告警分析报告刷新（当日累计）
        ops_alert_analyzer.set_report_engine(ops_alert_report_engine.clone());
        let ops_scan_engine = Arc::new(OpsScanEngine::new(
            ssh_connection_pool.clone(),
            ops_scan_task_mapper.clone(),
            ops_finding_mapper.clone(),
            ops_server_mapper.clone(),
            system_config_mapper.clone(),
            ops_alert_mapper.clone(),
            notify_dispatcher.clone(),
            datasource_pool.clone(),
            ops_datasource_mapper.clone(),
        ));
        // addServer（智能体侧）接入后触发默认分级危险扫描任务创建 + 延迟危险扫描
        ops_shared_deps.set_scan_engine(ops_scan_engine.clone());

        Self {
            app_metadata_mapper: Arc::new(AppMetadataMapperImpl::new(db.clone())),
            channel_mapper: Arc::new(ChannelMapperImpl::new(db.clone())),
            entities_vec_mapper: Arc::new(EntitiesVecMapperImpl::new(db.clone())),
            event_record_mapper,
            kg_entities_mapper: Arc::new(KgEntitiesMapperImpl::new(db.clone())),
            kg_entity_content_mapper: Arc::new(KgEntityContentMapperImpl::new(db.clone())),
            kg_relations_mapper: Arc::new(KgRelationsMapperImpl::new(db.clone())),
            mcp_server_mapper: Arc::new(McpServerMapperImpl::new(db.clone())),
            quest_info_mapper: Arc::new(QuestInfoMapperImpl::new(db.clone())),
            raw_memory_mapper: Arc::new(RawMemoryMapperImpl::new(db.clone())),
            schedule_task_mapper: Arc::new(ScheduleTaskMapperImpl::new(db.clone())),
            secret_key_mapper,
            script_exec_record_mapper: Arc::new(ScriptExecRecordMapperImpl::new(db.clone())),
            short_term_memory_mapper: Arc::new(ShortTermMemoryMapperImpl::new(db.clone())),
            skill_mapper: Arc::new(SkillMapperImpl::new(db.clone())),
            skill_resource_mapper: Arc::new(SkillResourceMapperImpl::new(db.clone())),
            skill_vec_mapper: Arc::new(SkillVecMapperImpl::new(db.clone())),
            system_config_mapper,
            todo_item_mapper: Arc::new(TodoItemMapperImpl::new(db.clone())),

            ops_server_mapper,
            ops_server_metric_mapper,
            ops_alert_mapper,
            ops_chat_session_mapper: Arc::new(OpsChatSessionMapperImpl::new(db.clone())),
            ops_audit_log_mapper,
            ops_server_service_mapper,
            obs_source_mapper,
            ops_resource_mapper,
            ops_resource_metric_mapper,
            ops_resource_alert_rule_mapper,
            ops_resource_collect_log_mapper,
            ops_resource_collector,
            ops_resource_discovery,
            ops_asset_purge,
            resource_topology,
            ops_resource_dependency_infer,
            ops_k8s_dependency_infer,
            ops_notify_channel_mapper,
            ops_notify_log_mapper,
            ops_metric_hourly_mapper,
            ops_metric_daily_mapper,
            ops_prediction_result_mapper,
            ops_report_mapper,
            ops_alert_report_mapper,
            ops_server_group_mapper,
            ops_dynamic_group_rule_mapper,
            ops_server_status_log_mapper,
            ops_scan_task_mapper,
            ops_widget_mapper,
            ops_finding_mapper,
            ops_datasource_mapper,
            ops_sql_exec_record_mapper,
            ops_datasource_metric_mapper,
            ops_datasource_metric_hourly_mapper,
            ops_datasource_metric_daily_mapper,
            db_adapter_registry,
            datasource_pool,
            db_confirm_manager,
            ops_db_metric_collector,
            db_metric_aggregator,
            ops_executor_registry,
            ops_handlers,
            notify_dispatcher,
            ops_metric_aggregator,
            ops_prediction_engine,
            ops_report_engine,
            ops_alert_report_engine,
            ops_scan_engine,
            ssh_connection_pool,
            ops_metric_collector,
            ops_alert_analyzer,

            weixin_qr_login_manager: WeixinQrLoginManager::new(db.clone()),
            db,
            data_dir: data_dir.clone(),
            resource_dir: resource_dir.clone(),
            chat_stop_flags,
            chat_pending_messages,
            system_config_cache: Arc::new(Mutex::new(HashMap::new())),
            shell_session_pool: Arc::new(
                ShellSessionPool::new().with_resource_dir(resource_dir.clone()),
            ),
            channel_runtime,
            chat_agent_registry,
            sub_agent_store: Arc::new(std::sync::Mutex::new(std::collections::HashMap::new())),
            schedule_engine: Arc::new(ScheduleEngine::new()),
            skin_manager,
            mcp_runtime: Arc::new(crab_mcp::McpRuntime::with_config(
                crab_mcp::McpRuntimeConfig {
                    oauth_credential_dir: Some(data_dir.join("mcp").join("oauth")),
                    tool_content_dir: Some(data_dir.join("mcp").join("content")),
                    runtime_dir: Some(resource_dir.join("runtime")),
                },
            )),
            update_status: Arc::new(Mutex::new(crate::updater::UpdateStatus::Idle)),
            model_context_windows: Arc::new(std::sync::RwLock::new(
                super::model_window::ModelContextWindowCache::default(),
            )),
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

    /// 当前使用等级（usageLevel；缺省回退 basic，见 config/usage_level.rs 与
    /// docs/服务器运维智能体设计文档/13-使用等级功能设计.md）
    pub async fn usage_level(&self) -> crab_chatagent::UsageLevel {
        crab_chatagent::UsageLevel::from_config_value(
            &self.get_config_value("usageLevel").await.unwrap_or_default(),
        )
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
            todo_item_mapper: self.todo_item_mapper.clone(),
            skill_mapper: self.skill_mapper.clone(),
            skill_resource_mapper: self.skill_resource_mapper.clone(),
            skill_vec_mapper: self.skill_vec_mapper.clone(),
            secret_key_mapper: self.secret_key_mapper.clone(),
            script_exec_record_mapper: self.script_exec_record_mapper.clone(),
            shell_session_pool: self.shell_session_pool.clone(),
            channel_runtime: self.channel_runtime.clone(),
            mcp_runtime: self.mcp_runtime.clone(),
            mcp_server_mapper: self.mcp_server_mapper.clone(),
            quest_info_mapper: self.quest_info_mapper.clone(),
            skin_manager: self.skin_manager.clone(),
            ops_widget_mapper: self.ops_widget_mapper.clone(),
            chat_stop_flags: self.chat_stop_flags.clone(),
            chat_pending_messages: self.chat_pending_messages.clone(),
            chat_agent_registry: self.chat_agent_registry.clone(),
            ops_handlers: self.ops_handlers.clone(),
            ops_chat_session_mapper: self.ops_chat_session_mapper.clone(),
            sub_agent_store: self.sub_agent_store.clone(),
            data_dir: self.data_dir.clone(),
            resource_dir: self.resource_dir.clone(),
            schedule_engine: self.schedule_engine.clone(),
            model_context_windows: self.model_context_windows.clone(),
        }
    }

    /// 刷新模型上下文窗口缓存（远程网关模型列表 + 本地模型配置；
    /// 远程查询失败保留旧值，见 `model_window::refresh_model_context_window_cache`）
    pub async fn refresh_model_context_window_cache(&self) {
        super::model_window::refresh_model_context_window_cache(
            &self.system_config_mapper,
            &self.model_context_windows,
        )
        .await;
    }
}

/// MCP 运行时事件桥接：OAuth 授权链接自动打开浏览器并通知前端，工具变更通知前端刷新
pub struct McpEventBridge {
    app_handle: tauri::AppHandle,
}

impl McpEventBridge {
    pub fn new(app_handle: tauri::AppHandle) -> Self {
        Self { app_handle }
    }
}

impl crab_mcp::McpEventHandler for McpEventBridge {
    fn on_oauth_authorize_url(&self, server_id: &str, url: &str) {
        use tauri::Emitter;
        use tauri_plugin_opener::OpenerExt;

        if let Err(e) = self.app_handle.opener().open_url(url, None::<&str>) {
            tracing::warn!(server_id, error = %e, "自动打开 OAuth 授权链接失败");
        }
        if let Err(e) = self.app_handle.emit(
            "mcp-oauth-authorize",
            serde_json::json!({"serverId": server_id, "url": url}),
        ) {
            tracing::warn!(server_id, error = %e, "MCP OAuth 事件推送失败");
        }
    }

    fn on_tools_changed(&self, server_id: &str) {
        use tauri::Emitter;

        if let Err(e) = self.app_handle.emit(
            "mcp-tools-changed",
            serde_json::json!({"serverId": server_id}),
        ) {
            tracing::warn!(server_id, error = %e, "MCP 工具变更事件推送失败");
        }
    }
}

/// 将存量明文服务器凭证迁移为 AES-256-GCM 密文（一次性，幂等）
///
/// 识别规则：`ops_server.credential` 不以 `v1:` 开头的非空值视为旧版明文。
/// 迁移成功后原明文被覆盖为密文；失败仅记录日志，不影响启动。
async fn migrate_server_credentials_to_encrypted(
    mapper: &Arc<dyn OpsServerMapper>,
    data_dir: &std::path::Path,
) -> std::result::Result<(), String> {
    let servers = mapper
        .select_all()
        .await
        .map_err(|e| format!("查询服务器列表失败: {e}"))?;

    let mut migrated = 0usize;
    for po in servers {
        let Some(plaintext) = po.credential.clone().filter(|c| !c.is_empty()) else {
            continue;
        };
        // 已加密（v1: 前缀）跳过
        if plaintext.starts_with("v1:") {
            continue;
        }
        let encrypted = super::credential_crypto::encrypt_server_credential(data_dir, &plaintext)
            .map_err(|e| format!("服务器 {} 凭证加密失败: {e}", po.id))?;
        let mut updated = po;
        updated.credential = Some(encrypted);
        mapper
            .update(&updated)
            .await
            .map_err(|e| format!("服务器 {} 凭证更新失败: {e}", updated.id))?;
        migrated += 1;
    }
    if migrated > 0 {
        tracing::info!(migrated, "旧版明文服务器凭证已迁移为密文");
    }
    Ok(())
}

#[cfg(test)]
mod block_on_sync_tests {
    use super::*;
    use crab_storage::entity::SystemConfigPo;
    use crab_storage::error::Result as StorageResult;

    /// 最小只读替身：让用例真正走到 `read_usize_config`（CLI 崩溃现场）
    struct FixedConfigMapper(&'static str);

    #[async_trait::async_trait]
    impl SystemConfigMapper for FixedConfigMapper {
        async fn select_by_key(&self, key: &str) -> StorageResult<Option<SystemConfigPo>> {
            Ok(Some(SystemConfigPo {
                id: "test".to_string(),
                config_key: key.to_string(),
                config_value: Some(self.0.to_string()),
                config_desc: None,
                create_time: None,
                update_time: None,
            }))
        }
        async fn select_all(&self) -> StorageResult<Vec<SystemConfigPo>> {
            Ok(Vec::new())
        }
        async fn insert(&self, _po: &SystemConfigPo) -> StorageResult<()> {
            Ok(())
        }
        async fn update(&self, _po: &SystemConfigPo) -> StorageResult<()> {
            Ok(())
        }
        async fn delete_by_key(&self, _key: &str) -> StorageResult<()> {
            Ok(())
        }
    }

    /// **CLI 真凶回归**：复刻 `main.rs` 的调用形状——自建运行时 + 顶层 `block_on`，
    /// 内部（`AppState::new` → `read_*_config`）再调同步桥。
    /// 旧实现（桥里直接 `tauri::async_runtime::block_on`）在此 panic：
    /// 「Cannot start a runtime from within a runtime」；CLI 全子命令因此 101 退出。
    #[test]
    fn block_on_sync_survives_private_runtime_block_on() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let v = rt.block_on(async { block_on_sync(async { 42u32 }) });
        assert_eq!(v, 42);
    }

    /// 同形状下走**真正的崩溃点** `read_usize_config`
    #[test]
    fn read_usize_config_survives_private_runtime_block_on() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let mapper: Arc<dyn SystemConfigMapper> = Arc::new(FixedConfigMapper("30"));

        let inside = rt.block_on(async { read_usize_config(&mapper, "some.key", 1, 300, 5) });
        assert_eq!(inside, 30, "运行时内应读到真实配置值，而不是默认值");

        let outside = read_usize_config(&mapper, "some.key", 1, 300, 5);
        assert_eq!(outside, 30, "无运行时上下文时应走 tauri 全局运行时分支");
    }

    /// 运行时内的 **worker 任务**里调用同样安全（多线程 flavor）
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn block_on_sync_works_inside_multi_thread_worker() {
        let v = block_on_sync(async {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            7u32
        });
        assert_eq!(v, 7, "block_in_place 内应真正驱动 future 而非直接返回");
    }

    /// 边界（显式记录，不是默默接受）：**current_thread** 运行时下 `block_in_place`
    /// 会 panic「can call blocking only when running on the multi-threaded runtime」。
    /// 旧实现在同一上下文里也会 panic（嵌套 block_on），故非回归；CLI / 桌面 / 本文件
    /// 其余用例均为多线程运行时。
    /// 另已实测：`spawn_blocking` 线程内调用**安全**（返回值正常），故实际唯一不安全
    /// 上下文是 current_thread / LocalSet。
    #[tokio::test]
    #[should_panic(expected = "can call blocking only when running on the multi-threaded runtime")]
    async fn block_on_sync_panics_on_current_thread_runtime() {
        let _ = block_on_sync(async { 1u32 });
    }

    /// 与**改后的 `main.rs` 完全同形**：tauri 全局运行时（`tauri::async_runtime::block_on`）
    /// 里驱动子命令 future，内部再调同步桥 —— 即 CLI 修复后的真实调用路径。
    #[test]
    fn read_usize_config_survives_tauri_runtime_block_on() {
        let mapper: Arc<dyn SystemConfigMapper> = Arc::new(FixedConfigMapper("30"));
        let v = tauri::async_runtime::block_on(async {
            read_usize_config(&mapper, "some.key", 1, 300, 5)
        });
        assert_eq!(v, 30);
    }
}

