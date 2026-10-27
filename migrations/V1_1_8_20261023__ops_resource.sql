-- ============================================
-- 升版 V1_1_8：中间件与应用资源管理（ops_resource）
--
-- 目标：把「非 SQL、非主机」的运维资产（中间件、应用、工作负载）纳入统一资源模型，
--       指标走通用键值表（metric_key 维度），告警走实体化字段 + 独立规则表。
--
-- 说明：
-- - 本迁移只建表 / 建索引 / 种子配置键，全部幂等；不改动既有 ops_server_metric /
--   ops_datasource_metric 等固定列指标表。
-- - ops_alert 的 entity_type / entity_id / rule_key 三列由 run_migrations 中的
--   ensure 列迁移补齐（SQLite 无 ADD COLUMN IF NOT EXISTS）。
-- - 资源间依赖关系存 Grafeo 图库（data/topology.grafeo），不建关系表。
-- ============================================

-- ---------- 资源实例注册表 ----------
CREATE TABLE IF NOT EXISTS `ops_resource` (
    `id` VARCHAR(60) PRIMARY KEY,
    `kind` VARCHAR(20) NOT NULL DEFAULT 'middleware', -- middleware / app / workload
    `type_code` VARCHAR(50) NOT NULL DEFAULT '',      -- redis / kafka / mongodb / jvm-app / ...
    `name` VARCHAR(300) NOT NULL,
    `server_id` VARCHAR(60) NOT NULL DEFAULT '',      -- 承载主机（空 = 外部托管/未绑定）
    `app_id` VARCHAR(60) NOT NULL DEFAULT '',         -- 归属应用（kind='app' 的 resource.id，空 = 未归类）
    `data_plane` VARCHAR(20) NOT NULL DEFAULT 'probe',-- collect / probe / query（采集口径，页面显性标记）
    `address` VARCHAR(300) NOT NULL DEFAULT '',       -- host:port / 连接地址
    `credential` TEXT,                                -- 连接凭证（AES-256-GCM 密文）
    `install_type` VARCHAR(20) NOT NULL DEFAULT 'direct', -- direct / docker / podman
    `service_record_id` VARCHAR(60) NOT NULL DEFAULT '',  -- 关联 ops_server_service 发现行（升格溯源）
    `probe_url` TEXT,                                 -- HTTP 健康探测地址（空 = 不做 HTTP 探测）
    `params_json` TEXT NOT NULL DEFAULT '{}',         -- 类型专属连接参数（vhost / db 序号 / bootstrap...）
    `status` VARCHAR(20) NOT NULL DEFAULT 'unknown',  -- online / warning / offline / unknown
    `status_text` VARCHAR(300) NOT NULL DEFAULT '',   -- 最近一次探测/采集的状态原文
    `enabled` INTEGER NOT NULL DEFAULT 1,
    `tags` VARCHAR(500) NOT NULL DEFAULT '',          -- 逗号分隔
    `group_name` VARCHAR(300) NOT NULL DEFAULT '',    -- 自定义分组（页面按分组筛选）
    `notify_channel_ids` TEXT NOT NULL DEFAULT '',    -- 通知渠道覆盖（空 = 继承全局）
    `last_probe_at` DATETIME,
    `last_collect_at` DATETIME,
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
    `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
    UNIQUE (`kind`, `type_code`, `name`, `server_id`)
);
CREATE INDEX IF NOT EXISTS `idx_ops_resource_server` ON `ops_resource` (`server_id`);
CREATE INDEX IF NOT EXISTS `idx_ops_resource_app` ON `ops_resource` (`app_id`);
CREATE INDEX IF NOT EXISTS `idx_ops_resource_type` ON `ops_resource` (`type_code`, `status`);

-- ---------- 通用指标明细（保留 24h，与既有两类指标表策略一致） ----------
CREATE TABLE IF NOT EXISTS `ops_resource_metric` (
    `id` VARCHAR(60) PRIMARY KEY,
    `resource_id` VARCHAR(60) NOT NULL,
    `metric_key` VARCHAR(100) NOT NULL,
    `value_num` REAL NOT NULL DEFAULT 0,
    `value_text` TEXT,                              -- 状态类指标（如集群状态/版本）
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX IF NOT EXISTS `idx_ops_resource_metric` ON `ops_resource_metric` (`resource_id`, `metric_key`, `create_time`);
CREATE INDEX IF NOT EXISTS `idx_ops_resource_metric_time` ON `ops_resource_metric` (`create_time`);

-- ---------- 小时级聚合（保留 30 天） ----------
CREATE TABLE IF NOT EXISTS `ops_resource_metric_hourly` (
    `id` VARCHAR(60) PRIMARY KEY,
    `resource_id` VARCHAR(60) NOT NULL,
    `metric_key` VARCHAR(100) NOT NULL,
    `hour` VARCHAR(20) NOT NULL,
    `avg` REAL NOT NULL DEFAULT 0,
    `min` REAL NOT NULL DEFAULT 0,
    `max` REAL NOT NULL DEFAULT 0,
    `p95` REAL NOT NULL DEFAULT 0,
    `sample_count` INTEGER NOT NULL DEFAULT 0,
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX IF NOT EXISTS `idx_ops_resource_metric_hourly` ON `ops_resource_metric_hourly` (`resource_id`, `metric_key`, `hour`);

-- ---------- 日级聚合（保留 1 年） ----------
CREATE TABLE IF NOT EXISTS `ops_resource_metric_daily` (
    `id` VARCHAR(60) PRIMARY KEY,
    `resource_id` VARCHAR(60) NOT NULL,
    `metric_key` VARCHAR(100) NOT NULL,
    `day` VARCHAR(20) NOT NULL,
    `avg` REAL NOT NULL DEFAULT 0,
    `min` REAL NOT NULL DEFAULT 0,
    `max` REAL NOT NULL DEFAULT 0,
    `p95` REAL NOT NULL DEFAULT 0,
    `sample_count` INTEGER NOT NULL DEFAULT 0,
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX IF NOT EXISTS `idx_ops_resource_metric_daily` ON `ops_resource_metric_daily` (`resource_id`, `metric_key`, `day`);

-- ---------- 告警规则（实例化自 profile 建议值，可编辑/停用） ----------
CREATE TABLE IF NOT EXISTS `ops_resource_alert_rule` (
    `id` VARCHAR(60) PRIMARY KEY,
    `resource_id` VARCHAR(60) NOT NULL,
    `metric_key` VARCHAR(100) NOT NULL,
    `op` VARCHAR(10) NOT NULL DEFAULT 'gte',        -- gte / lte / gt / lt / eq / ne
    `warning` REAL,                                 -- 空 = 该级不告警
    `critical` REAL,
    `for_secs` INTEGER NOT NULL DEFAULT 60,         -- 持续时长防抖
    `enabled` INTEGER NOT NULL DEFAULT 1,
    `notify_channel_ids` TEXT NOT NULL DEFAULT '',  -- 空 = 继承实体/全局
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
    `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
    UNIQUE (`resource_id`, `metric_key`, `op`)
);
CREATE INDEX IF NOT EXISTS `idx_ops_resource_alert_rule_resource` ON `ops_resource_alert_rule` (`resource_id`);

-- ---------- 采集日志（自证：执行了什么、耗时、失败原因；保留 7 天） ----------
CREATE TABLE IF NOT EXISTS `ops_resource_collect_log` (
    `id` VARCHAR(60) PRIMARY KEY,
    `resource_id` VARCHAR(60) NOT NULL,
    `data_plane` VARCHAR(20) NOT NULL DEFAULT '',
    `command` TEXT,                                 -- 已脱敏的命令/请求描述
    `status` VARCHAR(20) NOT NULL DEFAULT 'success',-- success / failed / timeout / skipped
    `duration_ms` INTEGER NOT NULL DEFAULT 0,
    `metrics_count` INTEGER NOT NULL DEFAULT 0,
    `error` TEXT,
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX IF NOT EXISTS `idx_ops_resource_collect_log` ON `ops_resource_collect_log` (`resource_id`, `create_time`);

-- ---------- 系统配置种子键（幂等：按 config_key 判存，id 用随机串避免与固定 id 冲突） ----------
INSERT INTO `system_config` (`id`, `config_key`, `config_value`, `config_desc`, `create_time`, `update_time`)
SELECT lower(hex(randomblob(16))), 'opsResourceCollectIntervalSec', '60', '中间件/应用指标采集间隔（秒，10-3600）', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP
WHERE NOT EXISTS (SELECT 1 FROM `system_config` WHERE `config_key` = 'opsResourceCollectIntervalSec');

INSERT INTO `system_config` (`id`, `config_key`, `config_value`, `config_desc`, `create_time`, `update_time`)
SELECT lower(hex(randomblob(16))), 'opsResourceMetricRetentionHours', '24', '中间件/应用指标明细保留时长（小时）', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP
WHERE NOT EXISTS (SELECT 1 FROM `system_config` WHERE `config_key` = 'opsResourceMetricRetentionHours');

INSERT INTO `system_config` (`id`, `config_key`, `config_value`, `config_desc`, `create_time`, `update_time`)
SELECT lower(hex(randomblob(16))), 'opsResourceOfflineFailCount', '3', '连续采集失败次数，达到判定资源失联', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP
WHERE NOT EXISTS (SELECT 1 FROM `system_config` WHERE `config_key` = 'opsResourceOfflineFailCount');

INSERT INTO `system_config` (`id`, `config_key`, `config_value`, `config_desc`, `create_time`, `update_time`)
SELECT lower(hex(randomblob(16))), 'opsResourceAggregateHourlyIntervalSec', '3600', '中间件指标小时聚合间隔（秒）', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP
WHERE NOT EXISTS (SELECT 1 FROM `system_config` WHERE `config_key` = 'opsResourceAggregateHourlyIntervalSec');

INSERT INTO `system_config` (`id`, `config_key`, `config_value`, `config_desc`, `create_time`, `update_time`)
SELECT lower(hex(randomblob(16))), 'opsResourceAggregateDailyIntervalSec', '86400', '中间件指标日聚合间隔（秒）', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP
WHERE NOT EXISTS (SELECT 1 FROM `system_config` WHERE `config_key` = 'opsResourceAggregateDailyIntervalSec');

INSERT INTO `system_config` (`id`, `config_key`, `config_value`, `config_desc`, `create_time`, `update_time`)
SELECT lower(hex(randomblob(16))), 'opsResourceCollectLogRetentionDays', '7', '中间件采集日志保留时长（天）', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP
WHERE NOT EXISTS (SELECT 1 FROM `system_config` WHERE `config_key` = 'opsResourceCollectLogRetentionDays');

INSERT INTO `system_config` (`id`, `config_key`, `config_value`, `config_desc`, `create_time`, `update_time`)
SELECT lower(hex(randomblob(16))), 'opsResourceAlertEnabled', 'true', '中间件/应用阈值告警总开关（关闭后只采集不告警）', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP
WHERE NOT EXISTS (SELECT 1 FROM `system_config` WHERE `config_key` = 'opsResourceAlertEnabled');

INSERT INTO `system_config` (`id`, `config_key`, `config_value`, `config_desc`, `create_time`, `update_time`)
SELECT lower(hex(randomblob(16))), 'opsResourceCollectTimeoutSec', '10', '中间件单次采集/探测超时（秒，3-60）', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP
WHERE NOT EXISTS (SELECT 1 FROM `system_config` WHERE `config_key` = 'opsResourceCollectTimeoutSec');

-- ---------- 存量 Redis 数据源迁入资源模型（V1_1_8 一步到位，幂等） ----------
-- 口径：数据源管理只保留 SQL 类连接（MySQL/PostgreSQL/...），Redis 归中间件。
-- 迁移顺序：先复制（保留原 id）→ 再删数据源行；两步都带存在性判断，重复执行无副作用。
-- 指标与聚合表不搬（数据源指标列模型与资源指标键值模型不同，历史数据留在原表；
-- 新采集从迁移时刻起写入 ops_resource_metric）。
INSERT INTO `ops_resource` (
    `id`, `kind`, `type_code`, `name`, `server_id`, `app_id`, `data_plane`, `address`,
    `credential`, `install_type`, `service_record_id`, `probe_url`, `params_json`, `status`,
    `status_text`, `enabled`, `tags`, `group_name`, `notify_channel_ids`,
    `last_probe_at`, `last_collect_at`, `create_time`, `update_time`
)
SELECT
    -- 采集口径：Redis 走协议采集（无凭证时免认证连接，失败会落采集日志并标 offline），
    -- 而不是「仅探活」——迁入中间件的意义就是拿到指标，探活口径会让人误以为没数据
    d.`id`, 'middleware', 'redis', d.`name`, '', '', 'collect',
    CASE
        WHEN trim(COALESCE(d.`host`, '')) = '' THEN ''
        WHEN COALESCE(d.`port`, 0) > 0 THEN trim(d.`host`) || ':' || d.`port`
        ELSE trim(d.`host`)
    END,
    NULLIF(d.`credential_encrypted`, ''), 'direct', '', NULL,
    CASE
        WHEN trim(COALESCE(d.`database`, '')) = '' THEN '{"source":"datasource"}'
        ELSE '{"source":"datasource","database":"' || trim(d.`database`) || '"}'
    END,
    CASE lower(trim(COALESCE(d.`status`, '')))
        WHEN 'online' THEN 'online'
        WHEN 'warning' THEN 'warning'
        ELSE 'offline'
    END,
    '',
    1, COALESCE(d.`tags`, ''), '', '',
    d.`last_connected_at`, NULL,
    COALESCE(d.`create_time`, CURRENT_TIMESTAMP), CURRENT_TIMESTAMP
FROM `ops_datasource` d
WHERE lower(trim(d.`db_type`)) = 'redis'
  AND NOT EXISTS (SELECT 1 FROM `ops_resource` r WHERE r.`id` = d.`id`);

DELETE FROM `ops_datasource` WHERE lower(trim(`db_type`)) = 'redis';
-- 迁移前的 Redis 数据源告警归档：这些告警的 server_id 就是原数据源 id（= 现在资源 id），
-- 归属已变（数据源 → 中间件），留未恢复会变成没人能处理的僵尸告警，故一次性置恢复并标注（幂等）。
UPDATE `ops_alert`
SET `resolved` = 1,
    `resolved_at` = COALESCE(`resolved_at`, CURRENT_TIMESTAMP),
    `update_time` = CURRENT_TIMESTAMP,
    `message` = `message` || '（历史告警归档：Redis 已从数据源迁入中间件）'
WHERE `resolved` = 0
  AND EXISTS (
      SELECT 1 FROM `ops_resource` r
      WHERE r.`id` = `ops_alert`.`server_id`
        AND r.`type_code` = 'redis'
        AND r.`params_json` LIKE '%"source":"datasource"%'
  );
