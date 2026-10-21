//! 运行时密钥占位符解析（可观测源 token 等「存占位符、用时解析」字段共用）。
//!
//! **单点实现**：占位符语法与密钥来源沿用看板 http 桥接那一套——
//! - 密钥来源：密钥管理表 `mutil_work_secret_key`
//!   （`crab_storage::SecretKeyMapper::get_content_by_name`，与「设置 → 密钥管理」同一份数据）
//! - 语法：`${name}`，`name` 仅 ASCII 字母数字下划线；单趟替换，密钥值内的 `${...}` 不再展开
//! - 解析器本体复用 [`crate::commands::widget::resolve_secret_placeholders`]（**不在本模块重写**，
//!   避免两套语法规则漂移），本模块只补「按名精确取密钥」这一步
//!
//! 解析是 **just-in-time** 的：调用方在**发请求前**解析，解析结果只用于该次请求，绝不落库、
//! 绝不回显；错误文案只出现**占位符名**，不出现密钥值。

use std::collections::HashMap;
use std::sync::Arc;

use crab_storage::SecretKeyMapper;

use crate::commands::widget::{collect_placeholder_names, resolve_secret_placeholders};
use crate::error::AppError;

/// 把 `raw` 中的 `${name}` 占位符解析为密钥管理里的真实值。
///
/// - 不含 `${` → 原样返回（**明文 token 路径零额外查库、行为不变**）
/// - 只有非法形态的 `${`（`${}` / 含非法字符 / 无 `}`）→ 原样返回（与桥接口径一致，视为普通文本）
/// - 引用的名称未登记 → `Err`（**点名占位符**、不含密钥值；绝不原样发出占位符字面量）
/// - 读库失败 → `Err`（不静默降级成"没有这个密钥"）
pub(crate) async fn resolve(
    secret_mapper: &Arc<dyn SecretKeyMapper>,
    raw: &str,
) -> Result<String, String> {
    if !raw.contains("${") {
        return Ok(raw.to_string());
    }
    let mut names: Vec<String> = Vec::new();
    collect_placeholder_names(raw, &mut names);
    if names.is_empty() {
        return Ok(raw.to_string());
    }
    let mut secrets: HashMap<String, String> = HashMap::with_capacity(names.len());
    for name in &names {
        // 按名精确查：不用 `list(limit)`——密钥多于该上限时靠后的名字会被误报成「未登记」。
        match secret_mapper.get_content_by_name(name).await {
            Ok(Some(content)) => {
                secrets.insert(name.clone(), content);
            }
            // 未登记：不放进 map，交给解析器给出「未登记」文案（点名占位符）
            Ok(None) => {}
            Err(e) => return Err(format!("读取密钥管理失败: {e}")),
        }
    }
    match resolve_secret_placeholders(raw, &secrets) {
        Ok(value) => Ok(value),
        // 只取 Validation 正文，避免把 "参数校验失败: " 前缀带进工具/查询错误文案
        Err(AppError::Validation(msg)) => Err(msg),
        Err(other) => Err(other.to_string()),
    }
}

/// 占位符存在性校验（创建/修改源时调用）：被引用的密钥必须已登记。
///
/// 复用 [`resolve`]（同一套语法与错误文案），解析结果**立即丢弃**——只用于判断成败，
/// 不回显、不外传、不落库。
pub(crate) async fn ensure_registered(
    secret_mapper: &Arc<dyn SecretKeyMapper>,
    raw: &str,
) -> Result<(), String> {
    resolve(secret_mapper, raw).await.map(|_| ())
}