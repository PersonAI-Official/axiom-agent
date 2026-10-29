#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::super::command_types::*;
    use super::super::console_utils::*;
    use super::super::exec_impl::TauriToolLocalExecHandler;
    use super::super::file_ops::*;
    use super::super::search_ops::*;
    use super::super::*;

    use crab_chatagent::handler::*;
    use crab_storage::*;

    fn temp_workspace(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("axiom-agent-{}-{}", tag, uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn slice_lines_is_1_based_inclusive() {
        let content = "a\nb\nc\nd";
        assert_eq!(slice_lines(content, 1, 1), "1 | a");
        assert_eq!(slice_lines(content, 1, 2), "1 | a\n2 | b");
        assert_eq!(slice_lines(content, 2, 3), "2 | b\n3 | c");
        assert_eq!(slice_lines(content, 4, 4), "4 | d");
    }

    #[test]
    fn slice_lines_out_of_range_does_not_panic() {
        let content = "a\nb";
        assert_eq!(slice_lines(content, 1, 99), "1 | a\n2 | b");
        assert_eq!(slice_lines(content, 100, 200), "");
        assert_eq!(slice_lines(content, 100, 10), "");
        assert_eq!(slice_lines(content, 2, 1), "");
    }

    #[test]
    fn glob_name_pattern_anchored() {
        assert!(matches_glob("*.rs", "main.rs"));
        assert!(matches_glob("*.rs", "src/main.rs"));
        assert!(!matches_glob("*.rs", "foo.rs.bak"));
        assert!(!matches_glob("*.rs", "main.py"));
        assert!(matches_glob("mod?.rs", "mod1.rs"));
        assert!(!matches_glob("mod?.rs", "mod12.rs"));
    }

    #[test]
    fn glob_path_pattern() {
        assert!(matches_glob("src/*.rs", "src/main.rs"));
        assert!(!matches_glob("src/*.rs", "src/sub/main.rs"));
        assert!(!matches_glob("src/*.rs", "other/main.rs"));
    }

    #[test]
    fn glob_double_star() {
        assert!(matches_glob("**/*.rs", "main.rs"));
        assert!(matches_glob("**/*.rs", "src/a/b/main.rs"));
        assert!(!matches_glob("**/*.rs", "src/a/b/main.py"));
        assert!(matches_glob("src/**/*.rs", "src/main.rs"));
        assert!(matches_glob("src/**/*.rs", "src/a/b.rs"));
        assert!(!matches_glob("src/**/*.rs", "other/b.rs"));
        assert!(matches_glob("**", "any/path.rs"));
        assert!(matches_glob("**/*", "any/path.rs"));
    }

    #[test]
    fn glob_recursive_matches_relative_paths() {
        let root = temp_workspace("glob");
        std::fs::create_dir_all(root.join("src/sub")).unwrap();
        std::fs::write(root.join("src/main.rs"), "").unwrap();
        std::fs::write(root.join("src/sub/lib.rs"), "").unwrap();
        std::fs::write(root.join("src/sub/lib.rs.bak"), "").unwrap();

        let mut results = Vec::new();
        glob_recursive(&root, &root, "**/*.rs", &mut results, 0);
        assert_eq!(results.len(), 2);

        let mut results = Vec::new();
        glob_recursive(&root, &root, "src/*.rs", &mut results, 0);
        assert_eq!(results.len(), 1);

        let mut results = Vec::new();
        glob_recursive(&root, &root, "*.rs", &mut results, 0);
        assert_eq!(results.len(), 2);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn grep_supports_regex_and_include_filter() {
        let root = temp_workspace("grep");
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("src/main.rs"), "fn main() {}\nlet value = 1;\n").unwrap();
        std::fs::write(root.join("src/readme.md"), "fn main() {}\n").unwrap();

        let options = GrepOptions {
            file_pattern: Some("*.rs".to_string()),
            ..Default::default()
        };
        let matcher = GrepMatcher::new(r"fn\s+main", &options);
        let mut results = Vec::new();
        grep_recursive(&root, &matcher, options.file_pattern.as_deref(), &mut results);
        assert_eq!(results.len(), 1);
        assert!(results[0].file_path.ends_with("main.rs"));
        assert_eq!(results[0].line_number, 1);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn grep_invalid_regex_falls_back_to_substring() {
        let root = temp_workspace("grep-fallback");
        std::fs::write(root.join("a.txt"), "a (b\n").unwrap();

        let matcher = GrepMatcher::new("a (b", &GrepOptions::default());
        let mut results = Vec::new();
        grep_recursive(&root, &matcher, None, &mut results);
        assert_eq!(results.len(), 1);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn grep_case_insensitive_option() {
        let root = temp_workspace("grep-ci");
        std::fs::write(root.join("a.txt"), "Hello World\n").unwrap();

        let options = GrepOptions {
            case_insensitive: true,
            ..Default::default()
        };
        let matcher = GrepMatcher::new("hello", &options);
        let mut results = Vec::new();
        grep_recursive(&root, &matcher, None, &mut results);
        assert_eq!(results.len(), 1);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn collect_files_skips_ignored_dirs() {
        let root = temp_workspace("collect");
        std::fs::create_dir_all(root.join("node_modules/dep")).unwrap();
        std::fs::create_dir_all(root.join(".git")).unwrap();
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("node_modules/dep/a.js"), "").unwrap();
        std::fs::write(root.join(".git/HEAD"), "").unwrap();
        std::fs::write(root.join("src/main.rs"), "").unwrap();

        let mut files = Vec::new();
        collect_files(&root, &mut files);
        assert_eq!(files.len(), 1);
        assert!(files[0].ends_with("main.rs"));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn stream_decoder_handles_split_multibyte_utf8() {
        let mut d = StreamDecoder::new();
        let bytes = "你好 world".as_bytes();
        // "你" 的 3 个字节拆到两个块
        assert_eq!(d.push(&bytes[..1]), "");
        assert_eq!(d.push(&bytes[1..3]), "你");
        assert_eq!(d.push(&bytes[3..]), "好 world");
        assert_eq!(d.finish(), "");
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn stream_decoder_falls_back_to_gbk() {
        let (gbk_bytes, _, _) = encoding_rs::GBK.encode("中文输出");
        let mut d = StreamDecoder::new();
        assert_eq!(d.push(&gbk_bytes), "中文输出");
        assert_eq!(d.finish(), "");
    }

    #[test]
    fn spawn_output_reader_reports_chunks_and_fills_sink() {
        let chunks: Arc<std::sync::Mutex<Vec<(String, String)>>> = Arc::new(std::sync::Mutex::new(Vec::new()));
        let chunks_clone = chunks.clone();
        let cb: crab_chatmodel::ToolOutputEmitter = Arc::new(move |delta, stream_type| {
            chunks_clone
                .lock()
                .unwrap()
                .push((delta.to_string(), stream_type.to_string()));
        });

        let sink = Arc::new(std::sync::Mutex::new(String::new()));
        let data = "line1\nline2\n".as_bytes();
        let handle = spawn_output_reader(data, "stdout", sink.clone(), Some(cb));
        handle.join().unwrap();

        let full = sink.lock().unwrap().clone();
        assert_eq!(full, "line1\nline2\n");
        let chunks = chunks.lock().unwrap();
        assert!(!chunks.is_empty());
        assert!(chunks.iter().all(|(_, st)| st == "stdout"));
        assert_eq!(
            chunks.iter().map(|(d, _)| d.as_str()).collect::<String>(),
            full
        );
    }

    // ─── 命令后台执行 ─────────────────────────────────────────

    struct NoopSecretKeyMapper;

    #[async_trait::async_trait]
    impl SecretKeyMapper for NoopSecretKeyMapper {
        async fn get_content_by_name(&self, _name: &str) -> Result<Option<String>> {
            Ok(None)
        }
        async fn list(&self, _limit: i64) -> Result<Vec<SecretKeyPo>> {
            Ok(vec![])
        }
        async fn insert(&self, _po: &SecretKeyPo) -> Result<()> {
            Ok(())
        }
        async fn update(&self, _po: &SecretKeyPo) -> Result<()> {
            Ok(())
        }
        async fn delete(&self, _id: &str) -> Result<()> {
            Ok(())
        }
        async fn delete_by_name(&self, _name: &str) -> Result<()> {
            Ok(())
        }
    }

    struct NoopScriptExecRecordMapper;

    #[async_trait::async_trait]
    impl ScriptExecRecordMapper for NoopScriptExecRecordMapper {
        async fn insert(&self, _po: &ScriptExecRecordPo) -> Result<()> {
            Ok(())
        }
        async fn update_terminal(
            &self,
            _id: &str,
            _exec_status: &str,
            _error_content: &str,
            _cancel_reason: &str,
        ) -> Result<()> {
            Ok(())
        }
        async fn list_by_quest(
            &self,
            _quest_id: &str,
        ) -> Result<Vec<ScriptExecRecordPo>> {
            Ok(vec![])
        }
    }

    fn test_handler(workspace: &std::path::Path, foreground_timeout: std::time::Duration) -> TauriToolLocalExecHandler {
        use crate::config::shell_session_pool::ShellSessionPool;
        TauriToolLocalExecHandler {
            quest_id: "test-quest".to_string(),
            workspace: workspace.to_string_lossy().to_string(),
            secret_key_mapper: Arc::new(NoopSecretKeyMapper),
            script_exec_record_mapper: Arc::new(NoopScriptExecRecordMapper),
            shell_session_pool: Arc::new(ShellSessionPool::new()),
            executions: Arc::new(std::sync::Mutex::new(std::collections::HashMap::new())),
            foreground_timeout,
            resource_dir: None,
            ops_deps: None,
        }
    }

    /// 长时间运行的命令：Windows 用 ping 约 30 秒，其他平台用 sleep
    #[cfg(target_os = "windows")]
    const LONG_RUNNING_CMD: &str = "ping -n 30 127.0.0.1 >nul";
    #[cfg(not(target_os = "windows"))]
    const LONG_RUNNING_CMD: &str = "sleep 30";

    #[tokio::test]
    async fn unknown_execution_ids_are_tool_failures_with_empty_registry() {
        use crab_chatagent::tools::local::{GetCurrentConsoleOutputTool, WaitCurrentCommandTool};
        use crab_chatmodel::FunctionTool;

        let root = temp_workspace("cmd-missing");
        let handler = Arc::new(test_handler(&root, std::time::Duration::from_secs(30)));
        let query = GetCurrentConsoleOutputTool::new(handler.clone());
        let wait = WaitCurrentCommandTool::new(handler.clone());
        for id in ["y", "z", "check", "53b1c02d-f79a-469b-81d0-2b31e38edf4f"] {
            for tool in [&query as &dyn FunctionTool, &wait as &dyn FunctionTool] {
                let result = tool.execute(serde_json::json!({"executorId": id})).await;
                assert!(!result.success, "{} 不应将未知 ID 标为成功", tool.name());
                assert!(result.result.contains("当前没有任何命令执行记录"));
                assert!(result.result.contains(id));
                assert!(result.result.contains("不要猜测或遍历"));
            }
        }
        assert!(handler.executions.lock().unwrap().is_empty());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn run_command_quick_finish_returns_output_and_not_registered() {
        let root = temp_workspace("cmd-quick");
        let handler = test_handler(&root, std::time::Duration::from_secs(30));

        let out = handler.run_command_streaming("echo hello", Some(root.to_str().unwrap()), None, false, None);
        assert!(out.contains("hello"), "unexpected output: {}", out);
        assert!(handler.executions.lock().unwrap().is_empty());
        assert!(handler
            .get_current_console_output("nonexistent")
            .unwrap_err()
            .contains("没有任何命令执行记录"));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn run_command_long_running_goes_background_then_query_and_stop() {
        let root = temp_workspace("cmd-bg");
        let handler = test_handler(&root, std::time::Duration::from_secs(1));

        let out = handler.run_command_streaming(LONG_RUNNING_CMD, Some(root.to_str().unwrap()), None, false, None);
        assert!(out.contains("已转入后台继续执行"), "unexpected output: {}", out);
        let execution_id = out
            .lines()
            .find_map(|l| l.strip_prefix("执行ID: "))
            .expect("应返回执行ID")
            .trim()
            .to_string();

        let console = handler.get_current_console_output(&execution_id).unwrap();
        assert!(console.contains("[执行中]"), "unexpected console: {}", console);

        assert!(handler.stop_current_command(&execution_id));
        // 重复停止应失败（已不在运行状态）
        assert!(!handler.stop_current_command(&execution_id));

        let console = handler.get_current_console_output(&execution_id).unwrap();
        assert!(console.contains("[已停止]"), "unexpected console: {}", console);

        let missing = handler.get_current_console_output("nonexistent").unwrap_err();
        assert!(missing.contains("未找到执行ID"), "unexpected: {}", missing);
        assert!(missing.contains(&execution_id), "应提示有效执行 ID: {}", missing);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn run_command_background_true_returns_execution_id_immediately() {
        let root = temp_workspace("cmd-async");
        let handler = test_handler(&root, std::time::Duration::from_secs(30));

        let started_at = std::time::Instant::now();
        let out = handler.run_command_streaming(LONG_RUNNING_CMD, Some(root.to_str().unwrap()), None, true, None);
        assert!(
            started_at.elapsed() < std::time::Duration::from_secs(10),
            "background=true 应立即返回，实际耗时 {:?}",
            started_at.elapsed()
        );
        assert!(out.contains("已转入后台异步执行"), "unexpected output: {}", out);
        let execution_id = out
            .lines()
            .find_map(|l| l.strip_prefix("执行ID: "))
            .expect("应返回执行ID")
            .trim()
            .to_string();

        let console = handler.get_current_console_output(&execution_id).unwrap();
        assert!(console.contains("[执行中]"), "unexpected console: {}", console);

        assert!(handler.stop_current_command(&execution_id));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn wait_current_command_times_out_then_returns_after_stop() {
        let root = temp_workspace("cmd-wait");
        let handler = test_handler(&root, std::time::Duration::from_secs(30));

        let out = handler.run_command_streaming(LONG_RUNNING_CMD, Some(root.to_str().unwrap()), None, true, None);
        let execution_id = out
            .lines()
            .find_map(|l| l.strip_prefix("执行ID: "))
            .expect("应返回执行ID")
            .trim()
            .to_string();

        // 命令仍在运行：等待超时后返回当前快照
        let started_at = std::time::Instant::now();
        let waited = handler.wait_current_command(&execution_id, 1).unwrap();
        assert!(started_at.elapsed() >= std::time::Duration::from_secs(1));
        assert!(waited.contains("等待超时"), "unexpected: {}", waited);
        assert!(waited.contains("[执行中]"), "unexpected: {}", waited);

        // 停止后等待立即返回最终状态
        assert!(handler.stop_current_command(&execution_id));
        let waited = handler.wait_current_command(&execution_id, 10).unwrap();
        assert!(waited.contains("[已停止]"), "unexpected: {}", waited);

        // 未知执行 ID 必须返回错误，不能伪装成等待成功。
        let missing = handler.wait_current_command("nonexistent", 1).unwrap_err();
        assert!(missing.contains("未找到执行ID"), "unexpected: {}", missing);

        let _ = std::fs::remove_dir_all(&root);
    }

    struct StaticSecretKeyMapper;

    #[async_trait::async_trait]
    impl SecretKeyMapper for StaticSecretKeyMapper {
        async fn get_content_by_name(&self, _name: &str) -> Result<Option<String>> {
            Ok(Some("s3cret-value".to_string()))
        }
        async fn list(&self, _limit: i64) -> Result<Vec<SecretKeyPo>> {
            Ok(vec![SecretKeyPo {
                id: "k1".to_string(),
                name: "MYKEY".to_string(),
                content: "s3cret-value".to_string(),
                description: None,
                create_time: None,
                update_time: None,
            }])
        }
        async fn insert(&self, _po: &SecretKeyPo) -> Result<()> {
            Ok(())
        }
        async fn update(&self, _po: &SecretKeyPo) -> Result<()> {
            Ok(())
        }
        async fn delete(&self, _id: &str) -> Result<()> {
            Ok(())
        }
        async fn delete_by_name(&self, _name: &str) -> Result<()> {
            Ok(())
        }
    }

    /// 按本机 Shell（与执行时 LocalShell 探测一致）引用环境变量 MYKEY：
    /// Git Bash/sh 用 $MYKEY，PowerShell 用 $env:MYKEY，cmd 用 %MYKEY%
    fn echo_secret_cmd() -> String {
        if !cfg!(target_os = "windows") {
            return "echo $MYKEY".to_string();
        }
        match crab_chatagent::LocalShell::global() {
            crab_chatagent::LocalShell::GitBash(_) | crab_chatagent::LocalShell::Sh => "echo $MYKEY".to_string(),
            crab_chatagent::LocalShell::PowerShell(_) => "Write-Output $env:MYKEY".to_string(),
            crab_chatagent::LocalShell::Cmd => "echo %MYKEY%".to_string(),
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn run_command_injects_secret_keys_as_env_vars() {
        let root = temp_workspace("cmd-secret");
        let mut handler = test_handler(&root, std::time::Duration::from_secs(30));
        handler.secret_key_mapper = Arc::new(StaticSecretKeyMapper);

        let out = handler.run_command_streaming(&echo_secret_cmd(), Some(root.to_str().unwrap()), None, false, None);
        assert!(out.contains("s3cret-value"), "unexpected output: {}", out);

        let _ = std::fs::remove_dir_all(&root);
    }

    // ─── 文件读写边界行为 ─────────────────────────────────────

    #[test]
    fn read_file_range_out_of_range_hints_total_lines() {
        let root = temp_workspace("read-range-oob");
        let handler = test_handler(&root, std::time::Duration::from_secs(30));
        let file = root.join("a.txt");
        std::fs::write(&file, "l1\nl2\nl3").unwrap();

        let err = handler
            .read_file_range(file.to_str().unwrap(), 100, 150)
            .expect_err("起始行越界应报错");
        assert!(err.contains("超出文件范围"), "unexpected: {}", err);
        assert!(err.contains("共 3 行"), "unexpected: {}", err);

        let empty = root.join("empty.txt");
        std::fs::write(&empty, "").unwrap();
        let out = handler
            .read_file_range(empty.to_str().unwrap(), 1, 50)
            .unwrap();
        assert!(out.content.contains("文件为空"), "unexpected: {}", out.content);
        assert_eq!(out.total_lines, 0);
        assert!(!out.truncated);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn read_file_range_returns_meta_and_hash() {
        let root = temp_workspace("read-range-meta");
        let handler = test_handler(&root, std::time::Duration::from_secs(30));
        let file = root.join("a.txt");
        std::fs::write(&file, "l1\nl2\nl3\n").unwrap();

        let out = handler.read_file_range(file.to_str().unwrap(), 1, 2).unwrap();
        assert_eq!(out.content, "1 | l1\n2 | l2");
        assert_eq!(out.total_lines, 3);
        assert_eq!(out.size_bytes, 9);
        assert!(!out.truncated);
        // ≤64KB 文件 hash 为全量 hash
        assert_eq!(
            out.hash,
            crab_chatagent::util::file_hash::hash_bytes(b"l1\nl2\nl3\n")
        );

        // end 超出文件末尾：truncated = true
        let out = handler.read_file_range(file.to_str().unwrap(), 1, 99).unwrap();
        assert!(out.truncated);
        assert_eq!(out.total_lines, 3);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn create_file_basic_behaviors() {
        let root = temp_workspace("create-file");
        let handler = test_handler(&root, std::time::Duration::from_secs(30));

        // 自动创建父目录，返回行数/字节数/hash
        let out = handler.create_file("sub/dir/a.txt", "l1\nl2\n").unwrap();
        assert_eq!(out.line_count, 2);
        assert_eq!(out.size_bytes, 6);
        assert_eq!(
            out.hash,
            crab_chatagent::util::file_hash::hash_bytes(b"l1\nl2\n")
        );
        assert_eq!(
            std::fs::read_to_string(root.join("sub/dir/a.txt")).unwrap(),
            "l1\nl2\n"
        );

        // 已存在报错（仅创建不覆盖）
        let err = handler.create_file("sub/dir/a.txt", "other").unwrap_err();
        assert!(err.contains("文件已存在"), "unexpected: {}", err);
        assert_eq!(
            std::fs::read_to_string(root.join("sub/dir/a.txt")).unwrap(),
            "l1\nl2\n"
        );

        // 超过 64KB 上限拒绝（报错含上限与当前大小）
        let big = "x".repeat(crab_chatagent::util::file_hash::MAX_WRITE_BYTES + 1);
        let err = handler.create_file("big.txt", &big).unwrap_err();
        assert!(err.contains("超过单次写入上限"), "unexpected: {}", err);
        assert!(err.contains("65536"), "unexpected: {}", err);
        assert!(!root.join("big.txt").exists());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn edit_file_by_replace_hash_check_and_chain() {
        let root = temp_workspace("edit-by-replace");
        let handler = test_handler(&root, std::time::Duration::from_secs(30));
        let file = root.join("a.txt");
        std::fs::write(&file, "l1\nl2\nl3\n").unwrap();

        let edit = |old: &str, new: &str| crab_chatagent::util::edit_engine::FileEdit {
            old_string: old.to_string(),
            new_string: new.to_string(),
            replace_all: false,
        };

        // hash 不匹配：报错含「hash 不匹配」与当前 hash，文件不变
        let err = handler
            .edit_file_by_replace(file.to_str().unwrap(), vec![edit("l2", "L2")], "deadbeefdeadbeef")
            .unwrap_err();
        let current = crab_chatagent::util::file_hash::hash_bytes(b"l1\nl2\nl3\n");
        assert!(err.contains("hash 不匹配"), "unexpected: {}", err);
        assert!(err.contains(&current), "unexpected: {}", err);
        assert!(err.contains("localReadFileRange"), "unexpected: {}", err);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "l1\nl2\nl3\n");

        // 多匹配默认拒绝（replaceAll=false）
        let err = handler
            .edit_file_by_replace(file.to_str().unwrap(), vec![edit("l", "L")], &current)
            .unwrap_err();
        assert!(err.contains("匹配到 3 处"), "unexpected: {}", err);

        // 正确 hash 成功编辑，返回新 hash；链式复用新 hash 再编辑
        let out = handler
            .edit_file_by_replace(file.to_str().unwrap(), vec![edit("l2", "L2")], &current)
            .unwrap();
        assert_eq!(out.applied_edits, 1);
        assert_eq!(out.replaced, 1);
        assert_eq!(out.old_line_count, 3);
        assert_eq!(out.new_line_count, 3);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "l1\nL2\nl3\n");

        let out2 = handler
            .edit_file_by_replace(file.to_str().unwrap(), vec![edit("l3", "L3")], &out.new_hash)
            .unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "l1\nL2\nL3\n");
        assert_eq!(
            out2.new_hash,
            crab_chatagent::util::file_hash::hash_bytes(b"l1\nL2\nL3\n")
        );

        // 文件不存在 → Err
        assert!(handler
            .edit_file_by_replace(root.join("missing.txt").to_str().unwrap(), vec![edit("a", "b")], "x")
            .is_err());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn get_content_tree_missing_path_reports_not_found() {
        let root = temp_workspace("content-tree-missing");
        let handler = test_handler(&root, std::time::Duration::from_secs(30));
        let out = handler.get_content_tree(root.join("not_exist.txt").to_str().unwrap());
        assert!(out.contains("路径不存在"), "unexpected: {}", out);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn move_copy_and_stat_file() {
        let root = temp_workspace("move-copy-stat");
        let handler = test_handler(&root, std::time::Duration::from_secs(30));
        let src = root.join("a.txt");
        std::fs::write(&src, "l1\nl2").unwrap();

        let stat = handler.get_file_stat("a.txt").unwrap();
        assert!(!stat.is_dir);
        assert_eq!(stat.size_bytes, 5);
        assert_eq!(stat.line_count, Some(2));
        assert!(stat.modified.is_some());

        // copy_file 支持相对路径并自动创建目标目录
        handler.copy_file("a.txt", "sub/b.txt").unwrap();
        assert_eq!(std::fs::read_to_string(root.join("sub/b.txt")).unwrap(), "l1\nl2");

        // 目标已存在时拒绝覆盖
        assert!(handler.copy_file("a.txt", "sub/b.txt").is_err());

        // 源与目标均可在工作空间外，复制后源文件保留
        let external_dir = root.parent().unwrap().join(format!("move-copy-stat-ext-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&external_dir).unwrap();
        std::fs::write(external_dir.join("ext.txt"), "ext").unwrap();
        handler
            .copy_file(external_dir.join("ext.txt").to_str().unwrap(), "from-ext.txt")
            .unwrap();
        assert_eq!(std::fs::read_to_string(root.join("from-ext.txt")).unwrap(), "ext");
        assert!(external_dir.join("ext.txt").exists());

        // 目标也可在工作空间外
        handler
            .copy_file("a.txt", external_dir.join("into-ext.txt").to_str().unwrap())
            .unwrap();
        assert_eq!(
            std::fs::read_to_string(external_dir.join("into-ext.txt")).unwrap(),
            "l1\nl2"
        );

        // 写入 / 删除等工作空间外路径同样放行
        let ext_write = external_dir.join("write-ext.txt");
        handler.set_file_content(ext_write.to_str().unwrap(), "w").unwrap();
        assert_eq!(std::fs::read_to_string(&ext_write).unwrap(), "w");
        handler.delete_file(ext_write.to_str().unwrap()).unwrap();
        assert!(!ext_write.exists());
        let _ = std::fs::remove_dir_all(&external_dir);

        handler.move_file("a.txt", "c.txt").unwrap();
        assert!(!src.exists());
        assert_eq!(std::fs::read_to_string(root.join("c.txt")).unwrap(), "l1\nl2");

        assert!(handler.move_file("c.txt", "sub/b.txt").is_err());

        let _ = std::fs::remove_dir_all(&root);
    }

    // ─── 运维确认门：ops_deps 为 None 时维持无确认的旧行为 ─────

    #[test]
    fn file_mutations_run_directly_without_ops_deps() {
        let root = temp_workspace("no-ops-deps");
        let handler = test_handler(&root, std::time::Duration::from_secs(30));
        assert!(handler.ops_deps.is_none());

        // 写 / 改 / 删均直接生效，无任何确认交互
        handler.set_file_content("a.txt", "hello").unwrap();
        assert_eq!(std::fs::read_to_string(root.join("a.txt")).unwrap(), "hello");

        let hash = crab_chatagent::util::file_hash::hash_bytes(b"hello");
        handler
            .edit_file_by_replace(
                "a.txt",
                vec![crab_chatagent::util::edit_engine::FileEdit {
                    old_string: "hello".to_string(),
                    new_string: "world".to_string(),
                    replace_all: false,
                }],
                &hash,
            )
            .unwrap();
        assert_eq!(std::fs::read_to_string(root.join("a.txt")).unwrap(), "world");

        handler.create_file("created.txt", "line1\nline2").unwrap();
        assert_eq!(std::fs::read_to_string(root.join("created.txt")).unwrap(), "line1\nline2");

        let results = handler.regex_replace_in_path("created.txt", "line", "row");
        assert_eq!(results.len(), 1);
        assert!(results[0].success);
        assert_eq!(results[0].replace_count, 2);

        handler.move_file("a.txt", "b.txt").unwrap();
        assert!(root.join("b.txt").exists());

        handler.delete_file("b.txt").unwrap();
        assert!(!root.join("b.txt").exists());

        std::fs::create_dir_all(root.join("sub")).unwrap();
        handler.delete_directory("sub", true).unwrap();
        assert!(!root.join("sub").exists());

        let _ = std::fs::remove_dir_all(&root);
    }

    // ─── 正则替换行锚语义：^/$ 为行首/行尾（(?m) 多行模式）─────

    #[test]
    fn regex_replace_line_anchors_match_per_line() {
        // 回归：默认模式 $ 只匹配整个内容的末尾，带换行的文件上行尾锚
        // 全部落空；(?m) 下应与 sed/grep 一致按行首/行尾匹配
        let root = temp_workspace("regex-line-anchor");
        let handler = test_handler(&root, std::time::Duration::from_secs(30));
        handler
            .create_file("a.txt", "first=1\nlast=2\nlast=3\n")
            .unwrap();

        // 行尾锚：非末行也能匹配；两处 last=N$ 全部替换
        let results = handler.regex_replace_in_path("a.txt", "last=[0-9]$", "last=9");
        assert_eq!(results.len(), 1);
        assert!(results[0].success);
        assert_eq!(results[0].replace_count, 2);
        assert_eq!(
            std::fs::read_to_string(root.join("a.txt")).unwrap(),
            "first=1\nlast=9\nlast=9\n"
        );

        // 行首锚：仅首个「first=1」行的行首匹配
        let results = handler.regex_replace_in_path("a.txt", "^first", "FIRST");
        assert!(results[0].success);
        assert_eq!(results[0].replace_count, 1);
        assert_eq!(
            std::fs::read_to_string(root.join("a.txt")).unwrap(),
            "FIRST=1\nlast=9\nlast=9\n"
        );

        // 行中位置不被 ^ 误匹配：「FIRST=1」中的 =1 不在行首，替换 0 处
        let results = handler.regex_replace_in_path("a.txt", "^=1", "=x");
        assert!(results[0].success);
        assert_eq!(results[0].replace_count, 0);

        let _ = std::fs::remove_dir_all(&root);
    }

    // ─── localSearchCode：path 支持目录与单个文件 ───────────────────

    #[test]
    fn search_code_in_file_matches_and_skips_non_code_ext() {
        let root = temp_workspace("search-code-file");
        let file = root.join("a.rs");
        std::fs::write(&file, "l1\nl2\nl3\nasync fn run() {}\nl5\nl6\nl7\n").unwrap();

        // 命中行前后各带上下文：命中第 4 行 → 片段为第 2~6 行
        let mut results = Vec::new();
        search_code_in_file(&file, "async fn", &mut results);
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].line_start, 2);
        assert_eq!(results[0].line_end, 6);
        assert!(results[0].snippet.contains("async fn run()"));

        // 非代码扩展名跳过
        let txt = root.join("b.txt");
        std::fs::write(&txt, "async fn in txt\n").unwrap();
        let mut results = Vec::new();
        search_code_in_file(&txt, "async fn", &mut results);
        assert!(results.is_empty());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn search_code_accepts_single_file_and_directory() {
        // 回归：path 指向单个文件时此前 read_dir 静默失败返回空
        let root = temp_workspace("search-code-branch");
        let handler = test_handler(&root, std::time::Duration::from_secs(30));
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("src/lib.rs"), "l1\nl2\nl3\nasync fn b() {}\nl5\n").unwrap();

        // 目录：递归搜索
        let results = handler.search_code("async fn", root.to_str().unwrap());
        assert_eq!(results.len(), 1);
        assert!(results[0].file_path.ends_with("lib.rs"));

        // 单文件：直接在该文件内搜索
        let file = root.join("src/lib.rs");
        let results = handler.search_code("async fn", file.to_str().unwrap());
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].line_start, 2);
        assert_eq!(results[0].line_end, 5);
        assert!(results[0].snippet.contains("async fn b()"));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn grep_limits_results_to_max() {
        let root = temp_workspace("grep-max");
        let content: String = (0..GREP_MAX_RESULTS + 30)
            .map(|i| format!("hit line {}\n", i))
            .collect();
        std::fs::write(root.join("a.txt"), content).unwrap();

        let matcher = GrepMatcher::new("hit", &GrepOptions::default());
        let mut results = Vec::new();
        grep_recursive(&root, &matcher, None, &mut results);
        assert_eq!(results.len(), GREP_MAX_RESULTS);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn search_code_limits_files_to_max() {
        let root = temp_workspace("search-code-max");
        for i in 0..SEARCH_CODE_MAX_FILES + 5 {
            std::fs::write(root.join(format!("m{}.rs", i)), "let target = 1;\n").unwrap();
        }

        let mut results = Vec::new();
        search_code_recursive(&root, "target", &mut results);
        assert_eq!(results.len(), SEARCH_CODE_MAX_FILES);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn read_file_range_caps_whole_file_output() {
        let root = temp_workspace("read-cap");
        let handler = test_handler(&root, std::time::Duration::from_secs(30));
        let content: String = (0..2000).map(|i| format!("line-{i:026}\n")).collect();
        let file = root.join("big.txt");
        std::fs::write(&file, &content).unwrap();

        let outcome = handler.read_file_range(file.to_str().unwrap(), 1, usize::MAX).unwrap();
        assert!(outcome.content.contains("文件内容过长，已截断"), "unexpected: {}", outcome.content.chars().take(200).collect::<String>());
        assert!(outcome.content.contains("续读请使用 startLine="));
        assert!(!outcome.hash.is_empty());
        assert!(outcome.content.chars().count() < 31_500);

        let _ = std::fs::remove_dir_all(&root);
    }

    const BIG_OUTPUT_CMD: &str = "i=0; while [ $i -lt 3000 ]; do echo 0123456789$i; i=$((i+1)); done";

    #[test]
    fn run_command_foreground_caps_output() {
        let root = temp_workspace("cmd-cap");
        let handler = test_handler(&root, std::time::Duration::from_secs(30));

        let out = handler.run_command_streaming(BIG_OUTPUT_CMD, Some(root.to_str().unwrap()), None, false, None);
        assert!(out.contains("仅显示尾部 6000"), "unexpected: {}", out.chars().take(200).collect::<String>());
        assert!(out.chars().count() < 7_500);

        let _ = std::fs::remove_dir_all(&root);
    }
}
