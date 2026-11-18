# AGENTS.md

> 供 AI 智能体 / 开发者快速熟悉 axiom-agent（axiom运维智能体）项目。完整设计说明见 `docs/`。

## 关键约定（改动前必读）

- **libsimple 词典路径编码（Windows 中文安装目录）**：libsimple 内部 cppjieba 用窄字符 `std::ifstream` 按系统 ANSI 代码页解释路径，且加载失败会 FATAL abort 崩溃整个进程（表现为安装到中文目录时启动白屏闪退）。传给 `jieba_dict(?)` 的词典路径必须经 `crab-storage::ffi::libsimple` 的编码适配函数传入（ASCII 原样 TEXT / 非 ASCII 转系统代码页字节 BLOB / 不可转换则降级跳过），不得绕过该函数直接传 UTF-8 路径；降级后运行期不得再调用 `jieba_query`（DLL 内会以默认词典路径构造 cppjieba 并 abort）。当前所有 FTS 表均使用 trigram 分词器，运行期不依赖 jieba。新增 C/C++ FFI 扩展读写文件路径时同样注意窄字符 API 的代码页问题。
- **数据库迁移顺序**：`run_migrations` 必须在扩展（sqlite-vec / libsimple）加载完成后执行——首启 init.sql 含 vec0 向量虚拟表，依赖 sqlite-vec 先加载（FTS 表为 trigram 内置分词器，不依赖 libsimple/jieba）。
- **SQLite 空间回收**：主库 `axiom-agent.db` 以 `auto_vacuum=INCREMENTAL` 运行（新库由 `DbPool::open` 在建表前设置）。存量库转换必须在**同一条连接**上 `PRAGMA auto_vacuum=INCREMENTAL` + `VACUUM`——非空库的 PRAGMA 只是连接级挂起设置，关闭连接即丢失——由 `run_migrations` 末尾的 `db_space::ensure_incremental_space` 完成（转换前校验 2 倍库文件的磁盘余量，失败只告警并留待下次启动）。周期回收由 `DbSpaceMaintenance` 每 5 分钟执行 `PRAGMA incremental_vacuum(1024)`；**不要用 `execute_batch` 执行 `incremental_vacuum`**，该 PRAGMA 每回收一页返回一行，`execute_batch` 只 step 一次、只会回收 1 页，必须用 `space::reclaim_free_pages`（显式 prepare + 循环 next）。
- **Person-AI Provider 可选化**：Person-AI 是可选 AI Provider，不是全局登录门禁。配置存 `system_config.personAiProvider`，凭据仍为 `serverAuth*`；统一由 `commands/person_ai.rs` 解析。未选中/未登录时，皮肤市场、远程技能、服务端通知、反馈、积分/签到、搜索/多媒体/建站 Handler、语音、远程嵌入均不可用或直接不注册；本地皮肤/技能/通知渠道、本地与直连模型不受影响。版本检查与插件分发只读 `serverurl`，**不得**要求登录或携带 Authorization。
- **指标源配置**：服务器指标采集**恒为 SSH**（服务器管理/数据源管理/运维监控页面一律 SSH 采集），外部指标源（Prometheus 协议）与链路源（标准 Jaeger HTTP API）**不参与采集**，仅用于「可观测」智能体工具与看板查询。`ops_server.metric_source` / `metric_instance` 两列与 `ops_server_metric.source` 列仅为兼容保留；采集落库的 `source` 恒为 `ssh`。外部源只承载**标准协议**（Prometheus / Jaeger HTTP API）；各公司自有的业务封装接口**不进产品**——由 skill + 智能体 `httpRequest` 调用，或由看板经 http 桥接（主机不限制；请求头白名单 + 密钥占位符；内网地址内置放行）访问。
