<div align="center">

<img src="app-icon.png" width="96" alt="Axiom Agent" />

# Axiom Agent

**Auditable server operations, driven by natural language**

[![License](https://img.shields.io/badge/license-AGPL--3.0-blue?style=flat-square)](LICENSE)
![Version](https://img.shields.io/badge/version-1.13.0-2ea44f?style=flat-square)
[![Rust](https://img.shields.io/badge/Rust-1.85%2B-dea584?style=flat-square&logo=rust&logoColor=white)](https://www.rust-lang.org/)
[![Tauri](https://img.shields.io/badge/Tauri-2-24C8DB?style=flat-square&logo=tauri&logoColor=white)](https://tauri.app/)
[![Vue](https://img.shields.io/badge/Vue-3-42B883?style=flat-square&logo=vue.js&logoColor=white)](https://vuejs.org/)
![Platform](https://img.shields.io/badge/platform-Windows%20%7C%20macOS%20%7C%20Linux-lightgrey?style=flat-square)

[中文文档](README.md) · [Quick start](#quick-start) · [Features](#features) · [Contributing](#contributing)

</div>

---

Axiom Agent is a **local-first desktop agent for Linux and Windows server operations**. Describe a problem in natural language and the agent runs the full loop by itself: understand the intent, select tools, classify risk, execute, observe the result and produce a conclusion — from SSH access, baseline scanning and alert triage to remediation and reporting.

- **Zero-touch onboarding** — targets only need standard SSH (or a client plugin over gRPC). No agent to install, no config to change.
- **Safe by design** — five-level risk classification for commands and SQL, confirmation thresholds, backups before file changes, and end-to-end audit logs.
- **Local data** — assets, metrics, sessions, audit trails, memory and the knowledge graph live in a local SQLite database. The desktop app starts no HTTP server and talks over Tauri IPC only.
- **Native agent runtime** — the ReAct loop, tool scheduling, context management, memory tiers, vector search, knowledge graph and sub-agents are implemented from scratch in Rust. No LangChain-style AI framework; LLMs are used only as inference backends over an OpenAI-compatible API.

> **Project status**: v1.13.0, under active development. This repository contains the desktop client only. The default hosted services (device authorization, model gateway, remote skills, skin marketplace, updates) are operated by the project maintainers, and the server-side code is **not** part of this repository. A self-hosted backend can be used by pointing `serverurl` at it.
>
> **Known limitations**: single-user desktop app (no web or multi-tenant edition); device authorization is required on first launch; conversation context is sent to whichever model service you configure (use a local model or your own gateway to keep data on-premises).

## Screenshots

| Dashboard | Chat-driven operations |
| :---: | :---: |
| ![Dashboard](docs/images/dashboard.png) | ![Chat](docs/images/chat.png) |
| Cluster health, alerts and findings at a glance | Tool calls and reasoning can be expanded and reviewed |

| Risk scan | Automation |
| :---: | :---: |
| ![Scan](docs/images/scan.png) | ![Automation](docs/images/schedule.png) |
| 200+ read-only rules, filtered by platform and category | Built-in collectors, aggregation, alerting and scan tasks |

## Features

- **Conversational operations (ReAct)** — 153 built-in tools in 25 categories (64 of them ops-specific: servers, middleware/apps, topology, monitoring, observability, remote exec, remote files, backups and databases). Sub-agent delegation, server/datasource allowlists, resumable sessions.
- **Assets and access** — password, private key or client-plugin (gRPC) access; connection pool and SFTP; groups, dynamic groups, batch connection tests and OS detection.
- **Scanning and inspection** — 213 read-only rules (150 Linux, 55 Windows, 8 SQL/database checks) covering security baselines, faults, anomalies and malware; schedules, per-rule toggles, findings that disappear automatically when a rescan passes.
- **Metrics and alerting** — CPU, memory, disk, network, disk I/O, latency/loss, load average, connections and handles; threshold, spike and service-baseline detection; host-offline detection; alerts trigger agent triage and an analysis report; optional auto-remediation within a configured scope and risk ceiling; trend prediction (linear regression + 3σ).
- **Database operations** — MySQL, MariaDB, PostgreSQL, SQLite, MSSQL, Doris, GreatDB, OceanBase, Dameng 8, KingbaseES and Oracle (the last four through a bundled JDBC bridge); pooled connections, AES-256-GCM encrypted credentials, five-level SQL risk checks, slow SQL, deadlocks, sessions, KILL, max-connection tuning and database security checks.
- **Safety** — `safe / low / medium / high / critical` classification with explanations and impact notes; unattended flows reject anything above their execution ceiling; backups before file changes; audit of every remote command and SQL statement; prompt-level refusal of catastrophic operations.
- **Reports and notifications** — per-alert analysis reports (Markdown) and daily/weekly/monthly ops reports (Excel) with SLA/MTTR, activity heatmaps and health rankings; desktop, webhook and email notifications; WeCom, Feishu and WeChat channel runtime.
- **Automation and extensibility** — five-field cron engine, inspection tasks, task templates, skill library (built-in, remote, AI-refined), MCP client (stdio/HTTP), 8 built-in skins plus designer/marketplace, custom dashboards, shortcuts, three usage levels, tray, single instance, auto-update and a headless CLI mode.

## Architecture

```
User request (natural language)
  │
  ▼
ReAct loop (crab-reactmodel, built from scratch)
Think → select tool → execute → observe → think again … until converged
  │
  ├─ Read-only queries ─── assets / metrics / alerts / topology / observability
  ├─ Remote exec & files ─ five-level risk check → confirm → SSH
  ├─ Database exec ─────── SQL risk check → confirm → datasource
  │
  ▼
Local SQLite (assets, metrics, audit, memory, knowledge graph, reports)
  │
  └─→ next-turn context · alert reports · periodic reports · long-term memory
```

```
Frontend front/ (Vue 3 + TypeScript · Tauri WebView)
└─ /ops workspace (dashboard / chat / scan / reports / settings …)
      │
      │ Tauri IPC (300 commands · no local HTTP server)
      ▼
Rust backend src-tauri/
├─ commands/  300 commands → config/ engines
│  ├─ SSH / datasource / shell pools · MCP and channel runtimes
│  ├─ metric collectors and aggregation · alert analysis · scan · prediction · reports · backup · notifications
│  └─ command and SQL risk classification · confirmation · audit
├─ Agent engine crates/ (all in-house)
│  ├─ crab-reactmodel   ReAct loop
│  ├─ crab-chatagent    tool scheduling · 153 tools · sub-agents · skills · schedules
│  └─ crab-chatmodel / crab-embedding   model and embedding abstractions
└─ crab-storage   SQLite (data/axiom-agent.db)
   ├─ entities + mappers · FTS5 (trigram) · sqlite-vec
   └─ knowledge graph · memory tiers · sessions · metric series · audit
```

## Tech stack

| Layer | Choice |
| --- | --- |
| Desktop shell | Tauri 2.11 (Rust) + WebView2 / WKWebView / WebKitGTK |
| Frontend | Vue 3.5 · TypeScript 5.8 · Vite 8 · Pinia · Vue Router · Element Plus · SCSS · Mermaid / KaTeX / Shiki |
| Agent | In-house ReAct engine and agent framework (tool scheduling, context management, memory, knowledge graph, sub-agents) |
| Storage | SQLite (rusqlite bundled) · FTS5 trigram · sqlite-vec |
| SSH / SFTP | russh / russh-sftp (async, pure Rust, no OpenSSL dependency) |
| Databases | Native clients for MySQL, MariaDB, PostgreSQL, SQLite, MSSQL, Doris and GreatDB + bundled JDBC bridge for OceanBase, Dameng, KingbaseES and Oracle |
| Models | OpenAI-compatible API; built-in provider catalog or any custom endpoint (Ollama, LM Studio, vLLM …) or the hosted gateway |
| Packaging | NSIS (Windows) · dmg (macOS, Intel + Apple Silicon) · deb (Linux) |

## Project layout

```
axiom-agent
├─ front/                 Vue 3 app (shared by the browser mock preview and the Tauri WebView)
├─ src-tauri/             Tauri desktop app: commands, engines, SSH, audit, updater
├─ crates/                8 workspace crates (storage, agent, ReAct, models, embedding, channels, MCP, skins)
├─ resources/             prompts, built-in skills/skins, tokenizer and vector extensions, MCP runtime
├─ migrations/            SQLite baseline migration (run once on first launch)
├─ jdbc-bridge/           JDBC bridge (Java, one process per connection)
├─ scripts/               icon generation and JDBC runtime preparation
├─ docs/                  design documents (01–17, Chinese) and screenshots
└─ package*.{bat,sh}      packaging scripts for Windows, macOS and Linux
```

## Quick start

> Just want to use it? Check the repository's Releases page for a prebuilt package first; the steps below build from source.

### Requirements

| Dependency | Version / notes |
| --- | --- |
| Node.js | `^20.19.0` or `>=22.12.0` (required by Vite 8), 22 LTS recommended |
| Package manager | yarn 1.22 (pinned as `yarn@1.22.22`) |
| Rust | stable ≥ 1.85 (driven by dependency MSRV), latest stable recommended |
| Tauri CLI | Optional: `cargo install tauri-cli --version "^2"`, or use the bundled CLI |
| sccache | Build dependency: enabled globally via `rustc-wrapper` in `.cargo/config.toml`; cargo builds fail without it (see FAQ) |
| Windows | WebView2 Runtime (preinstalled on Windows 11), Visual Studio Build Tools (MSVC + Windows SDK) |
| macOS | macOS 11+, Xcode Command Line Tools (`xcode-select --install`) |
| Linux | GTK 3, WebKitGTK 4.1, Ayatana AppIndicator, librsvg, OpenSSL, clang, mold |

Install yarn first if needed: `npm install -g yarn`.

Ubuntu / Debian build dependencies:

```bash
sudo apt install build-essential curl wget file libssl-dev libgtk-3-dev \
  libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev patchelf clang mold
```

### Run

```bash
git clone https://gitee.com/person-ai/axiom-agent.git
cd axiom-agent/front
yarn install
cd ..

cargo tauri dev
# or, without cargo-tauri:
node front/node_modules/@tauri-apps/cli/tauri.js dev
```

The first build compiles a large Rust dependency tree (typically 10–30 minutes). Development data is written to `target/<profile>/data/`.

### Frontend-only preview (mock data)

```bash
cd front
yarn dev:mock
```

Open <http://127.0.0.1:8083>. Vite increments the port when 8083 is busy and writes the actual port to `src-tauri/.vite-dev-port`.

### Packaging

| Platform | Command | Output |
| --- | --- | --- |
| Windows | `package.bat` | `target/release/bundle/nsis/*.exe` |
| macOS | `./package-macos.sh` (or `arm64` / `x64`) | `target/<arch>-apple-darwin/release/bundle/dmg/*.dmg` |
| Linux | `./package-linux.sh` | `target/release/bundle/deb/*.deb` |

`.cargo/config.toml` enables sccache globally through `rustc-wrapper`, so **every cargo build (packaging included) needs it**. Install with `winget install sccache` (Windows), `brew install sccache` (macOS) or `cargo install sccache` (any platform); if you do not want it, delete the `rustc-wrapper` line. Note that the packaging scripts' `NO_SCCACHE=1` only takes effect once that line is removed. All scripts run `scripts/prepare_jdbc_runtime.py`, which needs a local JDK 21+ and bundles a verified JRE plus drivers, so target machines do not need Java. The JRE archive is streamed into `target/jdbc-runtime-cache/` and resumed with HTTP Range after a dropped connection, so a flaky link does not restart a 45+ MiB download (TUNA keeps only the newest patch release, so the pinned version comes through a GitHub download proxy; the SHA-256 pinned in the script still gates the content). Windows installers are signed with the Certum certificate pinned in `src-tauri/tauri.conf.json`; **SimplySign Desktop must be running and signed in**, otherwise signtool cannot reach the private key and bundling fails with `No certificates were found that met all the given criteria`. For a local-only build run `set NO_SIGN=1 && package.bat` to skip signing. Windows builds only the NSIS installer: `src-tauri/tauri.windows.conf.json` limits `bundle.targets` to `nsis`. The MSI path goes through WiX and needs a working Windows Installer ICE validation, which fails on machines where security software blocks `light.exe` from writing `%TEMP%`; build it separately with `tauri bundle --bundles msi` when needed. macOS builds are unsigned by default; set `SIGNING_IDENTITY` (optionally with `APPLE_ID`, `APPLE_PASSWORD` and `APPLE_TEAM_ID` for notarization) for distribution.

### Headless CLI

```bash
BIN=./target/debug/axiom-agent-desktop   # axiom-agent-desktop.exe on Windows
$BIN quest create --name "triage nginx 502"
$BIN chat --quest-id <QUEST_ID> --question "why does nginx return 502?"
$BIN resume --quest-id <QUEST_ID> --resume-id <RESUME_ID> --answer "confirm"
```

## First run

1. **Authorize the device (optional).** Person-AI is an optional cloud provider; the app starts in local/direct mode. To use it, open *Settings → Models → Person-AI Provider*, enable the provider and click **Log in to Person-AI**; the login page opens directly in your browser and credentials are saved automatically after authorization. The default server is `https://personai.chat/person-ai-index` (model gateway, remote skills, skin marketplace, voice and credits). Change the server address in the same card to use a self-hosted backend, then sign in again.
2. **Configure models.** In *Settings → Models*, use a local provider (built-in catalog or any OpenAI-compatible endpoint, with high/medium/low tiers) or the hosted gateway. Embeddings can also be hosted or custom. Without a model, chat is unavailable and risk classification conservatively falls back to `high` (manual confirmation).
3. **Add a server.** *Servers → Add*: address, port, account and password/private key (or a plugin authorization code). A connection test and OS detection run on save. Windows hosts need OpenSSH Server enabled.
4. **Start chatting.** In *Chat*, pick the target server and describe the problem. Tool calls and risk verdicts are expandable, and risky operations ask for confirmation.
5. **Raise the usage level if needed.** The default `basic` level shows only chat, servers, datasources and settings. Dashboard, boards, risk scan, alerts, trends, reports, topology, middleware and collection logs require `advanced`; automation, skills and audit require `intermediate`. Switch under *Settings → Usage level*; it takes effect immediately.

## Data and configuration

| Mode | Data directory |
| --- | --- |
| Development (`cargo tauri dev`) | `target/debug/data/` (`target/release/data/` for release) |
| Packaged (Windows / Linux) | `data/` under the application installation directory (must be writable) |
| Packaged (macOS) | `~/Library/Application Support/cn.com.pucong.axiom.agent.desktop/data/` |

Key files: `axiom-agent.db` (the single SQLite database), `logs/desktop.log` (rotated at 50 MB), `back/<questId>/` (file backups and index), `secret.key` (AES-256-GCM master key for datasource credentials — back it up together with the database; losing it makes stored credentials unrecoverable) and `downloads/`.

Frequently used `system_config` keys: `serverurl`, `usageLevel` (`basic` / `intermediate` / `advanced`), `localModelProviders`, `opsAlertAutoHandle` / `opsDbAutoHandle` (auto-remediation, off by default) and the `*FixRejectLevel` / `*AnalyzeRejectLevel` execution ceilings. Prefer changing them through the UI.

> **Privacy note**: credentials, metrics, audit trails and memory stay in the local database. Conversation context and tool output are sent to the model service you configure; use a local model or self-hosted gateway if that data is sensitive.

Reset by quitting the app and deleting the whole data directory. Deleting only `axiom-agent.db` also removes assets, audit history, memory and reports; deleting `secret.key` makes saved datasource credentials undecryptable.

## FAQ

**Dependency downloads are slow / I want the official crates.io source.**
`.cargo/config.toml` points crates.io at the `rsproxy.cn` mirror and configures `clang + mold` for Linux. Remove the `[source.crates-io]` section to use the official registry, and remove the `[target.x86_64-unknown-linux-gnu]` section (or install clang and mold) if you do not have them.

**Builds fail with `sccache not found` / `could not execute process sccache`.**
`.cargo/config.toml` sets `rustc-wrapper = "sccache"`, so every cargo build needs it. Install with `winget install sccache` (Windows), `brew install sccache` (macOS) or `cargo install sccache` (any platform), or remove the `rustc-wrapper` line.

**Blank window on Windows.**
Install/repair the WebView2 Runtime (built into Windows 11). For the browser mock preview, make sure `yarn dev:mock` is running and use the port printed by Vite.

**I cannot see the dashboard / scan / alerts pages.**
The default usage level is `basic`. Switch to `advanced` under *Settings → Usage level*.

**OceanBase / Dameng / KingbaseES / Oracle datasources fail to connect.**
They use the JDBC bridge and need `resources/runtime/{jre,jdbc}`. Run `python scripts/prepare_jdbc_runtime.py --target windows-x64` in development (JDK 21+ required; other targets are listed in the script). Packaging scripts do this automatically.

**macOS says the app cannot be verified.**
Builds are unsigned by default. Allow it under *System Settings → Privacy & Security*, or sign and notarize your own build with `SIGNING_IDENTITY`.

## Documentation

Design documents are in `docs/服务器运维智能体设计文档/` (Chinese) and are maintained against the code. Start with the [overview and architecture](docs/服务器运维智能体设计文档/01-概述与架构.md) or the [full index](docs/服务器运维智能体设计文档/README.md).

## Contributing

Issues and pull requests are welcome.

1. Open an issue before large changes (schema, tool protocol, Tauri commands, routes).
2. Branch from `master` as `feat/xxx` or `fix/xxx`; use Conventional-Commit-style messages such as `feat(ops): ...`.
3. Before pushing, run:
   ```bash
   cargo fmt --all
   cargo test --workspace
   cd front && yarn lint
   ```
4. Update the matching document under `docs/` when you change tables, commands, tools or routes.
5. Bug reports should include the version, OS, reproduction steps and the relevant `data/logs/desktop.log` excerpt (redact IPs, accounts and secrets first).
6. Do **not** disclose security vulnerabilities publicly. Contact the maintainer privately; if that is not possible, open an issue that only asks for a private channel, and share details privately.
7. Be respectful and professional. Never commit credentials, server access or unauthorized data.

### Where to start

| Task | Start here |
| --- | --- |
| Add a read-only scan rule | `src-tauri/src/config/ops_scan_rules.rs` (platform, category and severity metadata) |
| Add an agent tool | Tool metadata in `crates/crab-chatagent/src/tools/mod.rs`; implementation under `src-tauri/src/config/handler_context/` |
| Add a Tauri command | `src-tauri/src/commands/`, then register it in `generate_handler!` in `src-tauri/src/lib.rs` |
| Add an ops page | `front/src/config/router/moudels/globalRouter.ts` + `front/src/views/ops/pages/` |
| Tune command / SQL risk rules | `ops_command_risk_judge.rs` / `db_sql_risk_judge.rs` |
| Change the schema | `migrations/` and `run_migrations` in `src-tauri/src/lib.rs` |

Developer conventions and known pitfalls (migration order, dictionary path encoding, metric-source rules) are documented in [AGENTS.md](AGENTS.md) (Chinese).

## License

Licensed under the **GNU Affero General Public License v3.0 (AGPL-3.0)**. See [LICENSE](LICENSE).

You may use, modify and distribute the project freely. If you run a modified version as a network service for others, AGPL-3.0 section 13 requires you to offer the corresponding source to its users. Local desktop use does not trigger the network clause, but copyright and license notices must be preserved. Third-party components, fonts, icons and skin assets remain under their respective licenses.

## Acknowledgements

Built on [Tauri](https://tauri.app/), [Vue](https://vuejs.org/), [Element Plus](https://element-plus.org/), [Vite](https://vite.dev/), [russh](https://github.com/Eugeny/russh), [sqlite-vec](https://github.com/asg017/sqlite-vec), [cppjieba](https://github.com/yanyiwu/cppjieba), [Mermaid](https://mermaid.js.org/), [Shiki](https://shiki.style/) and [KaTeX](https://katex.org/).

## Donors

Thank you to everyone who supports this project! Please remember to leave a note when donating so we can list you in the donor table below.

<img src="docs/images/wechat-pay.png" alt="WeChat Pay" width="240" />
<img src="docs/images/paypal-pay.jpg" alt="PayPal" width="240" />

| Donor | Amount |
| --- | --- |

---

If this project helps you, a star ⭐ or an issue with your feedback is appreciated.
