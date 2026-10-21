//! 密钥占位符的**唯一实现归属**：语法解析 + 按名取密钥 + `token` 字段专项判定。
//!
//! - 密钥来源：密钥管理表 `mutil_work_secret_key`
//!   （`crab_storage::SecretKeyMapper::get_content_by_name`，与「设置 → 密钥管理」同一份数据）
//! - 语法：`${name}`，`name` 仅 ASCII 字母数字下划线且非空；单趟替换，密钥值内的 `${...}` 不再展开；
//!   形态非法（`${}` / `${a b}` / 未闭合）→ 解析器按普通文本原样保留
//! - 看板 http 桥接（`commands/widget.rs`）通过再导出继续使用本模块的解析器与取密钥实现，
//!   **语法与取密钥只有这一份**
//!
//! 解析是 **just-in-time** 的：调用方在**发请求前**解析，解析结果只用于该次请求，绝不落库、
//! 绝不回显；错误文案只出现**占位符名**，不出现密钥值。

use std::collections::HashMap;
use std::sync::Arc;

use crab_storage::SecretKeyMapper;

use crate::error::AppError;

/// 按名精确读取密钥值（`name → content`）。每次调用实时读取，改动即时生效。
///
/// **只查真正用到的名字**——不用 `list(limit)`：密钥多于该上限时，靠后的名字会被误报成
/// 「未登记」（假错误）。读库失败 → 明确报错，不静默降级成"没有这个密钥"。
///
/// 单独一层便于单测注入替身 mapper；看板桥接同样走这里（`commands/widget.rs` 再导出）。
pub(crate) async fn load_secret_map_with(
    mapper: &Arc<dyn SecretKeyMapper>,
    names: &[String],
) -> Result<HashMap<String, String>, AppError> {
    let mut secrets = HashMap::with_capacity(names.len());
    for name in names {
        match mapper.get_content_by_name(name).await {
            Ok(Some(content)) => {
                secrets.insert(name.clone(), content);
            }
            // 未登记：不放进 map，交给 resolve_secret_placeholders 给出「未登记」文案
            Ok(None) => {}
            Err(e) => return Err(AppError::Business(format!("读取密钥管理失败: {e}"))),
        }
    }
    Ok(secrets)
}

/// 解析字符串中的密钥占位符：`${name}`（name 限 ASCII 字母数字下划线）替换为密钥值。
///
/// - 未登记的名称 → 报错（不静默发送占位符原文，避免上游把占位符当凭证造成困惑）
/// - 名称为空或含其他字符的 `${...}` → 视为普通文本原样保留
/// - 只做单趟替换，密钥值中的 `${...}` 不再展开（防递归注入）
pub(crate) fn resolve_secret_placeholders(
    input: &str,
    secrets: &HashMap<String, String>,
) -> Result<String, AppError> {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find("${") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        if let Some((name, remain)) = take_placeholder_name(after) {
            match secrets.get(name) {
                Some(value) => out.push_str(value),
                None => {
                    return Err(AppError::Validation(format!(
                        "密钥占位符 ${{{name}}} 未在密钥管理中登记，请先在 设置-密钥管理 中添加"
                    )))
                }
            }
            rest = remain;
            continue;
        }
        // 非法占位符形态：原样输出 "${" 并继续扫描其余部分
        out.push_str("${");
        rest = after;
    }
    out.push_str(rest);
    Ok(out)
}

/// 从 `${` 之后的内容里取出一个合法占位符名：名称非空且仅字母数字下划线。
/// 返回 `(名称, 剩余串)`；形态非法（空名 / 含非法字符 / 无 `}`）→ None（由调用方按普通文本处理）。
/// 占位符名的字符集口径在此**单点定义**，解析与预扫描共用，避免两处规则漂移。
fn take_placeholder_name(rest: &str) -> Option<(&str, &str)> {
    let end = rest.find('}')?;
    let name = &rest[..end];
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return None;
    }
    Some((name, &rest[end + 1..]))
}

/// 预扫描：收集文本中出现的全部 `${name}` 占位符名（去重、保持出现顺序）。
/// 用于**按名精确查库**——避免 `list(limit)` 因条数截断把靠后的密钥误报成「未登记」。
pub(crate) fn collect_placeholder_names(input: &str, out: &mut Vec<String>) {
    let mut rest = input;
    while let Some(start) = rest.find("${") {
        let after = &rest[start + 2..];
        match take_placeholder_name(after) {
            Some((name, remain)) => {
                if !out.iter().any(|n| n == name) {
                    out.push(name.to_string());
                }
                rest = remain;
            }
            None => rest = after,
        }
    }
}

/// `token` 字段里的 `${` 形态收敛：**出现 `${` 时，每一处都必须是合法占位符**。
///
/// 与解析器「非法形态按字面量保留」的宽容策略不同——那个策略是给看板桥接的 url / 请求头 /
/// 请求体用的（正文里出现字面量 `${` 可能是模板文本，合法）；而 **token 字段里的字面量
/// `${...}` 永远是用户写错了**，若放行就会把字面量当密钥发给上游（静默错误）。
/// 本函数只服务于 token 字段（写入前校验 + 查询前解析），不放宽也不误伤明文 token。
///
/// 错误文案不回显 token 值（token 可能同时含真实密钥）。
pub(crate) fn ensure_placeholder_syntax(raw: &str) -> Result<(), String> {
    let mut rest = raw;
    while let Some(start) = rest.find("${") {
        let after = &rest[start + 2..];
        match take_placeholder_name(after) {
            Some((_, remain)) => rest = remain,
            None => {
                return Err(
                    "token 里的 ${...} 形态非法：占位符必须写成 ${密钥名}（密钥名只能包含字母、数字、下划线，且不能为空）；若确实需要字面量 ${ 请不要写进 token".to_string(),
                )
            }
        }
    }
    Ok(())
}

/// 把 `raw` 中的 `${name}` 占位符解析为密钥管理里的真实值（**token 字段专用**）。
///
/// - 不含 `${` → 原样返回（**明文 token 路径零额外查库、行为不变**）
/// - 出现 `${` 但形态非法（`${}` / `${a b}` / 未闭合）→ `Err`（见 [`ensure_placeholder_syntax`]）
/// - 引用的名称未登记 → `Err`（**点名占位符**、不含密钥值；绝不原样发出占位符字面量）
/// - 读库失败 → `Err`（不静默降级成"没有这个密钥"）
pub(crate) async fn resolve(
    secret_mapper: &Arc<dyn SecretKeyMapper>,
    raw: &str,
) -> Result<String, String> {
    ensure_placeholder_syntax(raw)?;
    if !raw.contains("${") {
        return Ok(raw.to_string());
    }
    let mut names: Vec<String> = Vec::new();
    collect_placeholder_names(raw, &mut names);
    let secrets = load_secret_map_with(secret_mapper, &names)
        .await
        .map_err(|e| match e {
            // 只取正文，避免把 "业务异常: " 前缀带进查询/工具错误文案
            AppError::Business(msg) | AppError::Validation(msg) => msg,
            other => other.to_string(),
        })?;
    match resolve_secret_placeholders(raw, &secrets) {
        Ok(value) => Ok(value),
        // 只取 Validation 正文，避免把 "参数校验失败: " 前缀带进工具/查询错误文案
        Err(AppError::Validation(msg)) => Err(msg),
        Err(other) => Err(other.to_string()),
    }
}

/// 占位符写前校验（创建/修改源时调用）：形态必须合法，且被引用的密钥必须已登记。
///
/// 复用 [`resolve`]（同一套语法、取密钥与错误文案），解析结果**立即丢弃**——只用于判断成败，
/// 不回显、不外传、不落库。设置页与工具路径共用这一条判定。
pub(crate) async fn ensure_registered(
    secret_mapper: &Arc<dyn SecretKeyMapper>,
    raw: &str,
) -> Result<(), String> {
    resolve(secret_mapper, raw).await.map(|_| ())
}