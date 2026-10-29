//! 远程命令构造（per-OS 收敛点）
//!
//! 运维工具链给远程服务器下发的命令经 `ssh_pool.exec` 路由：SSH 目标（Linux 为主）
//! 直接交给远端 shell，插件目标（Windows）在目标机由 `cmd.exe /C` 执行。
//! 纯 Linux 命令在 Windows 目标上必然失败，故所有这类命令在此收敛为
//! 「带 `is_windows` 参数」的构造函数，调用方只负责判定目标系统：
//!
//! - `is_windows == false`：返回与历史完全一致的 Linux（sh）命令字符串；
//! - `is_windows == true`：返回 [`powershell`] 包装的 PowerShell 单行命令。
//!
//! PowerShell 侧约束（见 [`powershell`]）：
//! - 脚本内不得出现 `%`（cmd 会做 `%VAR%` 展开），环境变量用 `$env:XXX`；
//! - 脚本内只用单引号字符串（外层 `"` 会被 cmd 与 PowerShell 各解析一次），
//!   用户输入经 [`ps_lit`] 双写内部单引号转义；
//! - 路径一律 `-LiteralPath`，避免通配符展开。
//!
//! 输出形状尽量与 Linux 命令对齐，使解析器无需分叉：
//! - 文件大小 → 纯数字；`cat` → 原文（`[Console]::Out.Write` 不加尾换行）；
//! - `tail -n` → 末尾 n 行；
//! - `ls -la --time-style=long-iso` → 同字段数的 long-iso 形状行
//!   （Windows 无 unix 权限位/属主，类型字符 + 占位 `--------- 1 - -`，仅类型与大小/时间为真值）；
//! - `grep -rn` → `path:line:content`；`find -type f` → 绝对路径逐行；
//! - `Get-Content` / `Select-String` 一律显式 `-Encoding UTF8`：Windows PowerShell 5.1
//!   默认按系统 ANSI 代码页读文件，UTF-8 文件会整段乱码；反之非 UTF-8（如 GBK）文件
//!   在 Windows 侧按 UTF-8 解码会出现替换符（Linux 侧 grep/cat 为字节透传）。

use super::os_probe::powershell;

/// 大文件采样段边界标记（独占一行，base64 内容不含该串）
pub const SEG_HEAD_MARK: &str = "---SEG_HEAD---";
pub const SEG_MID_MARK: &str = "---SEG_MID---";
pub const SEG_TAIL_MARK: &str = "---SEG_TAIL---";

/// 单次采样的字节数（与 Linux `head -c 8192` 一致）
const SEG_BYTES: usize = 8192;

/// PowerShell 单引号字符串字面量（内部单引号双写转义）
pub fn ps_lit(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

/// 读取文件原文
///
/// Linux `cat -- path`；Windows `[IO.File]::ReadAllText(..., UTF8)` 经 `[Console]::Out.Write`
/// 输出（PowerShell 输出流会在每个输出对象后追加行尾，`Write` 直写控制台则与 `cat`
/// 一致：原文进原文出、不补尾换行；`Get-Content -Raw` 在 5.1 下按 ANSI 代码页解码，
/// UTF-8 文件会整段乱码，故用 .NET 显式指定 UTF-8）。
/// 文件不存在时两者都以非零退出码失败。
pub fn read_file(path: &str, is_windows: bool) -> String {
    if is_windows {
        powershell(&format!(
            "[Console]::Out.Write([IO.File]::ReadAllText({}, [Text.Encoding]::UTF8))",
            ps_lit(path)
        ))
    } else {
        format!("cat -- \"{}\"", path)
    }
}

/// 文件字节数（输出纯数字，供 `parse::<u64>()`）
///
/// Windows 必须前置 `$ErrorActionPreference='Stop'`：`Get-Item` 对不存在的路径是
/// 非终止错误，而 `$null.Length` 会「成功」返回 0 并把 `$?` 复位，导致退出码 0、
/// 输出 `0`（Linux `stat` 为退出码 1）；置 Stop 后两者都是非零退出。
pub fn file_size(path: &str, is_windows: bool) -> String {
    if is_windows {
        powershell(&format!(
            "$ErrorActionPreference='Stop'; (Get-Item -LiteralPath {}).Length",
            ps_lit(path)
        ))
    } else {
        format!("stat -c%s -- \"{}\"", path)
    }
}

/// 路径探测（下载预检）：目录输出 `DIR`，文件输出字节数
///
/// 路径不存在时 Linux 的 `stat` 非零退出（调用方报远程命令失败），
/// Windows 侧两个分支都不命中、输出为空（调用方按「无法获取远程文件大小」报错），
/// 两者都在调用方被拒（`$null.Length` 在 PowerShell 里返回 0，故必须显式判存在）。
pub fn path_kind(path: &str, is_windows: bool) -> String {
    if is_windows {
        powershell(&format!(
            "$p={p}; if (Test-Path -LiteralPath $p -PathType Container) {{ Write-Output 'DIR' }} elseif (Test-Path -LiteralPath $p) {{ Write-Output ((Get-Item -LiteralPath $p).Length) }}",
            p = ps_lit(path)
        ))
    } else {
        format!(
            "if test -d \"{path}\"; then echo DIR; else stat -c%s -- \"{path}\"; fi",
            path = path
        )
    }
}

/// 路径探测（上传预检）：目录输出 `DIR`，文件输出字节数，不存在输出 `NEW`
pub fn path_kind_or_new(path: &str, is_windows: bool) -> String {
    if is_windows {
        powershell(&format!(
            "$p={p}; if (Test-Path -LiteralPath $p -PathType Container) {{ Write-Output 'DIR' }} elseif (Test-Path -LiteralPath $p) {{ Write-Output ((Get-Item -LiteralPath $p).Length) }} else {{ Write-Output 'NEW' }}",
            p = ps_lit(path)
        ))
    } else {
        format!(
            "if test -d \"{path}\"; then echo DIR; else if test -e \"{path}\"; then stat -c%s -- \"{path}\"; else echo NEW; fi; fi",
            path = path
        )
    }
}

/// 存在性探测（`test -e` 语义：退出码 0 = 存在）
///
/// Windows 侧 `Test-Path` 的输出为 True/False 且退出码恒为 0，
/// 故显式 `exit 0/1` 对齐 Linux 的退出码语义。
pub fn path_exists(path: &str, is_windows: bool) -> String {
    if is_windows {
        powershell(&format!(
            "if (Test-Path -LiteralPath {p}) {{ exit 0 }} else {{ exit 1 }}",
            p = ps_lit(path)
        ))
    } else {
        format!("test -e \"{}\"", path)
    }
}

/// 末尾 n 行
pub fn tail(path: &str, lines: u32, is_windows: bool) -> String {
    if is_windows {
        powershell(&format!(
            "Get-Content -LiteralPath {} -Tail {} -Encoding UTF8",
            ps_lit(path),
            lines
        ))
    } else {
        format!("tail -n {} -- \"{}\"", lines, path)
    }
}

/// 按关键字过滤后取末尾 n 行（`grep -- kw path | tail -n n`）
///
/// Windows 侧用 `-SimpleMatch`（等价 `grep -F`）；Linux 的 `grep -- kw` 是 BRE，
/// 关键字含正则元字符时两者语义略有差异，但固定串语义更符合「关键字过滤」意图。
pub fn grep_tail(path: &str, keyword: &str, lines: u32, is_windows: bool) -> String {
    if is_windows {
        powershell(&format!(
            "Select-String -LiteralPath {p} -Pattern {kw} -SimpleMatch -Encoding UTF8 | Select-Object -Last {n} | ForEach-Object {{ $_.Line }}",
            p = ps_lit(path),
            kw = ps_lit(keyword),
            n = lines
        ))
    } else {
        format!("grep -- \"{}\" \"{}\" | tail -n {}", keyword, path, lines)
    }
}

/// 列目录（输出形状对齐 `ls -la --time-style=long-iso`）
///
/// Windows 无 unix 权限位与属主概念：首字符为类型（`d` 目录 / `l` 重解析点 / `-` 文件），
/// 其余权限位与链接数、属主、属组为占位；大小（目录记 0，与 long-iso 的目录项一致）、
/// 修改时间（`yyyy-MM-dd HH:mm`）、文件名为真值 —— 与 long-iso 列表逐字段对齐，解析器复用。
/// 目录型链接（junction/目录符号链接）按 `d` 处理（PowerShell 的 `PSIsContainer` 优先，
/// 且 `DirectoryInfo` 无 `Length`，否则会少一个字段导致该行被解析器丢弃）。
pub fn list_dir(path: &str, is_windows: bool) -> String {
    if is_windows {
        powershell(&format!(
            "$items = Get-ChildItem -LiteralPath {p} -Force; foreach ($i in $items) {{ if ($i.PSIsContainer) {{ $t = 'd'; $len = 0 }} else {{ $len = $i.Length; if ($i.Attributes -band [IO.FileAttributes]::ReparsePoint) {{ $t = 'l' }} else {{ $t = '-' }} }}; Write-Output ($t + '--------- 1 - - ' + $len + ' ' + $i.LastWriteTime.ToString('yyyy-MM-dd HH:mm') + ' ' + $i.Name) }}",
            p = ps_lit(path)
        ))
    } else {
        format!("ls -la --time-style=long-iso -- \"{}\"", path)
    }
}

/// 递归查找文件（`find <path> -maxdepth <n> -type f`，输出绝对路径）
///
/// Windows 的 `Get-ChildItem -Depth` 是「子目录层数」：`-Depth 0` 即只列直接子项，
/// 对应 `find -maxdepth 1`，故取 `max_depth - 1`。
pub fn find_files(path: &str, max_depth: u32, is_windows: bool) -> String {
    if is_windows {
        powershell(&format!(
            "Get-ChildItem -LiteralPath {p} -Force -Recurse -File -Depth {d} | ForEach-Object {{ $_.FullName }}",
            p = ps_lit(path),
            d = max_depth.saturating_sub(1)
        ))
    } else {
        format!("find \"{}\" -maxdepth {} -type f", path, max_depth)
    }
}

/// 按正则递归搜索文件内容（`grep -rn -E`，输出 `path:line:content`）
///
/// `include` 为文件名通配（对应 `--include=`），None/空表示不过滤。
/// `Select-String` 本身没有 `-Recurse`，递归由 `Get-ChildItem` 提供；
/// 无匹配时 PowerShell 退出码仍为 0（`grep` 为 1），调用方按输出为空归一。
pub fn grep_recursive(
    path: &str,
    pattern: &str,
    include: Option<&str>,
    is_windows: bool,
) -> String {
    match include.filter(|i| !i.trim().is_empty()) {
        Some(inc) if is_windows => powershell(&format!(
            "Get-ChildItem -LiteralPath {p} -Force -Recurse -File -Include {inc} | Select-String -Pattern {pat} -Encoding UTF8 | ForEach-Object {{ $_.Path + ':' + $_.LineNumber + ':' + $_.Line }}",
            p = ps_lit(path),
            inc = ps_lit(inc.trim()),
            pat = ps_lit(pattern)
        )),
        Some(inc) => format!(
            "grep -rn -E -- \"{}\" \"{}\" --include=\"{}\"",
            pattern,
            path,
            inc.trim()
        ),
        None if is_windows => powershell(&format!(
            "Get-ChildItem -LiteralPath {p} -Force -Recurse -File | Select-String -Pattern {pat} -Encoding UTF8 | ForEach-Object {{ $_.Path + ':' + $_.LineNumber + ':' + $_.Line }}",
            p = ps_lit(path),
            pat = ps_lit(pattern)
        )),
        None => format!("grep -rn -E -- \"{}\" \"{}\"", pattern, path),
    }
}

/// 删除文件（`rm -f` 语义：不提示、不因只读而失败）
pub fn remove(path: &str, is_windows: bool) -> String {
    if is_windows {
        powershell(&format!(
            "Remove-Item -LiteralPath {} -Force",
            ps_lit(path)
        ))
    } else {
        format!("rm -f -- \"{}\"", path)
    }
}

/// 写回文件内容（Linux 单条命令：base64 解码后重定向覆盖）
///
/// **仅 Linux**：Windows 的 `cmd.exe` 单行上限约 8191 字符，64KB 内容 base64 后
/// 约 87KB，无法单条下发（实测 `The command line is too long.`，退出码 1）。
/// Windows 目标改走本地临时文件 + 传输通道（SFTP / 插件 FileTransfer）落盘，
/// 见 `handler_context::ops_handlers::utils::write_remote_content`。
pub fn write_file_b64(path: &str, b64: &str) -> String {
    format!("echo '{}' | base64 -d > \"{}\"", b64, path)
}

/// 大文件采样命令：字节数 + 总行数 + 头/中/尾三个 8KB 段的 base64
///
/// 远端只提供字节，hash 由本地 `hash_content` 计算；段边界用独占行标记 + 单行 base64
/// 保证还原。Windows 侧用 `[IO.File]::OpenRead` 定位读取（不整文件载入内存），
/// `LINES` 用 `Measure-Object -Line` 计行（等价 Rust `lines().count()`，
/// 与 Linux `wc -l` 仅在「文件末尾无换行」时相差 1，与本地 ≤64KB 分支口径一致）。
pub fn sample_large_file(path: &str, is_windows: bool) -> String {
    if is_windows {
        powershell(&format!(
            "$p={p}; $fs=[IO.File]::OpenRead($p); $len=$fs.Length; $buf=New-Object byte[] {seg}; \
             Write-Output ('SIZE:' + $len); \
             Write-Output ('LINES:' + (Get-Content -LiteralPath $p -Encoding UTF8 | Measure-Object -Line).Lines); \
             Write-Output '{head}'; $fs.Position=0; $n=$fs.Read($buf,0,{seg}); Write-Output ([Convert]::ToBase64String($buf,0,$n)); \
             Write-Output '{mid}'; $fs.Position=[long][math]::Floor($len/2); $n=$fs.Read($buf,0,{seg}); Write-Output ([Convert]::ToBase64String($buf,0,$n)); \
             Write-Output '{tail}'; $fs.Position=[math]::Max(0,$len-{seg}); $n=$fs.Read($buf,0,{seg}); Write-Output ([Convert]::ToBase64String($buf,0,$n)); \
             $fs.Close()",
            p = ps_lit(path),
            seg = SEG_BYTES,
            head = SEG_HEAD_MARK,
            mid = SEG_MID_MARK,
            tail = SEG_TAIL_MARK
        ))
    } else {
        format!(
            "SIZE=$(stat -c%s -- \"{path}\"); printf 'SIZE:%s\\n' \"$SIZE\"; \
             LINES=$(wc -l < \"{path}\" 2>/dev/null); printf 'LINES:%s\\n' \"$LINES\"; \
             echo '{M_HEAD}'; head -c {seg} -- \"{path}\" | base64 | tr -d '\\n'; echo; \
             echo '{M_MID}'; tail -c +$((SIZE/2+1)) -- \"{path}\" | head -c {seg} | base64 | tr -d '\\n'; echo; \
             echo '{M_TAIL}'; tail -c {seg} -- \"{path}\" | base64 | tr -d '\\n'; echo",
            path = path,
            seg = SEG_BYTES,
            M_HEAD = SEG_HEAD_MARK,
            M_MID = SEG_MID_MARK,
            M_TAIL = SEG_TAIL_MARK,
        )
    }
}

/// 按命令行内容终止进程（`remoteStopExec` 的远程兜底）
///
/// Linux `pkill -TERM -f`（先转义单引号再截断 200 字符，与历史命令逐字节一致）；
/// Windows 无 SIGTERM，按命令行子串匹配后 `Stop-Process -Force`，并把自身进程
/// 及其整条祖先链排除（否则下发通道的 `cmd.exe`/插件宿主进程自身会命中模式而被误杀）。
pub fn terminate_by_command(pattern: &str, is_windows: bool) -> String {
    if is_windows {
        let pat = ps_lit(&pattern.chars().take(200).collect::<String>());
        powershell(&format!(
            "$pat={pat}; $self=$PID; $excl=@($self); $cur=$self; \
             for ($i=0; $i -lt 20; $i++) {{ $pp=(Get-CimInstance Win32_Process -Filter ('ProcessId=' + $cur) -ErrorAction SilentlyContinue).ParentProcessId; \
             if (-not $pp -or $pp -eq 0 -or $excl -contains $pp) {{ break }}; $excl += $pp; $cur = $pp }}; \
             Get-CimInstance Win32_Process | \
             Where-Object {{ $excl -notcontains $_.ProcessId -and $_.CommandLine -and $_.CommandLine.Contains($pat) }} | \
             ForEach-Object {{ Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }}"
        ))
    } else {
        let quoted = pattern.replace('\'', r"'\''");
        let quoted: String = quoted.chars().take(200).collect();
        format!("pkill -TERM -f '{}'", quoted)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Linux 命令必须与历史字符串逐字节一致（现有行为与测试依赖）
    #[test]
    fn linux_commands_unchanged() {
        assert_eq!(read_file("/a/b.txt", false), "cat -- \"/a/b.txt\"");
        assert_eq!(file_size("/a/b.txt", false), "stat -c%s -- \"/a/b.txt\"");
        assert_eq!(
            path_kind("/a", false),
            "if test -d \"/a\"; then echo DIR; else stat -c%s -- \"/a\"; fi"
        );
        assert_eq!(
            path_kind_or_new("/a", false),
            "if test -d \"/a\"; then echo DIR; else if test -e \"/a\"; then stat -c%s -- \"/a\"; else echo NEW; fi; fi"
        );
        assert_eq!(path_exists("/a", false), "test -e \"/a\"");
        assert_eq!(tail("/a", 100, false), "tail -n 100 -- \"/a\"");
        assert_eq!(
            grep_tail("/a", "kw", 20, false),
            "grep -- \"kw\" \"/a\" | tail -n 20"
        );
        assert_eq!(
            list_dir("/a", false),
            "ls -la --time-style=long-iso -- \"/a\""
        );
        assert_eq!(find_files("/a", 5, false), "find \"/a\" -maxdepth 5 -type f");
        assert_eq!(
            grep_recursive("/a", "err", None, false),
            "grep -rn -E -- \"err\" \"/a\""
        );
        assert_eq!(
            grep_recursive("/a", "err", Some(" *.log "), false),
            "grep -rn -E -- \"err\" \"/a\" --include=\"*.log\""
        );
        assert_eq!(remove("/a", false), "rm -f -- \"/a\"");
        assert_eq!(write_file_b64("/a", "QUJD"), "echo 'QUJD' | base64 -d > \"/a\"");
        assert_eq!(terminate_by_command("rm -rf /x", false), "pkill -TERM -f 'rm -rf /x'");
    }

    /// 大文件采样命令的 Linux 形态与历史 `fetch_remote_sample` 逐字节一致
    #[test]
    fn linux_sample_command_unchanged() {
        let cmd = sample_large_file("/a/b.log", false);
        assert!(cmd.contains("SIZE=$(stat -c%s -- \"/a/b.log\")"));
        assert!(cmd.contains("LINES=$(wc -l < \"/a/b.log\" 2>/dev/null)"));
        assert!(cmd.contains("head -c 8192 -- \"/a/b.log\" | base64 | tr -d '\\n'"));
        assert!(cmd.contains("tail -c +$((SIZE/2+1)) -- \"/a/b.log\""));
        assert!(cmd.contains("tail -c 8192 -- \"/a/b.log\""));
        assert!(cmd.contains(SEG_HEAD_MARK) && cmd.contains(SEG_MID_MARK) && cmd.contains(SEG_TAIL_MARK));
    }

    /// 单引号转义：Linux 命令里的路径闭合引号由注入校验兜底，PowerShell 侧双写转义
    #[test]
    fn ps_lit_escapes_single_quote() {
        assert_eq!(ps_lit("it's"), "'it''s'");
        assert_eq!(ps_lit("C:\\中文 目录\\a.txt"), "'C:\\中文 目录\\a.txt'");
    }

    /// Windows 命令统一形态：powershell 包装 + 无 `%` + `-LiteralPath` + 用户输入单引号包裹
    #[test]
    fn windows_commands_shape() {
        let path = "C:\\Program Files\\中文 目录\\a&b (x).txt";
        // 全部 PowerShell 命令：包装形态 + 无百分号（cmd 会展开 %VAR%）+ 路径用 -LiteralPath
        let path_cmds = [
            file_size(path, true),
            path_kind(path, true),
            path_kind_or_new(path, true),
            path_exists(path, true),
            tail(path, 50, true),
            grep_tail(path, "it's", 50, true),
            list_dir(path, true),
            find_files(path, 3, true),
            grep_recursive(path, "err|or", None, true),
            grep_recursive(path, "err", Some("*.log"), true),
            remove(path, true),
        ];
        for cmd in path_cmds
            .iter()
            .chain([sample_large_file(path, true), terminate_by_command("app.exe --serve", true)].iter())
        {
            assert!(
                cmd.starts_with("powershell -NoProfile -NonInteractive -Command \""),
                "{cmd}"
            );
            assert!(cmd.ends_with('"'), "{cmd}");
            assert!(!cmd.contains('%'), "{cmd}");
        }
        for cmd in path_cmds {
            // 路径一律字面量：Get-*/Test-* 用 -LiteralPath，.NET 直读用 [IO.File]
            assert!(cmd.contains("-LiteralPath"), "{cmd}");
        }
        assert!(read_file(path, true).contains("[IO.File]::ReadAllText("));
        // 用户输入一律单引号包裹（内部单引号双写）
        assert!(tail(path, 50, true).contains("Get-Content -LiteralPath 'C:\\Program Files\\中文 目录\\a&b (x).txt' -Tail 50"));
        assert!(grep_tail(path, "it's", 5, true).contains("-Pattern 'it''s' -SimpleMatch"));
    }

    /// find 的 maxdepth→-Depth 换算（-Depth 为子目录层数）
    #[test]
    fn windows_find_depth_mapping() {
        assert!(find_files("C:\\a", 1, true).contains("-Depth 0"));
        assert!(find_files("C:\\a", 5, true).contains("-Depth 4"));
        // 非法入参不产生负数
        assert!(find_files("C:\\a", 0, true).contains("-Depth 0"));
    }

    /// 终止命令：Windows 侧排除自身与祖先链，且一轮内不出现未转义的模式文本
    #[test]
    fn windows_terminate_excludes_ancestors() {
        let cmd = terminate_by_command("evil'thing", true);
        assert!(cmd.contains("$pat='evil''thing'"));
        assert!(cmd.contains("$excl=@($self)"));
        assert!(cmd.contains("ParentProcessId"));
        assert!(cmd.contains("Stop-Process -Id $_.ProcessId -Force"));
    }
}