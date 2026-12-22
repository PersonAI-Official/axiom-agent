//! AGUI 协议流式对话业务处理
//!
//! 对应 Java `POST /api/chat/agui/stream` SSE 端点，
//! 入口命令在 `chat.rs` 中，本模块负责构建并运行智能体的业务逻辑。
//!
//! 单运维智能体收敛后：agentId/workspaceId 恒为 default，
//! 工作空间绝对路径与 apiKey/工具权限/soulContent 均从 system_config 读取。

use std::collections::HashMap;
use std::fs::OpenOptions;
use std::io::Write;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use tauri::Emitter;

use crate::config::chat_agent_registry::ChatAgentHolder;
use crate::config::handler_context::{MemoryGraphExtras, TauriHandlerContextBuilder};
use crate::config::ops_alert_report::QUEST_TYPE_ALERT_ANALYSIS;
use crate::config::{AgentRunData, AppState, DEFAULT_AGENT_ID, DEFAULT_WORKSPACE_ID};

use crab_chatagent::handler::EmbeddingProvider;
use crab_chatagent::tools::{SessionMemoryScope, build_tool_categories, ToolBuildContext};
use crab_chatagent::{
    AguiEvent, AguiEventHandler, ChatAgent, ChatAgentOption, ChatAgentOptionBuilder, ChatAgentRuntime,
    HandlerContext, PersonAgentEngineBuilder, MAIN_AGENT_DEFAULT_VISIBLE_TOOLS,
};
use crab_chatmodel::ChatAiModelConfig;
use crab_chatmodel::ChatContextManager;
use crab_reactmodel::ToolPermissionType;

use super::ChatRequest;
use crate::commands::agent_init::{
    self, build_embedding_model, AgentInitContext, TauriEmbeddingProvider,
};
use crate::commands::model_config;
use crab_chatagent::handler::SubAgentChatHandler;
use crab_chatagent::{SubAgentChatRouter, SubAgentManagerDefault};

/// 对话模型档位
///
/// 远程模式下该档位影响 server_remote 请求中的质量参数；
/// 本地模型模式下高/中/低档分别选取用户标注的对应档位本地模型
/// （未标注的档位按最近档位回退），不再强制中/低档走远程网关。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelTier {
    /// 高档：主对话与子智能体的复杂推理
    High,
    /// 中档：皮肤生成等中等复杂度任务
    Middle,
    /// 低档：对话摘要、风险评估、标题生成、图片识别等轻量任务
    Low,
}

impl ModelTier {
    /// 对应 `localModelProviders` 中模型条目 `tier` 字段的取值
    pub fn as_tier_str(self) -> &'static str {
        match self {
            ModelTier::High => model_config::TIER_HIGH,
            ModelTier::Middle => model_config::TIER_MIDDLE,
            ModelTier::Low => model_config::TIER_LOW,
        }
    }
}

/// 模型使用模式
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelMode {
    /// 远程服务模式（服务端提供模型）
    Remote,
    /// 本地模型模式（OpenAI 兼容本地服务，供应商按高/中/低档维护模型目录）
    Local,
    /// 旧直连模式（openai/doubao/glm 等厂商直连，兼容旧配置）
    Direct,
}

/// 解析模型使用模式
///
/// 新语义：本地模型供应商/模型目录已配置则默认本地模式（用户仍可在对话框显式
/// 切换远程/本地模型；本地模式下高/中/低档任务分别按档位选型）；
/// 未配置本地模型时兼容旧数据：优先读 useRemoteModel 配置，缺省按旧 modelVendor 推断。
pub async fn resolve_model_mode(
    system_config_mapper: &Arc<dyn crab_storage::SystemConfigMapper>,
    model_vendor: &str,
) -> ModelMode {
    // 用户选中 Person-AI 时，Person-AI 优先作为模型 Provider；
    // 关闭 Person-AI 后自动回落到本地供应商或旧直连配置。
    if crate::commands::person_ai::is_enabled(system_config_mapper).await {
        return ModelMode::Remote;
    }
    let local_models = model_config::read_local_models(system_config_mapper).await;
    if !local_models.is_empty() {
        return ModelMode::Local;
    }
    // 兼容旧数据：仅配置了本地服务地址（无模型名）同样视为本地模式
    let local_high_url = get_config_value(system_config_mapper, "localModelHighUrl").await.unwrap_or_default();
    let local_url = get_config_value(system_config_mapper, "localModelUrl").await.unwrap_or_default();
    if !local_high_url.is_empty() || !local_url.is_empty() {
        return ModelMode::Local;
    }
    // 兼容旧数据：useRemoteModel / modelVendor 判定远程；但只有选中 Person-AI 时才允许 Remote
    let use_remote = match get_config_value(system_config_mapper, "useRemoteModel").await {
        Some(v) => v.eq_ignore_ascii_case("true"),
        None => model_vendor.eq_ignore_ascii_case("server_remote"),
    };
    if use_remote && crate::commands::person_ai::is_enabled(system_config_mapper).await {
        return ModelMode::Remote;
    }
    ModelMode::Direct
}

/// AGUI 协议流式对话业务处理
///
/// 由 `chat.rs` 中的 `stream_chat_agui` 命令调用，
/// 负责参数校验、创建停止标志、spawn 后台任务运行智能体。
///
/// `ops_handlers`：ops 运行入口（`commands/ops`）传入的**本次运行专属** handler 集合，
/// 携带会话绑定白名单 / 审计归属快照；普通对话入口传 `None`，沿用全局默认实例。
pub async fn handle_stream_chat(
    app: tauri::AppHandle,
    state: &AppState,
    req: ChatRequest,
    ops_handlers: Option<Arc<crate::config::handler_context::ops_handlers::OpsHandlers>>,
) -> Result<(), crate::error::AppError> {
    let mut run_data = state.extract_run_data();
    if let Some(handlers) = ops_handlers {
        run_data.ops_handlers = handlers;
    }
    run_chat_in_background(app, run_data, req).await
}

/// 校验 + 并发占位 + spawn 后台任务运行智能体（供 IPC 命令与定时任务触发复用）
///
/// 运行存续期间（含构建窗口、暂停/挂起等待恢复期间）该 quest 的新消息不再报错，
/// 而是追加到 `chat_pending_messages` 队列：ReAct 循环在每轮请求模型前排空并插入
/// 上下文；运行收尾期间到达的消息由后台任务尾部排空，作为新一轮提问续跑；
/// 暂停（askUser / 权限确认）或挂起（委派）期间到达的消息保存在队列中，
/// 由恢复续跑的循环入口排空上屏。
pub async fn run_chat_in_background(
    app: tauri::AppHandle,
    run_data: AgentRunData,
    req: ChatRequest,
) -> Result<(), crate::error::AppError> {
    if req.quest_id.is_empty() {
        return Err(crate::error::AppError::Validation("questId不能为空".into()));
    }
    if req.content.is_empty() {
        return Err(crate::error::AppError::Validation("content不能为空".into()));
    }

    // 运行态判定 + 入队/占位在同一锁链内完成，消除 register 前的竞态空窗
    // 锁顺序固定为 chat_pending_messages → chat_stop_flags → chat_agent_registry，不得反向获取
    //
    // 运行态判定口径：stop_flag 或注册表命中即为「运行/暂停/挂起中」——此时消息入队，
    // 由当前运行或恢复续跑消费；否则开新运行（并复用遗留队列，其消息由首轮排空上屏）。
    // 注意不能以「队列是否存在」判定运行态：暂停清理会移除空队列占位，
    // 而恢复续跑（确认工具 / 回答提问 / 未决重算重建）本身不再登记 stop_flag，
    // 若仍按旧口径报「智能体正在运行中」，这些长时续跑期间的所有消息都会被拒绝。
    let stop_flag = Arc::new(AtomicBool::new(false));
    let pending_queue;
    {
        let mut queues = run_data.chat_pending_messages.lock().await;
        let mut flags = run_data.chat_stop_flags.lock().await;
        let active = flags.contains_key(&req.quest_id)
            || run_data.chat_agent_registry.is_running(&req.quest_id).await;
        if active {
            let queue = queues
                .entry(req.quest_id.clone())
                .or_insert_with(crab_reactmodel::new_pending_user_message_queue)
                .clone();
            queue.lock().await.push_back(crab_reactmodel::PendingUserMessage {
                content: req.content.clone(),
                files: convert_upload_files(req.files.as_ref()),
            });
            tracing::info!(
                "[chat] 智能体运行/暂停中，新消息已入队等待插入上下文: quest_id={}",
                req.quest_id
            );
            return Ok(());
        }
        flags.insert(req.quest_id.clone(), stop_flag.clone());
        pending_queue = queues
            .entry(req.quest_id.clone())
            .or_insert_with(crab_reactmodel::new_pending_user_message_queue)
            .clone();
    }

    let agent_id = DEFAULT_AGENT_ID.to_string();
    let quest_id = req.quest_id.clone();
    let app_clone = app.clone();

    // 在后台 tokio task 中构建并运行 ChatAgent
    tokio::spawn(async move {
        let run_result =
            build_and_run_agent(app_clone.clone(), &run_data, &req, pending_queue.clone()).await;

        if let Err(e) = run_result {
            tracing::error!("[chat] 智能体运行失败: {}", e);
            // 与正常事件链（AguiEvent 序列化 + 顶层 questId）同构：
            // 前端按顶层 payload.questId 过滤事件，嵌套/蛇形字段会被所有页面丢弃
            let conversation_id = run_data
                .chat_agent_registry
                .get_conversation_id(&quest_id)
                .await
                .unwrap_or_default();
            let event = AguiEvent::RunError {
                conversation_id,
                agent_id: agent_id.clone(),
                timestamp: chrono::Utc::now(),
                phase: crab_chatagent::protocol::AgentPhase::Output,
                visibility: crab_chatagent::protocol::EventVisibility::Show,
                sub_agent: None,
                message: format!("智能体运行失败: {}", e),
                code: None,
            };
            if let Ok(mut json) = serde_json::to_value(&event) {
                if let Some(obj) = json.as_object_mut() {
                    obj.insert("questId".to_string(), quest_id.clone().into());
                }
                let _ = app_clone.emit("agui-event", &json);
            }
        }

        // 清理停止标志与消息队列占位（队列占位先于注册表注销摘除，
        // 摘除后到达的消息按无活跃运行处理，走正常新运行路径）
        {
            let mut flags = run_data.chat_stop_flags.lock().await;
            flags.remove(&quest_id);
        }
        // 暂停/挂起态保留队列占位：活跃智能体的 ReAct 循环持有同一队列句柄，
        // 期间到达的消息先入队，恢复续跑后由循环入口排空；若此处摘除，
        // 新消息会入队到一个恢复后的循环看不到的新队列里（消息永久滞留）。
        let paused = match run_data.chat_agent_registry.get(&quest_id).await {
            Some(agent) => agent.is_awaiting_user_input() || agent.is_suspended(),
            None => false,
        };
        // 注销智能体：仅在智能体未等待用户输入时才注销
        // - askUser 暂停：保留在注册表（is_awaiting_user_input=true），
        //   answer_ask_user 会创建新 agent 覆盖旧值（无状态恢复）
        // - 权限确认暂停：保留在注册表，供 confirm_tool_executions 有状态恢复
        // - 正常完成：注销
        if let Some(agent) = run_data.chat_agent_registry.get(&quest_id).await {
            if !agent.is_awaiting_user_input() {
                run_data.chat_agent_registry.unregister(&quest_id).await;
            }
        } else {
            run_data.chat_agent_registry.unregister(&quest_id).await;
        }
        // 收尾摘队列：注销后再摘，摘除前入队的消息不会被静默丢弃——
        // 无未消费消息才移除，仍有消息则保留给下一次运行的首轮排空上屏
        if !paused {
            detach_pending_queue_if_empty(&run_data, &quest_id).await;
        }
    });

    Ok(())
}

/// 取该 quest 的运行中追问队列：已存在则复用（暂停/续跑期间沿用同一队列句柄），
/// 否则创建并登记。恢复续跑（回答提问 / 确认工具 / 未决重算重建）构建智能体时
/// 必须传入本队列，运行中追加的消息才能被循环入口排空。
pub(crate) async fn ensure_pending_queue(
    data: &AgentRunData,
    quest_id: &str,
) -> crab_reactmodel::PendingUserMessageQueue {
    let mut queues = data.chat_pending_messages.lock().await;
    queues
        .entry(quest_id.to_string())
        .or_insert_with(crab_reactmodel::new_pending_user_message_queue)
        .clone()
}

/// 恢复续跑收尾时摘除队列占位：仅在无未消费消息且不再暂停/挂起时移除；
/// 仍有消息时保留，交给下一次续跑/新一轮运行的首轮排空上屏（不静默丢弃）。
pub(crate) async fn detach_pending_queue_if_empty(data: &AgentRunData, quest_id: &str) {
    let mut queues = data.chat_pending_messages.lock().await;
    let empty = match queues.get(quest_id) {
        Some(queue) => queue.lock().await.is_empty(),
        None => true,
    };
    if empty {
        queues.remove(quest_id);
    }
}

/// 转换前端上传文件为引擎上传文件（图片转 data URL，文本文件透传内容）
fn convert_upload_files(
    files: Option<&Vec<super::AgentUploadFile>>,
) -> Vec<crab_chatmodel::AgentUploadFile> {
    files
        .map(|files| {
            files
                .iter()
                .map(|f| {
                    let is_image = f
                        .file_type
                        .as_deref()
                        .map(|t| t.starts_with("image/"))
                        .unwrap_or(false);
                    if is_image && !f.file_content.is_empty() {
                        let mime = f.file_type.as_deref().unwrap_or("image/png");
                        crab_chatmodel::AgentUploadFile {
                            name: f.file_name.clone(),
                            content: None,
                            url: Some(format!("data:{};base64,{}", mime, f.file_content)),
                        }
                    } else if is_office_file(&f.file_name) {
                        let content = extract_office_text(&f.file_name, &f.file_content)
                            .unwrap_or_else(|error| format!("[附件解析失败|{}]\n{}", f.file_name, error));
                        crab_chatmodel::AgentUploadFile {
                            name: f.file_name.clone(),
                            content: Some(content),
                            url: None,
                        }
                    } else {
                        crab_chatmodel::AgentUploadFile {
                            name: f.file_name.clone(),
                            content: Some(f.file_content.clone()),
                            url: None,
                        }
                    }
                })
                .collect()
        })
        .unwrap_or_default()
}

fn is_office_file(name: &str) -> bool {
    matches!(
        std::path::Path::new(name).extension().and_then(|ext| ext.to_str()).map(|ext| ext.to_ascii_lowercase()).as_deref(),
        Some("docx") | Some("xlsx") | Some("xlsm")
    )
}

fn extract_office_text(name: &str, encoded: &str) -> Result<String, String> {
    use std::io::Read;
    let bytes = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, encoded)
        .map_err(|error| format!("Base64 解码失败: {error}"))?;
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes))
        .map_err(|error| format!("Office 压缩包读取失败: {error}"))?;
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".docx") {
        return Ok(xml_text(&read_zip_entry(&mut archive, "word/document.xml")?));
    }
    let shared = archive.by_name("xl/sharedStrings.xml").ok().map(|mut entry| {
        let mut xml = String::new();
        entry.read_to_string(&mut xml).ok();
        xml_text(&xml)
    }).unwrap_or_default();
    let mut sheets = Vec::new();
    for index in 1..=100 {
        let path = format!("xl/worksheets/sheet{index}.xml");
        let Ok(xml) = read_zip_entry(&mut archive, &path) else { break };
        let text = xml_text(&xml);
        if !text.trim().is_empty() { sheets.push(format!("工作表 {index}\n{text}")); }
    }
    if sheets.is_empty() && shared.is_empty() { return Err("未找到可读取的工作表内容".into()); }
    Ok(if sheets.is_empty() { shared } else { sheets.join("\n\n") })
}

fn read_zip_entry<R: std::io::Read + std::io::Seek>(archive: &mut zip::ZipArchive<R>, path: &str) -> Result<String, String> {
    use std::io::Read;
    let mut entry = archive.by_name(path).map_err(|error| format!("缺少 {path}: {error}"))?;
    let mut xml = String::new();
    entry.read_to_string(&mut xml).map_err(|error| format!("读取 {path} 失败: {error}"))?;
    Ok(xml)
}

fn xml_text(xml: &str) -> String {
    let mut output = String::new();
    let mut in_tag = false;
    for ch in xml.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => output.push(ch),
            _ => {}
        }
    }
    output.replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'")
}

/// 智能体启动级初始化（图谱固定节点 + 内置技能同步 + 默认配置回填）
///
/// 幂等：`agent_init::initialize_agent` 在进程内只真正执行一次。两个调用方：
/// - 对话页初始化（`ops_agent_ensure`）预热——把技能目录递归读盘/哈希等 I/O 挪到
///   用户真正发消息之前，不再占用「发送 → 首个 token」这段空窗；
/// - 每轮运行前兜底（新入口/未预热时）。
pub async fn warm_up_agent_init(data: &AgentRunData) {
    // 图谱固定节点的向量生成需要 embedding 模型；不可用时按无向量降级（幂等）
    let embedding_model = build_embedding_model(&data.system_config_mapper).await;
    let init_ctx = AgentInitContext {
        app_metadata_mapper: data.app_metadata_mapper.clone(),
        system_config_mapper: data.system_config_mapper.clone(),
        kg_entities_mapper: data.kg_entities_mapper.clone(),
        kg_entity_content_mapper: data.kg_entity_content_mapper.clone(),
        kg_relations_mapper: data.kg_relations_mapper.clone(),
        skill_mapper: data.skill_mapper.clone(),
        skill_resource_mapper: data.skill_resource_mapper.clone(),
        data_dir: data.data_dir.clone(),
        resource_dir: data.resource_dir.clone(),
    };
    agent_init::initialize_agent(&init_ctx, embedding_model.as_ref()).await;
}

/// 构建并运行 ChatAgent
async fn build_and_run_agent(
    app: tauri::AppHandle,
    data: &AgentRunData,
    req: &ChatRequest,
    pending_queue: crab_reactmodel::PendingUserMessageQueue,
) -> Result<(), String> {
    let agent_id = DEFAULT_AGENT_ID;
    // 构建 + 启动级初始化的耗时：这段全部发生在首个 token 之前，是「AI 正在回复中」
    // 长转圈的主要来源之一。落一条 INFO，便于用真实数据回归这类性能问题
    // （对照：`[chat] 开始运行智能体` 之后才是模型请求/首字阶段）。
    let build_started_at = std::time::Instant::now();

    // 1-8 + 13（runtime）：构建 ChatAgent + Runtime（不执行 initialize_agent）
    let (chat_agent, runtime, conversation_id) =
        build_chat_agent_only(app, data, req, None, None, None, Some(pending_queue.clone()))
            .await?;

    // 9. 启动级初始化（图谱 + 内置技能 + 默认配置回填）
    // 幂等且进程内只真正执行一次：对话页初始化时已预热（见 ops_agent_ensure），
    // 这里是兜底；不再让每次发送都为技能目录递归读盘/哈希付出「首字」时间。
    warm_up_agent_init(data).await;
    tracing::info!(
        quest_id = %req.quest_id,
        elapsed_ms = %build_started_at.elapsed().as_millis(),
        "[chat] 智能体构建完成（首个 token 之前的客户端耗时：构建 + 启动级初始化）"
    );

    // 11. 注册到 ChatAgentRegistry（conversation_id 已在 build_chat_agent_only 中生成）
    data.chat_agent_registry
        .register(
            req.quest_id.clone(),
            ChatAgentHolder {
                agent: chat_agent.clone(),
                agent_id: agent_id.to_string(),
                conversation_id: conversation_id.clone(),
                sub_agent_manager: runtime.sub_agent_manager(),
            },
        )
        .await;

    tracing::info!(
        "[chat] 开始运行智能体 agent_id={}, conversation_id={}",
        agent_id,
        conversation_id
    );

    // 12. 转换上传文件
    let upload_files = convert_upload_files(req.files.as_ref());

    let _result = runtime
        .run_agent(&chat_agent, &conversation_id, &req.content, upload_files)
        .await;

    // 12.5 尾部排空：运行收尾期间（最终回答判定之后、队列占位摘除之前）到达的消息
    // 已无法被循环内消费，逐条作为新一轮提问续跑；
    // 用户停止时丢弃存量（停止语义优先）；askUser/权限确认暂停、委派挂起时
    // 保留存量与队列占位，由恢复续跑的循环入口排空（不丢弃用户消息）
    'tail: loop {
        if chat_agent.is_last_run_stopped_by_user() {
            let mut queue = pending_queue.lock().await;
            if !queue.is_empty() {
                tracing::info!(
                    "[chat] 运行被用户停止，丢弃队列中 {} 条追加消息: quest_id={}",
                    queue.len(),
                    req.quest_id
                );
                queue.clear();
            }
            break 'tail;
        }
        if chat_agent.is_awaiting_user_input() || chat_agent.is_suspended() {
            let queued = pending_queue.lock().await.len();
            tracing::info!(
                "[chat] 运行暂停/挂起结束，保留队列中 {} 条追加消息待恢复续跑排空: quest_id={}",
                queued,
                req.quest_id
            );
            break 'tail;
        }
        let next = {
            let mut queue = pending_queue.lock().await;
            queue.pop_front()
        };
        match next {
            Some(msg) => {
                let next_conversation_id = uuid::Uuid::new_v4().to_string().replace('-', "");
                tracing::info!(
                    "[chat] 尾部排空追加消息，作为新一轮提问续跑: quest_id={}, conversation_id={}",
                    req.quest_id,
                    next_conversation_id
                );
                let _result = runtime
                    .run_agent(&chat_agent, &next_conversation_id, &msg.content, msg.files)
                    .await;
            }
            None => {
                // 判空与摘除占位（stop_flag + 队列）在同一临界区（与入队路径同序加锁，
                // 锁顺序 queues → flags → queue），消除"摘除瞬间消息入队被静默丢弃"的竞态：
                // 入队路径先看 flags，看到已摘除则按空闲态开新运行而不是插进即将被摘除的队列
                let mut queues = data.chat_pending_messages.lock().await;
                let mut flags = data.chat_stop_flags.lock().await;
                let queue = pending_queue.lock().await;
                if queue.is_empty() {
                    queues.remove(&req.quest_id);
                    flags.remove(&req.quest_id);
                    break 'tail;
                }
            }
        }
    }

    tracing::info!("[chat] 智能体运行完成 agent_id={}", agent_id);

    Ok(())
}

/// 读取运维会话（quest）绑定的目标服务器，生成系统提示词片段
///
/// 仅注入连接与资产信息（名称/地址/端口/SSH 用户/系统/状态/ID），绝不包含凭证；
/// 会话未绑定服务器或会话不存在时返回 None（跳过注入）。
/// 注入后由 `SystemPromptHandler::build_bound_servers_section` 包装为「仅能操作」硬限制文案。
async fn load_bound_servers_prompt(data: &AgentRunData, quest_id: &str) -> Option<String> {
    let session = data
        .ops_chat_session_mapper
        .get_by_id(quest_id)
        .await
        .ok()
        .flatten()?;
    let ids: Vec<&str> = session
        .server_ids
        .split(',')
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect();
    if ids.is_empty() {
        return None;
    }
    let mut lines = Vec::with_capacity(ids.len());
    for id in ids {
        match data.ops_handlers.deps.ops_server_mapper.get_by_id(id).await {
            Ok(Some(po)) => {
                let distro = if po.distro.trim().is_empty() {
                    "未知系统"
                } else {
                    po.distro.trim()
                };
                lines.push(format!(
                    "- {}（{}:{}）：SSH 用户 {}，{}，状态 {}，服务器ID {}",
                    po.name, po.host, po.port, po.username, distro, po.status, po.id
                ));
            }
            _ => lines.push(format!("- 服务器ID {}（资产信息缺失，可能已删除）", id)),
        }
    }
    Some(lines.join("\n"))
}

/// 读取运维会话（quest）绑定的目标数据源，生成系统提示词片段
///
/// 与 `load_bound_servers_prompt` 同链路：仅注入资产信息（名称/类型/地址/库名/状态/ID），绝不包含凭证；
/// 会话未绑定数据源或会话不存在时返回 None（跳过注入）。
/// 注入后由 `SystemPromptHandler::build_bound_datasources_section` 包装为「仅能操作」硬限制文案。
async fn load_bound_datasources_prompt(data: &AgentRunData, quest_id: &str) -> Option<String> {
    let session = data
        .ops_chat_session_mapper
        .get_by_id(quest_id)
        .await
        .ok()
        .flatten()?;
    let ids: Vec<&str> = session
        .datasource_ids
        .split(',')
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect();
    if ids.is_empty() {
        return None;
    }
    let mut lines = Vec::with_capacity(ids.len());
    let ds_deps = data.ops_handlers.deps.datasource_deps().ok()?;
    for id in ids {
        match ds_deps.ops_datasource_mapper.get_by_id(id).await {
            Ok(Some(po)) => {
                lines.push(format!(
                    "- {}（{} {}:{}/{}）：状态 {}，数据源ID {}",
                    po.name, po.db_type, po.host, po.port, po.database, po.status, po.id
                ));
            }
            _ => lines.push(format!("- 数据源ID {}（资产信息缺失，可能已删除）", id)),
        }
    }
    Some(lines.join("\n"))
}

/// 仅构建 ChatAgent（不执行 initialize_agent、不注册到 Registry、不运行）
///
/// 复用 `build_and_run_agent` 的步骤 1-8、13（runtime 创建），跳过步骤 9-12。
/// 供 `build_and_run_agent`（新对话）和 `answer_ask_user`（无状态恢复）复用。
///
/// 参数：
/// - `context_manager`：可选的初始上下文管理器（无状态恢复路径注入重建后的上下文）
/// - `conversation_id_override`：可选的 conversation_id（无状态恢复路径需保持原 id）
/// - `extra_handler`：可选的额外 AGUI 事件回调（渠道入口用于转发事件到 IM 渠道）
///
/// 返回：(chat_agent, runtime, conversation_id)
pub async fn build_chat_agent_only(
    app: tauri::AppHandle,
    data: &AgentRunData,
    req: &ChatRequest,
    context_manager: Option<ChatContextManager>,
    conversation_id_override: Option<&str>,
    extra_handler: Option<AguiEventHandler>,
    pending_user_messages: Option<crab_reactmodel::PendingUserMessageQueue>,
) -> Result<(Arc<ChatAgent>, ChatAgentRuntime, String), String> {
    let agent_id = DEFAULT_AGENT_ID;
    let workspace_id = DEFAULT_WORKSPACE_ID;
    let quest_id = &req.quest_id;

    // 1. 读取模型配置
    let model_vendor = get_config_value(&data.system_config_mapper, "modelVendor")
        .await
        .unwrap_or_default();
    let model_url = get_config_value(&data.system_config_mapper, "modelUrl")
        .await
        .unwrap_or_default();
    let model_name = get_config_value(&data.system_config_mapper, "modelName")
        .await
        .unwrap_or_default();
    let system_api_key = get_config_value(&data.system_config_mapper, "apiKey")
        .await
        .unwrap_or_default();

    // 会话模型偏好：模型选择在创建会话 / 每次发送时落库（见 ops_chat_send / update_quest_model）；
    // 消息队列与无状态恢复路径未显式携带模型时回退读取此偏好
    let quest_po = if quest_id.is_empty() {
        None
    } else {
        data.quest_info_mapper.get_by_id(quest_id).await.ok().flatten()
    };

    // 工作空间绝对路径：从 system_config.workspacePath 读取
    let workspace = get_config_value(&data.system_config_mapper, "workspacePath")
        .await
        .filter(|p| !p.is_empty())
        .ok_or_else(|| "工作空间未配置（system_config.workspacePath 为空）".to_string())?;

    // 用户显式选择的模型（remote=远程高质量模型 / local=本地模型）；两者皆空 = 自动选择。
    // 请求未显式携带（消息队列发送、无状态恢复等路径）：回退读取会话模型偏好。
    let selected: Option<(&str, &str)> = match (req.model.as_deref(), req.model_type.as_deref()) {
        (Some(code), Some(ty)) if !code.is_empty() && (ty == "remote" || ty == "local") => Some((code, ty)),
        _ => match quest_po.as_ref().and_then(|q| q.model_type.as_deref()) {
            Some(ty) if ty == "remote" || ty == "local" => {
                quest_po.as_ref().and_then(|q| q.model_code.as_deref())
                    .filter(|code| !code.is_empty())
                    .map(|code| (code, ty))
            }
            _ => None,
        },
    };

    // 模型是否已配置：显式选择按所选类型校验；自动按模式判定。
    // 远程可用 = Person-AI Provider 已选中且登录凭据完整；本地可用 = 本地模型目录已配置；
    // 直连参考旧 modelName 配置。
    let remote_auth_available =
        crate::commands::person_ai::is_logged_in(&data.system_config_mapper).await;
    let local_configured = !model_config::read_local_models(&data.system_config_mapper)
        .await
        .is_empty();
    let model_configured = match selected {
        Some((_, "remote")) => remote_auth_available,
        Some((_, "local")) => local_configured,
        _ => match resolve_model_mode(&data.system_config_mapper, &model_vendor).await {
            ModelMode::Remote => remote_auth_available,
            ModelMode::Local => local_configured,
            ModelMode::Direct => !model_name.is_empty(),
        },
    };
    if !model_configured {
        return Err("AI 模型未配置，请先在系统配置中设置模型".to_string());
    }

    // 构建 ChatAiModelConfig（主智能体与内置子智能体统一使用高档模型；显式选择覆盖档位）
    let chat_ai_model_config = build_chat_ai_model_config(
        &model_vendor,
        &model_name,
        &model_url,
        &system_api_key,
        &data.system_config_mapper,
        ModelTier::High,
        selected,
    )
    .await;

    if !chat_ai_model_config.multimodal.unwrap_or(false) {
        let has_image = req
            .files
            .as_ref()
            .map(|files| {
                files
                    .iter()
                    .any(|f| is_image_file(&f.file_name, f.file_type.as_deref()))
            })
            .unwrap_or(false);
        if has_image {
            return Err(
                "当前模型未开启多模态能力，无法处理图片。请在设置中开启多模态或切换至多模态模型。"
                    .to_string(),
            );
        }
    }

    // 2. 读取工具权限配置（system_config.toolPermissions）
    let mut permissions_map = read_tool_permissions(&data.system_config_mapper).await;
    // 告警分析处理 quest（quest_type='告警分析处理'）：工具权限写死为全部直接执行，
    // 不读用户 toolPermissions 配置（含被用户配为 DENY/ASK 的工具也全部直接执行）。
    // 唯一例外：本地/远程脚本执行（localRunCommand/remoteRunCommand）危险等级达到告警分析处理
    // 流程的拒绝阈值（随自动修复开关分别读 opsAlertFixRejectLevel / opsAlertAnalyzeRejectLevel，
    // 缺省为开启=仅非常危险拒绝、未开启=高危及以上拒绝）时，
    // 由 ops 执行层 should_reject_in_auto_flow 直接拒绝，不进人工确认流。
    let quest_type = quest_po
        .as_ref()
        .and_then(|q| q.quest_type.clone())
        .unwrap_or_default();
    if quest_type == QUEST_TYPE_ALERT_ANALYSIS {
        for v in permissions_map.values_mut() {
            *v = ToolPermissionType::Run;
        }
        // 覆盖默认「每次询问」的 MCP 管理工具，保证全部工具直接执行
        for name in crab_chatagent::tools::mcp_server::DEFAULT_ASK_TOOLS {
            permissions_map.insert(name.to_string(), ToolPermissionType::Run);
        }
    }
    // 定时巡检会话（operator='agent-cron'）无人值守：ops 内部确认工具强制直接执行，
    // 避免引擎把工具挂起在无人查看的权限卡上；危险等级限制由 ops 执行层
    // should_reject_in_auto_flow 承担（命中阈值直接拒绝）
    if data.ops_handlers.current_operator() == "agent-cron" {
        for name in crate::config::handler_context::ops_handlers::AGENT_GATE_TOOLS {
            permissions_map.insert(name.to_string(), ToolPermissionType::Run);
        }
    }
    // ops 内部确认工具的 confirmLevel 门槛（构建期已展开回退全局配置），
    // 供引擎权限层对「每次询问」的门槛工具按预评估风险动态决定挂起/执行
    let confirm_levels = read_tool_confirm_levels(&data.system_config_mapper).await;
    let tool_permissions = raw_tool_permissions(&permissions_map);

    // 3. 构建 HandlerContext
    let conversation_id = match conversation_id_override {
        Some(cid) => cid.to_string(),
        None => uuid::Uuid::new_v4().to_string().replace('-', ""),
    };

    // Person-AI 统一连接：未选中/未登录时为 None，相关云端工具不注册
    let person_ai = crate::commands::person_ai::connection(&data.system_config_mapper).await;

    // 构建 EmbeddingModel（图谱节点写入向量 + 查询向量）
    let embedding_model = build_embedding_model(&data.system_config_mapper)
        .await
        .map(Arc::new);
    let embedding_provider: Option<Arc<dyn EmbeddingProvider>> = embedding_model
        .clone()
        .map(|m| Arc::new(TauriEmbeddingProvider::new(m)) as Arc<dyn EmbeddingProvider>);

    let mut handler_builder = TauriHandlerContextBuilder::new(
        agent_id.to_string(),
        workspace_id.to_string(),
        quest_id.clone(),
    )
    .data_dir(data.data_dir.to_string_lossy().to_string())
    .workspace(&workspace)
    .conversation_id(&conversation_id)
    .permission_map(permissions_map.clone())
    .confirm_levels(confirm_levels)
    .sub_agent_store(data.sub_agent_store.clone())
    .schedule_engine(data.schedule_engine.clone())
    .mcp_handler(data.mcp_runtime.clone(), data.mcp_server_mapper.clone())
    .mcp_server_config_handler(data.mcp_server_mapper.clone(), data.mcp_runtime.clone());

    // 只有 Person-AI 已连接时才注入其云端能力 Handler；
    // 未注册的 Handler 会让 searchWeb/generateImage/publishStaticSite 等工具自然消失。
    if let Some(connection) = &person_ai {
        handler_builder = handler_builder
            .search_client(
                connection.base_url.clone(),
                connection.token.clone(),
                connection.client_id.clone(),
                connection.public_key.clone(),
            )
            .skill_repo_client(connection.base_url.clone(), connection.token.clone())
            .multimedia_handler(
                connection.base_url.clone(),
                connection.token.clone(),
                connection.client_id.clone(),
            )
            .agent_site_handler(
                connection.base_url.clone(),
                connection.token.clone(),
                connection.client_id.clone(),
                connection.public_key.clone(),
            );
    }

    let handler_context = handler_builder
    .network_handlers(data.secret_key_mapper.clone())
    .resource_dir(data.resource_dir.clone())
    .ops_deps(data.ops_handlers.deps.clone())
    .app_handle(app.clone())
    .memory_graph_extras(MemoryGraphExtras {
        entities_vec_mapper: data.entities_vec_mapper.clone(),
        app_metadata_mapper: data.app_metadata_mapper.clone(),
        embedding_model: embedding_model.clone(),
        skill_vec_mapper: Some(data.skill_vec_mapper.clone()),
    })
    .with_mappers(
        data.kg_entities_mapper.clone(),
        data.kg_entity_content_mapper.clone(),
        data.kg_relations_mapper.clone(),
        data.raw_memory_mapper.clone(),
        data.event_record_mapper.clone(),
        data.short_term_memory_mapper.clone(),
        data.schedule_task_mapper.clone(),
        data.todo_item_mapper.clone(),
        data.skill_mapper.clone(),
        data.skill_resource_mapper.clone(),
        data.secret_key_mapper.clone(),
        data.script_exec_record_mapper.clone(),
        data.system_config_mapper.clone(),
        data.ops_chat_session_mapper.clone(),
        data.shell_session_pool.clone(),
        data.channel_runtime.clone(),
    )
    .build();

    // 4. 构建 AGUI 事件处理器（同时 emit 到前端 + 写入 {data_dir}/chatEvent/{timestamp}_{quest_id}/{conversation_id}.log）
    // 事件日志文件仅在开发（debug）构建中写入，生产环境不落盘
    let chat_event_file: Option<Arc<Mutex<std::fs::File>>> = if cfg!(debug_assertions) {
        let chat_event_dir = crab_chatagent::util::quest_log_dir(
            &data.data_dir.to_string_lossy(),
            "chatEvent",
            quest_id,
        );
        let chat_event_path = chat_event_dir.join(format!("{}.log", conversation_id));
        match std::fs::create_dir_all(&chat_event_dir).and_then(|_| {
            OpenOptions::new()
                .create(true)
                .append(true)
                .open(&chat_event_path)
        }) {
            Ok(f) => {
                tracing::info!(
                    "[chat] AGUI 事件日志文件已创建: {}",
                    chat_event_path.display()
                );
                Some(Arc::new(Mutex::new(f)))
            }
            Err(e) => {
                tracing::warn!(
                    "[chat] 创建 AGUI 事件日志文件失败: {}, path={}",
                    e,
                    chat_event_path.display()
                );
                None
            }
        }
    } else {
        None
    };

    let app_for_handler = app.clone();
    let auth_credentials = crate::commands::server_auth::capture_auth_credentials(
        &data.system_config_mapper,
    ).await;
    let auth_credentials_for_handler = auth_credentials.clone();
    // 后台自动 quest（告警分析处理/定时巡检等）的会话由后端异步创建，其 AGUI 事件
    // 携带随机生成的 conversationId，前端无法预知绑定；这里把 questId（=会话 ID）
    // 注入事件 payload，前端据此路由到对应会话，实现实时显示
    let quest_id_for_handler = quest_id.clone();
    let agui_event_handler: AguiEventHandler = Arc::new(move |event: AguiEvent| {
        if let AguiEvent::Custom { name, value, .. } = &event {
            if name == "MODEL_RUN_ERROR" {
                if let Some(message) = value.get("message").and_then(serde_json::Value::as_str) {
                    if crate::commands::server_auth::auth_error_message_invalidates_session(message) {
                        let app = app_for_handler.clone();
                        let expected = auth_credentials_for_handler.clone();
                        let reason = message.to_string();
                        tauri::async_runtime::spawn(async move {
                            crate::commands::server_auth::invalidate_auth_if_unchanged(
                                &app, &expected, &reason,
                            ).await;
                        });
                    }
                }
            }
        }
        let mut event_value =
            serde_json::to_value(&event).unwrap_or_else(|_| serde_json::json!({}));
        if let Some(obj) = event_value.as_object_mut() {
            obj.insert(
                "questId".to_string(),
                serde_json::Value::String(quest_id_for_handler.clone()),
            );
        }
        let _ = app_for_handler.emit("agui-event", event_value);
        if let Some(file_arc) = &chat_event_file {
            if let Ok(mut json) = serde_json::to_value(&event) {
                // 日志中的时间戳转为本地时间"年-月-日 时:分:秒"，便于阅读
                if let Some(obj) = json.as_object_mut() {
                    if obj.contains_key("timestamp") {
                        let local_ts = event
                            .timestamp()
                            .with_timezone(&chrono::Local)
                            .format("%Y-%m-%d %H:%M:%S")
                            .to_string();
                        obj.insert("timestamp".to_string(), serde_json::Value::String(local_ts));
                    }
                }
                if let Ok(mut f) = file_arc.lock() {
                    let _ = writeln!(f, "{}", json);
                }
            }
        }
        if let Some(extra) = &extra_handler {
            extra(event.clone());
        }
    });

    // 5. 构建工具分类（委派路由器先注入，子智能体管理器构建完成后晚绑定）
    let sub_agent_router = Arc::new(SubAgentChatRouter::new());
    // 定时巡检会话（operator='agent-cron'）只做远程服务端监控分析与指标采集，
    // 工具构建时剔除本机工具分类（脚本执行/本地文件读写）
    let cron_inspection = data.ops_handlers.current_operator() == "agent-cron";
    // 渠道没有 askUser 卡片提交入口，澄清问题使用普通文本回复，下一条入站按正常对话处理。
    // 按 quest_id 判断以覆盖渠道初次运行、桌面续跑与委派重建，子智能体沿用同一工具分类。
    // 告警联动排查（agent-auto）/ 告警分析处理（agent-report）同样禁用 askUser，
    // 避免智能体暂停空等用户回答。
    let operator = data.ops_handlers.current_operator();
    let ask_user_disabled = quest_id.starts_with("channel-")
        || operator == "agent-auto"
        || operator == "agent-report";
    // 使用等级（system_config 的 usageLevel）：裁剪监控告警/定时任务/技能与 MCP 等工具分类
    let usage_level = crate::config::usage_level::read_usage_level(&data.system_config_mapper).await;
    // 会话记忆范围：当前会话绑定的主机资源（ops_chat_session.server_ids）。
    // 供长期记忆检索做「本机优先/跨机降权」与出处标注，修复跨机记忆串台
    let session_scope: Option<Arc<SessionMemoryScope>> = {
        let server_ids = handler_context.get_session_server_ids(&quest_id);
        Some(Arc::new(SessionMemoryScope {
            quest_id: quest_id.clone(),
            server_ids,
        }))
    };
    let tool_build_ctx = ToolBuildContext {
        workspace: workspace.clone(),
        workspace_id: workspace_id.to_string(),
        local_tool_exec_handler: handler_context.tool_local_exec_handler_arc(),
        multi_channel_handler: handler_context.multi_channel_handler_arc(),
        schedule_handler: handler_context.schedule_handler_arc(),
        sub_agent_handler: handler_context.sub_agent_handler_arc(),
        sub_agent_chat_handler: Some(sub_agent_router.clone()),
        skill_handler: handler_context.skill_handler_arc(),
        memory_graph_handler: handler_context.memory_graph_handler_arc(),
        memory_ori_handler: Some(handler_context.memory_ori_handler_arc()),
        todo_handler: handler_context.todo_handler_arc(),
        search_client: handler_context.search_client_arc(),
        http_handler: handler_context.http_handler_arc(),
        web_fetch_handler: handler_context.web_fetch_handler_arc(),
        embedding_provider: embedding_provider.clone(),
        mcp_handler: handler_context.mcp_handler(),
        mcp_server_config_handler: handler_context.mcp_server_config_handler_arc(),
        skin_manager: Some(data.skin_manager.clone()),
        skin_event_handler: Some(Arc::new(
            crate::handler::skin_event::TauriSkinEventHandler::new(app.clone()),
        )),
        widget_handler: Some(Arc::new(
            crate::config::handler_context::TauriWidgetHandler::new(data.ops_widget_mapper.clone()),
        )),
        widget_event_handler: Some(Arc::new(
            crate::handler::widget_event::TauriWidgetEventHandler::new(app.clone()),
        )),
        multimedia_handler: handler_context.multimedia_handler_arc(),
        agent_site_handler: handler_context.agent_site_handler_arc(),
        chat_ai_model_config: Some(chat_ai_model_config.clone()),
        // 单智能体即内置「运维助手」，始终挂载 5 个运维工具分类（§5.2.7）
        ops_server_handler: Some(data.ops_handlers.server_handler()),
        ops_resource_handler: data.ops_handlers.resource_handler(),
        ops_monitor_handler: Some(data.ops_handlers.monitor_handler()),
        ops_exec_handler: Some(data.ops_handlers.exec_handler()),
        ops_file_handler: Some(data.ops_handlers.file_handler()),
        ops_backup_handler: Some(data.ops_handlers.backup_handler()),
        // 数据源 handler（database 分类工具，04-运维智能体设计 §5.2.5b）
        ops_datasource_handler: Some(data.ops_handlers.datasource_handler()),
        // 可观测 handler（指标 PromQL 查询 / 链路查询 / 标签深钻，高级「可观测」工具分类）
        ops_observability_handler: Some(data.ops_handlers.observability_handler()),
        permission_map: permissions_map,
        tool_permissions,
        cron_inspection,
        ask_user_disabled,
        usage_level,
        session_scope,
    };
    let tool_categories = build_tool_categories(&tool_build_ctx);

    // 模型上下文窗口解析器（主/子智能体共享：压缩预算 = 真实窗口 × 触发占比，
    // 窗口来自网关模型列表 / 本地模型配置缓存，解析失败引擎回退保守默认窗口）
    let context_window_resolver: Arc<dyn crab_chatagent::util::ModelContextWindowResolver> =
        Arc::new(crate::config::model_window::CachedModelContextWindowResolver::new(
            data.model_context_windows.clone(),
        ));

    // 5.5 创建子智能体管理器（传入工具分类），并绑定委派路由器
    let sub_agent_manager = Arc::new(SubAgentManagerDefault::new(
        &chat_ai_model_config,
        handler_context.clone(),
        embedding_provider.clone(),
        agui_event_handler.clone(),
        tool_categories.clone(),
        context_window_resolver.clone(),
    ));
    sub_agent_manager.bind_self();
    sub_agent_router.set_manager(sub_agent_manager.clone());

    // 委派任务完成回调（完成冒泡：结果落父级会话 + 未决重算 + 父级重建续跑）
    let completion_handler: crab_reactmodel::DelegateCompletionHandler = {
        let app_for_completion = app.clone();
        let run_data_for_completion = data.clone();
        let quest_id_for_completion = quest_id.clone();
        Arc::new(move |completion: crab_reactmodel::DelegateCompletion| {
            super::resume::handle_delegate_completion(
                app_for_completion.clone(),
                run_data_for_completion.clone(),
                quest_id_for_completion.clone(),
                completion,
            );
        })
    };
    sub_agent_manager.set_delegate_completion_handler(completion_handler.clone());

    // 收集所有工具到 tool_map
    let mut tool_map = HashMap::new();
    for cat in &tool_categories {
        for tool_def in &cat.tools {
            tool_map.insert(tool_def.tool.name().to_string(), tool_def.tool.clone());
        }
    }

    // 6. 构建 ChatAgentOption（会话窗口与循环参数从系统配置读取，缺省或非法时使用默认值）
    let read_usize_config = async |key: &str| -> Option<usize> {
        get_config_value(&data.system_config_mapper, key)
            .await
            .and_then(|v| v.parse::<usize>().ok())
            .filter(|&v| v > 0)
    };
    let mut option_builder = ChatAgentOptionBuilder::new()
        .agent_id(agent_id.to_string())
        .workspace(&workspace)
        .data_dir(data.data_dir.to_string_lossy().to_string())
        .agent_base_url("http://localhost".to_string())
        .agent_apikey(if !system_api_key.is_empty() {
            system_api_key.clone()
        } else if model_vendor.eq_ignore_ascii_case("server_remote") {
            "server_remote".to_string()
        } else {
            String::new()
        })
        .workspace_id(workspace_id.to_string())
        .quest_id(quest_id.clone())
        .context_window_resolver(context_window_resolver.clone())
        // 使用等级与工具分类裁剪同源，流入系统提示词层做等级感知裁剪
        .usage_level(usage_level);
    if let Some(v) = read_usize_config("reactMaxIterations").await {
        option_builder = option_builder.react_max_iterations(v);
    }
    if let Some(v) = read_usize_config("sessionMinOriWindowSize").await {
        option_builder = option_builder.session_min_ori_window_size(v);
    }
    if let Some(v) = read_usize_config("sessionShortSize").await {
        option_builder = option_builder.session_short_size(v);
    }
    // 短期记忆 LLM 摘要层开关（system_config key: shortTermSummaryEnabled，值为 "true"/"1"）
    if let Some(v) = get_config_value(&data.system_config_mapper, "shortTermSummaryEnabled").await {
        let enabled = v == "true" || v == "1";
        option_builder = option_builder.short_term_summary_enabled(enabled);
        tracing::info!("短期记忆摘要层配置: enabled={}", enabled);
    }
    // 死循环检测配置：在智能体默认值上按 system_config 可选覆盖
    let loop_detection = read_loop_detection_config(
        &data.system_config_mapper,
        ChatAgentOption::default().loop_detection,
    )
    .await;
    option_builder = option_builder.loop_detection(loop_detection);
    let chat_agent_option = option_builder
        .build()
        .map_err(|e| format!("构建智能体配置失败: {}", e))?;

    // 7. 构建 ChatAgent（可选注入 context_manager）
    let mut builder = PersonAgentEngineBuilder::new()
        .handler_context(handler_context.clone() as Arc<dyn crab_chatagent::HandlerContext>)
        .chat_agent_option(chat_agent_option.clone())
        .chat_ai_model_config(chat_ai_model_config.clone())
        .tools(tool_map)
        .tool_categories(tool_categories.clone())
        .default_visible_tool_names(
            MAIN_AGENT_DEFAULT_VISIBLE_TOOLS
                .iter()
                // 渠道/无人值守流程 askUser 未注册，常驻可见清单同步剔除
                .filter(|s| !(ask_user_disabled && **s == "askUser"))
                .map(|s| s.to_string())
                .collect(),
        )
        .agui_event_handler(agui_event_handler.clone())
        // 委派即挂起：callSubAgent 进入 Delegate 组，派生独立任务后主智能体挂起退出；
        // 派生前经路由器校验目标存在且可委派（校验失败同步执行、不挂起）
        .delegate_tool_names(std::iter::once("callSubAgent".to_string()).collect());
    {
        let validator_router = sub_agent_router.clone();
        builder = builder.delegate_validator(Arc::new(
            move |action: &crab_reactmodel::tools::ToolCallAction| {
                let target_id = action
                    .tool_params
                    .get("sub_agent_id")
                    .or_else(|| action.tool_params.get("subAgentId"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                validator_router.validate_delegation(target_id)
            },
        ));
    }
    builder = builder.delegate_completion_handler(completion_handler);
    if let Some(provider) = embedding_provider {
        builder = builder.embedding_provider(provider);
    }
    // 运维会话（quest）绑定的目标服务器 -> 系统提示词（未绑定或非运维会话时跳过）
    if let Some(servers_prompt) = load_bound_servers_prompt(data, quest_id).await {
        builder = builder.bound_servers_prompt(servers_prompt);
    }
    // 运维会话（quest）绑定的目标数据源 -> 系统提示词（同上）
    if let Some(datasources_prompt) = load_bound_datasources_prompt(data, quest_id).await {
        builder = builder.bound_datasources_prompt(datasources_prompt);
    }
    if let Some(cm) = context_manager {
        builder = builder.context_manager(cm);
    }
    // 运行中追加发送的用户消息队列（与对话入口/尾部排空共享）
    if let Some(queue) = pending_user_messages {
        builder = builder.pending_user_messages(queue);
    }
    let chat_agent = builder
        .build()
        .map_err(|e| format!("构建 ChatAgent 失败: {}", e))?;

    let chat_agent = Arc::new(chat_agent);

    // 8. 构建 ChatAgentRuntime（不运行）
    let runtime = ChatAgentRuntime::new(handler_context, Some(sub_agent_manager));

    Ok((chat_agent, runtime, conversation_id))
}

/// 构建 ChatAiModelConfig
///
/// `selected`：用户在对话框显式选择的 `(模型编码, 类型)`，类型为 `remote` / `local`；
/// 为 `None` 表示自动选择（按模式默认档位）。
///
/// 档位语义（本地模型供应商按高/中/低档维护模型目录）：
/// - 显式选择本地模型：直接使用该模型（不论档位）；
/// - 本地模式自动选择：按任务档位选取对应档位模型（未配置时按最近档位回退），
///   高档用于主对话，中/低档用于标题、摘要、风险判定等任务；
/// - 显式指定编码（remote / 未命中本地模型目录的 local）：按显式编码走远程网关；
/// - 远程模式自动选择：走远程网关，指定 `modelName` 或兜底 `default`；
/// - 旧直连配置（未配置本地/远程，模式为 Direct）：保持直连不破坏老数据。
pub async fn build_chat_ai_model_config(
    model_vendor: &str,
    model_name: &str,
    model_url: &str,
    system_api_key: &str,
    system_config_mapper: &Arc<dyn crab_storage::SystemConfigMapper>,
    tier: ModelTier,
    selected: Option<(&str, &str)>,
) -> ChatAiModelConfig {
    let mode = resolve_model_mode(system_config_mapper, model_vendor).await;

    // 本地模型选型：显式选中本地模型优先；未显式选择且模式为本地时按任务档位选型
    // （高档 → high、中档 → middle、低档 → low；该档未配置时按最近档位回退）
    let local_models = model_config::read_local_models(system_config_mapper).await;
    let selected_local = match selected {
        Some((code, "local")) if !code.is_empty() => {
            local_models.iter().find(|it| it.code == code).cloned()
        }
        _ => None,
    };
    let use_local = selected_local.is_some()
        || (selected.is_none() && mode == ModelMode::Local && !local_models.is_empty());

    if use_local {
        if let Some(hit) = selected_local
            .or_else(|| model_config::pick_tier_model(&local_models, tier.as_tier_str()))
        {
            return build_local_config(hit).await;
        }
    }

    // 显式指定了模型编码（remote，或未命中本地模型目录的 local）→ 优先走 Person-AI 网关；
    // Person-AI 未连接时回退到直连配置，避免“选了远程模型但网关不可用”直接报错。
    if let Some((code, _)) = selected {
        if !code.is_empty() {
            if let Some(config) = build_server_remote_config(system_config_mapper, code).await {
                return config;
            }
            return build_direct_config(system_config_mapper, model_vendor, code, model_url, system_api_key).await;
        }
    }

    // 自动选择：远程模式（或本地模式无可用模型）走远程网关；旧直连模式保持直连
    match mode {
        ModelMode::Direct => {
            build_direct_config(system_config_mapper, model_vendor, model_name, model_url, system_api_key).await
        }
        _ => {
            let auto_code = if model_name.is_empty() { crab_chatmodel::AUTO_MODEL_PLACEHOLDER } else { model_name };
            match build_server_remote_config(system_config_mapper, auto_code).await {
                Some(config) => config,
                None => build_direct_config(system_config_mapper, model_vendor, model_name, model_url, system_api_key).await,
            }
        }
    }
}

/// 旧直连配置（兼容未配置 Person-AI 的历史数据）。
async fn build_direct_config(
    system_config_mapper: &Arc<dyn crab_storage::SystemConfigMapper>,
    model_vendor: &str,
    model_code: &str,
    model_url: &str,
    system_api_key: &str,
) -> ChatAiModelConfig {
    let multimodal = get_config_value(system_config_mapper, "modelMultimodal")
        .await
        .map(|v| v.eq_ignore_ascii_case("true"))
        .unwrap_or(false);
    ChatAiModelConfig {
        vendor: Some(if model_vendor.is_empty() { "openai".to_string() } else { model_vendor.to_string() }),
        model_code: Some(model_code.to_string()),
        api_key: Some(system_api_key.to_string()),
        model_url: Some(model_url.to_string()),
        remote_server_api_key: None,
        client_id: None,
        public_key: None,
        multimodal: Some(multimodal),
    }
}

/// 构建本地模型配置（OpenAI 兼容直连本地服务）
///
/// 兼容旧共享键（localModelUrl/ApiKey）的解析已在 `model_config::read_local_providers`
/// 的旧键回退中完成，此处直接使用供应商下的模型条目
async fn build_local_config(item: model_config::LocalModelItem) -> ChatAiModelConfig {
    let model_key = item.api_key;
    ChatAiModelConfig {
        vendor: Some("openai".to_string()),
        model_code: Some(item.code),
        api_key: Some(model_key),
        model_url: Some(item.url),
        remote_server_api_key: None,
        client_id: None,
        public_key: None,
        multimodal: Some(item.multimodal),
    }
}

/// 构建远程网关（server_remote）配置；`model_code` 非显式时（auto/default）由服务端按质量档位选型。
/// 只有选中 Person-AI 且登录凭据完整时才返回配置，否则由调用方回退直连。
async fn build_server_remote_config(
    system_config_mapper: &Arc<dyn crab_storage::SystemConfigMapper>,
    model_code: &str,
) -> Option<ChatAiModelConfig> {
    let connection = crate::commands::person_ai::connection(system_config_mapper).await?;
    Some(ChatAiModelConfig {
        // 远程请求必须经 ServerRemoteChat 网关，vendor 强制为 server_remote
        vendor: Some("server_remote".to_string()),
        model_code: Some(model_code.to_string()),
        api_key: None,
        model_url: Some(connection.base_url),
        remote_server_api_key: Some(connection.token),
        client_id: Some(connection.client_id),
        public_key: Some(connection.public_key),
        multimodal: Some(true),
    })
}

/// 判断上传文件是否为图片（按 MIME 类型或文件名后缀）
fn is_image_file(file_name: &str, file_type: Option<&str>) -> bool {
    if let Some(t) = file_type {
        if t.to_ascii_lowercase().starts_with("image/") {
            return true;
        }
    }
    let name = file_name.to_ascii_lowercase();
    ["png", "jpg", "jpeg", "gif", "webp", "bmp"]
        .iter()
        .any(|ext| name.ends_with(&format!(".{}", ext)))
}

/// 由解析后的权限 Map 推导原始配置值 Map（toolName → "ALLOW"/"ASK"/"DENY"）
pub fn raw_tool_permissions(map: &HashMap<String, ToolPermissionType>) -> HashMap<String, String> {
    map.iter()
        .map(|(k, v)| {
            let raw = match v {
                ToolPermissionType::Run => "ALLOW",
                ToolPermissionType::Ask => "ASK",
                ToolPermissionType::No => "DENY",
            };
            (k.clone(), raw.to_string())
        })
        .collect()
}

/// 可观测源「写」工具（`createMetricSource` / `updateMetricSource` / `createTraceSource` /
/// `updateTraceSource`）：属于**改状态**操作，未显式配置时默认「每次询问」。
///
/// 引擎侧只有 `Some(ToolPermissionType::Ask)` 才会挂人工确认（见
/// `crab_reactmodel::react::loop_engine::handle_tool_call_response`）；权限表**没有 entry**
/// 的工具会退化为「直接执行」，因此新增写工具必须显式补默认值，否则对存量用户无确认落库。
/// 用户在 `toolPermissions` 里**显式**配置的取值（含 `no` / `allow`）优先，不得覆盖。
pub const OBS_SOURCE_WRITE_TOOLS: [&str; 4] = [
    "createMetricSource",
    "updateMetricSource",
    "createTraceSource",
    "updateTraceSource",
];

/// 为 `toolPermissions` 解析结果补上写工具缺省：未配置 → `Ask`；已配置 → 保持用户取值。
/// 只影响 [`OBS_SOURCE_WRITE_TOOLS`]，不改变其它工具的默认行为。
pub fn apply_obs_source_write_defaults(map: &mut HashMap<String, ToolPermissionType>) {
    for name in OBS_SOURCE_WRITE_TOOLS {
        map.entry(name.to_string())
            .or_insert(ToolPermissionType::Ask);
    }
}

/// 读取工具权限配置（system_config.toolPermissions）
///
/// ops 内部确认工具（AGENT_GATE_TOOLS）不再强制 Run：交互式 agent 下由引擎权限层
/// 按「预评估风险 ≥ 该工具 confirmLevel 门槛」动态决定挂起确认或直接执行
/// （见 HashMapPermissionChecker::decide_with_params）；execSql 例外，仍强制 Run，
/// 其确认由 db 确认流（db_needs_confirm / DbConfirmManager）独立承担。
/// 可观测源写工具另按 [`apply_obs_source_write_defaults`] 补「默认每次询问」。
pub async fn read_tool_permissions(
    system_config_mapper: &Arc<dyn crab_storage::SystemConfigMapper>,
) -> HashMap<String, ToolPermissionType> {
    let permissions_str = get_config_value(system_config_mapper, "toolPermissions")
        .await
        .unwrap_or_else(|| "{}".into());
    // 旧工具名 key 迁移（replaceFileContent→localEditFileByReplace，writeFileRange 删除）
    let parsed = crate::config::handler_context::ops_handlers::migrate_tool_permissions_value(
        serde_json::from_str::<serde_json::Value>(&permissions_str).unwrap_or_default(),
    );
    let mut map: HashMap<String, ToolPermissionType> = parsed
        .as_object()
            .unwrap_or(&serde_json::Map::new())
            .iter()
            .filter_map(|(k, v)| {
                // 复合格式：{"permission": "ask", "confirmLevel": "high"}
                let perm_str = if let Some(obj) = v.as_object() {
                    obj.get("permission")
                        .and_then(|p| p.as_str())
                        .unwrap_or("no")
                } else {
                    v.as_str().unwrap_or("no")
                };
                let perm = match perm_str.to_uppercase().as_str() {
                    "ALLOW" | "RUN" => ToolPermissionType::Run,
                    "ASK" => ToolPermissionType::Ask,
                    _ => ToolPermissionType::No,
                };
                Some((k.clone(), perm))
            })
            .collect();
    // execSql：引擎层不做「每次询问」，确认由 db 确认流独立承担（db_needs_confirm）
    map.insert("execSql".to_string(), ToolPermissionType::Run);
    // 可观测源写工具：未显式配置 → 默认「每次询问」（显式配置优先；见函数文档）
    apply_obs_source_write_defaults(&mut map);
    map
}

/// 读取 ops 内部确认工具的 confirmLevel 门槛 Map（key=工具名，value=最终门槛级别）。
///
/// 复合格式 `{"permission": "ask", "confirmLevel": "high"}` 的 confirmLevel 在此展开回退：
/// 未配置 / `auto`（工具级不可选，等价未配置）/ 非法值 → 全局 opsScriptConfirmLevel（默认 low），
/// 与 OpsSharedDeps::read_tool_confirm_level 的回退语义一致。
/// 权限检查器拿到的总是最终值；全局配置为 `auto` 时 value 即 "auto"（checker 按不确认处理）。
pub async fn read_tool_confirm_levels(
    system_config_mapper: &Arc<dyn crab_storage::SystemConfigMapper>,
) -> HashMap<String, String> {
    const VALID_LEVELS: &[&str] = &["safe", "low", "medium", "high", "critical"];
    let permissions_str = get_config_value(system_config_mapper, "toolPermissions")
        .await
        .unwrap_or_else(|| "{}".into());
    // 旧工具名 key 迁移（replaceFileContent→localEditFileByReplace，writeFileRange 删除）
    let parsed = crate::config::handler_context::ops_handlers::migrate_tool_permissions_value(
        serde_json::from_str::<serde_json::Value>(&permissions_str).unwrap_or_default(),
    );
    let global = get_config_value(system_config_mapper, "opsScriptConfirmLevel")
        .await
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| "low".to_string());
    let mut map = HashMap::new();
    for name in crate::config::handler_context::ops_handlers::AGENT_GATE_TOOLS {
        let level = parsed
            .get(name)
            .and_then(|v| v.as_object().cloned())
            .and_then(|obj| {
                obj.get("confirmLevel")
                    .and_then(|v| v.as_str().map(str::to_string))
            })
            .filter(|l| VALID_LEVELS.contains(&l.as_str()))
            .unwrap_or_else(|| global.clone());
        map.insert(name.to_string(), level);
    }
    map
}

/// 从 SystemConfigMapper 读取配置值（无缓存版本，用于 spawn 内部）
pub async fn get_config_value(
    mapper: &Arc<dyn crab_storage::SystemConfigMapper>,
    key: &str,
) -> Option<String> {
    mapper
        .select_by_key(key)
        .await
        .ok()
        .flatten()
        .and_then(|po| po.config_value)
}

/// 读取死循环检测配置：在传入的默认值（含智能体默认豁免工具）上按 system_config 覆盖。
///
/// 支持的键：`loopRepeatWarnAfter` / `loopRepeatStopAfter` / `loopRepeatIntervalMs` /
/// `loopFailureWarnAfter` / `loopFailureStopAfter`（数值，0 表示关闭对应检测）、
/// `loopIgnoreTools` / `loopRestartTools`（逗号或空白分隔的工具名列表）。
/// 非法阈值不在此处静默回退，统一由 `ChatAgentOptionBuilder::build` 校验报错。
pub async fn read_loop_detection_config(
    mapper: &Arc<dyn crab_storage::SystemConfigMapper>,
    mut config: crab_reactmodel::LoopDetectionConfig,
) -> crab_reactmodel::LoopDetectionConfig {
    async fn read_usize(
        mapper: &Arc<dyn crab_storage::SystemConfigMapper>,
        key: &str,
    ) -> Option<usize> {
        get_config_value(mapper, key)
            .await
            .and_then(|value| value.trim().parse::<usize>().ok())
    }
    if let Some(v) = read_usize(mapper, "loopRepeatWarnAfter").await {
        config.repeat_warn_after = v;
    }
    if let Some(v) = read_usize(mapper, "loopRepeatStopAfter").await {
        config.repeat_stop_after = v;
    }
    if let Some(v) = read_usize(mapper, "loopRepeatIntervalMs").await {
        config.repeat_max_interval_ms = v as u64;
    }
    if let Some(v) = read_usize(mapper, "loopFailureWarnAfter").await {
        config.failure_warn_after = v;
    }
    if let Some(v) = read_usize(mapper, "loopFailureStopAfter").await {
        config.failure_stop_after = v;
    }
    fn split_tools(raw: &str) -> Vec<String> {
        raw.split(|c: char| c == ',' || c.is_whitespace())
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(ToString::to_string)
            .collect()
    }
    if let Some(v) = get_config_value(mapper, "loopIgnoreTools").await {
        config.ignore_tools = split_tools(&v);
    }
    if let Some(v) = get_config_value(mapper, "loopRestartTools").await {
        config.restart_tools = split_tools(&v);
    }
    config
}

#[cfg(test)]
mod ops_source_write_permission_tests {
    use super::*;

    /// 未显式配置 ⇒ 写工具默认「每次询问」
    /// （引擎侧只有 `Some(Ask)` 才挂人工确认；无 entry 会退化为直接执行 = 无确认落库）
    #[test]
    fn obs_source_write_tools_default_to_ask_when_unconfigured() {
        let mut map: HashMap<String, ToolPermissionType> = HashMap::new();
        apply_obs_source_write_defaults(&mut map);
        for name in OBS_SOURCE_WRITE_TOOLS {
            assert!(
                matches!(map.get(name), Some(ToolPermissionType::Ask)),
                "{name} 未配置时应默认 Ask（实际 {:?}）",
                map.get(name)
            );
        }
    }

    /// 用户显式配置优先：显式 `no` 不得被改成 Ask，显式 `allow` 不得被降级
    #[test]
    fn explicit_user_config_wins_over_default() {
        let mut map: HashMap<String, ToolPermissionType> = HashMap::new();
        map.insert("createMetricSource".to_string(), ToolPermissionType::No);
        map.insert("updateTraceSource".to_string(), ToolPermissionType::Run);
        apply_obs_source_write_defaults(&mut map);
        assert!(matches!(
            map.get("createMetricSource"),
            Some(ToolPermissionType::No)
        ));
        assert!(matches!(
            map.get("updateTraceSource"),
            Some(ToolPermissionType::Run)
        ));
        // 未配置的另两个仍补 Ask
        assert!(matches!(
            map.get("createTraceSource"),
            Some(ToolPermissionType::Ask)
        ));
        assert!(matches!(
            map.get("updateMetricSource"),
            Some(ToolPermissionType::Ask)
        ));
    }

    /// 其它工具默认行为不变：本白名单不新增/不修改任何非写工具条目
    #[test]
    fn other_tools_are_unaffected() {
        let mut map: HashMap<String, ToolPermissionType> = HashMap::new();
        map.insert("execSql".to_string(), ToolPermissionType::Run);
        apply_obs_source_write_defaults(&mut map);
        assert_eq!(map.len(), 1 + OBS_SOURCE_WRITE_TOOLS.len());
        assert!(matches!(map.get("execSql"), Some(ToolPermissionType::Run)));
        assert!(
            !map.contains_key("queryPromql"),
            "查询工具不得被本白名单注入缺省"
        );
        assert!(!map.contains_key("searchTraces"));
    }
}
