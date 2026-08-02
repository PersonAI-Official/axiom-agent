-- axiom-agent 运维增强表结构（Sprint 1~3）
-- 通知通道 / 指标聚合 / 预测 / 服务器分组 / 文件版本 / 报表 / 状态日志
-- 全部 CREATE TABLE IF NOT EXISTS，新库老库幂等执行。

-- ─── 通知渠道 / 通知记录（Sprint 1）──────────────────────────
CREATE TABLE IF NOT EXISTS `ops_notify_channel` (
    `id` VARCHAR(60) PRIMARY KEY,
    `name` VARCHAR(300) NOT NULL,
    `channel_type` VARCHAR(30) NOT NULL,              -- desktop / webhook / email / relay
    `config` TEXT,                                     -- 渠道配置 JSON（URL/密钥/SMTP 等）
    `enabled` INTEGER NOT NULL DEFAULT 1,
    `rate_limit_per_min` INTEGER NOT NULL DEFAULT 10, -- 每分钟限流阈值
    `silent_periods` TEXT,                             -- 静默时段 JSON
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
    `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP
);

CREATE TABLE IF NOT EXISTS `ops_notify_log` (
    `id` VARCHAR(60) PRIMARY KEY,
    `alert_id` VARCHAR(60),
    `channel_id` VARCHAR(60) NOT NULL,
    `channel_type` VARCHAR(30) NOT NULL,
    `level` VARCHAR(20) NOT NULL,                     -- critical / warning / info
    `status` VARCHAR(20) NOT NULL,                    -- success / failed
    `error` TEXT,
    `send_time` DATETIME DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX IF NOT EXISTS `idx_ops_notify_log_channel` ON `ops_notify_log` (`channel_id`, `send_time`);

-- ─── 指标聚合（Sprint 2：小时级保留30天 / 日级保留1年）─────────
CREATE TABLE IF NOT EXISTS `ops_metric_hourly` (
    `id` VARCHAR(60) PRIMARY KEY,
    `server_id` VARCHAR(60) NOT NULL,
    `metric` VARCHAR(30) NOT NULL,                    -- cpu / memory / disk / net_in / net_out
    `hour` VARCHAR(20) NOT NULL,                      -- "yyyy-MM-dd HH:00:00"
    `avg` REAL NOT NULL DEFAULT 0,
    `min` REAL NOT NULL DEFAULT 0,
    `max` REAL NOT NULL DEFAULT 0,
    `p95` REAL NOT NULL DEFAULT 0,
    `sample_count` INTEGER NOT NULL DEFAULT 0,
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX IF NOT EXISTS `idx_ops_metric_hourly` ON `ops_metric_hourly` (`server_id`, `metric`, `hour`);

CREATE TABLE IF NOT EXISTS `ops_metric_daily` (
    `id` VARCHAR(60) PRIMARY KEY,
    `server_id` VARCHAR(60) NOT NULL,
    `metric` VARCHAR(30) NOT NULL,
    `day` VARCHAR(20) NOT NULL,                       -- "yyyy-MM-dd"
    `avg` REAL NOT NULL DEFAULT 0,
    `min` REAL NOT NULL DEFAULT 0,
    `max` REAL NOT NULL DEFAULT 0,
    `p95` REAL NOT NULL DEFAULT 0,
    `sample_count` INTEGER NOT NULL DEFAULT 0,
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX IF NOT EXISTS `idx_ops_metric_daily` ON `ops_metric_daily` (`server_id`, `metric`, `day`);

-- ─── 预测结果（Sprint 2）──────────────────────────────────────
CREATE TABLE IF NOT EXISTS `ops_prediction_result` (
    `id` VARCHAR(60) PRIMARY KEY,
    `server_id` VARCHAR(60) NOT NULL,
    `metric` VARCHAR(30) NOT NULL,
    `predicted_at` DATETIME,
    `trend` VARCHAR(30) NOT NULL,                     -- rising / falling / stable / anomaly
    `forecast_days` REAL,                             -- 预计耗尽天数（趋势型指标，NULL 表示不适用）
    `confidence` REAL NOT NULL DEFAULT 0,             -- 置信度 0~1
    `detail` TEXT,                                    -- 详细参数 JSON
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX IF NOT EXISTS `idx_ops_prediction_result` ON `ops_prediction_result` (`server_id`, `metric`, `create_time`);

-- ─── 服务器分组 / 动态分组规则（Sprint 2）─────────────────────
CREATE TABLE IF NOT EXISTS `ops_server_group` (
    `id` VARCHAR(60) PRIMARY KEY,
    `name` VARCHAR(300) NOT NULL,
    `parent_id` VARCHAR(60) NOT NULL DEFAULT '',      -- 父分组ID（空=根分组）
    `env` VARCHAR(20) NOT NULL DEFAULT 'unknown',     -- 环境标签
    `sort` INTEGER NOT NULL DEFAULT 0,
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
    `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX IF NOT EXISTS `idx_ops_server_group_parent` ON `ops_server_group` (`parent_id`);

CREATE TABLE IF NOT EXISTS `ops_dynamic_group_rule` (
    `id` VARCHAR(60) PRIMARY KEY,
    `group_id` VARCHAR(60) NOT NULL,
    `rule_json` TEXT NOT NULL,                        -- 规则定义 JSON
    `last_match_count` INTEGER NOT NULL DEFAULT 0,
    `last_match_at` DATETIME,
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
    `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP
);

-- ─── 文件版本 / 快照（Sprint 3 配置文件版本控制）──────────────
CREATE TABLE IF NOT EXISTS `ops_file_version` (
    `id` VARCHAR(60) PRIMARY KEY,
    `server_id` VARCHAR(60) NOT NULL,
    `file_path` VARCHAR(1000) NOT NULL,
    `version` INTEGER NOT NULL,
    `snapshot_id` VARCHAR(60) NOT NULL,
    `size` INTEGER NOT NULL DEFAULT 0,
    `checksum` VARCHAR(64),
    `message` VARCHAR(500),
    `created_by` VARCHAR(100) NOT NULL DEFAULT '',
    `created_at` DATETIME DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX IF NOT EXISTS `idx_ops_file_version` ON `ops_file_version` (`server_id`, `file_path`, `version`);

CREATE TABLE IF NOT EXISTS `ops_file_snapshot` (
    `id` VARCHAR(60) PRIMARY KEY,
    `server_id` VARCHAR(60) NOT NULL,
    `file_path` VARCHAR(1000) NOT NULL,
    `content` BLOB,                                   -- 文件内容（二进制）
    `size` INTEGER NOT NULL DEFAULT 0,
    `checksum` VARCHAR(64) NOT NULL DEFAULT '',
    `created_at` DATETIME DEFAULT CURRENT_TIMESTAMP
);

-- ─── 报表（Sprint 3）──────────────────────────────────────────
CREATE TABLE IF NOT EXISTS `ops_report` (
    `id` VARCHAR(60) PRIMARY KEY,
    `type` VARCHAR(20) NOT NULL,                      -- daily / weekly / monthly
    `period_start` VARCHAR(20) NOT NULL,
    `period_end` VARCHAR(20) NOT NULL,
    `data_json` TEXT,
    `created_at` DATETIME DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX IF NOT EXISTS `idx_ops_report_type` ON `ops_report` (`type`, `period_start`);

-- ─── 服务器状态变更日志（Sprint 3 SLA 依赖）──────────────────
CREATE TABLE IF NOT EXISTS `ops_server_status_log` (
    `id` VARCHAR(60) PRIMARY KEY,
    `server_id` VARCHAR(60) NOT NULL,
    `from_status` VARCHAR(20),
    `to_status` VARCHAR(20) NOT NULL,
    `change_time` DATETIME DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX IF NOT EXISTS `idx_ops_server_status_log` ON `ops_server_status_log` (`server_id`, `change_time`);
