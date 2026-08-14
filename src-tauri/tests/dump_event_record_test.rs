//! 导出指定 quest 的 event_record 事件流为 JSONL，用于验证前端解析逻辑。
//!
//! 运行方式：
//! ```bash
//! cargo test -p axiom-agent-desktop --test dump_event_record_test -- --ignored --nocapture
//! ```
//!
//! 环境变量：
//! - `DUMP_QUEST_ID`   - quest ID（默认 529eea6c68c54693941405380145820c）
//! - `DUMP_DB_PATH`    - 数据库路径（默认 ../target/debug/data/axiom-agent.db）
//! - `DUMP_OUT`        - 输出文件（默认 ../data/chatEvent/dump-{quest_id}.jsonl）

use std::io::Write;

use crab_storage::{DbPool, EventRecordPo, StorageError};

fn quest_id() -> String {
    std::env::var("DUMP_QUEST_ID")
        .unwrap_or_else(|_| "529eea6c68c54693941405380145820c".to_string())
}

#[tokio::test]
#[ignore]
async fn test_dump_event_record() {
    let db_path = std::env::var("DUMP_DB_PATH")
        .unwrap_or_else(|_| "../target/debug/data/axiom-agent.db".to_string());
    let quest = quest_id();
    let out_path = std::env::var("DUMP_OUT")
        .unwrap_or_else(|_| format!("../data/chatEvent/dump-{}.jsonl", quest));

    let db = DbPool::open(std::path::Path::new(&db_path)).expect("打开数据库失败");

    let quest_for_query = quest.clone();
    let mut rows: Vec<EventRecordPo> = db
        .query(move |conn| {
            let mut stmt = conn.prepare(
                "SELECT id, event_type, agent_type, conversation_id, agent_phase, \
                 visibility, payload, sequence_no, quest_id, create_time \
                 FROM event_record WHERE quest_id = ? \
                 ORDER BY create_time ASC, sequence_no ASC",
            )?;
            let rows = stmt.query_map([quest_for_query], |row| {
                Ok(EventRecordPo {
                    id: row.get(0)?,
                    event_type: row.get(1)?,
                    agent_type: row.get(2)?,
                    conversation_id: row.get(3)?,
                    agent_phase: row.get(4)?,
                    visibility: row.get(5)?,
                    payload: row.get(6)?,
                    sequence_no: row.get(7)?,
                    quest_id: row.get(8)?,
                    create_time: row.get(9)?,
                })
            })?;
            rows.collect::<std::result::Result<Vec<_>, _>>()
                .map_err(StorageError::from)
        })
        .await
        .expect("查询失败");

    if let Some(parent) = std::path::Path::new(&out_path).parent() {
        std::fs::create_dir_all(parent).ok();
    }
    let mut f = std::fs::File::create(&out_path).expect("创建输出文件失败");

    rows.sort_by(|a, b| {
        a.create_time
            .cmp(&b.create_time)
            .then(a.sequence_no.cmp(&b.sequence_no))
    });

    let mut count = 0usize;
    for po in &rows {
        let line = serde_json::json!({
            "id": po.id,
            "eventType": po.event_type,
            "agentType": po.agent_type,
            "conversationId": po.conversation_id,
            "agentPhase": po.agent_phase,
            "visibility": po.visibility,
            "payload": po.payload,
            "sequenceNo": po.sequence_no,
            "createTime": po.create_time,
        });
        writeln!(f, "{}", line).unwrap();
        count += 1;
    }

    println!("[导出完成] {} 条事件 -> {}", count, out_path);

    let mut stats: std::collections::BTreeMap<String, usize> = Default::default();
    for po in &rows {
        *stats
            .entry(format!("{}/{}", po.agent_type, po.event_type))
            .or_default() += 1;
    }
    for (k, v) in stats {
        println!("  {} x{}", k, v);
    }
}
