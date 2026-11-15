# JDBC 数据源运行时

`JdbcBridge.java` 是按数据源连接启动的本地 Java 进程。Rust 通过标准输入输出发送连接参数、SQL 和结果；辅助进程不监听端口。连接关闭或应用退出时，Rust 关闭并回收进程；单次请求超过 35 秒会终止进程。

打包前运行 `python scripts/prepare_jdbc_runtime.py --target windows-x64`（其他目标为 `windows-aarch64`、`linux-x64`、`linux-aarch64`、`mac-x64`、`mac-aarch64`）。编译 jdbc-bridge 需要本机装有 JDK 21+（脚本自动探测 `JAVA_HOME`、`PATH` 和常见安装目录）；打包产物只含 JRE，目标机器无需安装 Java。脚本固定 Temurin JRE 21.0.12.1+1、OceanBase Connector/J 2.4.18、DmJdbcDriver8 8.1.5.45、KingbaseES kingbase8 9.0.1 和 Oracle ojdbc11 23.26.3.0.0，校验发布方校验文件及源码内固定的 SHA-256，并将 JRE、驱动、POM、许可证和第三方声明写入 `resources/runtime/`。`--verify` 可对本机资源做离线启动和完整性检查。

KingbaseES 走 `jdbc:kingbase8://host:port/db`，默认端口 54321；驱动 kingbase8 9.0.1 面向 V8R6 及以上，更老实例可换成 8.6.x 驱动 jar，同时同步 `DRIVERS` / `DRIVER_SHA256`、`src-tauri/src/config/db_adapter/jdbc.rs` 中的 jar 文件名以及 `prepare_jdbc_runtime.py` 的 `verify()` 驱动列表。驱动参数可填 `kingbaseSchema` 指定连接后的默认模式（SET search_path）。

> 再分发前请确认厂商授权：kingbase8 源码仓库未声明 LICENSE，JAR 仅在 POM / MANIFEST 声明 Apache-2.0；本项目按 POM 声明补入 Apache-2.0 全文并固定 SHA-256。

新方言只启用已实现的连接、SQL、元数据和基础指标；会话管理、慢 SQL、锁查询、安全巡检及阈值告警待真实实例验证后再开放。指标视图无权限时记录可用字段和连接延迟，保持连接状态。
