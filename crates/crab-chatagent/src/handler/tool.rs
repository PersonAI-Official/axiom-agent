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
    /// 对应 Java: `localRunCommand`
    ///
    /// # 参数
    /// - `command` - 需要执行的命令内容
    /// - `working_dir` - 工作目录（可选）
    ///
    /// # 返回
    /// 执行结果输出
    fn run_command(&self, command: &str, working_dir: Option<&str>) -> String;

    /// 预评估本地变更风险（供 TOOL_CALL_START 参数补充与引擎权限门槛判定）
    ///
    /// # 参数
    /// - `tool_command` - 语义化工具命令（如 `localSetFileContent /path`），与执行路径判定串一致以命中判定缓存
    /// - `intent` - 变更意图说明
    ///
    /// # 返回
    /// None 表示无风险判定能力（未接入 ops 判定依赖），调用方保守按需确认处理。
    /// 默认实现返回 None。
    fn assess_local_risk(
        &self,
        tool_command: &str,
        intent: &str,
    ) -> Option<crate::handler::ops::OpsRiskAssessVo> {
        let _ = (tool_command, intent);
        None
    }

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
    /// `background` 为 true 时不做前台等待，命令立即转入后台执行，
    /// 返回值直接携带执行 ID（适用于预知执行时间很长的任务）。
    ///
    /// `record` 为 Some 时实现方应落一条脚本执行记录（开始 running、结束回写终态）。
    ///
    /// 默认实现忽略回调、`background` 与 `record`，退化为阻塞式 [`ToolLocalExecHandler::run_command`]。
    fn run_command_streaming(
        &self,
        command: &str,
        working_dir: Option<&str>,
        on_output: Option<crab_chatmodel::ToolOutputEmitter>,
        background: bool,
        record: Option<ScriptExecRecordMeta>,
    ) -> String {
        let _ = (on_output, background, record);
        self.run_command(command, working_dir)
    }

    /// 停止指定执行 ID 的命令
    ///
    /// 对应 Java: `stopCommandByExecutorId`
    ///
    /// # 参数
    /// - `execution_id` - 执行 ID（localRunCommand 转入后台执行时返回）
    ///
    /// # 返回
    /// 是否成功停止（执行 ID 不存在或命令已结束时返回 false）
    fn stop_current_command(&self, execution_id: &str) -> bool;

    /// 获取指定执行 ID 的命令控制台输出
    ///
    /// 对应 Java: `getCurrentConsoleOutputByExecutorId`
    ///
    /// # 参数
    /// - `execution_id` - 执行 ID（localRunCommand 转入后台执行时返回）
    ///
    /// # 返回
    /// 命令当前状态与已累计的控制台输出；执行 ID 不存在时返回 Err。
    fn get_current_console_output(&self, execution_id: &str) -> Result<String, String>;

    /// 阻塞等待指定执行 ID 的命令执行完成
    ///
    /// 在等待上限内轮询进程退出状态，命令结束后返回最终状态与输出；
    /// 到达等待上限仍未结束时返回当前输出快照，调用方可再次调用继续等待。
    /// 供 localWaitCommand 工具使用，避免反复轮询 `get_current_console_output`。
    ///
    /// # 参数
    /// - `execution_id` - 执行 ID（localRunCommand 转入后台执行时返回）
    /// - `timeout_secs` - 本次等待上限（秒）
    ///
    /// # 返回
    /// 命令最终状态与输出，或等待超时时的当前输出快照；执行 ID 不存在时返回 Err。
    ///
    /// 默认实现退化为单次查询（不支持阻塞等待的环境）。
    fn wait_current_command(&self, execution_id: &str, timeout_secs: u64) -> Result<String, String> {
        let _ = timeout_secs;
        self.get_current_console_output(execution_id)
    }

    /// 分页读取文件内容
    ///
    /// 对应 Java: `getFileContent`
    ///
    /// 实现方返回带行号前缀的内容片段、文件总行数、字节数与内容 hash
    /// （hash 采样规则见 `util::file_hash`，编辑类工具的 `expectedHash` 即取自此处）。
    ///
    /// # 参数
    /// - `path` - 文件路径
    /// - `start` - 起始行号
    /// - `end` - 结束行号
    ///
    /// # 返回
    /// 文件内容片段与元信息；读取失败返回错误说明
    fn read_file_range(&self, path: &str, start: usize, end: usize) -> Result<ReadRangeOutcome, String>;

    /// 设置文件内容（仅整文件覆盖）
    ///
    /// 对应 Java: `localSetFileContent`
    ///
    /// 内容不得超过 `util::file_hash::MAX_WRITE_BYTES`（64KB），超限拒绝。
    ///
    /// # 参数
    /// - `path` - 文件路径
    /// - `content` - 文件内容
    ///
    /// # 返回
    /// 写入结果，失败时返回错误原因
    fn set_file_content(&self, path: &str, content: &str) -> Result<(), String>;

    /// 创建新文件（仅创建，已存在报错，无 overwrite）
    ///
    /// 一次性写入完整内容（≤ `util::file_hash::MAX_WRITE_BYTES`，超限拒绝），
    /// 自动创建父目录；成功后返回行数/字节数/hash（hash 可直接作为后续
    /// `edit_file_by_replace` 的 `expected_hash`）。
    ///
    /// # 参数
    /// - `path` - 文件路径
    /// - `content` - 完整文件内容
    ///
    /// # 返回
    /// 写入结果（路径 + 行数 + 字节数 + hash），失败时返回错误原因
    fn create_file(&self, path: &str, content: &str) -> Result<WriteOutcome, String>;

    /// 按精确匹配编辑文件（`localEditFileByReplace`）
    ///
    /// 实现方职责：读全文 → **先校验 `expected_hash`**（不匹配返回当前 hash，
    /// 提示重新读取）→ 调 `util::edit_engine::apply_edits` 逐条验证合成新全文
    /// （任一失败全部不落盘）→ 写盘 → 在合成的新全文缓冲上算新 hash 返回
    /// （可供链式编辑直接复用为下一次的 `expected_hash`）。
    ///
    /// 仅改已存在文件；文件或合成新全文超过 `util::file_hash::MAX_WRITE_BYTES`
    /// 时拒绝并说明。
    ///
    /// # 参数
    /// - `path` - 文件路径
    /// - `edits` - 编辑列表（顺序执行，原子落盘）
    /// - `expected_hash` - 读取时拿到的 hash（必填，防过期内容编辑）
    ///
    /// # 返回
    /// 编辑处数、行数变化与新 hash；失败时返回错误说明
    fn edit_file_by_replace(
        &self,
        path: &str,
        edits: Vec<crate::util::edit_engine::FileEdit>,
        expected_hash: &str,
    ) -> Result<EditOutcome, String>;

    /// 正则替换文件内容
    ///
    /// 对指定文件或目录（递归）中的文件内容按正则表达式进行替换，
    /// replacement 中可用 `$1`/`${name}` 引用捕获组。仅处理可读为 UTF-8 文本的文件。
    ///
    /// # 参数
    /// - `path` - 文件或目录路径（目录时递归处理其下全部文件）
    /// - `pattern` - 正则表达式
    /// - `replacement` - 替换文本（支持捕获组引用）
    ///
    /// # 返回
    /// 每个处理文件的替换结果列表
    fn regex_replace_in_path(
        &self,
        path: &str,
        pattern: &str,
        replacement: &str,
    ) -> Vec<RegexReplaceResult> {
        let _ = (path, pattern, replacement);
        Vec::new()
    }

    /// 删除文件
    ///
    /// 实现方应校验路径合法性。
    ///
    /// # 参数
    /// - `path` - 文件路径
    fn delete_file(&self, path: &str) -> Result<(), String> {
        std::fs::remove_file(path).map_err(|e| format!("删除失败: {}", e))
    }

    /// 删除目录
    ///
    /// `recursive` 为 false 时仅允许删除空目录。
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

    /// 移动/重命名文件
    ///
    /// 实现方应校验目标路径合法性；源与目标均支持工作空间外路径。
    ///
    /// # 参数
    /// - `source` - 源文件路径
    /// - `target` - 目标文件路径
    fn move_file(&self, source: &str, target: &str) -> Result<(), String> {
        std::fs::rename(source, target).map_err(|e| format!("移动文件失败: {}", e))
    }

    /// 复制文件
    ///
    /// 复制为无损读取，源与目标均支持工作空间外路径。
    ///
    /// # 参数
    /// - `source` - 源文件路径
    /// - `target` - 目标文件路径
    fn copy_file(&self, source: &str, target: &str) -> Result<(), String> {
        std::fs::copy(source, target)
            .map(|_| ())
            .map_err(|e| format!("复制文件失败: {}", e))
    }

    /// 获取文件元信息（大小/行数/修改时间）
    ///
    /// # 参数
    /// - `path` - 文件路径
    fn get_file_stat(&self, path: &str) -> Result<FileStatInfo, String> {
        let p = std::path::Path::new(path);
        let meta = std::fs::metadata(p).map_err(|e| format!("获取文件信息失败: {}: {}", path, e))?;
        let line_count = if meta.is_file() {
            std::fs::read_to_string(p).ok().map(|c| c.lines().count())
        } else {
            None
        };
        let modified = meta
            .modified()
            .ok()
            .map(|t| chrono::DateTime::<chrono::Local>::from(t).format("%Y-%m-%d %H:%M:%S").to_string());
        Ok(FileStatInfo {
            path: path.to_string(),
            is_dir: meta.is_dir(),
            size_bytes: meta.len(),
            line_count,
            modified,
        })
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
    /// 对应 Java: `localGetDirectoryTree`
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

/// 脚本执行记录元信息
///
/// localRunCommand 执行时随命令传递给执行处理器，用于落 `script_exec_record` 表。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ScriptExecRecordMeta {
    /// 脚本内容
    pub script_content: String,
    /// 脚本说明
    pub script_desc: String,
    /// 风险等级（critical/high/medium/low/safe 或空）
    pub risk_level: String,
    /// 执行权限（ALLOW/ASK）
    pub exec_permission: String,
}

/// 文件片段读取结果
///
/// 供 `localReadFileRange` 工具输出头部展示总行数、字节数与内容 hash。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReadRangeOutcome {
    /// 请求范围内的内容（含行号前缀）
    pub content: String,
    /// 文件总行数
    pub total_lines: usize,
    /// 文件字节数
    pub size_bytes: u64,
    /// 内容 hash（采样规则见 `util::file_hash`）
    pub hash: String,
    /// 是否因超出文件末尾被截断（实际返回行少于请求范围）
    pub truncated: bool,
}

/// 文件创建/写入结果
///
/// 供 `localCreateFile` 工具返回路径、行数、字节数与 hash。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WriteOutcome {
    /// 文件路径
    pub path: String,
    /// 写入内容的行数
    pub line_count: usize,
    /// 写入内容的字节数
    pub size_bytes: usize,
    /// 写入内容的 hash（可直接作为后续编辑的 `expectedHash`）
    pub hash: String,
}

/// 精确匹配编辑结果
///
/// 供 `localEditFileByReplace` 工具返回编辑处数、行数变化与新 hash。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EditOutcome {
    /// 成功应用的编辑条数
    pub applied_edits: usize,
    /// 实际替换总处数
    pub replaced: usize,
    /// 编辑前行数
    pub old_line_count: usize,
    /// 编辑后行数
    pub new_line_count: usize,
    /// 新内容 hash（链式编辑可直接复用为下一次的 `expectedHash`）
    pub new_hash: String,
}

/// 文件元信息
///
/// 供 `localGetFileStat` 工具返回文件大小、行数与修改时间。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileStatInfo {
    /// 文件路径
    pub path: String,
    /// 是否为目录
    pub is_dir: bool,
    /// 文件大小（字节）
    pub size_bytes: u64,
    /// 文本文件行数（目录或不可读为 UTF-8 文本时为 None）
    pub line_count: Option<usize>,
    /// 最后修改时间（本地时间，格式 YYYY-MM-DD HH:MM:SS）
    pub modified: Option<String>,
}

/// 读取图片文件大小上限（10 MB），防止超大图片撑爆模型上下文
const PICTURE_MAX_BYTES: u64 = 10 * 1024 * 1024;

/// 读取图片文件并编码为 data URL，按扩展名识别 MIME 类型
pub fn read_picture_as_data_url(path: &std::path::Path) -> Result<String, String> {
    use base64::Engine;

    if path.to_string_lossy().contains("://") {
        return Err(format!(
            "仅支持本地图片文件路径，不支持 URL: {}；请先下载到本地再读取",
            path.display()
        ));
    }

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
        .map_err(|e| format!("读取图片失败: {}: {}", path.display(), e))?
        .len();
    if size > PICTURE_MAX_BYTES {
        return Err(format!(
            "图片过大（{} MB），超过 10 MB 上限: {}",
            size / 1024 / 1024,
            path.display()
        ));
    }

    let bytes = std::fs::read(path).map_err(|e| format!("读取图片失败: {}: {}", path.display(), e))?;
    let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
    Ok(format!("data:{};base64,{}", mime, b64))
}

/// localGrep 工具单次返回的最大匹配条数
pub const GREP_MAX_RESULTS: usize = 50;

/// localSearchCode 工具单次返回的最大文件数
pub const SEARCH_CODE_MAX_FILES: usize = 10;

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

/// 正则替换结果
///
/// 表示单个文件的正则替换结果。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RegexReplaceResult {
    /// 文件绝对路径
    pub file_path: String,
    /// 替换次数
    pub replace_count: usize,
    /// 是否成功
    pub success: bool,
    /// 失败原因（成功时为 None）
    pub error: Option<String>,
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
