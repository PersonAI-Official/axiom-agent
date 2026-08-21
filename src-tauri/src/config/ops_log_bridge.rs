//! 采集日志桥（运维 → 采集日志页面）
//!
//! 将后台指标采集器（服务器 / 数据源）与危险扫描引擎的关键采集动作，
//! 以结构化字段实时推送到前端，事件名 `ops_collect_log`，
//! payload 为 `{ ts, level, source, name, method, result }`：
//! - ts     采集时间（HH:MM:SS.mmm，本地时区）
//! - level  告警等级（INFO / WARN / ERROR）
//! - source 来源模块（指标采集 / 数据源采集 / 危险扫描）
//! - name   采集名称（服务器名 / 数据源名 / 扫描任务或目标）
//! - method 采集方式（定时任务 / SSH 命令 / SQL 查询 / SQL 巡检）
//! - result 采集结果（成功摘要 / 失败原因 / 隐患命中摘要）
//!
//! 前端页面见 front/src/views/ops/pages/CollectLogPage.vue。
//! AppHandle 在 Tauri setup 阶段通过 [`set_app_handle`] 注入；注入前的调用会被跳过。

use parking_lot::RwLock;
use tauri::{AppHandle, Emitter};

/// setup 阶段注入的 AppHandle
static APP_HANDLE: RwLock<Option<AppHandle>> = RwLock::new(None);

/// 注入 AppHandle（在 Tauri setup 中调用一次）
pub fn set_app_handle(handle: AppHandle) {
    *APP_HANDLE.write() = Some(handle);
}

/// 截断过长文本（按字符计，超出追加省略号），用于把命令输出 / 命中证据放入日志结果列
pub fn truncate(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    format!("{}…", text.chars().take(max_chars).collect::<String>())
}

/// 向前端推送一条结构化采集日志（ops_collect_log 事件）
pub fn emit_collect_log(level: &str, source: &str, name: &str, method: &str, result: &str) {
    let app = APP_HANDLE.read().clone();
    let Some(app) = app else {
        return;
    };
    let _ = app.emit(
        "ops_collect_log",
        serde_json::json!({
            "ts": chrono::Local::now().format("%H:%M:%S%.3f").to_string(),
            "level": level,
            "source": source,
            "name": name,
            "method": method,
            "result": result,
        }),
    );
}
