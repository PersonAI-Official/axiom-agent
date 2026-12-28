# 桌面安装包发布

`.github/workflows/build.yml` 在推送 tag 或手动触发（`workflow_dispatch`，输入要重建的 tag 名）时运行，不运行 lint、类型检查或测试，也不依赖其他 CI。前端打包设置 `AXIOM_SKIP_LINT=1`，跳过 Vite 中的 ESLint 自动修复。

```mermaid
flowchart LR
    T[推送 tag 或手动触发] --> M[macOS Apple Silicon · dmg]
    T --> L[Linux x64 · AppImage / deb / rpm]
    M --> R[全部成功：收集安装包并生成 SHA256SUMS]
    L --> R
    R --> D[创建草稿并上传附件]
    D --> P[公开 GitHub Release]
```

矩阵关闭了 fail-fast：任一平台失败不会取消其他平台，便于一次看到全部结果，但只有启用平台全部成功才会进入 Release。Linux 与 macOS 的安装包必须存在且非空；Windows 任务当前暂时禁用，若其产物不存在则跳过，存在时照常纳入发布。缺包、重名或上传失败会中止发布。上传全部成功后才公开 Release；上传失败可能保留未公开的草稿，重跑发布前需删除该草稿。

构建使用的 tag（推送 tag 时的 `GITHUB_REF_NAME`，手动触发时为输入的 `tag`）必须与根 `Cargo.toml`、`src-tauri/Cargo.toml`、`front/package.json`、`front/package-lock.json` 中的版本完全一致，例如 `1.14.0`，不加 `v`。tag 不符时直接失败，不会修改源码版本。

| 平台 | 构建环境 | Rust 目标 | 安装包 |
| --- | --- | --- | --- |
| macOS Apple Silicon | `macos-15` | `aarch64-apple-darwin` | `.dmg` |
| Windows 11 x64（暂时禁用） | `windows-2022` | `x86_64-pc-windows-msvc` | NSIS `.exe` |
| Linux x64 | `ubuntu-24.04` | `x86_64-unknown-linux-gnu` | `.AppImage`、`.deb`、`.rpm` |

Windows 任务在 `build.yml` 的矩阵中暂时注释停用，恢复构建时取消注释并重新启用对应平台即可；其发布校验已支持有/无 Windows 产物两种情况。Linux 安装包以 Ubuntu 24.04 的系统库为基线。macOS 固定使用 `macos-15`（arm64）：`macos-latest` 当前对应 macOS 26，曾两次因托管 arm64 runner 容量不足在 15 分钟后取不到机器而失败。

工具链与 Tron 一致，使用 Node 24、Rust 1.95.0、sccache 和 Cargo 缓存。前端沿用现有锁文件，以 `npm ci --legacy-peer-deps` 安装；当前 Shiki 4 与 Markdown 组件声明的 Shiki 3 peer 范围存在冲突，普通 `npm ci` 无法通过。额外安装 Python 3.13、JDK 21，调用现有脚本准备带校验的 JRE 和 JDBC 驱动。macOS 和 Linux 只携带 JRE/JDBC，不把仓库中的 Windows Node/Python/uv 可执行文件装进去；这些平台的 MCP Node/Python/uv 沿用系统运行时。

安装包保留为 Actions artifact 14 天，同时作为附件上传 GitHub Release。Release 与 Tron 一致标记为 prerelease，并自动生成说明。发布使用内置 `GITHUB_TOKEN` 的 `contents: write` 权限，无需额外 Token。

macOS 通过 `tauri.macos.conf.json` 的 `signingIdentity: "-"` 对 `.app` 做 ad-hoc 签名，CI 不传 `--no-sign`，并在打包后校验签名完整性及 ad-hoc 类型。此签名无需 Apple 证书，不做公证；下载后首次运行仍可能需要在「隐私与安全性」中放行。正式分发可接入 Developer ID 证书与公证凭据。

Windows 和 Linux 保持 `--no-sign`。Windows 安装包未经签名，不依赖本机 Certum 证书；需要正式签名时，应接入 CI 可用的证书与凭据，再移除 Windows 的该参数。

`libsimple` 与 `vec` 在 `resources/` 下同时保存了各平台的本地库。此前各平台会把全部平台的 `.so`/`.dll`/`.dylib` 一起打进安装包；Linux AppImage 里混入 Android 的 `libsimple.so` 与 `vec0.so` 后，linuxdeploy 扫描 AppDir 时对它们执行 `ldd` 得到退出码 1，抛出 `Failed to run ldd: exited with code 1`，表现为 `failed to run linuxdeploy`。现在 `tauri.linux.conf.json`、`tauri.macos.conf.json`、`tauri.windows.conf.json` 只为当前平台保留对应的 `libsimple` 库、`vec0` 库和词典，其余平台目录用 `null` 排除。

内置的 JRE 原生库 `RPATH` 为 `$ORIGIN`，却依赖位于 `lib/server` 的 `libjvm.so`；平时由 java 启动器设置库路径，但 linuxdeploy 会直接对 AppDir 内每个 ELF 执行 `ldd`，因此报 `Could not find dependency: libjvm.so`。Linux 打包步骤现在把 AppDir 内 JRE 的 `lib` 与 `lib/server` 加入 `LD_LIBRARY_PATH`（编译发生在 AppDir 创建之前，不受影响），使 `ldd` 能解析这些库。

CI 传入 `--verbose`，失败时保留 linuxdeploy 的完整输出（非 verbose 模式下 bundler 只报 `failed to run linuxdeploy`，看不到真正错误）；并在打包失败后输出磁盘与工具缓存信息用于排查。
