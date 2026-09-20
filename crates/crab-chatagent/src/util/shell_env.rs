//! 本机 Shell 环境探测
//!
//! 模型生成的命令以 Unix 语法为主（`ls`、`&&`、`$0`），Windows 上交给 cmd.exe
//! 执行会大量报「不是内部或外部命令」。因此 Windows 下优先探测 Git Bash
//! （Unix 语义完整；bash.exe 由 MSYS 运行时自动把 `/usr/bin`、`/mingw64/bin`
//! 前置到 PATH，继承的 Windows PATH 会转为 `/c/...` 形式追加在后，
//! 无需手动拼接），回退系统自带 PowerShell，最后才是 cmd.exe。
//!
//! 注意：不使用 PATH 中裸的 `bash` —— 那可能是 WSL 的 bash.exe，
//! 文件系统与宿主机不一致。

use std::path::PathBuf;
use std::sync::OnceLock;

/// 本机 Shell 类型
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LocalShell {
    /// Git Bash，携带 bash.exe 完整路径
    GitBash(PathBuf),
    /// Windows PowerShell，携带 powershell.exe 完整路径
    PowerShell(PathBuf),
    /// cmd.exe
    Cmd,
    /// 类 Unix 平台的 sh
    Sh,
}

impl LocalShell {
    /// 进程级单例：探测结果缓存，命令执行与系统提示词共用同一结论
    pub fn global() -> &'static LocalShell {
        static SHELL: OnceLock<LocalShell> = OnceLock::new();
        SHELL.get_or_init(|| {
            #[cfg(target_os = "windows")]
            {
                Self::detect_windows()
            }
            #[cfg(not(target_os = "windows"))]
            {
                LocalShell::Sh
            }
        })
    }

    #[cfg(target_os = "windows")]
    fn detect_windows() -> LocalShell {
        if let Some(bash) = find_git_bash() {
            return LocalShell::GitBash(bash);
        }
        if let Some(pwsh) = find_powershell() {
            return LocalShell::PowerShell(pwsh);
        }
        LocalShell::Cmd
    }

    /// 拼装启动 argv：`argv("echo hi")` → `[<shell>, "-c"|"​/C", "echo hi"]`
    pub fn argv(&self, command: &str) -> Vec<String> {
        match self {
            LocalShell::GitBash(bash) => vec![
                bash.to_string_lossy().into_owned(),
                "-c".to_string(),
                command.to_string(),
            ],
            LocalShell::PowerShell(pwsh) => {
                let mut argv = vec![
                    pwsh.to_string_lossy().into_owned(),
                    "-NoLogo".to_string(),
                    "-NoProfile".to_string(),
                    "-NonInteractive".to_string(),
                    "-ExecutionPolicy".to_string(),
                    "Bypass".to_string(),
                    "-Command".to_string(),
                ];
                argv.push(format!("{}{}", POWERSHELL_UTF8_PREFIX, command));
                argv
            }
            LocalShell::Cmd => vec!["cmd".to_string(), "/C".to_string(), command.to_string()],
            LocalShell::Sh => vec!["sh".to_string(), "-c".to_string(), command.to_string()],
        }
    }

    /// 系统提示词中描述本机命令环境的文案，与 `argv` 的实际执行环境一致
    pub fn prompt_description(&self) -> &'static str {
        match self {
            LocalShell::GitBash(_) => {
                "命令环境 bash（Git Bash），直接使用 Unix 命令（ls/grep/cat/sed 等均可用）"
            }
            LocalShell::PowerShell(_) => {
                "命令环境 Windows PowerShell，可用 ls/pwd/cat 等 Unix 别名与 Get-ChildItem/Get-Content 等 cmdlet；连接多个命令用 `;`（不支持 `&&`）"
            }
            LocalShell::Cmd => "命令环境 cmd.exe（避免 bash 专有语法，列目录用 dir、查看文件用 type）",
            LocalShell::Sh => "命令环境 sh",
        }
    }
}

/// PowerShell 输出统一转 UTF-8 的前缀（中文 Windows 默认按 GBK 输出）
const POWERSHELL_UTF8_PREFIX: &str =
    "[Console]::OutputEncoding = [System.Text.Encoding]::UTF8; $OutputEncoding = [System.Text.Encoding]::UTF8; ";

/// 探测 Git Bash：常见安装路径优先，再沿 PATH 中的 git.exe 推导安装根目录；
/// 绝不使用裸 `bash`（可能是 WSL 的 bash.exe）
#[cfg(target_os = "windows")]
fn find_git_bash() -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(dir) = std::env::var_os("ProgramFiles") {
        candidates.push(PathBuf::from(dir).join(r"Git\bin\bash.exe"));
    }
    if let Some(dir) = std::env::var_os("ProgramFiles(x86)") {
        candidates.push(PathBuf::from(dir).join(r"Git\bin\bash.exe"));
    }
    if let Some(dir) = std::env::var_os("LocalAppData") {
        candidates.push(PathBuf::from(dir).join(r"Programs\Git\bin\bash.exe"));
    }
    if let Some(home) = std::env::var_os("USERPROFILE") {
        candidates.push(PathBuf::from(home).join(r"scoop\apps\git\current\bin\bash.exe"));
    }
    candidates.retain(|p| p.is_file());
    if let Some(found) = candidates.into_iter().next() {
        return Some(found);
    }
    let git_exe = git_exe_on_path()?;
    bash_beside_git(&git_exe)
}

/// 从 git.exe 路径向上最多 4 级查找 bin\bash.exe / usr\bin\bash.exe
/// （兼容 `<root>\cmd\git.exe`、`<root>\bin\git.exe`、`<root>\mingw64\bin\git.exe` 等布局）
#[cfg(target_os = "windows")]
fn bash_beside_git(git_exe: &std::path::Path) -> Option<PathBuf> {
    let mut dir = git_exe.parent()?.to_path_buf();
    for _ in 0..4 {
        for tail in [r"bin\bash.exe", r"usr\bin\bash.exe"] {
            let candidate = dir.join(tail);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
        dir = dir.parent()?.to_path_buf();
    }
    None
}

#[cfg(target_os = "windows")]
fn git_exe_on_path() -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join("git.exe"))
        .find(|p| p.is_file())
}

/// 探测系统 PowerShell（System32 固定位置），返回完整路径
#[cfg(target_os = "windows")]
fn find_powershell() -> Option<PathBuf> {
    let exe = std::env::var_os("SystemRoot")
        .map(|root| PathBuf::from(root).join(r"System32\WindowsPowerShell\v1.0\powershell.exe"))?;
    exe.is_file().then_some(exe)
}

#[cfg(all(test, target_os = "windows"))]
mod tests {
    use super::*;

    #[test]
    fn global_shell_argv_is_well_formed() {
        let shell = LocalShell::global();
        let argv = shell.argv("echo hi");
        assert!(argv.len() >= 3, "argv too short: {argv:?}");
        let exe = argv[0].to_lowercase();
        assert_ne!(exe, "bash", "不允许裸 bash（可能是 WSL）: {argv:?}");
        let last = argv[argv.len() - 1].clone();
        assert!(last.contains("echo hi"), "命令缺失: {argv:?}");
    }

    #[test]
    fn installed_git_bash_is_preferred() {
        if find_git_bash().is_some() {
            assert!(matches!(*LocalShell::global(), LocalShell::GitBash(_)));
        }
    }

    #[test]
    fn bash_beside_git_supports_common_layouts() {
        let base = std::env::temp_dir().join(format!("axiom-shell-env-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);

        // <root>\cmd\git.exe + <root>\bin\bash.exe（Git for Windows 典型布局）
        let root = base.join("typical");
        std::fs::create_dir_all(root.join("cmd")).unwrap();
        std::fs::create_dir_all(root.join("bin")).unwrap();
        std::fs::write(root.join(r"cmd\git.exe"), b"").unwrap();
        std::fs::write(root.join(r"bin\bash.exe"), b"").unwrap();
        assert_eq!(
            bash_beside_git(&root.join(r"cmd\git.exe")),
            Some(root.join(r"bin\bash.exe"))
        );

        // <root>\mingw64\bin\git.exe + <root>\usr\bin\bash.exe（MSYS 完整布局）
        let root = base.join("msys");
        std::fs::create_dir_all(root.join(r"mingw64\bin")).unwrap();
        std::fs::create_dir_all(root.join(r"usr\bin")).unwrap();
        std::fs::write(root.join(r"mingw64\bin\git.exe"), b"").unwrap();
        std::fs::write(root.join(r"usr\bin\bash.exe"), b"").unwrap();
        assert_eq!(
            bash_beside_git(&root.join(r"mingw64\bin\git.exe")),
            Some(root.join(r"usr\bin\bash.exe"))
        );

        let _ = std::fs::remove_dir_all(&base);
    }
}
