<div align="center">

<img src="app-icon.png" width="96" alt="Axiom Agent" />

# Axiom Agent · axiom 运维智能体

**用一句自然语言，完成一次可审计的服务器运维**

[![License](https://img.shields.io/badge/license-AGPL--3.0-blue?style=flat-square)](LICENSE)
![Version](https://img.shields.io/badge/version-1.13.0-2ea44f?style=flat-square)
[![Rust](https://img.shields.io/badge/Rust-1.85%2B-dea584?style=flat-square&logo=rust&logoColor=white)](https://www.rust-lang.org/)
[![Tauri](https://img.shields.io/badge/Tauri-2-24C8DB?style=flat-square&logo=tauri&logoColor=white)](https://tauri.app/)
[![Vue](https://img.shields.io/badge/Vue-3-42B883?style=flat-square&logo=vue.js&logoColor=white)](https://vuejs.org/)
![Platform](https://img.shields.io/badge/platform-Windows%20%7C%20macOS%20%7C%20Linux-lightgrey?style=flat-square)

[快速开始](#快速开始) · [核心能力](#核心能力) · [工作原理](#工作原理) · [参与贡献](#参与贡献) · [English](README.en.md)

</div>

---

Axiom Agent 是一个**本地运行的桌面运维智能体**。你用自然语言描述问题，它自己完成「理解意图 → 选择工具 → 风险判定 → 执行 → 观察结果 → 收敛结论」的闭环：登录服务器、巡检隐患、定位故障、执行修复、生成报告。

- **零侵入纳管**：目标机只需要标准 SSH（或客户端插件 gRPC），不装 Agent、不改配置；支持 Linux 与 Windows 主机（Windows 走 OpenSSH + PowerShell）。
- **安全可逆**：命令与 SQL 五级风险分级、人工确认阈值、变更前备份、全链路审计；变更全程可追溯，文件变更可一键回滚。
- **数据本地化**：资产、指标、会话、审计、记忆、知识图谱全部落在本机 SQLite；桌面端不启动任何 HTTP 服务，只走 Tauri IPC。
- **智能体原生自研**：ReAct 循环、工具调度、上下文管理、四级记忆、向量检索、知识图谱、子智能体全部由 Rust 原生实现，不依赖 LangChain 等 AI 框架；大模型仅作为推理后端经 OpenAI 兼容协议接入。

> **项目状态**：当前版本 **v1.13.0**，处于活跃迭代期。本仓库只包含桌面端；默认云端服务（设备授权、模型网关、远程技能、皮肤市场、版本更新）由项目方提供，**服务端实现不在本仓库内**。若你有自建服务端，可在配置中替换服务端地址。
>
> **已知限制**：单用户桌面应用，暂无 Web 版与多租户；首次使用需完成设备授权；对话上下文会发送到你所选择的模型服务（本地模型或自建网关可避免外发）。

**目录**：[界面预览](#界面预览) · [核心能力](#核心能力) · [工作原理](#工作原理) · [技术栈](#技术栈) · [项目结构](#项目结构) · [快速开始](#快速开始) · [首次使用](#首次使用) · [数据与配置](#数据与配置) · [常见问题](#常见问题) · [设计文档](#设计文档) · [参与贡献](#参与贡献) · [开源许可](#开源许可)

## 界面预览

| 运维仪表盘 | 对话运维 |
| :---: | :---: |
| ![运维仪表盘](docs/images/dashboard.png) | ![对话运维](docs/images/chat.png) |
| 资源水位、告警与隐患一屏总览 | 自然语言驱动，工具调用过程可展开复看 |

| 危险扫描 | 自动化 |
| :---: | :---: |
| ![危险扫描](docs/images/scan.png) | ![自动化](docs/images/schedule.png) |
| 200+ 条只读规则，按平台与类型筛选 | 内置采集/聚合/告警/扫描任务与运维模板 |

## 核心能力

### 1. 对话式运维（ReAct）

- 自然语言下达指令，智能体在「思考 → 行动 → 观察」循环中自主选择工具、多轮取证并收敛结论；
- 内置 **153 个工具、25 个分类**，其中 **64 个运维专用工具**：服务器资产 7、中间件与应用 7、依赖拓扑 4、监控告警 4、可观测 10、远程执行 3、远程文件 12、远程备份 3、数据库数据源 14；
- 支持虚拟子智能体委派：复杂故障可拆分给多个子智能体并行分析，再汇总裁决；进程重启后可恢复被中断的委派；
- 会话可绑定目标服务器/数据源白名单，智能体只操作本次授权的对象。

### 2. 服务器资产与接入

- 主机增删改查、标签/位置管理、分组与动态分组、批量连接测试、发行版自动识别；
- 三种接入方式：密码、私钥（russh 异步连接池 + SFTP）、客户端插件（gRPC 直连内网）；
- SSH 加固类操作内置约束：只改不影响既有登录通道的项，变更前备份、变更后语法校验与登录复核。

### 3. 自动化巡检与危险扫描

- 内置 **213 条只读扫描规则**：Linux 150 条、Windows 55 条、数据库 SQL 巡检 8 条；覆盖安全基线、故障、异常隐患、病毒/恶意程序四类；
- 规则按目标平台自动下发，支持逐条启停、重规则（全盘遍历等）默认关闭、定时扫描；
- 命中结果落库为「隐患」，聚合进入告警；复扫消失自动消除，避免噪音堆积；
- 扫描发现异常可自动交给智能体定位，排查结论即时写入告警分析报告。

### 4. 指标监控与告警

- 后台周期采集 CPU / 内存 / 磁盘 / 网络 / 磁盘 IO / 延迟丢包 / loadavg / 连接数 / 句柄等指标；
- 三重判定：阈值告警 + 滑动窗口突增检测 + 服务/容器状态基线对比；采集连续失败判定主机失联；
- 告警自动联动智能体排查；排查成功即生成一份分析报告（正文即最终结论，一天可多份）；
- 可开启「告警自动修复」：仅在配置的场景范围内执行，且受最高可自动执行风险等级限制，超限直接拒绝并留审计；
- 趋势预测（线性回归 + 3σ）提前预警磁盘耗尽等容量隐患。

### 5. 数据库数据源运维

- 适配器模式接入 **11 种数据库**：MySQL、MariaDB、PostgreSQL、SQLite、MSSQL、Doris、万里 GreatDB、OceanBase、达梦 8、人大金仓 KingbaseES、Oracle（后四者经自研 JDBC 桥）；
- 连接池、连接测试、凭证 AES-256-GCM 加密（主密钥 `secret.key` 不落库）；
- SQL 五级风险判定 + 人工确认 + 全量审计；支持慢 SQL、死锁与锁等待、会话管理、KILL 会话、运行期最大连接数调整；
- 七大类数据库指标采集、阈值告警与数据库安全巡检。

### 6. 安全与可逆

- **五级风险分级**：safe / low / medium / high / critical，逐条给出命令解释与影响说明；阈值可按工具独立配置；
- 无人值守流程（定时巡检、告警联动）中，超过执行等级上限的操作**直接拒绝**并记录审计；模型不可用时保守回退 high；
- **备份先行**：远程文件写入/替换/删除前自动备份原内容，支持版本查看与一键恢复；
- **全链路审计**：谁、何时、哪台机器、执行了什么、结果如何，全部落库（运维审计 + SQL 执行记录）；
- 提示词层对删库、删系统盘等灾难级操作直接拒绝，与风险判定形成双保险。

### 7. 报告与通知

- 告警分析报告（Markdown，可导出）与日/周/月运维报表（Excel）：主机概览、告警趋势、SLA/MTTR、操作热力、健康排名；
- 周期报表的统计口径来自真实落库的审计日志、扫描隐患与指标趋势；告警分析结论同样基于真实工具输出，避免凭空生成；
- 通知渠道：桌面通知、Webhook、邮件；消息渠道运行时支持企业微信、飞书、微信。

### 8. 自动化与扩展

- 自研 5 字段 cron 引擎，定时巡检任务由智能体自主驱动；内置采集/聚合/告警/扫描/预测/报表等系统任务，提供开箱即用的运维任务模板；
- 技能库：内置技能、远程技能仓库、AI 技能提炼（把可复用的排查套路沉淀成技能）；
- MCP 客户端：stdio / HTTP 方式接入外部工具；
- 桌面端特性：8 套内置皮肤 + 皮肤设计器/市场、自定义看板组件、快捷键、初级/中级/高级三档使用等级、单实例运行、托盘常驻、应用自更新；
- 命令行模式：不开界面也能对话、续跑被 askUser 暂停的会话（需已配置模型）。

## 工作原理

```
用户自然语言
  │
  ▼
ReAct 循环（crab-reactmodel，全部自研）
思考 → 选择工具 → 执行 → 观察结果 → 继续思考 …… 直到收敛
  │
  ├─ 只读查询 ──────────── 资产 / 指标 / 告警 / 拓扑 / 可观测
  ├─ 远程执行与文件变更 ── 五级风险判定 → 确认 → SSH 执行
  ├─ 数据库执行 ────────── SQL 五级风险判定 → 确认 → 数据源执行
  │
  ▼
本地 SQLite 落库（资产 / 指标 / 审计 / 记忆 / 知识图谱 / 报告）
  │
  └─→ 下一轮上下文 · 告警分析报告 · 周期报表 · 长期记忆
```

分层结构：

```
前端 front/（Vue 3 + TypeScript · Tauri WebView）
└─ /ops 运维工作台（仪表盘 / 对话 / 扫描 / 报表 / 设置 …）
      │
      │ Tauri IPC（300 个命令 · 无本地 HTTP 服务）
      ▼
Rust 后端 src-tauri/
├─ commands/  300 个命令 → config/ 业务引擎
│  ├─ SSH / 数据源 / Shell 连接池 · MCP / 渠道运行时
│  ├─ 指标采集与聚合 · 告警分析 · 扫描引擎 · 预测 · 报表 · 备份 · 通知
│  └─ 命令与 SQL 风险判定 · 人工确认 · 审计
├─ 智能体引擎 crates/（全部自研）
│  ├─ crab-reactmodel   ReAct 循环
│  ├─ crab-chatagent    工具分类与调度 · 153 个工具 · 子智能体 · 技能 · 定时
│  └─ crab-chatmodel / crab-embedding  模型与向量化抽象
└─ crab-storage   SQLite（data/axiom-agent.db）
   ├─ 实体 + mapper · FTS5(trigram) 全文索引 · sqlite-vec 向量索引
   └─ 知识图谱 · 四级记忆 · 会话 · 指标时序 · 审计
```

## 技术栈

| 层 | 选型 |
| --- | --- |
| 桌面框架 | Tauri 2.11（Rust 后端 + WebView2 / WKWebView / WebKitGTK） |
| 前端 | Vue 3.5 · TypeScript 5.8 · Vite 8 · Pinia · Vue Router · Element Plus · SCSS · Mermaid / KaTeX / Shiki |
| 智能体 | 自研 ReAct 引擎 + 智能体框架（工具调度、上下文管理、四级记忆、知识图谱、子智能体） |
| 存储 | SQLite（rusqlite bundled）· FTS5 trigram 全文索引 · sqlite-vec 向量索引 |
| SSH / SFTP | russh / russh-sftp（纯 Rust 异步，无 OpenSSL 依赖） |
| 数据库 | MySQL / MariaDB / PostgreSQL / SQLite / MSSQL / Doris / 万里 GreatDB 原生客户端 + 自研 JDBC 桥（OceanBase / 达梦 / 人大金仓 / Oracle） |
| 模型接入 | OpenAI 兼容协议；支持内置供应商目录与自定义地址（Ollama、LM Studio、vLLM 等），或使用远程模型网关 |
| 打包 | NSIS（Windows）· dmg（macOS，Intel + Apple Silicon）· deb（Linux） |

## 项目结构

```
axiom-agent
├─ front/                    Vue 3 前端：浏览器 Mock 预览与 Tauri WebView 共用
│  └─ src/
│     ├─ views/ops/          运维页面、设置面板、组件与 Pinia store
│     ├─ api/                Tauri IPC 封装
│     └─ mock/               纯前端预览用 Mock 数据
├─ src-tauri/                Tauri 桌面端（Rust）
│  └─ src/
│     ├─ commands/           300 个 IPC 命令（chat / ops / datasource / config …）
│     ├─ config/             业务引擎（SSH、采集、告警、扫描、预测、报表、备份、通知）
│     ├─ handler_context/    智能体工具实现（含 ops_handlers 六组运维 handler）
│     ├─ cli/                命令行模式
│     └─ updater/            版本检查与自更新
├─ crates/                   8 个 workspace crate（应用主体在 src-tauri）
├─ resources/                提示词、内置技能/皮肤、分词与向量扩展、MCP 运行时
├─ migrations/               SQLite 基线迁移（首启一次性执行）
├─ jdbc-bridge/              JDBC 数据源桥（Java，按连接拉起子进程）
├─ scripts/                  图标生成、JDBC 运行时准备
├─ docs/                     设计文档（01–17）与截图
├─ package.bat               Windows 打包（NSIS）
├─ package-macos.sh          macOS 打包（dmg，双架构）
└─ package-linux.sh          Linux 打包（deb）
```

| workspace 成员 | 职责 |
| --- | --- |
| `axiom-agent-desktop`（`src-tauri/`） | Tauri 应用主体：命令层、业务引擎、托盘、更新器 |
| `crab-storage` | SQLite 存储：实体与 mapper、连接池、FTS/向量扩展加载 |
| `crab-chatagent` | 智能体框架：工具分类与调度、子智能体、技能、定时任务、系统提示词 |
| `crab-reactmodel` | ReAct 循环引擎：思考-行动-观察迭代、事件与协议 |
| `crab-chatmodel` | 聊天模型抽象与各厂商实现 |
| `crab-embedding` | 向量化模型抽象与实现（知识库、技能检索） |
| `crab-channels` | 消息渠道运行时：企业微信 / 飞书 / 微信 |
| `crab-mcp` | MCP 客户端运行时：stdio / HTTP 连接与工具桥接 |
| `crab-skin` | 皮肤管理：安装、激活、导入导出、内置皮肤播种 |

## 快速开始

> 只想安装使用？请先查看仓库的 Releases（发行版）页面是否已提供对应平台的安装包；以下为从源码构建的完整步骤。

### 环境要求

| 依赖 | 版本 / 说明 |
| --- | --- |
| Node.js | `^20.19.0` 或 `>=22.12.0`（Vite 8 要求），推荐 22 LTS |
| 包管理器 | yarn 1.22（`package.json` 已固定 `yarn@1.22.22`） |
| Rust | stable ≥ 1.85（由依赖的最低支持版本决定，推荐最新 stable） |
| Tauri CLI | 可选：`cargo install tauri-cli --version "^2"`；也可直接用仓库内 CLI |
| sccache | 构建依赖：`.cargo/config.toml` 通过 `rustc-wrapper` 全局启用；未安装时 cargo 构建会失败（见常见问题） |
| Windows | WebView2 Runtime（Win11 自带）、Visual Studio Build Tools（MSVC + Windows SDK） |
| macOS | macOS 11+、Xcode Command Line Tools（`xcode-select --install`） |
| Linux | GTK 3、WebKitGTK 4.1、Ayatana AppIndicator、librsvg、OpenSSL、clang、mold |

首次使用请先安装 yarn：`npm install -g yarn`。

Ubuntu / Debian 的 Linux 构建依赖：

```bash
sudo apt install build-essential curl wget file libssl-dev libgtk-3-dev \
  libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev patchelf clang mold
```

### 1. 获取代码

```bash
git clone https://gitee.com/person-ai/axiom-agent.git
cd axiom-agent
```

### 2. 安装前端依赖

```bash
cd front
yarn install
cd ..
```

### 3. 启动桌面端开发环境

```bash
cargo tauri dev
# 未安装 cargo-tauri 时，使用仓库内的 Tauri CLI：
node front/node_modules/@tauri-apps/cli/tauri.js dev
```

首次编译需要下载并编译大量 Rust 依赖（视机器而定，通常 10–30 分钟）。开发态数据固定写入 `target/<profile>/data/`，不会污染源码目录。

### 4. 只预览前端（Mock 数据，无需 Rust 后端）

```bash
cd front
yarn dev:mock
```

打开 <http://127.0.0.1:8083> 即可用内置假数据浏览全部页面，适合调 UI。端口被占用时 Vite 会自动 +1，并把实际端口写入 `src-tauri/.vite-dev-port`。

### 5. 打包安装包

推送版本 tag 后，GitHub Actions 会并行构建 macOS Apple Silicon、Windows x64、Linux x64 安装包，全部成功后自动发布 GitHub Release。流程与版本要求见 [桌面安装包发布](docs/desktop-release.md)。

| 平台 | 命令 | 产物 |
| --- | --- | --- |
| Windows | `package.bat` | `target/release/bundle/nsis/*.exe`（NSIS 安装包） |
| macOS | `./package-macos.sh`（或 `arm64` / `x64`） | `target/<arch>-apple-darwin/release/bundle/dmg/*.dmg` |
| Linux | `./package-linux.sh` | `target/release/bundle/deb/*.deb` |

- 仓库通过 `.cargo/config.toml` 的 `rustc-wrapper` **全局启用 sccache**，任何 cargo 构建（含打包）都需要它。安装：Windows `winget install sccache`、macOS `brew install sccache`、其他平台 `cargo install sccache`；不想使用时删除该行配置即可（删除前打包脚本的 `NO_SCCACHE=1` 不会生效）。
- 三个脚本都会调用 `python scripts/prepare_jdbc_runtime.py` 准备 JDBC 运行时：需要本机 **JDK 21+**，脚本会固定下载并校验 JRE 与驱动，打包产物内置 JRE，目标机无需安装 Java。JRE 归档流式落盘到 `target/jdbc-runtime-cache/`，断线后按已下载字节续传、命中缓存则不再重下（TUNA 只保留最新补丁版，固定版本走 GitHub 下载代理，最终仍由源码内的 SHA-256 校验）。
- Windows 安装包使用 `src-tauri/tauri.conf.json` 里固定的 Certum 代码签名证书；签名前需启动 **SimplySign Desktop 并登录**，否则 signtool 拿不到私钥（报 `No certificates were found that met all the given criteria`）。只在本机试用可执行 `set NO_SIGN=1 && package.bat` 跳过签名，产物未签名、不可用于正式分发。
- Windows 只构建 NSIS 安装包：`src-tauri/tauri.windows.conf.json` 把 `bundle.targets` 限定为 `nsis`（与上表产物一致）。MSI 走 WiX，需要 Windows Installer 的 ICE 验证；在装有安全软件、light.exe 无法写 `%TEMP%` 的机器上会失败，确需 MSI 时单独执行 `tauri bundle --bundles msi`。
- macOS 默认使用 ad-hoc 签名，不做公证；下载后首次运行仍可能需要在「隐私与安全性」中放行。正式分发可设置 `SIGNING_IDENTITY`（配合 `APPLE_ID` / `APPLE_PASSWORD` / `APPLE_TEAM_ID` 自动公证），详见 `package-macos.sh` 头部说明。

### 6. 命令行模式（可选）

不启动 GUI，直接与智能体对话（复用同一数据目录与授权配置）：

```bash
BIN=./target/debug/axiom-agent-desktop        # Windows 为 target\debug\axiom-agent-desktop.exe

# 会话（quest）管理
$BIN quest create --name "排查 nginx 502"
$BIN quest list

# 对话；--file 可重复指定附件（文本 / 图片）
$BIN chat --quest-id <QUEST_ID> --question "检查 nginx 为什么返回 502"

# 续跑被 askUser 暂停的会话
$BIN resume --quest-id <QUEST_ID> --resume-id <RESUME_ID> --answer "确认执行"
```

## 首次使用

1. **完成设备授权（可选）**
   应用默认以本地/直连模型进入 `/ops`，Person-AI 是可选云端 Provider。需要云端能力时，在「系统配置 → 模型 → Person-AI 云端 Provider」中启用并点击「登录 Person-AI」，应用会直接在浏览器打开登录页，授权完成后自动回填凭据。默认服务端为 `https://personai.chat/person-ai-index`；授权用于模型网关、远程技能仓库、皮肤市场、语音与积分等云端能力。若使用自建服务端，可在同一卡片修改服务地址后重新登录。

2. **配置模型**
   「系统配置 → 模型」支持两种方式：
   - **本地供应商**：内置供应商目录 + 自定义 OpenAI 兼容地址，可为每个模型标注高/中/低档（Ollama、LM Studio、vLLM、火山、千帆等）；配置后对话默认走本地模型；
   - **远程模型**：登录后由服务端网关托管的高质量模型，仍可在对话输入框显式选择。

   向量化模型（知识图谱、记忆检索、技能匹配）同样支持远程网关或自定义嵌入接口。**未配置任何模型时对话不可用；风险判定在模型不可用时保守回退 high（需人工确认）。**

3. **添加服务器**
   「服务器管理 → 新增」填写地址、端口、账号与密码/私钥（或客户端插件授权码）。保存后会自动做连接测试与系统识别。Windows 主机需启用 OpenSSH Server。

4. **开始对话**
   进入「对话运维」，在输入框选择目标服务器，直接用自然语言描述问题；工具调用与风险判定过程可展开复看，需确认的命令会弹出确认卡。

5. **按需调高使用等级**
   系统默认「初级」：只显示对话、服务器、数据源、系统配置等基础页面。仪表盘、看板、危险扫描、告警、趋势、报表、拓扑、中间件、采集日志等页面属于「高级」，中间级的自动化/技能/审计也需相应等级。到「系统配置 → 使用等级」切换即可，立即生效。

## 数据与配置

| 运行方式 | 数据目录 |
| --- | --- |
| 开发（`cargo tauri dev`） | `target/debug/data/`（release 为 `target/release/data/`） |
| 打包版（Windows / Linux） | 应用安装目录下的 `data/`（需保证该目录可写） |
| 打包版（macOS） | `~/Library/Application Support/cn.com.pucong.axiom.agent.desktop/data/` |

主要文件：

- `axiom-agent.db`：唯一 SQLite 库（资产、指标、会话、审计、记忆、图谱、报告）；
- `logs/desktop.log`：应用日志（50 MB 滚动，超限转 `desktop.log.1`）；
- `back/<questId>/`：文件备份区与 `backup-index.json` 索引；
- `secret.key`：数据源凭证 AES-256-GCM 主密钥（**不落库**，与数据库一起备份；丢失后已保存的凭证无法解密）；
- `downloads/`：从远程主机下载的文件。

> **隐私提示**：服务器凭证、指标、审计与记忆保存在本地 SQLite，不会上传；但对话消息与工具输出等上下文会发送到你选择的模型服务。若数据敏感，请使用本地模型或自建模型网关。

常用配置项（存于 `system_config` 表，建议通过界面修改）：

| 配置键 | 说明 |
| --- | --- |
| `serverurl` | 服务端基础地址（登录、模型网关、远程技能/皮肤、更新） |
| `usageLevel` | 使用等级：`basic` / `intermediate` / `advanced`，默认 `basic` |
| `localModelProviders` | 自定义模型供应商与档位映射（JSON） |
| `opsAlertAutoHandle` / `opsDbAutoHandle` | 服务器 / 数据源告警自动修复开关，默认关闭 |
| `opsAlertFixRejectLevel` 等 | 无人值守流程允许自动执行的风险等级上限 |

重置：退出应用后删除整个数据目录即可回到初始状态。只删除 `axiom-agent.db` 会同时丢失资产、审计、记忆与报告；若同时删除了 `secret.key`，已保存的数据源凭证也将无法解密。

## 常见问题

**Q：依赖下载慢，或想换回官方源？**
仓库的 `.cargo/config.toml` 已把 crates.io 指向国内镜像 `rsproxy.cn`，并给 Linux 配置了 `clang + mold` 链接器。海外网络或企业环境可直接删除 `[source.crates-io]` 段；Linux 未安装 clang/mold 时删除 `[target.x86_64-unknown-linux-gnu]` 段，或安装对应工具。

**Q：构建时报 `sccache not found` / `could not execute process sccache`？**
`.cargo/config.toml` 用 `rustc-wrapper = "sccache"` 全局启用了编译缓存，未安装时所有 cargo 构建都会失败。安装：Windows `winget install sccache`、macOS `brew install sccache`、其他平台 `cargo install sccache`；不想使用时删除 `rustc-wrapper` 行。

**Q：Windows 启动白屏 / 窗口空白？**
安装或修复 WebView2 Runtime（Win10 需要手动安装，Win11 自带）。仅前端预览请确认 `yarn dev:mock` 已启动且访问的是终端打印的端口。

**Q：登录页打不开，或提示授权失效？**
检查网络与代理、`serverurl` 是否可达；提示「设备已解绑」表示服务端授权失效，需要重新登录。设备授权本身需要联网完成，但已有的本机数据不会因云端不可用而丢失。

**Q：看不到仪表盘 / 危险扫描 / 告警页面？**
默认使用等级为「初级」，请到「系统配置 → 使用等级」切换到「高级」。

**Q：数据源连接失败（OceanBase / 达梦 / 人大金仓 / Oracle）？**
这四类走 JDBC 桥，需要 `resources/runtime/{jre,jdbc}`。开发环境执行 `python scripts/prepare_jdbc_runtime.py --target windows-x64`（其他目标见脚本说明，需 JDK 21+）；打包脚本会自动准备。未准备 JDBC 运行时不影响 MySQL / PostgreSQL / Redis / 万里 GreatDB 等原生数据源。

**Q：macOS 打开提示「无法验证开发者」？**
产物默认未签名。可在「系统设置 → 隐私与安全性」中放行，或使用 `SIGNING_IDENTITY` 自行签名并公证。

**Q：8083 端口被占用？**
Vite 会自动递增端口，并写入 `src-tauri/.vite-dev-port`，Tauri 开发模式会跟随实际端口；也可以手动指定其他端口启动。

**Q：首次编译很慢 / target 目录很大？**
Rust 依赖较多，首次编译耗时属正常；`target/` 会占用数 GB 空间，可通过 `cargo clean` 清理。

## 设计文档

仓库内附有逐篇与代码核对过的设计文档，适合深入了解实现细节与取舍：

| 文档 | 内容 |
| --- | --- |
| [设计文档总览](docs/服务器运维智能体设计文档/README.md) | 各子文档索引与实施状态 |
| [01 概述与总体架构](docs/服务器运维智能体设计文档/01-概述与架构.md) | 分层架构、9 个 workspace 成员、命令与工具总览、启动流程 |
| [02 数据库设计](docs/服务器运维智能体设计文档/02-数据库设计.md) | 表结构、FTS/向量虚拟表与触发器、配置种子 |
| [03 后端模块设计](docs/服务器运维智能体设计文档/03-后端模块设计.md) | SSH/数据源连接池、风险判定、采集、告警、备份、通知 |
| [04 运维智能体设计](docs/服务器运维智能体设计文档/04-运维智能体设计.md) | 系统提示词组装、64 个运维工具参数、确认流与审计 |
| [05 Tauri 命令与前端对接](docs/服务器运维智能体设计文档/05-Tauri命令与前端对接.md) | 命令分组、前后端事件对照、前端 IPC 适配层 |
| [10 子智能体设计](docs/服务器运维智能体设计文档/10-子智能体设计.md) | 子智能体注册表、委派与恢复机制 |
| [11 知识图谱设计](docs/服务器运维智能体设计文档/11-知识图谱设计.md) | 图谱存储、混合召回与工具 |
| [13 使用等级功能设计](docs/服务器运维智能体设计文档/13-使用等级功能设计.md) | 三档等级的页面/工具/引擎裁剪矩阵 |
| [15 告警梯度设计](docs/服务器运维智能体设计文档/15-告警梯度设计.md) | 告警分级设计稿与现状取证（未全部实施） |

智能体提示词位于 `resources/ai/`（`ops/soul.txt` 为运维场景提示词，`subAgent/` 为子智能体提示词）。

## 参与贡献

欢迎 Issue、PR 与设计讨论。提交前请阅读以下约定：

1. **先讨论再动手**：较大改动（数据库结构、工具协议、Tauri 命令、前端路由）建议先开 Issue 说明动机与方案，避免返工。
2. **分支与提交**：从 `master` 切出 `feat/xxx`、`fix/xxx`；提交信息沿用仓库风格，例如
   `feat(ops): 支持按标签批量纳管服务器`、`fix(ui): 修复告警列表分页错位`。
3. **本地检查**：
   ```bash
   cargo fmt --all
   cargo test --workspace        # 覆盖存储、风险判定、命令 handler 等核心模块
   cd front && yarn lint
   ```
4. **文档同步**：涉及数据库表、Tauri 命令、智能体工具或前端路由的改动，请同步更新 `docs/` 对应章节。
5. **Issue 信息**：反馈 Bug 请附版本号、操作系统、复现步骤，以及 `data/logs/desktop.log` 中相关片段（请先脱敏 IP、账号与密钥）。
6. **安全漏洞**：请勿公开披露利用细节。请通过维护者主页所示联系方式私下告知；若一时无法联系，可先开 Issue 仅说明「存在安全问题，请提供私信渠道」，再私下补充复现方式与影响范围。
7. **交流原则**：尊重、专业、对事不对人；不接受任何形式的凭据、服务器权限或未授权数据提交到仓库。

### 扩展点速查

| 想做什么 | 从哪里开始 |
| --- | --- |
| 新增只读扫描规则 | `src-tauri/src/config/ops_scan_rules.rs`（规则元数据含平台、分类、等级） |
| 新增智能体工具 | 工具元数据在 `crates/crab-chatagent/src/tools/mod.rs`，实现在 `src-tauri/src/config/handler_context/` |
| 新增 Tauri 命令 | `src-tauri/src/commands/`，并在 `src-tauri/src/lib.rs` 的 `generate_handler!` 注册 |
| 新增运维页面 | `front/src/config/router/moudels/globalRouter.ts` + `front/src/views/ops/pages/` |
| 调整命令 / SQL 风险判定 | `ops_command_risk_judge.rs` / `db_sql_risk_judge.rs` |
| 修改数据库结构 | `migrations/` 与 `src-tauri/src/lib.rs` 的 `run_migrations` |

开发约定与已知坑位（迁移顺序、词典路径编码、指标源口径等）见 [AGENTS.md](AGENTS.md)。

## 开源许可

本项目采用 **GNU Affero General Public License v3.0（AGPL-3.0）**，完整条款见 [LICENSE](LICENSE)。

- 你可以自由使用、修改、分发本项目；
- 若修改后的版本通过网络向他人提供服务，需按 AGPL-3.0 第 13 条向使用者提供对应源码；
- 桌面端本地使用不触发网络服务条款，但仍需保留版权与许可声明；
- 仓库内第三方组件、字体、图标与皮肤素材的版权归各自权利人所有。

## 致谢

感谢这些开源项目让本项目成为可能：[Tauri](https://tauri.app/)、[Vue](https://vuejs.org/)、[Element Plus](https://element-plus.org/)、[Vite](https://vite.dev/)、[russh](https://github.com/Eugeny/russh)、[sqlite-vec](https://github.com/asg017/sqlite-vec)、[cppjieba](https://github.com/yanyiwu/cppjieba)、[Mermaid](https://mermaid.js.org/)、[Shiki](https://shiki.style/)、[KaTeX](https://katex.org/)。

## 捐赠者

感谢每一位支持本项目的朋友！捐赠时请记得写上备注，方便将您列入下方的捐赠者名单中。

<img src="docs/images/wechat-pay.png" alt="微信支付" width="240" />
<img src="docs/images/paypal-pay.jpg" alt="PayPal" width="240" />

| 捐赠者 | 金额 |
| --- | --- |

---

如果这个项目对你有帮助，欢迎 Star ⭐、提交 Issue，或在 Issue 中分享你的使用体验。
