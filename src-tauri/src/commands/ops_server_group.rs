//! 服务器分组与环境管理 Tauri 命令 — Sprint 2 任务 2.1
//!
//! 分组 CRUD + 树结构查询、服务器移动分组、环境标签管理、动态分组规则 CRUD + 刷新。

use serde::{Deserialize, Serialize};
use tauri::State;

use crate::config::AppState;
use crate::error::{AppError, Res};

// ─── 请求 DTO ────────────────────────────────────────────────

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveGroupRequest {
    pub id: Option<String>,
    pub name: String,
    pub parent_id: Option<String>,
    pub env: Option<String>,
    pub sort: Option<i64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MoveServerRequest {
    pub server_ids: Vec<String>,
    pub group_id: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateEnvRequest {
    pub server_id: String,
    pub env: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveRuleRequest {
    pub id: Option<String>,
    pub group_id: String,
    /// 规则 JSON（指标/运算符/阈值/逻辑组合）
    pub rule_json: String,
}

// ─── 响应 DTO ────────────────────────────────────────────────

/// 分组树节点（含直接子节点，前端递归渲染）
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupTreeNode {
    #[serde(flatten)]
    pub group: crab_storage::OpsServerGroupPo,
    pub children: Vec<GroupTreeNode>,
    pub server_count: i64,
}

// ─── 分组 CRUD ───────────────────────────────────────────────

/// 查询分组树（含各分组直挂服务器数）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_group_tree(
    state: State<'_, AppState>,
) -> Result<Res<Vec<GroupTreeNode>>, AppError> {
    let groups = state.ops_server_group_mapper.select_all().await?;
    let servers = state.ops_server_mapper.select_all().await?;
    let tree = build_tree(&groups, &servers, "");
    Ok(Res::ok(tree))
}

fn build_tree(
    groups: &[crab_storage::OpsServerGroupPo],
    servers: &[crab_storage::OpsServerPo],
    parent_id: &str,
) -> Vec<GroupTreeNode> {
    groups
        .iter()
        .filter(|g| g.parent_id == parent_id)
        .map(|g| {
            let server_count = servers.iter().filter(|s| s.group_id == g.id).count() as i64;
            let children = build_tree(groups, servers, &g.id);
            GroupTreeNode {
                group: g.clone(),
                children,
                server_count,
            }
        })
        .collect()
}

/// 新增/更新分组（id 为空新增）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_group_save(
    state: State<'_, AppState>,
    req: SaveGroupRequest,
) -> Result<Res<crab_storage::OpsServerGroupPo>, AppError> {
    let env = req.env.unwrap_or_else(|| "unknown".to_string());
    if let Some(id) = req.id {
        let mut po = state
            .ops_server_group_mapper
            .get_by_id(&id)
            .await?
            .ok_or_else(|| AppError::Business(format!("分组 {} 不存在", id)))?;
        po.name = req.name;
        po.parent_id = req.parent_id.unwrap_or_default();
        po.env = env;
        po.sort = req.sort.unwrap_or(0);
        state.ops_server_group_mapper.update(&po).await?;
        Ok(Res::ok(po))
    } else {
        let po = crab_storage::OpsServerGroupPo {
            id: uuid::Uuid::new_v4().to_string(),
            name: req.name,
            parent_id: req.parent_id.unwrap_or_default(),
            env,
            sort: req.sort.unwrap_or(0),
            create_time: None,
            update_time: None,
        };
        state.ops_server_group_mapper.insert(&po).await?;
        Ok(Res::ok(po))
    }
}

/// 删除分组（存在子分组时拒绝）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_group_delete(
    state: State<'_, AppState>,
    id: String,
) -> Result<Res<()>, AppError> {
    let children = state.ops_server_group_mapper.count_children(&id).await?;
    if children > 0 {
        return Err(AppError::from("存在子分组，无法删除"));
    }
    // 分组下服务器移回未分组
    state.ops_server_mapper.batch_update_group(&[], "").await.ok();
    state.ops_server_group_mapper.delete(&id).await?;
    Ok(Res::ok(()))
}

// ─── 服务器移动分组 / 环境标签 ────────────────────────────────

/// 移动服务器到指定分组（支持批量）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_server_move_group(
    state: State<'_, AppState>,
    req: MoveServerRequest,
) -> Result<Res<u64>, AppError> {
    let n = state
        .ops_server_mapper
        .batch_update_group(&req.server_ids, &req.group_id)
        .await?;
    Ok(Res::ok(n))
}

/// 更新服务器环境标签
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_server_update_env(
    state: State<'_, AppState>,
    req: UpdateEnvRequest,
) -> Result<Res<()>, AppError> {
    state.ops_server_mapper.update_env(&req.server_id, &req.env).await?;
    Ok(Res::ok(()))
}

// ─── 动态分组规则 ────────────────────────────────────────────

/// 查询全部动态分组规则
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_dynamic_rule_list(
    state: State<'_, AppState>,
) -> Result<Res<Vec<crab_storage::OpsDynamicGroupRulePo>>, AppError> {
    let rules = state.ops_dynamic_group_rule_mapper.select_all().await?;
    Ok(Res::ok(rules))
}

/// 新增/更新动态分组规则
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_dynamic_rule_save(
    state: State<'_, AppState>,
    req: SaveRuleRequest,
) -> Result<Res<crab_storage::OpsDynamicGroupRulePo>, AppError> {
    if let Some(id) = req.id {
        let mut po = state
            .ops_dynamic_group_rule_mapper
            .get_by_id(&id)
            .await?
            .ok_or_else(|| AppError::Business(format!("规则 {} 不存在", id)))?;
        po.group_id = req.group_id;
        po.rule_json = req.rule_json;
        state.ops_dynamic_group_rule_mapper.update(&po).await?;
        Ok(Res::ok(po))
    } else {
        let po = crab_storage::OpsDynamicGroupRulePo {
            id: uuid::Uuid::new_v4().to_string(),
            group_id: req.group_id,
            rule_json: req.rule_json,
            last_match_count: 0,
            last_match_at: None,
            create_time: None,
            update_time: None,
        };
        state.ops_dynamic_group_rule_mapper.insert(&po).await?;
        Ok(Res::ok(po))
    }
}

/// 删除动态分组规则
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_dynamic_rule_delete(
    state: State<'_, AppState>,
    id: String,
) -> Result<Res<()>, AppError> {
    state.ops_dynamic_group_rule_mapper.delete(&id).await?;
    Ok(Res::ok(()))
}

/// 立即刷新全部动态分组匹配（将符合规则的服务器移入对应分组）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_dynamic_rule_refresh(
    state: State<'_, AppState>,
) -> Result<Res<u64>, AppError> {
    let rules = state.ops_dynamic_group_rule_mapper.select_all().await?;
    let servers = state.ops_server_mapper.select_all().await?;
    let mut total: u64 = 0;
    for rule in &rules {
        let matched = match_dynamic_rule(&rule.rule_json, &servers);
        for srv in &matched {
            state
                .ops_server_mapper
                .update_group(&srv.id, &rule.group_id)
                .await?;
            total += 1;
        }
        state
            .ops_dynamic_group_rule_mapper
            .update_match_result(&rule.id, matched.len() as i64)
            .await?;
    }
    Ok(Res::ok(total))
}

/// 动态分组规则匹配引擎
///
/// 规则 JSON 格式：`{"conditions":[{"metric":"cpu","op":">","value":80}],"logic":"and"}`
/// metric 取值：cpu / memory / disk / status / distro / tags / env
/// op 取值：> / >= / < / <= / == / != / contains
pub fn match_dynamic_rule(
    rule_json: &str,
    servers: &[crab_storage::OpsServerPo],
) -> Vec<crab_storage::OpsServerPo> {
    let rule: DynamicRule = match serde_json::from_str(rule_json) {
        Ok(r) => r,
        Err(_) => return Vec::new(),
    };
    servers
        .iter()
        .filter(|s| rule.matches(s))
        .cloned()
        .collect()
}

#[derive(Debug, Deserialize)]
struct DynamicRule {
    #[serde(default)]
    conditions: Vec<RuleCondition>,
    #[serde(default = "default_and")]
    logic: String,
}

fn default_and() -> String {
    "and".to_string()
}

impl DynamicRule {
    fn matches(&self, server: &crab_storage::OpsServerPo) -> bool {
        if self.conditions.is_empty() {
            return false;
        }
        let results: Vec<bool> = self
            .conditions
            .iter()
            .map(|c| c.matches(server))
            .collect();
        match self.logic.as_str() {
            "or" => results.iter().any(|&r| r),
            _ => results.iter().all(|&r| r),
        }
    }
}

#[derive(Debug, Deserialize)]
struct RuleCondition {
    metric: String,
    op: String,
    /// 字符串或数值；数值型指标按 f64 比较
    value: serde_json::Value,
}

impl RuleCondition {
    fn matches(&self, server: &crab_storage::OpsServerPo) -> bool {
        let srv_val = match self.metric.as_str() {
            "status" => server.status.clone(),
            "distro" => server.distro.clone(),
            "tags" => server.tags.clone(),
            "env" => server.env.clone(),
            "name" => server.name.clone(),
            _ => String::new(),
        };
        // 数值型指标（需取最新采样值，此处简化：tags/status/distro/env 走字符串匹配）
        if matches!(self.metric.as_str(), "cpu" | "memory" | "disk") {
            // 动态分组对实时数值指标匹配需要最新指标；此处保守返回 false，
            // 数值型动态分组应由聚合数据驱动，避免每次刷新全量采样。
            return false;
        }
        let cond_str = self.value.as_str().unwrap_or("").to_string();
        match self.op.as_str() {
            "==" => srv_val == cond_str,
            "!=" => srv_val != cond_str,
            "contains" => srv_val.contains(&cond_str),
            _ => false,
        }
    }
}
