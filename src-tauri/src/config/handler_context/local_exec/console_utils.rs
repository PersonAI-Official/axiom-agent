use std::sync::Arc;

use super::command_types::push_capped;

// ==================== kill_process_tree ====================

/// 停止指定 PID 的进程
///
/// Windows 用 taskkill /T 终止整个进程树（Shell 启动的子孙进程一并结束）；
/// 其他平台只能终止 shell 自身，其子孙进程可能存活
#[cfg(target_os = "windows")]
pub(super) fn kill_process_tree(pid: u32) {
    use std::os::windows::process::CommandExt;
    let mut cmd = std::process::Command::new("taskkill");
    cmd.args(["/PID", &pid.to_string(), "/T", "/F"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .creation_flags(0x08000000); // CREATE_NO_WINDOW，避免 GUI 主进程下闪现命令行窗口
    let _ = cmd.status();
}

#[cfg(not(target_os = "windows"))]
pub(super) fn kill_process_tree(pid: u32) {
    let _ = std::process::Command::new("kill")
        .args(["-9", &pid.to_string()])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
}

// ==================== decode_console_output ====================

// Windows 中文系统 cmd 内置命令按 GBK (CP936) 输出，而 git/node 等工具输出 UTF-8；
// 优先按 UTF-8 解码，非法 UTF-8 时回退 GBK
#[cfg(target_os = "windows")]
pub(super) fn decode_console_output(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(s) => s.to_string(),
        Err(_) => encoding_rs::GBK.decode(bytes).0.into_owned(),
    }
}

#[cfg(not(target_os = "windows"))]
pub(super) fn decode_console_output(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).to_string()
}

// ==================== new_shell_command ====================

/// 按本机 Shell（Windows：Git Bash → PowerShell → cmd 探测，见 LocalShell）拼装命令；
/// Git Bash 由 MSYS 运行时自动前置 /usr/bin 到 PATH，无需额外环境注入
pub(super) fn new_shell_command(command: &str, dir: std::path::PathBuf) -> std::process::Command {
    let argv = crab_chatagent::LocalShell::global().argv(command);
    let mut process = std::process::Command::new(&argv[0]);
    process
        .args(&argv[1..])
        .current_dir(dir)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    // Windows GUI 主进程无控制台可继承，系统会为子 shell 新建控制台窗口（弹黑框）；
    // CREATE_NO_WINDOW 抑制窗口分配，stdout/stderr 走管道的输出捕获不受影响
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        process.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
    process
}

// ==================== GBK 流式解码辅助 ====================

/// GBK 流式解码：`decode_to_string` 不会自动扩容，
/// 输出缓冲满时返回 `OutputFull` 且只消费部分输入，需扩容后循环调用直至输入耗尽
#[cfg(target_os = "windows")]
fn gbk_decode(decoder: &mut encoding_rs::Decoder, bytes: &[u8], last: bool) -> String {
    let mut s = String::with_capacity(bytes.len() + bytes.len() / 2 + 8);
    let mut consumed = 0;
    loop {
        let (result, read, _) = decoder.decode_to_string(&bytes[consumed..], &mut s, last);
        consumed += read;
        match result {
            encoding_rs::CoderResult::InputEmpty => break,
            encoding_rs::CoderResult::OutputFull => {
                s.reserve(std::cmp::max(bytes.len() - consumed, 32));
            }
        }
    }
    s
}

// ==================== StreamDecoder ====================

/// 增量流解码器
///
/// 按块读取进程输出时，多字节字符可能横跨两个块；
/// 优先按 UTF-8 解码并暂存不完整尾部序列，
/// 遇到确定非法的 UTF-8 字节（Windows 中文系统 cmd 内置命令按 GBK 输出）时
/// 切换为 GBK 流式解码（`encoding_rs` 解码器内部处理跨块边界）。
pub(super) struct StreamDecoder {
    pending: Vec<u8>,
    #[cfg(target_os = "windows")]
    gbk: Option<encoding_rs::Decoder>,
}

impl StreamDecoder {
    pub(super) fn new() -> Self {
        Self {
            pending: Vec::new(),
            #[cfg(target_os = "windows")]
            gbk: None,
        }
    }

    /// 追加一段字节，返回本次可解码出的文本（不完整的尾部序列暂存等待后续字节）
    pub(super) fn push(&mut self, bytes: &[u8]) -> String {
        #[cfg(target_os = "windows")]
        if let Some(decoder) = self.gbk.as_mut() {
            return gbk_decode(decoder, bytes, false);
        }

        self.pending.extend_from_slice(bytes);
        match std::str::from_utf8(&self.pending) {
            Ok(s) => {
                let text = s.to_string();
                self.pending.clear();
                text
            }
            Err(e) => {
                let valid_up_to = e.valid_up_to();
                if e.error_len().is_none() {
                    // 末尾是不完整的多字节序列，先解码已完整的部分
                    let text = String::from_utf8_lossy(&self.pending[..valid_up_to]).into_owned();
                    self.pending.drain(..valid_up_to);
                    text
                } else {
                    #[cfg(target_os = "windows")]
                    {
                        let mut decoder = encoding_rs::GBK.new_decoder();
                        let text = gbk_decode(&mut decoder, &self.pending, false);
                        self.pending.clear();
                        self.gbk = Some(decoder);
                        return text;
                    }
                    #[cfg(not(target_os = "windows"))]
                    {
                        let text = String::from_utf8_lossy(&self.pending).into_owned();
                        self.pending.clear();
                        text
                    }
                }
            }
        }
    }

    /// 冲刷剩余未解码字节
    pub(super) fn finish(&mut self) -> String {
        #[cfg(target_os = "windows")]
        if let Some(decoder) = self.gbk.as_mut() {
            return gbk_decode(decoder, &[], true);
        }
        decode_console_output(&self.pending)
    }
}

// ==================== spawn_output_reader ====================

/// 启动输出读取线程：增量读取进程输出管道，每读到一段即解码、
/// 追加到共享缓冲并通过回调上报
pub(super) fn spawn_output_reader<R: std::io::Read + Send + 'static>(
    mut reader: R,
    stream_type: &'static str,
    sink: Arc<std::sync::Mutex<String>>,
    on_output: Option<crab_chatmodel::ToolOutputEmitter>,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let mut decoder = StreamDecoder::new();
        let mut buf = [0u8; 4096];
        loop {
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    let text = decoder.push(&buf[..n]);
                    if !text.is_empty() {
                        push_capped(&mut sink.lock().unwrap(), &text);
                        if let Some(cb) = &on_output {
                            cb(&text, stream_type);
                        }
                    }
                }
                Err(_) => break,
            }
        }
        let tail = decoder.finish();
        if !tail.is_empty() {
            push_capped(&mut sink.lock().unwrap(), &tail);
            if let Some(cb) = &on_output {
                cb(&tail, stream_type);
            }
        }
    })
}