-- ============================================
-- 升版 V1_1_7：可观测数据源清单（指标源 / 链路源）
--
-- 用户可配置多个源（开发/测试/正式等），每个源有唯一编码 code；
-- 智能体工具与看板按 code 指定从哪个源查询。**不参与服务器指标采集**（采集恒 SSH）。
-- 一条记录 = 一个源，metric / trace 共用本表，用 kind 区分。
-- ============================================

CREATE TABLE IF NOT EXISTS `ops_obs_source` (
    `id` INTEGER PRIMARY KEY AUTOINCREMENT,
    `code` TEXT NOT NULL,                          -- 唯一编码（大小写不敏感、去空格后唯一，见下方唯一索引）
    `kind` TEXT NOT NULL,                          -- 'metric' 指标源 / 'trace' 链路源
    `name` TEXT NOT NULL DEFAULT '',               -- 显示名
    `tags` TEXT NOT NULL DEFAULT '',               -- 逗号分隔标签（与服务器资产 tags 同风格）
    `api_type` TEXT NOT NULL DEFAULT 'prometheus', -- metric: prometheus 原生 / custom 业务封装；trace: jaeger
    `base_url` TEXT NOT NULL DEFAULT '',
    `series_path` TEXT NOT NULL DEFAULT '',        -- 业务封装信封路径（如 data；空 = 缺省）
    `tag_queries` TEXT NOT NULL DEFAULT '',        -- 标签发现查询（一行一个 PromQL；空 = 内置默认 up）
    `auth_scheme` TEXT NOT NULL DEFAULT 'bearer',  -- none / bearer
    `token` TEXT NOT NULL DEFAULT '',              -- 密文（v1: 前缀），禁止明文
    `allowlist` TEXT NOT NULL DEFAULT '',          -- 出网白名单，每行一条
    `allow_intranet` INTEGER NOT NULL DEFAULT 1,   -- 是否允许内网地址
    `remark` TEXT NOT NULL DEFAULT '',
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
    `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP
);

-- 编码唯一（大小写不敏感 + 去空格）：按 `kind` 分命名空间（metric / trace 各自唯一），
-- 配合应用层校验给出友好提示。早期版本曾建过全局唯一索引 uq_ops_obs_source_code
-- （会让 metric / trace 的 `default` 互相冲突），此处幂等删除以自愈。
DROP INDEX IF EXISTS `uq_ops_obs_source_code`;
CREATE UNIQUE INDEX IF NOT EXISTS `uq_ops_obs_source_kind_code`
    ON `ops_obs_source` (`kind`, lower(trim(`code`)));

-- ============================================
-- 存量库一次性迁移：旧单条全局配置 → 各 1 条记录（code='default'）
--
-- 幂等三重保证：① 该 kind 的标记位（opsObsSourceMigratedMetric / opsObsSourceMigratedTrace）；
-- ② 该 kind 尚无记录；③ 旧地址非空。标记位按 kind 独立，早期版本写过的全局标记
-- opsObsSourceMigrated 已被本版本忽略（该表述已废弃，仅保留在库里）。
-- 标记位先于插入判定：用户若删除了迁移出来的记录，重启不会把旧配置"复活"。
-- 加密 token 原样搬运（不解密再加密）；旧 key 保留兜底，但代码不再读写它们。
-- ============================================

INSERT INTO `ops_obs_source`
    (`code`, `kind`, `name`, `tags`, `api_type`, `base_url`, `series_path`, `tag_queries`,
     `auth_scheme`, `token`, `allowlist`, `allow_intranet`, `remark`)
SELECT
    'default',
    'metric',
    '默认指标源（迁移自原配置）',
    '迁移',
    COALESCE(NULLIF(lower(trim((SELECT `config_value` FROM `system_config` WHERE `config_key` = 'opsMetricSourceApiType'))), ''), 'prometheus'),
    trim((SELECT `config_value` FROM `system_config` WHERE `config_key` = 'opsMetricSourceUrl')),
    COALESCE((SELECT `config_value` FROM `system_config` WHERE `config_key` = 'opsMetricSourceSeriesPath'), ''),
    COALESCE((SELECT `config_value` FROM `system_config` WHERE `config_key` = 'opsMetricSourceTagQueries'), ''),
    COALESCE(NULLIF(lower(trim((SELECT `config_value` FROM `system_config` WHERE `config_key` = 'opsMetricSourceAuthScheme'))), ''), 'bearer'),
    COALESCE((SELECT `config_value` FROM `system_config` WHERE `config_key` = 'opsMetricSourceToken'), ''),
    COALESCE((SELECT `config_value` FROM `system_config` WHERE `config_key` = 'opsMetricSourceAllowlist'), ''),
    CASE WHEN lower(trim(COALESCE((SELECT `config_value` FROM `system_config` WHERE `config_key` = 'opsMetricSourceAllowIntranet'), '1'))) IN ('0', 'false', 'no') THEN 0 ELSE 1 END,
    ''
WHERE NOT EXISTS (SELECT 1 FROM `ops_obs_source` WHERE `kind` = 'metric')
  AND COALESCE((SELECT `config_value` FROM `system_config` WHERE `config_key` = 'opsObsSourceMigratedMetric'), '') <> '1'
  AND COALESCE(trim((SELECT `config_value` FROM `system_config` WHERE `config_key` = 'opsMetricSourceUrl')), '') <> '';

INSERT INTO `ops_obs_source`
    (`code`, `kind`, `name`, `tags`, `api_type`, `base_url`, `series_path`, `tag_queries`,
     `auth_scheme`, `token`, `allowlist`, `allow_intranet`, `remark`)
SELECT
    'default',
    'trace',
    '默认链路源（迁移自原配置）',
    '迁移',
    COALESCE(NULLIF(lower(trim((SELECT `config_value` FROM `system_config` WHERE `config_key` = 'opsTraceSourceApiType'))), ''), 'jaeger'),
    trim((SELECT `config_value` FROM `system_config` WHERE `config_key` = 'opsTraceSourceUrl')),
    COALESCE((SELECT `config_value` FROM `system_config` WHERE `config_key` = 'opsTraceSourceSeriesPath'), ''),
    COALESCE((SELECT `config_value` FROM `system_config` WHERE `config_key` = 'opsTraceSourceTagQueries'), ''),
    COALESCE(NULLIF(lower(trim((SELECT `config_value` FROM `system_config` WHERE `config_key` = 'opsTraceSourceAuthScheme'))), ''), 'bearer'),
    COALESCE((SELECT `config_value` FROM `system_config` WHERE `config_key` = 'opsTraceSourceToken'), ''),
    COALESCE((SELECT `config_value` FROM `system_config` WHERE `config_key` = 'opsTraceSourceAllowlist'), ''),
    CASE WHEN lower(trim(COALESCE((SELECT `config_value` FROM `system_config` WHERE `config_key` = 'opsTraceSourceAllowIntranet'), '1'))) IN ('0', 'false', 'no') THEN 0 ELSE 1 END,
    ''
WHERE NOT EXISTS (SELECT 1 FROM `ops_obs_source` WHERE `kind` = 'trace')
  AND COALESCE((SELECT `config_value` FROM `system_config` WHERE `config_key` = 'opsObsSourceMigratedTrace'), '') <> '1'
  AND COALESCE(trim((SELECT `config_value` FROM `system_config` WHERE `config_key` = 'opsTraceSourceUrl')), '') <> '';

-- 写入按 kind 的一次性迁移标记（幂等；用随机 id 避免与种子固定 id 冲突）
INSERT INTO `system_config` (`id`, `config_key`, `config_value`, `config_desc`, `create_time`, `update_time`)
SELECT lower(hex(randomblob(16))), 'opsObsSourceMigratedMetric', '1', '指标源一次性迁移标记', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP
WHERE NOT EXISTS (SELECT 1 FROM `system_config` WHERE `config_key` = 'opsObsSourceMigratedMetric');

INSERT INTO `system_config` (`id`, `config_key`, `config_value`, `config_desc`, `create_time`, `update_time`)
SELECT lower(hex(randomblob(16))), 'opsObsSourceMigratedTrace', '1', '链路源一次性迁移标记', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP
WHERE NOT EXISTS (SELECT 1 FROM `system_config` WHERE `config_key` = 'opsObsSourceMigratedTrace');