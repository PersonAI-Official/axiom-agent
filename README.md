# axiom运维智能体

#### 介绍
axiom运维智能体（Axiom Agent）—— Linux 服务器运维智能体（桌面端）。用户通过自然语言对话驱动 Linux 服务器运维：意图识别 → 命令生成 → 安全分级审查 → SSH 执行 → 结果解读，辅以资产看板、监控与审计。

#### 软件架构

- `front/` —— 前端：Vue 3 + TypeScript + Vite + Pinia + Tailwind CSS。
  - 纯浏览器启动（`yarn dev`）时使用内置 Mock 数据（`front/src/mock/`），无需后端即可预览全部页面样式。
  - 在 Tauri 桌面环境中自动切换为 IPC 调用 Rust 后端（`front/src/api/`）。
- `src-tauri/` —— 桌面后端：Tauri 2 + Rust。
  - `commands/` IPC 命令层（servers / chat / audit / dashboard / settings）
  - `db/` SQLite（rusqlite bundled）本地持久化（服务器资产、会话、审计、设置、监控采样）
  - `ssh.rs` SSH 连接与命令执行（ssh2）
  - `safety.rs` 命令风险分级（forbidden / high / low / readonly）
  - `llm/` OpenAI 兼容大模型客户端（未配置 API Key 时回退本地规则引擎）
- 移动端：复用 person-ai-rust 项目的 uni-app 移动端，本仓库不涉及。

#### 安装教程

1. 安装依赖：Node.js + yarn、Rust 工具链（1.77+）、Windows 需 WebView2（Win11 自带）；macOS 打包需 macOS 11+ 与 Xcode Command Line Tools（`xcode-select --install`）。打包额外需要 `cargo-tauri` CLI 与 `sccache`（Windows：`winget install sccache`；macOS：`brew install sccache`）。
2. `cd front && yarn install`
3. 桌面端首次编译：`cd src-tauri && cargo build`

#### 使用说明

1. **纯前端预览（Mock 数据）**：`cd front && yarn dev`，浏览器访问 http://localhost:5173
2. **桌面端开发**：`cd src-tauri && cargo tauri dev`（自动拉起前端 dev server 并打开桌面窗口）
3. **桌面端打包**：
   - Windows：根目录 `package.bat`（NSIS 安装包 exe，产物 `src-tauri/target/release/bundle/nsis/`；需已安装 sccache）
   - macOS：根目录 `./package-macos.sh`（dmg 安装包，Intel + Apple Silicon 双架构，需在 macOS 上执行，可选参数 `arm64` / `x64` 仅打单架构；需已安装 sccache，默认不签名，正式分发设 `SIGNING_IDENTITY` 环境变量，见脚本头部说明）
4. 配置大模型（可选）：桌面端设置中填入 OpenAI 兼容接口的 Base URL / API Key / Model；不配置则使用内置规则引擎生成命令。

#### 参与贡献

1.  Fork 本仓库
2.  新建 Feat_xxx 分支
3.  提交代码
4.  新建 Pull Request


#### 特技

1.  使用 Readme\_XXX.md 来支持不同的语言，例如 Readme\_en.md, Readme\_zh.md
2.  Gitee 官方博客 [blog.gitee.com](https://blog.gitee.com)
3.  你可以 [https://gitee.com/explore](https://gitee.com/explore) 这个地址来了解 Gitee 上的优秀开源项目
4.  [GVP](https://gitee.com/gvp) 全称是 Gitee 最有价值开源项目，是综合评定出的优秀开源项目
5.  Gitee 官方提供的使用手册 [https://gitee.com/help](https://gitee.com/help)
6.  Gitee 封面人物是一档用来展示 Gitee 会员风采的栏目 [https://gitee.com/gitee-stars/](https://gitee.com/gitee-stars/)
