//! 工具执行处理器模块
//!
//! 对应 Java: `handler/tool/` 包
//!
//! 包含本地工具执行处理器和多通道消息处理器接口，
//! 提供命令执行、文件操作、代码搜索等能力。

use serde::{Deserialize, Serialize};

// ─── 本地工具执行处理器 ──────────────────────────────────────

/// 本地工具执行处理器
///
/// 对应 Java: `ToolLocalExecHandler` / `AbstractLocalToolExecHandler`
///
/// 提供本地文件操作、命令执行、代码搜索等能力，
/// 是智能体操作本地环境的核心接口。
pub trait ToolLocalExecHandler: Send + Sync {
    /// 本地执行终端命令
    ///
    /// 对应 Java: `runCommand`
    ///
    /// # 参数
    /// - `command` - 需要执行的命令内容
    /// - `working_dir` - 工作目录（可选）
    ///
    /// # 返回
    /// 执行结果输出
    fn run_command(&self, command: &str, working_dir: Option<&str>) -> String;

    /// 本地执行终端命令（支持流式输出）
    ///
    /// 执行期间每读到一段输出即通过 `on_output` 回调上报
    /// （参数为输出增量与流类型 `stdout`/`stderr`），
    /// 用于长时间运行的命令向前端流式推送执行过程。
    ///
    /// 实现方应为命令设置前台等待上限（约 10 分钟）：
    /// 超时后命令转入后台继续执行，返回值中携带执行 ID，
    /// 调用方可凭执行 ID 通过 [`ToolLocalExecHandler::get_current_console_output`]
    /// 查看输出、通过 [`ToolLocalExecHandler::stop_current_command`] 停止执行。
    ///
    /// 默认实现忽略回调，退化为阻塞式 [`ToolLocalExecHandler::run_command`]。
    fn run_command_streaming(
        &self,
        command: &str,
        working_dir: Option<&str>,
        on_output: Option<crab_chatmodel::ToolOutputEmitter>,
    ) -> String {
        let _ = on_output;
        self.run_command(command, working_dir)
    }

    /// 停止指定执行 ID 的命令
    ///
    /// 对应 Java: `stopCommandByExecutorId`
    ///
    /// # 参数
    /// - `execution_id` - 执行 ID（runCommand 转入后台执行时返回）
    ///
    /// # 返回
    /// 是否成功停止（执行 ID 不存在或命令已结束时返回 false）
    fn stop_current_command(&self, execution_id: &str) -> bool;

    /// 获取指定执行 ID 的命令控制台输出
    ///
    /// 对应 Java: `getCurrentConsoleOutputByExecutorId`
    ///
    /// # 参数
    /// - `execution_id` - 执行 ID（runCommand 转入后台执行时返回）
    ///
    /// # 返回
    /// 命令当前状态与已累计的控制台输出
    fn get_current_console_output(&self, execution_id: &str) -> String;

    /// 分页读取文件内容
    ///
    /// 对应 Java: `getFileContent`
    ///
    /// # 参数
    /// - `path` - 文件路径
    /// - `start` - 起始行号
    /// - `end` - 结束行号
    ///
    /// # 返回
    /// 文件内容片段
    fn read_file_range(&self, path: &str, start: usize, end: usize) -> String;

    /// 设置文件内容
    ///
    /// 对应 Java: `setFileContent`
    ///
    /// # 参数
    /// - `path` - 文件路径
    /// - `content` - 文件内容
    ///
    /// # 返回
    /// 是否设置成功
    fn set_file_content(&self, path: &str, content: &str) -> bool;

    /// 按行范围写入文件内容
    ///
    /// 替换文件中 `start_line` 到 `end_line`（1-based，闭区间）的行为新内容，
    /// 其余行保持不变。文件不存在时应回退到全量写入。
    ///
    /// 默认实现：读取全文 → 拼接前段 + 新内容 + 后段 → 调用 `set_file_content`。
    /// 实现方可覆盖此方法以提供备份等额外逻辑。
    ///
    /// # 参数
    /// - `path` - 文件路径
    /// - `start_line` - 起始行号（1-based）
    /// - `end_line` - 结束行号（1-based，闭区间）
    /// - `content` - 替换内容
    ///
    /// # 返回
    /// 是否写入成功
    fn write_file_range(&self, path: &str, start_line: usize, end_line: usize, content: &str) -> bool {
        let full = match self.read_file_range(path, 1, usize::MAX) {
            ref s if s.starts_with("读取文件失败") => {
                return self.set_file_content(path, content);
            }
            s => s,
        };
        let lines: Vec<&str> = full.lines().collect();
        let total = lines.len();
        let s = start_line.saturating_sub(1).min(total);
        let e = end_line.min(total).max(s);
        let mut result = String::new();
        if s > 0 {
            result.push_str(&lines[..s].join("\n"));
            result.push('\n');
        }
        result.push_str(content);
        if e < total {
            result.push('\n');
            result.push_str(&lines[e..].join("\n"));
        }
        self.set_file_content(path, &result)
    }

    /// 替换文件内容
    ///
    /// 对应 Java: `replaceFileContent`
    ///
    /// # 参数
    /// - `path` - 文件路径
    /// - `old_text` - 待替换的文本
    /// - `new_text` - 替换后的文本
    ///
    /// # 返回
    /// 是否替换成功
    fn replace_file_content(&self, path: &str, old_text: &str, new_text: &str) -> bool;

    /// 删除文件
    ///
    /// 实现方应在删除前完成备份（如有备份机制），并校验路径合法性。
    ///
    /// # 参数
    /// - `path` - 文件路径
    fn delete_file(&self, path: &str) -> Result<(), String> {
        std::fs::remove_file(path).map_err(|e| format!("删除失败: {}", e))
    }

    /// 删除目录
    ///
    /// `recursive` 为 false 时仅允许删除空目录；
    /// 实现方应在递归删除前备份目录内全部文件（如有备份机制）。
    ///
    /// # 参数
    /// - `path` - 目录路径
    /// - `recursive` - 是否递归删除子文件与子目录
    fn delete_directory(&self, path: &str, recursive: bool) -> Result<(), String> {
        let result = if recursive {
            std::fs::remove_dir_all(path)
        } else {
            std::fs::remove_dir(path)
        };
        result.map_err(|e| format!("删除失败: {}", e))
    }

    /// 正则搜索文件内容
    ///
    /// 对应 Java: `CodeSearchService` 中的 grep 能力
    ///
    /// # 参数
    /// - `pattern` - 正则表达式
    /// - `path` - 搜索路径
    /// - `options` - 搜索选项（可选）
    ///
    /// # 返回
    /// 匹配结果列表
    fn grep(&self, pattern: &str, path: &str, options: Option<GrepOptions>) -> Vec<GrepResult>;

    /// Glob 文件匹配
    ///
    /// # 参数
    /// - `pattern` - Glob 匹配模式
    /// - `path` - 搜索路径
    ///
    /// # 返回
    /// 匹配的文件路径列表
    fn glob(&self, pattern: &str, path: &str) -> Vec<String>;

    /// 代码语义搜索
    ///
    /// 对应 Java: `CodeSearchService`
    ///
    /// # 参数
    /// - `query` - 搜索查询
    /// - `path` - 搜索路径
    ///
    /// # 返回
    /// 代码搜索结果列表
    fn search_code(&self, query: &str, path: &str) -> Vec<CodeSearchResult>;

    /// 获取目录树结构
    ///
    /// 对应 Java: `getDirectoryTree`
    ///
    /// # 参数
    /// - `path` - 目录绝对路径
    /// - `max_depth` - 最大递归层级（可选，默认 3）
    ///
    /// # 返回
    /// 目录树的文本表示
    fn get_directory_tree(&self, path: &str, max_depth: Option<usize>) -> String;

    /// 获取内容树（含文件内容的目录树）
    ///
    /// # 参数
    /// - `path` - 目录路径
    ///
    /// # 返回
    /// 内容树的文本表示
    fn get_content_tree(&self, path: &str) -> String;

    /// 获取密钥列表
    ///
    /// 对应 Java: `getSecretKeyList`
    ///
    /// # 返回
    /// 密钥信息列表
    fn secret_key_list(&self) -> Vec<SecretKeyInfo>;

    /// 读取本地图片文件并转为 data URL
    ///
    /// 默认实现按给定路径直接读取；实现方可覆盖以支持相对路径解析等逻辑。
    ///
    /// # 参数
    /// - `path` - 图片文件路径
    ///
    /// # 返回
    /// 形如 `data:image/png;base64,...` 的 data URL，供多模态模型消费
    fn read_picture(&self, path: &str) -> Result<String, String> {
        read_picture_as_data_url(std::path::Path::new(path))
    }
}

/// 读取图片文件大小上限（10 MB），防止超大图片撑爆模型上下文
const PICTURE_MAX_BYTES: u64 = 10 * 1024 * 1024;

/// 读取图片文件并编码为 data URL，按扩展名识别 MIME 类型
pub fn read_picture_as_data_url(path: &std::path::Path) -> Result<String, String> {
    use base64::Engine;

    let mime = match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .as_deref()
    {
        Some("png") => "image/png",
        Some("jpg") | Some("jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("bmp") => "image/bmp",
        _ => {
            return Err(format!(
                "不支持的图片格式: {}，仅支持 png/jpg/jpeg/gif/webp/bmp",
                path.display()
            ))
        }
    };

    let size = std::fs::metadata(path)
        .map_err(|e| format!("读取图片失败: {}", e))?
        .len();
    if size > PICTURE_MAX_BYTES {
        return Err(format!(
            "图片过大（{} MB），超过 10 MB 上限: {}",
            size / 1024 / 1024,
            path.display()
        ));
    }

    let bytes = std::fs::read(path).map_err(|e| format!("读取图片失败: {}", e))?;
    let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
    Ok(format!("data:{};base64,{}", mime, b64))
}

/// 命令安全判定器
///
/// 判断 shell 命令执行时是否会创建/修改/删除/移动文件，
/// 用于 runCommand 的执行层拦截（文件操作必须走专用工具以便自动备份）。
/// 通常由低档位快速对话模型实现。
#[async_trait::async_trait]
pub trait CommandSafetyJudge: Send + Sync {
    /// 判定命令是否会执行文件操作
    ///
    /// 返回 `Ok(true)` 表示会执行文件操作（应拦截）；
    /// 返回 `Err` 表示判定失败，调用方应回退到本地规则。
    async fn is_file_operation(&self, command: &str) -> Result<bool, String>;
}

/// Grep 搜索选项
///
/// 用于控制 `ToolLocalExecHandler::grep` 的搜索行为。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GrepOptions {
    /// 是否忽略大小写
    pub case_insensitive: bool,
    /// 是否启用多行模式
    pub multiline: bool,
    /// 文件名过滤模式（如 "*.rs"）
    pub file_pattern: Option<String>,
}

/// Grep 搜索结果
///
/// 表示单条匹配结果。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GrepResult {
    /// 匹配的文件路径
    pub file_path: String,
    /// 匹配的行号
    pub line_number: usize,
    /// 匹配的行内容
    pub line_content: String,
}

/// 代码语义搜索结果
///
/// 对应 Java: `CodeSearchService` 的搜索结果项。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CodeSearchResult {
    /// 匹配的文件路径
    pub file_path: String,
    /// 匹配起始行号
    pub line_start: usize,
    /// 匹配结束行号
    pub line_end: usize,
    /// 相关性得分
    pub score: f32,
    /// 代码片段
    pub snippet: String,
}

/// 密钥信息
///
/// 对应 Java: `ToolLocalExecHandler.SecretKeyListVo`
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SecretKeyInfo {
    /// 密钥唯一标识
    pub id: String,
    /// 密钥名称
    pub name: String,
    /// 密钥内容
    pub content: String,
    /// 密钥描述
    pub description: Option<String>,
}

// ─── 文件备份恢复处理器 ──────────────────────────────────────

/// 文件备份条目
///
/// 对应 `BackupIndexEntry` 的对外契约类型（camelCase 序列化，
/// 不含 `fileExtension` 等内部字段），供智能体工具返回给模型。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileBackupEntry {
    /// 产生备份的会话 ID
    pub conversation_id: String,
    /// 备份文件唯一标识
    pub file_uuid: String,
    /// 原文件路径
    pub file_path: String,
    /// 变更类型：added | modified | deleted
    pub change_type: String,
    /// 该文件累计备份次数
    pub modify_count: u32,
    /// 首次备份时间（RFC3339）
    pub first_backup_time: String,
    /// 最近备份时间（RFC3339）
    pub last_backup_time: String,
}

/// 文件备份恢复处理器
///
/// 提供文件操作备份的查询、查看与恢复能力，
/// 由上层模块（如 src-tauri）基于备份索引实现并注入。
pub trait FileBackupHandler: Send + Sync {
    /// 列出备份条目
    ///
    /// # 参数
    /// - `conversation_id` - 会话 ID（None 时聚合 quest 下所有会话）
    /// - `file_path` - 路径子串过滤（可选）
    ///
    /// # 返回
    /// 备份条目列表（按最近备份时间倒序）
    fn list_backups(
        &self,
        conversation_id: Option<&str>,
        file_path: Option<&str>,
    ) -> Vec<FileBackupEntry>;

    /// 读取版本内容（old=变更前，new=变更后）
    ///
    /// # 返回
    /// None 表示该版本不存在（如新增文件无 old）；Some("") 表示内容为空
    fn get_backup_content(
        &self,
        conversation_id: &str,
        file_uuid: &str,
        version: &str,
    ) -> Option<String>;

    /// 将指定版本写回原文件路径
    ///
    /// 实现方应在恢复前对当前磁盘内容做一次备份以保证可逆。
    fn restore_backup(
        &self,
        conversation_id: &str,
        file_uuid: &str,
        version: &str,
    ) -> Result<(), String>;
}

// ─── 多通道消息处理器 ────────────────────────────────────────

/// 多通道消息处理器
///
/// 对应 Java: `MultiChannelHandler`
///
/// 提供智能体向外部通道（如 WebSocket、消息队列）发送消息的能力。
pub trait MultiChannelHandler: Send + Sync {
    /// 智能体发送通道消息
    ///
    /// 对应 Java: `sendMsgByChannel`
    ///
    /// # 参数
    /// - `channel_name` - 通道名称
    /// - `message` - 消息内容
    ///
    /// # 返回
    /// 是否发送成功
    fn send_message(&self, channel_name: &str, message: &str) -> bool;
}
