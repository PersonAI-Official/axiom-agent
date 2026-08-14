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
            backup_manager: None,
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

    #[test]
    fn run_command_quick_finish_returns_output_and_not_registered() {
        let root = temp_workspace("cmd-quick");
        let handler = test_handler(&root, std::time::Duration::from_secs(30));

        let out = handler.run_command_streaming("echo hello", Some(root.to_str().unwrap()), None, false, None);
        assert!(out.contains("hello"), "unexpected output: {}", out);
        assert!(handler.executions.lock().unwrap().is_empty());
        assert!(handler
            .get_current_console_output("nonexistent")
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

        let console = handler.get_current_console_output(&execution_id);
        assert!(console.contains("[执行中]"), "unexpected console: {}", console);

        assert!(handler.stop_current_command(&execution_id));
        // 重复停止应失败（已不在运行状态）
        assert!(!handler.stop_current_command(&execution_id));

        let console = handler.get_current_console_output(&execution_id);
        assert!(console.contains("[已停止]"), "unexpected console: {}", console);

        let missing = handler.get_current_console_output("nonexistent");
        assert!(missing.contains("未找到执行ID"), "unexpected: {}", missing);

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

        let console = handler.get_current_console_output(&execution_id);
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
        let waited = handler.wait_current_command(&execution_id, 1);
        assert!(started_at.elapsed() >= std::time::Duration::from_secs(1));
        assert!(waited.contains("等待超时"), "unexpected: {}", waited);
        assert!(waited.contains("[执行中]"), "unexpected: {}", waited);

        // 停止后等待立即返回最终状态
        assert!(handler.stop_current_command(&execution_id));
        let waited = handler.wait_current_command(&execution_id, 10);
        assert!(waited.contains("[已停止]"), "unexpected: {}", waited);

        // 未知执行ID 退化为单次查询的未找到提示
        let missing = handler.wait_current_command("nonexistent", 1);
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

    /// 按平台引用环境变量 MYKEY：Windows cmd 用 %MYKEY%，其他平台 sh 用 $MYKEY
    #[cfg(target_os = "windows")]
    const ECHO_SECRET_CMD: &str = "echo %MYKEY%";
    #[cfg(not(target_os = "windows"))]
    const ECHO_SECRET_CMD: &str = "echo $MYKEY";

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn run_command_injects_secret_keys_as_env_vars() {
        let root = temp_workspace("cmd-secret");
        let mut handler = test_handler(&root, std::time::Duration::from_secs(30));
        handler.secret_key_mapper = Arc::new(StaticSecretKeyMapper);

        let out = handler.run_command_streaming(ECHO_SECRET_CMD, Some(root.to_str().unwrap()), None, false, None);
        assert!(out.contains("s3cret-value"), "unexpected output: {}", out);

        let _ = std::fs::remove_dir_all(&root);
    }

    // ─── 文件读写边界行为 ─────────────────────────────────────

    #[test]
    fn write_file_range_out_of_range_returns_error_and_keeps_file() {
        let root = temp_workspace("write-range-oob");
        let handler = test_handler(&root, std::time::Duration::from_secs(30));
        let file = root.join("a.txt");
        std::fs::write(&file, "l1\nl2\nl3").unwrap();

        let result = handler.write_file_range(file.to_str().unwrap(), 500, 500, "x");
        let err = result.expect_err("行号越界写入应报错");
        assert!(err.contains("超出文件范围"), "unexpected: {}", err);
        assert!(err.contains("共 3 行"), "unexpected: {}", err);
        // 文件内容保持不变
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "l1\nl2\nl3");

        // start_line == 总行数 + 1 等价于末尾追加，允许
        handler.write_file_range(file.to_str().unwrap(), 4, 4, "l4").unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "l1\nl2\nl3\nl4");

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn read_file_range_out_of_range_hints_total_lines() {
        let root = temp_workspace("read-range-oob");
        let handler = test_handler(&root, std::time::Duration::from_secs(30));
        let file = root.join("a.txt");
        std::fs::write(&file, "l1\nl2\nl3").unwrap();

        let out = handler.read_file_range(file.to_str().unwrap(), 100, 150);
        assert!(out.contains("超出文件范围"), "unexpected: {}", out);
        assert!(out.contains("共 3 行"), "unexpected: {}", out);

        let empty = root.join("empty.txt");
        std::fs::write(&empty, "").unwrap();
        let out = handler.read_file_range(empty.to_str().unwrap(), 1, 50);
        assert!(out.contains("文件为空"), "unexpected: {}", out);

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

        assert!(handler.replace_file_content("a.txt", "hello", "world"));
        assert_eq!(std::fs::read_to_string(root.join("a.txt")).unwrap(), "world");

        handler
            .write_file_range("a.txt", 1, 1, "line1\nline2")
            .unwrap();
        assert_eq!(std::fs::read_to_string(root.join("a.txt")).unwrap(), "line1\nline2");

        let results = handler.regex_replace_in_path("a.txt", "line", "row");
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
}