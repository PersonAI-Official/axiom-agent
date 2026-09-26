//! 对话记录摘要维护
//!
//! 对应 Java: `LongMemoryManagerAgent.processBatchSummary` / `saveLongTermMemoryToGraph`
//!
//! 长期记忆维护子智能体触发时、ReAct 循环执行前调用：
//! 基于一批未摘要的原始对话记录生成抽象文本（description）与详细摘要（content），
//! 按 对话记录 -> 工作空间 -> 年 -> 月 -> 日 -> 摘要 结构写入记忆图谱，并将记录标记为已摘要。

use std::sync::Arc;

use chrono::{Datelike, Utc};
use tracing::{error, info};

use crab_chatmodel::builder::ChatModelInstance;
use crab_chatmodel::{ChatAiModel, ChatAiModelBuilder, ChatAiModelConfig, ChatContextManager, QualityType};

use crate::handler::memory::{GraphEdgeSaveDto, GraphNodeSaveDto, GraphNodeVo, GraphQueryDto};
use crate::handler::{HandlerContext, MemoryGraphHandler, OriChatRecordVo, WorkspaceInfoVo};
use crate::util::quest_log_dir::quest_log_dir;

const INCLUDE_RELATION_LABEL: &str = "包含";
const LONG_TERM_MEMORY_NODE_TYPE: &str = "LongTermMemory";
const DIALOGUE_RECORD_NODE_TYPE: &str = "DialogueRecord";
const DIALOGUE_WORKSPACE_NODE_TYPE: &str = "DialogueWorkspace";
const DIALOGUE_YEAR_NODE_TYPE: &str = "DialogueYear";
const DIALOGUE_MONTH_NODE_TYPE: &str = "DialogueMonth";
const DIALOGUE_DAY_NODE_TYPE: &str = "DialogueDay";
const DIALOGUE_SUMMARY_NODE_TYPE: &str = "DialogueSummary";
const ABSTRACTION_MAX_LENGTH: usize = 200;
const SUMMARY_MIN_LENGTH: usize = 500;
const SUMMARY_PAD_TARGET_LENGTH: usize = 520;

/// 单次维护链最多生成摘要的会话分组数
///
/// 摘要按会话（conversation）分批生成，避免跨会话记录揉进同一个摘要节点
/// 造成不同主机的档案混写（跨机串台）；超出上限的分组保留未摘要状态，
/// 由下一轮维护继续处理。
const MAX_SUMMARY_GROUPS_PER_RUN: usize = 6;

/// 基于一批对话记录生成抽象文本与详细摘要，并写入对话记录节点下的摘要图谱节点
///
/// 记录先按会话分组（同会话才有资格揉进同一个摘要节点），每组独立生成
/// 一个携带来源出处（quest_ids / server_ids）的摘要节点；
/// 返回本次新增的摘要节点 ID（用于后续近重复检测），未写入时返回空
pub async fn process_batch_summary(
    handler_context: &Arc<dyn HandlerContext>,
    chat_ai_model_config: &ChatAiModelConfig,
    agent_name: &str,
    records: &[OriChatRecordVo],
) -> Vec<String> {
    if records.is_empty() {
        return Vec::new();
    }
    let groups = group_records_by_conversation(records);
    let mut new_node_ids = Vec::new();
    for group in groups.into_iter().take(MAX_SUMMARY_GROUPS_PER_RUN) {
        if let Some(node_id) =
            process_single_conversation_group(handler_context, chat_ai_model_config, agent_name, &group).await
        {
            new_node_ids.push(node_id);
        }
    }
    new_node_ids
}

/// 按会话对原始记录分组（保持插入顺序）
///
/// 分组键优先取 conversation_id，缺失时回退 quest_id；两者皆缺的旧记录
/// 归入同一遗留组（不携带出处，检索时按通用记忆对待）。
fn group_records_by_conversation(records: &[OriChatRecordVo]) -> Vec<Vec<OriChatRecordVo>> {
    let mut ordered_keys: Vec<String> = Vec::new();
    let mut groups: std::collections::HashMap<String, Vec<OriChatRecordVo>> =
        std::collections::HashMap::new();
    for record in records {
        let key = if !record.conversation_id.is_empty() {
            format!("conv:{}", record.conversation_id)
        } else if let Some(quest_id) = record.quest_id.as_deref().filter(|q| !q.is_empty()) {
            format!("quest:{quest_id}")
        } else {
            "legacy".to_string()
        };
        if !groups.contains_key(&key) {
            ordered_keys.push(key.clone());
        }
        groups.entry(key).or_default().push(record.clone());
    }
    ordered_keys
        .into_iter()
        .map(|key| groups.remove(&key).unwrap_or_default())
        .collect()
}

/// 为单个会话分组的记录生成摘要节点（生成失败时返回 None，保留未摘要状态）
async fn process_single_conversation_group(
    handler_context: &Arc<dyn HandlerContext>,
    chat_ai_model_config: &ChatAiModelConfig,
    agent_name: &str,
    records: &[OriChatRecordVo],
) -> Option<String> {
    let conversation_text = records
        .iter()
        .map(|r| r.content.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let conversation_id = uuid::Uuid::new_v4().to_string().replace('-', "");
    let chat_log_dir = if cfg!(debug_assertions) {
        Some(
            quest_log_dir(handler_context.data_dir(), "chatLog", handler_context.quest_id())
                .to_string_lossy()
                .into_owned(),
        )
    } else {
        None
    };

    let abstraction_prompt = format!(
        "任务：生成长期记忆抽象内容。\n要求：\n1) 仅输出一段抽象文本，不要标题、不要序号、不要多段；\n2) 中文；\n3) 内容不超过200字；\n4) 尽量包含：主题、关键实体（人/事/物）、关键结论/约束。\n5) 强制执行指代消解（Coreference Resolution）：将代词（如\"他\"、\"她\"、\"那里\"、\"那个\"）替换为具体的实体名称（如\"Bob\"、\"星巴克\"）。\n6) 强制执行时间归一化（Temporal Normalization）：将相对时间（如\"明天\"、\"下周\"）转换为绝对的 ISO-8601 时间戳（如\"2025-11-20\"），参考对话记录中的时间戳进行转换。\n\n对话记录：\n{}",
        conversation_text
    );
    let summary_prompt = format!(
        "任务：生成长期记忆摘要。\n要求：\n1) 中文；\n2) 长度不少于500字，尽量不超过800字；\n3) 仅输出摘要正文，不要标题、不要序号；\n4) 保留关键事实、决策、约束、待办事项（如果有），避免无关细节。\n5) 强制执行指代消解（Coreference Resolution）：将代词替换为具体实体名称，确保摘要在脱离上下文时依然清晰。\n6) 强制执行时间归一化（Temporal Normalization）：将相对时间转换为 ISO-8601 绝对时间戳，参考对话记录中的时间戳进行转换。\n\n对话记录：\n{}",
        conversation_text
    );

    // 抽象与摘要互不依赖，并行生成以缩短维护链耗时
    let (abstraction_result, summary_result) = tokio::join!(
        send_middle_text(
            chat_ai_model_config,
            agent_name,
            "你是一个信息抽取助手。你的任务是生成用于检索的长期记忆抽象内容。",
            &abstraction_prompt,
            &conversation_id,
            chat_log_dir.as_deref(),
        ),
        send_middle_text(
            chat_ai_model_config,
            agent_name,
            "你是一个专业的对话摘要助手。你的任务是生成可读性强的长期记忆摘要。",
            &summary_prompt,
            &conversation_id,
            chat_log_dir.as_deref(),
        ),
    );

    let abstraction = match abstraction_result {
        Ok(text) => normalize_abstraction_content(&text),
        Err(e) => {
            error!("生成对话抽象文本失败: {}", e);
            return None;
        }
    };

    let summary = match summary_result {
        Ok(text) => normalize_summary_content(&text, records),
        Err(e) => {
            error!("生成对话摘要失败: {}", e);
            return None;
        }
    };

    let workspace_id = records
        .iter()
        .filter_map(|r| r.workspace_id.clone())
        .find(|id| !id.is_empty())
        .unwrap_or_else(|| handler_context.workspace_id().to_string());
    let workspace = resolve_workspace_info(handler_context, &workspace_id);

    // 来源出处：会话（quest）列表 + 由会话绑定解析出的主机资源列表。
    // 跨机串台治理的关键字段——检索侧据此做「本机优先/跨机降权」与出处标注
    let quest_ids: Vec<String> = distinct_non_empty(records.iter().filter_map(|r| r.quest_id.clone()));
    let server_ids = resolve_server_ids(handler_context, &quest_ids);

    let saved = save_summary_to_graph(
        handler_context.memory_graph_handler(),
        records,
        &summary,
        &abstraction,
        &workspace,
        quest_ids,
        server_ids,
    );

    match saved {
        Some(node_id) => {
            let record_ids: Vec<String> = records.iter().map(|r| r.id.clone()).collect();
            handler_context
                .memory_ori_handler()
                .update_summary_status(&record_ids);
            info!("成功生成并保存对话摘要，关联记录数: {}", record_ids.len());
            Some(node_id)
        }
        None => {
            error!("摘要写入图谱失败，保留记录为未摘要状态，等待下轮重试");
            None
        }
    }
}

/// 去重并剔除空串，保持首次出现顺序
fn distinct_non_empty<I>(values: I) -> Vec<String>
where
    I: Iterator<Item = String>,
{
    let mut result: Vec<String> = Vec::new();
    for value in values.filter(|v| !v.is_empty()) {
        if !result.contains(&value) {
            result.push(value);
        }
    }
    result
}

/// 依次解析各会话绑定的主机资源 ID（去重）；会话未绑定资源时返回空
fn resolve_server_ids(
    handler_context: &Arc<dyn HandlerContext>,
    quest_ids: &[String],
) -> Vec<String> {
    let mut server_ids: Vec<String> = Vec::new();
    for quest_id in quest_ids {
        for server_id in handler_context.get_session_server_ids(quest_id) {
            if !server_id.is_empty() && !server_ids.contains(&server_id) {
                server_ids.push(server_id);
            }
        }
    }
    server_ids
}

/// 使用 low 档模型生成文本（流式请求，SERVER_REMOTE 对话网关仅支持流式接口）
pub(crate) async fn send_middle_text(
    config: &ChatAiModelConfig,
    agent_name: &str,
    system: &str,
    prompt: &str,
    conversation_id: &str,
    chat_log_dir: Option<&str>,
) -> Result<String, String> {
    let mut context_manager = ChatContextManager::new();
    context_manager.add_user_message(prompt);

    let mut builder = ChatAiModelBuilder::new()
        .vendor(config.vendor.clone().unwrap_or_else(|| "openai".to_string()))
        .model_code(config.model_code.clone().unwrap_or_default())
        .system(system)
        .agent_name(agent_name)
        .quality(QualityType::Low)
        .context_manager(context_manager);
    if let Some(api_key) = &config.api_key {
        builder = builder.api_key(api_key);
    }
    if let Some(model_url) = &config.model_url {
        builder = builder.model_url(model_url);
    }
    if let Some(remote_key) = &config.remote_server_api_key {
        builder = builder.remote_server_api_key(remote_key);
    }
    if let Some(client_id) = &config.client_id {
        builder = builder.client_id(client_id);
    }
    if let Some(public_key) = &config.public_key {
        builder = builder.public_key(public_key);
    }
    if let Some(dir) = chat_log_dir {
        builder = builder.chat_log_dir(dir);
    }

    let instance = builder.build()?;
    let answer = match instance {
        ChatModelInstance::OpenAi(m) => m.send_to_ai_stream(conversation_id).await,
        ChatModelInstance::DeepSeek(m) => m.send_to_ai_stream(conversation_id).await,
        ChatModelInstance::Doubao(m) => m.send_to_ai_stream(conversation_id).await,
        ChatModelInstance::GLM(m) => m.send_to_ai_stream(conversation_id).await,
        ChatModelInstance::Kimi(m) => m.send_to_ai_stream(conversation_id).await,
        ChatModelInstance::MiniMax(m) => m.send_to_ai_stream(conversation_id).await,
        ChatModelInstance::Qwen(m) => m.send_to_ai_stream(conversation_id).await,
        ChatModelInstance::OpenRouter(m) => m.send_to_ai_stream(conversation_id).await,
        ChatModelInstance::ServerRemote(m) => m.send_to_ai_stream(conversation_id).await,
    }
    .map_err(|e| e.to_string())?;
    Ok(answer.text_content().to_string())
}

/// 将摘要内容写入图谱：挂载到 对话记录 -> 工作空间 -> 年 -> 月 -> 日 -> 摘要节点 之下
///
/// 摘要节点携带来源出处（quest_ids / server_ids），供检索层做资源隔离与出处标注。
/// 返回新增的摘要节点 ID；失败时返回 None，调用方不得将原始记录标记为已摘要
#[allow(clippy::too_many_arguments)]
fn save_summary_to_graph(
    graph: &dyn MemoryGraphHandler,
    records: &[OriChatRecordVo],
    summary: &str,
    abstraction: &str,
    workspace: &WorkspaceInfoVo,
    quest_ids: Vec<String>,
    server_ids: Vec<String>,
) -> Option<String> {
    if summary.trim().is_empty() {
        return None;
    }
    let dialogue_record_id = match ensure_dialogue_record_root(graph) {
        Some(id) => id,
        None => {
            error!("对话记录根节点不可用，跳过摘要写入图谱");
            return None;
        }
    };
    let workspace_node_id = ensure_workspace_node(graph, &dialogue_record_id, workspace);
    if workspace_node_id.is_empty() {
        error!("工作空间节点不可用，跳过摘要写入图谱");
        return None;
    }

    let first_time = records
        .iter()
        .map(|r| r.create_time)
        .min()
        .unwrap_or_else(Utc::now);
    let last_time = records
        .iter()
        .map(|r| r.create_time)
        .max()
        .unwrap_or_else(Utc::now);
    let local = first_time.with_timezone(&chrono::Local);
    let (year, month, day) = (local.year(), local.month(), local.day());

    let year_node_id = ensure_child_node(
        graph,
        &workspace_node_id,
        &format!("{}年", year),
        &format!("{}年", year),
        DIALOGUE_YEAR_NODE_TYPE,
    );
    let month_node_id = ensure_child_node(
        graph,
        &year_node_id,
        &format!("{:02}月", month),
        &format!("{:04}-{:02}", year, month),
        DIALOGUE_MONTH_NODE_TYPE,
    );
    let day_node_id = ensure_child_node(
        graph,
        &month_node_id,
        &format!("{:02}日", day),
        &format!("{:04}-{:02}-{:02}", year, month, day),
        DIALOGUE_DAY_NODE_TYPE,
    );

    let conversation_ids: Vec<String> = records
        .iter()
        .map(|r| r.conversation_id.clone())
        .filter(|cid| !cid.is_empty())
        .fold(Vec::new(), |mut acc, cid| {
            if !acc.contains(&cid) {
                acc.push(cid);
            }
            acc
        });
    let attributes = serde_json::json!({
        "conversationIds": conversation_ids,
        "firstRecordCreateTime": first_time.timestamp_millis(),
        "lastRecordCreateTime": last_time.timestamp_millis(),
        "day": format!("{:04}-{:02}-{:02}", year, month, day),
        "abstraction": abstraction,
        "year": year,
        "month": month,
        "workspaceId": workspace.id,
    });

    let record_ids: Vec<String> = records.iter().map(|r| r.id.clone()).collect();
    let node_id = graph.add_node(GraphNodeSaveDto {
        name: local.format("%Y-%m-%d %H:%M").to_string(),
        content: summary.to_string(),
        description: Some(abstraction.to_string()),
        attributes: Some(attributes.to_string()),
        parent_id: None,
        r#type: DIALOGUE_SUMMARY_NODE_TYPE.to_string(),
        source_ref: Some(crate::util::memory_text::build_raw_source_ref(&record_ids)),
        server_ids: Some(server_ids).filter(|v| !v.is_empty()),
        quest_ids: Some(quest_ids).filter(|v| !v.is_empty()),
    });
    if node_id.is_empty() {
        error!("摘要节点写入图谱失败");
        return None;
    }
    graph.add_edge(GraphEdgeSaveDto {
        source_id: day_node_id,
        target_id: node_id.clone(),
        relation_label: INCLUDE_RELATION_LABEL.to_string(),
    });
    Some(node_id)
}

/// 确保对话记录根节点存在（缺失时连同长期记忆根节点一起创建）
fn ensure_dialogue_record_root(graph: &dyn MemoryGraphHandler) -> Option<String> {
    let all_nodes = graph.query_nodes(&GraphQueryDto::default());
    if let Some(node) = all_nodes.iter().find(|n| n.r#type == DIALOGUE_RECORD_NODE_TYPE) {
        return Some(node.id.clone());
    }
    let long_term_memory_id = match all_nodes.iter().find(|n| n.r#type == LONG_TERM_MEMORY_NODE_TYPE) {
        Some(node) => node.id.clone(),
        None => graph.add_node(GraphNodeSaveDto {
            name: "长期记忆".to_string(),
            content: "长期记忆".to_string(),
            description: None,
            attributes: None,
            parent_id: None,
            r#type: LONG_TERM_MEMORY_NODE_TYPE.to_string(),
            source_ref: None,
            server_ids: None,
            quest_ids: None,
        }),
    };
    if long_term_memory_id.is_empty() {
        return None;
    }
    let dialogue_record_id = graph.add_node(GraphNodeSaveDto {
        name: "对话记录".to_string(),
        content: "对话记录".to_string(),
        description: None,
        attributes: None,
        parent_id: None,
        r#type: DIALOGUE_RECORD_NODE_TYPE.to_string(),
        source_ref: None,
        server_ids: None,
        quest_ids: None,
    });
    if dialogue_record_id.is_empty() {
        return None;
    }
    graph.add_edge(GraphEdgeSaveDto {
        source_id: long_term_memory_id,
        target_id: dialogue_record_id.clone(),
        relation_label: INCLUDE_RELATION_LABEL.to_string(),
    });
    Some(dialogue_record_id)
}

/// 解析工作空间信息：优先通过 HandlerContext 查询工作空间表，缺失时回退为基础信息
fn resolve_workspace_info(
    handler_context: &Arc<dyn HandlerContext>,
    workspace_id: &str,
) -> WorkspaceInfoVo {
    if !workspace_id.is_empty() {
        if let Some(info) = handler_context.get_workspace_info(workspace_id) {
            return info;
        }
    }
    let fallback_path = if handler_context.workspace_id() == workspace_id
        && !handler_context.workspace().is_empty()
    {
        Some(handler_context.workspace().to_string())
    } else {
        None
    };
    let fallback_name = fallback_path
        .as_deref()
        .and_then(|p| std::path::Path::new(p).file_name())
        .map(|n| n.to_string_lossy().to_string())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| {
            if workspace_id.is_empty() {
                "默认工作空间".to_string()
            } else {
                workspace_id.to_string()
            }
        });
    WorkspaceInfoVo {
        id: workspace_id.to_string(),
        name: fallback_name,
        absolute_path: fallback_path,
    }
}

/// 确保对话记录根节点下的工作空间节点存在（携带工作空间 ID、名称、路径），不存在则创建并挂「包含」边
fn ensure_workspace_node(
    graph: &dyn MemoryGraphHandler,
    parent_id: &str,
    workspace: &WorkspaceInfoVo,
) -> String {
    let children = graph.query_nodes(&GraphQueryDto {
        parent_id: Some(parent_id.to_string()),
        query: None,
        query_embedding: None,
        limit: Some(100),
        expand_neighbors: None,
        include_expired: None,
        as_of: None,
        server_ids: None,
    });
    if let Some(node) = children.iter().find(|n| {
        n.r#type == DIALOGUE_WORKSPACE_NODE_TYPE && workspace_node_matches(n, workspace)
    }) {
        return node.id.clone();
    }
    let attributes = serde_json::json!({
        "workspaceId": workspace.id,
        "workspaceName": workspace.name,
        "workspacePath": workspace.absolute_path,
    });
    let node_id = graph.add_node(GraphNodeSaveDto {
        name: workspace.name.clone(),
        content: workspace
            .absolute_path
            .clone()
            .unwrap_or_else(|| workspace.name.clone()),
        description: None,
        attributes: Some(attributes.to_string()),
        parent_id: None,
        r#type: DIALOGUE_WORKSPACE_NODE_TYPE.to_string(),
        source_ref: None,
        server_ids: None,
        quest_ids: None,
    });
    if node_id.is_empty() {
        return node_id;
    }
    graph.add_edge(GraphEdgeSaveDto {
        source_id: parent_id.to_string(),
        target_id: node_id.clone(),
        relation_label: INCLUDE_RELATION_LABEL.to_string(),
    });
    node_id
}

/// 判断图谱节点是否对应指定工作空间：路径已知时以内容（路径）为稳定标识（工作空间可能重命名导致名称漂移），
/// 路径未知时退化为名称匹配
fn workspace_node_matches(node: &GraphNodeVo, workspace: &WorkspaceInfoVo) -> bool {
    match &workspace.absolute_path {
        Some(path) => node.content == *path,
        None => node.name == workspace.name,
    }
}

/// 确保父节点下指定类型与名称的子节点存在，不存在则创建并挂「包含」边
fn ensure_child_node(
    graph: &dyn MemoryGraphHandler,
    parent_id: &str,
    name: &str,
    description: &str,
    node_type: &str,
) -> String {
    let children = graph.query_nodes(&GraphQueryDto {
        parent_id: Some(parent_id.to_string()),
        query: None,
        query_embedding: None,
        limit: Some(100),
        expand_neighbors: None,
        include_expired: None,
        as_of: None,
        server_ids: None,
    });
    if let Some(node) = children
        .iter()
        .find(|n| n.r#type == node_type && n.name == name)
    {
        return node.id.clone();
    }
    let node_id = graph.add_node(GraphNodeSaveDto {
        name: name.to_string(),
        content: description.to_string(),
        description: None,
        attributes: None,
        parent_id: None,
        r#type: node_type.to_string(),
        source_ref: None,
        server_ids: None,
        quest_ids: None,
    });
    if node_id.is_empty() {
        return node_id;
    }
    graph.add_edge(GraphEdgeSaveDto {
        source_id: parent_id.to_string(),
        target_id: node_id.clone(),
        relation_label: INCLUDE_RELATION_LABEL.to_string(),
    });
    node_id
}

/// 规范化抽象文本：去除换行、限制 200 字
fn normalize_abstraction_content(content: &str) -> String {
    content
        .trim()
        .replace(['\r', '\n'], "")
        .chars()
        .take(ABSTRACTION_MAX_LENGTH)
        .collect()
}

/// 规范化详细摘要：不足 500 字时补充对话原句节选
fn normalize_summary_content(content: &str, records: &[OriChatRecordVo]) -> String {
    let trimmed = content.trim();
    if trimmed.chars().count() >= SUMMARY_MIN_LENGTH {
        return trimmed.to_string();
    }
    let mut result = format!("{}\n\n补充信息（对话原句节选）:\n", trimmed);
    for record in records {
        if result.chars().count() >= SUMMARY_PAD_TARGET_LENGTH {
            break;
        }
        let text = record.content.trim();
        if text.is_empty() {
            continue;
        }
        let remain = SUMMARY_PAD_TARGET_LENGTH.saturating_sub(result.chars().count());
        let excerpt: String = text.chars().take(remain).collect();
        result.push_str(&excerpt);
        result.push('\n');
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use std::sync::Mutex;

    fn make_record(content: &str) -> OriChatRecordVo {
        OriChatRecordVo {
            id: uuid::Uuid::new_v4().to_string(),
            role: "user".to_string(),
            content: content.to_string(),
            agent_type: "main".to_string(),
            conversation_id: "cid".to_string(),
            is_summary: false,
            upload_file_list: Vec::new(),
            input_token: None,
            output_token: None,
            cached_input_token: None,
            create_time: Utc.with_ymd_and_hms(2026, 5, 22, 10, 0, 0).unwrap(),
            sequence_no: 1,
            workspace_id: Some("ws-1".to_string()),
            quest_id: None,
        }
    }

    #[derive(Default)]
    struct MockGraphHandler {
        nodes: Mutex<Vec<GraphNodeVo>>,
        edges: Mutex<Vec<(String, String)>>,
    }

    impl MemoryGraphHandler for MockGraphHandler {
        fn add_node(&self, node: GraphNodeSaveDto) -> String {
            let id = format!("node-{}", self.nodes.lock().unwrap().len() + 1);
            self.nodes.lock().unwrap().push(GraphNodeVo {
                id: id.clone(),
                name: node.name,
                content: node.content,
                parent_id: None,
                r#type: node.r#type,
                source_ref: node.source_ref,
                server_ids: node.server_ids.unwrap_or_default(),
                quest_ids: node.quest_ids.unwrap_or_default(),
                valid_from: None,
                valid_to: None,
            });
            id
        }

        fn update_node(&self, _id: &str, _dto: crate::handler::GraphNodeUpdateDto) -> bool {
            true
        }

        fn delete_node(&self, _id: &str) -> bool {
            true
        }

        fn get_node_by_id(&self, id: &str) -> Option<GraphNodeVo> {
            self.nodes.lock().unwrap().iter().find(|n| n.id == id).cloned()
        }

        fn query_nodes(&self, query: &GraphQueryDto) -> Vec<GraphNodeVo> {
            let nodes = self.nodes.lock().unwrap();
            match &query.parent_id {
                Some(parent_id) => {
                    let edges = self.edges.lock().unwrap();
                    nodes
                        .iter()
                        .filter(|n| {
                            edges
                                .iter()
                                .any(|(s, t)| s == parent_id && t == &n.id)
                        })
                        .cloned()
                        .collect()
                }
                None => nodes.clone(),
            }
        }

        fn add_edge(&self, edge: GraphEdgeSaveDto) -> String {
            self.edges
                .lock()
                .unwrap()
                .push((edge.source_id, edge.target_id));
            String::new()
        }

        fn delete_edge(&self, _id: &str) -> bool {
            true
        }
    }

    impl MockGraphHandler {
        fn parent_of(&self, node_id: &str) -> Option<String> {
            self.edges
                .lock()
                .unwrap()
                .iter()
                .find(|(_, t)| t == node_id)
                .map(|(s, _)| s.clone())
        }

        fn find_node(&self, node_type: &str, name: &str) -> Option<GraphNodeVo> {
            self.nodes
                .lock()
                .unwrap()
                .iter()
                .find(|n| n.r#type == node_type && n.name == name)
                .cloned()
        }

        fn node_count(&self) -> usize {
            self.nodes.lock().unwrap().len()
        }
    }

    fn make_workspace() -> WorkspaceInfoVo {
        WorkspaceInfoVo {
            id: "ws-1".to_string(),
            name: "工作空间A".to_string(),
            absolute_path: Some("/data/ws-a".to_string()),
        }
    }

    #[test]
    fn abstraction_strips_newlines_and_truncates() {
        let input = format!("第一段\n第二段\r\n{}", "长".repeat(300));
        let normalized = normalize_abstraction_content(&input);
        assert!(!normalized.contains('\n'));
        assert_eq!(normalized.chars().count(), ABSTRACTION_MAX_LENGTH);
    }

    #[test]
    fn summary_over_min_length_kept_as_is() {
        let input = "摘".repeat(600);
        let normalized = normalize_summary_content(&input, &[]);
        assert_eq!(normalized, input);
    }

    #[test]
    fn short_summary_padded_with_record_excerpts() {
        let records = vec![make_record(&"原".repeat(100))];
        let normalized = normalize_summary_content("简短摘要", &records);
        assert!(normalized.starts_with("简短摘要\n\n补充信息（对话原句节选）:\n"));
        assert!(normalized.chars().count() >= 100);
    }

    #[test]
    fn summary_graph_contains_workspace_level() {
        let graph = MockGraphHandler::default();
        let records = vec![make_record("对话内容")];
        save_summary_to_graph(&graph, &records, &"摘".repeat(600), "抽象文本", &make_workspace(), Vec::new(), Vec::new());

        let record_root = graph.find_node(DIALOGUE_RECORD_NODE_TYPE, "对话记录").unwrap();
        let workspace_node = graph
            .find_node(DIALOGUE_WORKSPACE_NODE_TYPE, "工作空间A")
            .unwrap();
        assert_eq!(workspace_node.content, "/data/ws-a");
        assert_eq!(
            graph.parent_of(&workspace_node.id).as_deref(),
            Some(record_root.id.as_str())
        );

        let year_node = graph
            .find_node(DIALOGUE_YEAR_NODE_TYPE, "2026年")
            .unwrap();
        assert_eq!(
            graph.parent_of(&year_node.id).as_deref(),
            Some(workspace_node.id.as_str())
        );
        let summary_node = graph
            .nodes
            .lock()
            .unwrap()
            .iter()
            .find(|n| n.r#type == DIALOGUE_SUMMARY_NODE_TYPE)
            .cloned()
            .unwrap();
        assert_eq!(
            summary_node.source_ref.as_deref(),
            Some(format!("raw:{}", records[0].id).as_str())
        );
        let day_node_id = graph.parent_of(&summary_node.id).unwrap();
        let month_node_id = graph.parent_of(&day_node_id).unwrap();
        assert_eq!(graph.parent_of(&month_node_id).as_deref(), Some(year_node.id.as_str()));
    }

    #[test]
    fn workspace_node_reused_on_repeat_save() {
        let graph = MockGraphHandler::default();
        let records = vec![make_record("对话内容")];
        save_summary_to_graph(&graph, &records, &"摘".repeat(600), "抽象文本", &make_workspace(), Vec::new(), Vec::new());
        let count_after_first = graph.node_count();
        save_summary_to_graph(&graph, &records, &"摘".repeat(600), "抽象文本", &make_workspace(), Vec::new(), Vec::new());
        assert_eq!(graph.node_count(), count_after_first + 1);
    }

    #[test]
    fn workspace_node_reused_after_workspace_rename() {
        let graph = MockGraphHandler::default();
        let records = vec![make_record("对话内容")];
        save_summary_to_graph(&graph, &records, &"摘".repeat(600), "抽象文本", &make_workspace(), Vec::new(), Vec::new());
        let count_after_first = graph.node_count();

        let renamed = WorkspaceInfoVo {
            name: "工作空间A-新名称".to_string(),
            ..make_workspace()
        };
        save_summary_to_graph(&graph, &records, &"摘".repeat(600), "抽象文本", &renamed, Vec::new(), Vec::new());

        assert_eq!(graph.node_count(), count_after_first + 1);
        let workspace_nodes = graph
            .nodes
            .lock()
            .unwrap()
            .iter()
            .filter(|n| n.r#type == DIALOGUE_WORKSPACE_NODE_TYPE)
            .count();
        assert_eq!(workspace_nodes, 1);
    }

    #[test]
    fn group_records_by_conversation_splits_by_conversation() {
        let mut a = make_record("会话A");
        a.conversation_id = "conv-a".to_string();
        let mut b = make_record("会话B");
        b.conversation_id = "conv-b".to_string();
        let mut no_conv = make_record("无会话ID");
        no_conv.conversation_id = String::new();
        no_conv.quest_id = Some("q-9".to_string());
        let legacy = {
            let mut r = make_record("遗留记录");
            r.conversation_id = String::new();
            r.quest_id = None;
            r
        };
        let groups = group_records_by_conversation(&[a.clone(), b, no_conv, a]);
        assert_eq!(groups.len(), 3, "按会话分组且保持首现顺序");
        assert_eq!(groups[0].len(), 2);
        assert_eq!(groups[1][0].conversation_id, "conv-b");
        assert_eq!(groups[2][0].quest_id.as_deref(), Some("q-9"));

        let legacy_groups = group_records_by_conversation(&[legacy]);
        assert_eq!(legacy_groups.len(), 1);
    }

    #[test]
    fn summary_node_carries_quest_and_server_scope() {
        let graph = MockGraphHandler::default();
        let records = vec![make_record("对话内容")];
        save_summary_to_graph(
            &graph,
            &records,
            &"摘".repeat(600),
            "抽象文本",
            &make_workspace(),
            vec!["q-1".to_string()],
            vec!["srv-1".to_string(), "srv-2".to_string()],
        );
        let node = graph
            .nodes
            .lock()
            .unwrap()
            .iter()
            .find(|n| n.r#type == DIALOGUE_SUMMARY_NODE_TYPE)
            .cloned()
            .unwrap();
        assert_eq!(node.quest_ids, vec!["q-1".to_string()]);
        assert_eq!(node.server_ids, vec!["srv-1".to_string(), "srv-2".to_string()]);
    }

    #[test]
    fn summary_node_without_scope_stays_none() {
        let graph = MockGraphHandler::default();
        let records = vec![make_record("对话内容")];
        save_summary_to_graph(
            &graph,
            &records,
            &"摘".repeat(600),
            "抽象文本",
            &make_workspace(),
            Vec::new(),
            Vec::new(),
        );
        let node = graph
            .nodes
            .lock()
            .unwrap()
            .iter()
            .find(|n| n.r#type == DIALOGUE_SUMMARY_NODE_TYPE)
            .cloned()
            .unwrap();
        assert!(node.quest_ids.is_empty());
        assert!(node.server_ids.is_empty());
    }
}
