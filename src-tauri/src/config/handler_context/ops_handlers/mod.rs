//! 运维模式 Handler 的 src-tauri 侧实现（阶段 4b1 + 数据库安全管理 §10.4）
//!
//! 对应设计文档: `docs/2026-07-29-服务器运维模式实施方案.md` §4.4 / §4.5 / §4.6 / §5.2、
//! `docs/服务器运维智能体设计文档/04-运维智能体设计.md` §5.2.5b
//!
//! 实现 crab-chatagent `handler::ops` 的 trait：
//! - [`TauriOpsServerHandler`]    服务器资产（直读 mapper + 凭证加密存 ops_server.credential + 审计）
//! - [`TauriOpsMonitorHandler`]   监控告警（查询只读；reportAlert 落库告警并触发联动排查）
//! - [`TauriOpsExecHandler`]      远程执行（风险分级 → 人工确认 → SSH 执行 → 审计）
//! - [`TauriOpsFileHandler`]      远程文件（写/删前自动备份 → 确认流 → SSH → 审计）
//! - [`TauriOpsBackupHandler`]    备份管理（本地索引查询 + 确认流恢复）
//! - [`TauriOpsDatasourceHandler`] 数据源（只读直读连接池；写工具风险分级 → 确认流 → 审计）
//!
//! 所有方法为 sync 签名，内部经 `super::block_on_async` 桥接 async mapper 与 SSH 层。
//! AGUI 事件经 [`OpsEventSink`] 抽象推送，4b2 注入真正的 app.emit 闭包；为 None 时跳过。

pub mod backup_handler;
pub mod db_handler;
pub mod exec_handler;
pub mod file_handler;
pub mod monitor_handler;
pub mod observability_handler;
pub mod resource_handler;
pub mod server_handler;
pub mod shared;
pub mod utils;

pub use backup_handler::*;
pub use db_handler::*;
pub use exec_handler::*;
pub use file_handler::*;
pub use monitor_handler::*;
pub use observability_handler::*;
pub use resource_handler::*;
pub use server_handler::*;
pub use shared::*;
pub use utils::*;

// Re-export block_on_async from parent module so sub-modules can use `super::block_on_async`
pub(crate) use super::block_on_async;

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, RwLock};

use crab_chatagent::handler::{
    OpsBackupHandler, OpsDatasourceHandler, OpsExecHandler, OpsFileHandler, OpsMonitorHandler,
    OpsObservabilityHandler, OpsResourceHandler, OpsServerHandler,
};

#[cfg(test)]
mod tests;

// ─── 集合体（挂 AppState，供 4b2 注入 ToolBuildContext） ─────

/// 运维工具 handler 集合。
///
/// 每个实例绑定一份**不可变的驱动上下文**（`deps.drive_context`）：app 启动时建一份
/// 无上下文的全局实例（页面直连命令用），每次 ops 运行再经 [`Self::run_for`] 派生独立实例，
/// 由 `AgentRunData.ops_handlers` 带着走 ⇒ 并发运行（交互会话 / 告警自动排查 / 定时巡检）
/// 各自的白名单、审计 session_id、operator 互不覆盖。
pub struct OpsHandlers {
    pub deps: Arc<OpsSharedDeps>,
    server: Arc<TauriOpsServerHandler>,
    monitor: Arc<TauriOpsMonitorHandler>,
    exec: Arc<TauriOpsExecHandler>,
    file: Arc<TauriOpsFileHandler>,
    backup: Arc<TauriOpsBackupHandler>,
    datasource: Arc<TauriOpsDatasourceHandler>,
    observability: Arc<TauriOpsObservabilityHandler>,
    /// 中间件 / 应用与依赖拓扑 handler（app_state 资源组件构建完成后晚绑定）
    resource: Arc<RwLock<Option<Arc<dyn OpsResourceHandler>>>>,
    /// 按会话缓存的运行实例：供 askUser 回答 / 未决重算等「重建智能体」路径取回同一份
    /// 运行上下文（应用重启后为空，回退全局默认实例，与改动前行为一致）。
    session_runs: Arc<RwLock<HashMap<String, Arc<OpsHandlers>>>>,
}

impl OpsHandlers {
    pub fn new(deps: Arc<OpsSharedDeps>) -> Self {
        Self::build(
            deps,
            Arc::new(RwLock::new(HashMap::new())),
            Arc::new(RwLock::new(None)),
        )
    }

    fn build(
        deps: Arc<OpsSharedDeps>,
        session_runs: Arc<RwLock<HashMap<String, Arc<OpsHandlers>>>>,
        resource: Arc<RwLock<Option<Arc<dyn OpsResourceHandler>>>>,
    ) -> Self {
        Self {
            server: Arc::new(TauriOpsServerHandler::new(deps.clone())),
            monitor: Arc::new(TauriOpsMonitorHandler::new(deps.clone())),
            exec: Arc::new(TauriOpsExecHandler::new(deps.clone())),
            file: Arc::new(TauriOpsFileHandler::new(deps.clone())),
            backup: Arc::new(TauriOpsBackupHandler::new(deps.clone())),
            datasource: Arc::new(TauriOpsDatasourceHandler::new(deps.clone())),
            observability: Arc::new(TauriOpsObservabilityHandler::new(deps.clone())),
            resource,
            deps,
            session_runs,
        }
    }

    /// 为一次 ops 运行创建**上下文独立**的 handler 集合，并按会话登记以便续跑复用。
    ///
    /// `allowed_server_ids` / `allowed_datasource_ids`：本次运行的白名单
    /// （`None` 不启用校验、`Some(空)` 拒绝全部，见 `OpsSharedDeps::set_context` 语义）。
    pub fn run_for(
        &self,
        session_id: &str,
        operator: &str,
        allowed_server_ids: Option<HashSet<String>>,
        allowed_datasource_ids: Option<HashSet<String>>,
    ) -> Arc<OpsHandlers> {
        let deps = self.deps.fork_with_context(
            Some(session_id.to_string()),
            operator,
            allowed_server_ids,
            allowed_datasource_ids,
        );
        let run = Arc::new(Self::build(
            deps,
            self.session_runs.clone(),
            self.resource.clone(),
        ));
        self.session_runs
            .write()
            .unwrap()
            .insert(session_id.to_string(), run.clone());
        run
    }

    /// 取该会话已登记的运行实例；未登记（非 ops 入口 / 应用重启后重建）返回 None。
    pub fn for_session(&self, session_id: &str) -> Option<Arc<OpsHandlers>> {
        self.session_runs.read().unwrap().get(session_id).cloned()
    }

    /// 删除会话时清掉其运行实例，避免注册表随会话数量无界增长。
    pub fn forget_session(&self, session_id: &str) {
        self.session_runs.write().unwrap().remove(session_id);
    }

    /// 4b2 注入真正的 app.emit 闭包
    pub fn set_event_sink(&self, sink: Option<OpsEventSink>) {
        self.deps.set_event_sink(sink);
    }

    /// 当前驱动上下文的操作人（'agent' / 'agent-auto' / 'agent-cron'）。
    ///
    /// 只应读取**本次运行实例**（`AgentRunData.ops_handlers`）的值；全局实例恒为 'agent'。
    pub fn current_operator(&self) -> String {
        self.deps.current_operator()
    }

    pub fn server_handler(&self) -> Arc<dyn OpsServerHandler> {
        self.server.clone()
    }

    pub fn monitor_handler(&self) -> Arc<dyn OpsMonitorHandler> {
        self.monitor.clone()
    }

    pub fn exec_handler(&self) -> Arc<dyn OpsExecHandler> {
        self.exec.clone()
    }

    pub fn file_handler(&self) -> Arc<dyn OpsFileHandler> {
        self.file.clone()
    }

    pub fn backup_handler(&self) -> Arc<dyn OpsBackupHandler> {
        self.backup.clone()
    }

    pub fn datasource_handler(&self) -> Arc<dyn OpsDatasourceHandler> {
        self.datasource.clone()
    }

    /// 可观测 handler（指标 PromQL 查询 / 链路查询 / 标签深钻，高级「可观测」工具分类）
    pub fn observability_handler(&self) -> Arc<dyn OpsObservabilityHandler> {
        self.observability.clone()
    }

    /// app_state 资源组件构建完成后注入；之后创建的运行实例共享同一份 handler。
    pub fn set_resource_handler(&self, handler: Arc<dyn OpsResourceHandler>) {
        *self.resource.write().unwrap() = Some(handler);
    }

    pub fn resource_handler(&self) -> Option<Arc<dyn OpsResourceHandler>> {
        self.resource.read().unwrap().clone()
    }

    /// 页面直连恢复（阶段 7 `ops_backup_restore` 命令）：跳过确认流，仍保留再备份与审计
    pub fn restore_remote_backup_direct(
        &self,
        file_uuid: &str,
        version: &str,
        intent: &str,
    ) -> Result<(), String> {
        self.backup
            .restore_remote_backup_direct(file_uuid, version, intent)
    }
}
