-- 服务器运维模式（ops）数据层迁移
-- 新增 5 张 ops_ 前缀表：服务器资产、指标采样、告警、运维会话绑定、审计日志
-- 另初始化 system_config 运维模式配置项（sceneMode 与采集/告警/排查参数）
-- 详见 docs/2026-07-29-服务器运维模式实施方案/02-数据库设计.md

-- ─── ops_server（服务器资产表）───────────────────────────────
CREATE TABLE IF NOT EXISTS `ops_server` (
    `id` VARCHAR(60) PRIMARY KEY,
    `name` VARCHAR(300) NOT NULL,              -- 主机名，如 prod-web-01
    `host` VARCHAR(300) NOT NULL,              -- 连接地址（IP 或域名）
    `port` INTEGER NOT NULL DEFAULT 22,        -- SSH 端口
    `username` VARCHAR(100) NOT NULL,          -- SSH 登录用户
    `auth_type` VARCHAR(20) NOT NULL DEFAULT 'password', -- password / private_key
    `secret_key_id` VARCHAR(60),               -- 凭证引用 mutil_work_secret_key.id，密码/私钥不落本表
    `distro` VARCHAR(200) NOT NULL DEFAULT '', -- 系统发行版（连接后自动识别）
    `tags` VARCHAR(500) NOT NULL DEFAULT '',   -- 标签，逗号分隔
    `location` VARCHAR(200) NOT NULL DEFAULT '',
    `status` VARCHAR(20) NOT NULL DEFAULT 'offline', -- online / warning / offline
    `last_connected_at` DATETIME,              -- 最近连接成功时间
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
    `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP
);

CREATE INDEX IF NOT EXISTS `idx_ops_server_status` ON `ops_server` (`status`);

-- ─── ops_server_metric（指标采样表，仅保留近 24 小时明细）─────
CREATE TABLE IF NOT EXISTS `ops_server_metric` (
    `id` VARCHAR(60) PRIMARY KEY,
    `server_id` VARCHAR(60) NOT NULL,
    `cpu` REAL NOT NULL DEFAULT 0,             -- CPU 使用率 %
    `memory` REAL NOT NULL DEFAULT 0,          -- 内存使用率 %
    `disk` REAL NOT NULL DEFAULT 0,            -- 磁盘使用率 %（根分区）
    `net_in` REAL NOT NULL DEFAULT 0,          -- 网络入速率 KB/s
    `net_out` REAL NOT NULL DEFAULT 0,         -- 网络出速率 KB/s
    `load_avg` VARCHAR(50) NOT NULL DEFAULT '',-- 负载 "0.42, 0.58, 0.71"
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP -- 采样时间
);

CREATE INDEX IF NOT EXISTS `idx_ops_metric_server_time` ON `ops_server_metric` (`server_id`, `create_time`);

-- ─── ops_alert（告警表）──────────────────────────────────────
CREATE TABLE IF NOT EXISTS `ops_alert` (
    `id` VARCHAR(60) PRIMARY KEY,
    `server_id` VARCHAR(60) NOT NULL,
    `level` VARCHAR(20) NOT NULL,              -- critical / warning / info
    `message` VARCHAR(1000) NOT NULL,
    `resolved` INTEGER NOT NULL DEFAULT 0,     -- 0 未恢复 / 1 已恢复
    `analyze_status` VARCHAR(20) NOT NULL DEFAULT 'pending', -- 智能体排查状态：pending / analyzing / done / failed / skipped（防抖跳过）
    `analysis` TEXT,                           -- 智能体排查结论（原因分析与建议）
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
    `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP
);

CREATE INDEX IF NOT EXISTS `idx_ops_alert_server` ON `ops_alert` (`server_id`, `resolved`);

-- ─── ops_chat_session（运维会话绑定表，id 与 quest_info.id 一致）
CREATE TABLE IF NOT EXISTS `ops_chat_session` (
    `id` VARCHAR(60) PRIMARY KEY,              -- 与 quest_info.id 一致
    `title` VARCHAR(300) NOT NULL DEFAULT '新会话',
    `server_ids` VARCHAR(2000) NOT NULL DEFAULT '', -- 目标服务器 id，逗号分隔
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
    `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP
);

-- ─── ops_audit_log（审计日志表）──────────────────────────────
CREATE TABLE IF NOT EXISTS `ops_audit_log` (
    `id` VARCHAR(60) PRIMARY KEY,
    `session_id` VARCHAR(60),                  -- 来源会话（ops_chat_session.id），手动操作为空
    `server_id` VARCHAR(60) NOT NULL,
    `server_name` VARCHAR(300) NOT NULL DEFAULT '', -- 冗余，便于列表展示
    `operator` VARCHAR(100) NOT NULL DEFAULT '',    -- 操作人（agent / 用户名）
    `intent` VARCHAR(300) NOT NULL DEFAULT '',      -- 命令意图（AI 生成）
    `explanation` TEXT,                          -- 命令解释（low 档模型生成，与风险等级同源）
    `command` TEXT NOT NULL,                     -- 实际执行命令
    `risk` VARCHAR(20) NOT NULL,               -- 五级风险：safe / low / medium / high / critical
    `status` VARCHAR(20) NOT NULL,             -- success / failed / blocked / pending
    `output` TEXT,                             -- 执行输出（截断存储，上限 64KB）
    `exit_code` INTEGER,
    `duration` INTEGER NOT NULL DEFAULT 0,     -- 耗时 ms
    `confirmed_by` VARCHAR(100),               -- 命令确认人，系统内置自动流程（采集/自动排查）为空
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
    `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP
);

CREATE INDEX IF NOT EXISTS `idx_ops_audit_server` ON `ops_audit_log` (`server_id`, `create_time`);
CREATE INDEX IF NOT EXISTS `idx_ops_audit_risk` ON `ops_audit_log` (`risk`, `status`);

-- ─── system_config 运维模式配置项（id 接续现有最大值 24）─────────
-- INSERT OR IGNORE：重复迁移或用户已改过值时不覆盖（对标 V1_1_5）
INSERT OR IGNORE INTO `system_config` (`id`, `config_key`, `config_value`, `config_desc`, `create_time`, `update_time`) VALUES
('25', 'sceneMode', 'free', '当前场景模式(free自由/ops服务器运维)', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('26', 'opsMetricIntervalSec', '60', '服务器指标采集间隔（秒）', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('27', 'opsMetricRetentionHours', '24', '服务器指标明细保留时长（小时）', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('28', 'opsAlertCpuThreshold', '90', 'CPU告警阈值（%），达到触发critical', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('29', 'opsAlertMemoryThreshold', '85', '内存告警阈值（%），达到触发critical', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('30', 'opsAlertDiskThreshold', '85', '磁盘告警阈值（%），达到触发warning', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('31', 'opsAlertOfflineFailCount', '3', '连续采样失败次数，达到判定主机失联', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('32', 'opsAnalyzeDebounceMin', '30', '告警自动排查防抖窗口（分钟）', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('33', 'opsAnalyzeConcurrency', '2', '告警自动排查并发上限', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP);
