//! quest 日志目录（chatLog / chatEvent）命名辅助
//!
//! 目录命名规则：`{yyyyMMdd_HHmmss}_{quest_id}`，时间戳前缀便于按时间排查问题。
//! 同一 quest 多次构建时复用已存在的目录（兼容旧的 `{quest_id}` 命名），
//! 避免每条消息生成一个新目录。

use std::path::{Path, PathBuf};

/// 解析 quest 的日志目录路径：优先复用已有目录，不存在时创建带时间戳前缀的新目录
///
/// - `category`：日志类别目录名（如 `chatLog`、`chatEvent`）
/// - 返回 `{data_dir}/{category}/{yyyyMMdd_HHmmss}_{quest_id}`（或复用目录）的完整路径
pub fn quest_log_dir(data_dir: &str, category: &str, quest_id: &str) -> PathBuf {
    let base_dir = Path::new(data_dir).join(category);
    if let Some(existing) = find_quest_log_dir_in(&base_dir, quest_id) {
        return existing;
    }
    let timestamp = chrono::Local::now().format("%Y%m%d_%H%M%S");
    base_dir.join(format!("{}_{}", timestamp, quest_id))
}

/// 仅查找 quest 已有的日志目录（不创建），用于删除等场景
pub fn find_quest_log_dir(data_dir: &str, category: &str, quest_id: &str) -> Option<PathBuf> {
    find_quest_log_dir_in(&Path::new(data_dir).join(category), quest_id)
}

/// 在 `base_dir` 下查找 quest 对应的日志目录：
/// 兼容 `{quest_id}`（旧命名）与 `{时间戳}_{quest_id}`（新命名）
fn find_quest_log_dir_in(base_dir: &Path, quest_id: &str) -> Option<PathBuf> {
    let suffix = format!("_{}", quest_id);
    let entries = std::fs::read_dir(base_dir).ok()?;
    let mut matched: Vec<PathBuf> = entries
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false))
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .map(|n| n == quest_id || n.ends_with(&suffix))
                .unwrap_or(false)
        })
        .collect();
    // 多个匹配时取目录名最大的（时间戳最新的）
    matched.sort();
    matched.pop()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creates_timestamped_dir_name() {
        let tmp = std::env::temp_dir().join(format!("quest_log_dir_test_new_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(tmp.join("chatLog")).unwrap();

        let dir = quest_log_dir(tmp.to_str().unwrap(), "chatLog", "abc123");
        let name = dir.file_name().unwrap().to_str().unwrap().to_string();
        assert!(name.ends_with("_abc123"), "目录名应以 quest_id 结尾: {}", name);
        let prefix = &name[..name.len() - "_abc123".len()];
        assert_eq!(prefix.len(), 15, "时间戳前缀应为 yyyyMMdd_HHmmss: {}", prefix);

        // 再次调用应复用同一目录，而不是生成新时间戳
        let dir2 = quest_log_dir(tmp.to_str().unwrap(), "chatLog", "abc123");
        // dir2 与 dir 可能不同秒创建，但 find 逻辑要求：先手动创建 dir 再调用
        std::fs::create_dir_all(&dir).unwrap();
        let dir3 = quest_log_dir(tmp.to_str().unwrap(), "chatLog", "abc123");
        assert_eq!(dir3, dir);

        let _ = dir2;
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn reuses_legacy_dir_name() {
        let tmp = std::env::temp_dir().join(format!("quest_log_dir_test_legacy_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let legacy = tmp.join("chatEvent").join("quest_1");
        std::fs::create_dir_all(&legacy).unwrap();

        let dir = quest_log_dir(tmp.to_str().unwrap(), "chatEvent", "quest_1");
        assert_eq!(dir, legacy);
        assert_eq!(
            find_quest_log_dir(tmp.to_str().unwrap(), "chatEvent", "quest_1"),
            Some(legacy)
        );
        assert_eq!(
            find_quest_log_dir(tmp.to_str().unwrap(), "chatEvent", "not_exist"),
            None
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
