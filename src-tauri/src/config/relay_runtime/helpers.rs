use crab_serverapi::relay::QuestMessageItem;

use crate::config::AgentRunData;

/// 确保 quest_info 记录存在（不存在则插入）
pub(crate) async fn ensure_quest_record(
    run_data: &AgentRunData,
    quest_id: &str,
    content: &str,
) {
    if let Ok(Some(_)) = run_data.quest_info_mapper.get_by_id(quest_id).await {
        return;
    }
    let now = chrono::Utc::now().format("%Y-%m-%d %H:%M:%S").to_string();
    let title: String = content.chars().take(30).collect();
    let po = crab_storage::QuestInfoPo {
        id: quest_id.to_string(),
        name: if title.is_empty() {
            "移动端任务".to_string()
        } else {
            title
        },
        create_time: Some(now),
    };
    let _ = run_data.quest_info_mapper.insert(&po).await;
}

/// 读取 quest 的聊天历史记录，按时间倒序返回（最新在前）
///
/// 参考 `get_chat_history_event` 接口：从 event_record 表查询 AGUI 事件，
/// 重放 RUN_STARTED（提取用户输入）与 TEXT_MESSAGE_*（提取助手回复），
/// 转换为扁平的 QuestMessageItem 列表（每项附带 seq，即事件行 rowid，供移动端去重与游标分页）。
///
/// 分页方式：
/// - `before` 存在（游标分页）：只取 rowid 更小的（更旧的）事件，不受新事件写入影响。
///   游标必须用 rowid 而非 sequence_no：sequence_no 由运行时共享计数器生成，
///   同一 quest 多轮续跑时会从 1 重置，在同一 quest_id 下重复，按它分页会误判取尽返回空页
/// - `before` 为空（兼容旧移动端页码分页）：按 page/limit 计算 offset
///
/// 返回 limit + 1 条以判断 hasMore，调用方 take(limit) 后检查 len > limit。
/// 子智能体事件一并返回，由移动端回放渲染子代理执行过程。
///
/// 取数方式：个别事件 payload 解析失败不占配额，内部以游标循环取数
/// 直到凑够条数或事件取尽，避免 hasMore 误判。
pub(crate) async fn load_quest_chat_messages(
    run_data: &AgentRunData,
    quest_id: &str,
    page: usize,
    limit: usize,
    before: Option<i64>,
) -> Vec<QuestMessageItem> {
    // 单次取数窗口：每轮对话约产生 5-10 个事件，按 5 倍放大
    let row_limit = ((page * limit + 1) as i64) * 5;
    // 游标分页无需偏移；页码分页 offset = (page - 1) * limit
    let mut offset = if before.is_some() {
        0
    } else if page > 0 {
        (page - 1) * limit
    } else {
        0
    };

    let mut items: Vec<QuestMessageItem> = Vec::new();
    // 内部游标循环取数：个别事件 payload 解析失败不占配额，
    // 循环直到凑够 limit + 1 条或事件取尽，避免 hasMore 误判
    let mut cursor = before;
    loop {
        let events = match cursor {
            Some(c) => {
                run_data
                    .event_record_mapper
                    .select_by_quest_id_before(quest_id, c, row_limit)
                    .await
            }
            None => {
                run_data
                    .event_record_mapper
                    .select_by_quest_id(quest_id, row_limit)
                    .await
            }
        };
        let events = match events {
            Ok(e) => e,
            Err(_) => break,
        };
        let fetched = events.len();

        for record in events {
            cursor = Some(record.sequence_no);

            let payload = match record.payload.as_ref() {
                Some(p) => p.clone(),
                None => continue,
            };
            let event: serde_json::Value = match serde_json::from_str(&payload) {
                Ok(v) => v,
                Err(_) => continue,
            };

            let event_type = event.get("type").and_then(|t| t.as_str()).unwrap_or("").to_string();

            // 跳过偏移量之前的记录
            if offset > 0 {
                offset -= 1;
                continue;
            }
            // 达到 limit + 1 数量后停止，多取一条用于判断 hasMore
            if items.len() >= limit + 1 {
                break;
            }

            items.push(QuestMessageItem {
                event_type,
                payload,
                seq: record.sequence_no,
            });
        }

        // 凑够判定条数，或本次取数不足窗口（事件已取尽）时结束
        if items.len() >= limit + 1 || (fetched as i64) < row_limit {
            break;
        }
    }

    // 反转为正序（最旧在前）
    items.reverse();
    items
}