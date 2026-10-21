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
--
-- 【链路源的诚实性】旧版链路源可能配的是「业务封装的单一查询端点」，而现在的产品口径是
-- 「链路源只支持标准协议（Jaeger HTTP API）」。把这种地址仍然声明成 `api_type='jaeger'` 的
-- 可用源，等于配置在撒谎：用户看到「我是标准 Jaeger 源」，真机上却只是 404/301。
-- 因此本迁移按下面的**通用判据**区分，非标准形态一律落成 `base_url=''` + 「待重新配置」文案：
--
--   非标准 Jaeger 根地址 ⟺ ① 地址不含 `://`，或 `://` 之后为空（不是绝对 URL）；或
--                          ② 带 query 串（`?…`，根地址不会有）；或
--                          ③ 主机之后的路径**≥ 3 段**（0 段 = `http://host:16686`，
--                             1–2 段允许反向代理前缀 `https://host/jaeger`、`https://host/observability/jaeger`；
--                             ≥3 段基本只可能是具体动作端点，如 `…/api/monitor/<业务>/query`）；或
--                          ④ 路径**尾段是通用动作词**（query / query_range / search / traces /
--                             services / api / report / exec —— 全是 HTTP/链路领域的通用词，
--                             不含任何公司/厂商名，也不写死任何网关路径）。
--
-- 判据纯通用；只会把**明显不像根地址**的形态清空。反例检查（task-55 回报逐条实测）：
--   判为「标准根地址 → 原样迁移」：`http://host:16686`、`http://host:16686/`、`http://127.0.0.1:16686`、
--     `https://host/jaeger`、`https://host/observability/jaeger`、`https://host:16686/jaeger/`
--   判为「非标准 → 清空 + 提示」：旧封装单一查询端点（≥3 段且以 `query` 结尾）、`…/jaeger/api`、
--     带 `?` 的地址、非绝对 URL
--   已知残留假阴性（如实记录）：恰好 2 段且尾段不是动作词的端点（如 `…/a/b`）仍会被当成根地址——
--   宁可少清不可误清：**清空的代价是用户要重填地址，误清的代价是"看起来能用实际 404"**已由 ②③④ 覆盖。
--
-- 判据实测（task-55 交付时的 14 条反例检查，真库副本 + 内存库跑通，逐条与预期一致）：
--   标准根地址（原样迁移）：http://host:16686 | http://host:16686/ | http://127.0.0.1:16686 |
--     https://host/jaeger | https://host/observability/jaeger | https://host:16686/jaeger/
--   非标准（清空 + 提示）：https://<任意网关>/api/monitor/<业务>/query（≥3 段 + 尾段 query）|
--     https://host/jaeger/api（尾段动作词）| https://host/query?service=x（带 query 串）|
--     https://host/a/b/c（≥3 段）| not-a-url | http://
--   已知假阴性（如实记录，见上）：https://host/a/b
-- 幂等：本文件可任意次重复执行——清空后 `base_url <> ''` 不再命中；自愈 UPDATE 只认「与旧 key 原值逐字相等」
--   的行，用户后来手填/改过的地址**绝不覆盖**（真库副本二次执行 diff 为空）。
-- 旧 key **保留不动**（用户可自行取回原地址）；代码不读它们。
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

-- 链路源地址判据（只算一次，INSERT 与下方自愈 UPDATE 共用同一套口径；见文件头）
-- 链路 INSERT 用 `WITH`：先把旧地址拆成 url / rest（主机之后）/ rp（去掉主机与前导、尾斜杠后的路径）
WITH `legacy_trace` AS (
    SELECT trim(COALESCE((SELECT `config_value` FROM `system_config` WHERE `config_key` = 'opsTraceSourceUrl'), '')) AS `url`
),
`legacy_trace_parts` AS (
    SELECT `url`,
           CASE WHEN instr(`url`, '://') > 0 THEN substr(`url`, instr(`url`, '://') + 3) ELSE '' END AS `rest`
    FROM `legacy_trace`
),
`legacy_trace_path` AS (
    SELECT `url`, `rest`,
           CASE WHEN instr(`rest`, '/') > 0
                THEN rtrim(substr(`rest`, instr(`rest`, '/') + 1), '/')
                ELSE '' END AS `rp`
    FROM `legacy_trace_parts`
),
`legacy_trace_verdict` AS (
    SELECT `url`, `rest`, `rp`,
           CASE WHEN (
                instr(`url`, '://') = 0
                OR `rest` = ''
                OR instr(`url`, '?') > 0
                OR (length(`rp`) - length(replace(`rp`, '/', ''))) >= 2
                OR `rp` IN ('query', 'query_range', 'search', 'traces', 'services', 'api', 'report', 'exec')
                OR `rp` LIKE '%/query' OR `rp` LIKE '%/query_range' OR `rp` LIKE '%/search'
                OR `rp` LIKE '%/traces' OR `rp` LIKE '%/services' OR `rp` LIKE '%/api'
                OR `rp` LIKE '%/report' OR `rp` LIKE '%/exec'
           ) THEN 0 ELSE 1 END AS `is_standard`
    FROM `legacy_trace_path`
)
INSERT INTO `ops_obs_source`
    (`code`, `kind`, `name`, `tags`, `api_type`, `base_url`, `series_path`, `tag_queries`,
     `auth_scheme`, `token`, `allowlist`, `allow_intranet`, `remark`)
SELECT
    'default',
    'trace',
    CASE WHEN `v`.`is_standard` = 1 THEN '默认链路源（迁移自原配置）' ELSE '默认链路源（待重新配置）' END,
    '迁移',
    COALESCE(NULLIF(lower(trim((SELECT `config_value` FROM `system_config` WHERE `config_key` = 'opsTraceSourceApiType'))), ''), 'jaeger'),
    CASE WHEN `v`.`is_standard` = 1 THEN `v`.`url` ELSE '' END,
    COALESCE((SELECT `config_value` FROM `system_config` WHERE `config_key` = 'opsTraceSourceSeriesPath'), ''),
    COALESCE((SELECT `config_value` FROM `system_config` WHERE `config_key` = 'opsTraceSourceTagQueries'), ''),
    COALESCE(NULLIF(lower(trim((SELECT `config_value` FROM `system_config` WHERE `config_key` = 'opsTraceSourceAuthScheme'))), ''), 'bearer'),
    COALESCE((SELECT `config_value` FROM `system_config` WHERE `config_key` = 'opsTraceSourceToken'), ''),
    COALESCE((SELECT `config_value` FROM `system_config` WHERE `config_key` = 'opsTraceSourceAllowlist'), ''),
    CASE WHEN lower(trim(COALESCE((SELECT `config_value` FROM `system_config` WHERE `config_key` = 'opsTraceSourceAllowIntranet'), '1'))) IN ('0', 'false', 'no') THEN 0 ELSE 1 END,
    CASE WHEN `v`.`is_standard` = 1 THEN '' ELSE '迁移自旧版业务封装配置，现已只支持标准协议，请填写标准 Jaeger 根地址（如 http://<host>:16686）' END
FROM `legacy_trace_verdict` AS `v`
WHERE NOT EXISTS (SELECT 1 FROM `ops_obs_source` WHERE `kind` = 'trace')
  AND COALESCE((SELECT `config_value` FROM `system_config` WHERE `config_key` = 'opsObsSourceMigratedTrace'), '') <> '1'
  AND `v`.`url` <> '';

-- ============================================
-- 幂等自愈：修掉更早版本的本迁移已经写坏的存量行（升级用户已经在库里、不会被重新 INSERT）
--
-- ① 「假标准链路源」：`kind='trace'` 且 **`base_url` 仍逐字等于旧 key 的原值**（说明迁移之后
--    没人改过它）且形态不是标准 Jaeger 根地址 → 清空 base_url + 「待重新配置」文案。
--    只认「等于旧 key 原值」是关键：用户后来手填/改过的地址**绝不覆盖**（不误伤）。
--    幂等：清空后 `base_url <> ''` 不再成立 → 二次启动不再命中，也不会重复改。
-- ② 历史 apiType 字面量归一：旧版业务封装配置写进库里的历史值 → `custom`。
--    这是**配置数据值**兼容（旧版写进用户库的字面量），不是厂商引用；其它未知值**不动**
--    （由 provider 明确报错，不静默当成原生源）。
-- ============================================
WITH `legacy_trace` AS (
    SELECT lower(trim(COALESCE((SELECT `config_value` FROM `system_config` WHERE `config_key` = 'opsTraceSourceUrl'), ''))) AS `url`
),
`legacy_trace_parts` AS (
    SELECT `url`,
           CASE WHEN instr(`url`, '://') > 0 THEN substr(`url`, instr(`url`, '://') + 3) ELSE '' END AS `rest`
    FROM `legacy_trace`
),
`legacy_trace_path` AS (
    SELECT `url`, `rest`,
           CASE WHEN instr(`rest`, '/') > 0
                THEN rtrim(substr(`rest`, instr(`rest`, '/') + 1), '/')
                ELSE '' END AS `rp`
    FROM `legacy_trace_parts`
),
`legacy_trace_verdict` AS (
    SELECT `url`,
           CASE WHEN (
                instr(`url`, '://') = 0
                OR `rest` = ''
                OR instr(`url`, '?') > 0
                OR (length(`rp`) - length(replace(`rp`, '/', ''))) >= 2
                OR `rp` IN ('query', 'query_range', 'search', 'traces', 'services', 'api', 'report', 'exec')
                OR `rp` LIKE '%/query' OR `rp` LIKE '%/query_range' OR `rp` LIKE '%/search'
                OR `rp` LIKE '%/traces' OR `rp` LIKE '%/services' OR `rp` LIKE '%/api'
                OR `rp` LIKE '%/report' OR `rp` LIKE '%/exec'
           ) THEN 0 ELSE 1 END AS `is_standard`
    FROM `legacy_trace_path`
)
UPDATE `ops_obs_source`
SET `base_url` = '',
    `name` = '默认链路源（待重新配置）',
    `remark` = '迁移自旧版业务封装配置，现已只支持标准协议，请填写标准 Jaeger 根地址（如 http://<host>:16686）'
WHERE `kind` = 'trace'
  AND `base_url` <> ''
  -- 只认「与旧 key 原值逐字相等」的行 = 迁移之后没人改过它；用户手填/改过的地址绝不覆盖
  AND lower(trim(`base_url`)) = (SELECT `url` FROM `legacy_trace_verdict`)
  AND (SELECT `is_standard` FROM `legacy_trace_verdict`) = 0;

UPDATE `ops_obs_source`
SET `api_type` = 'custom'
WHERE `kind` = 'metric'
  AND lower(trim(`api_type`)) = 'poseidon';

-- 写入按 kind 的一次性迁移标记（幂等；用随机 id 避免与种子固定 id 冲突）
INSERT INTO `system_config` (`id`, `config_key`, `config_value`, `config_desc`, `create_time`, `update_time`)
SELECT lower(hex(randomblob(16))), 'opsObsSourceMigratedMetric', '1', '指标源一次性迁移标记', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP
WHERE NOT EXISTS (SELECT 1 FROM `system_config` WHERE `config_key` = 'opsObsSourceMigratedMetric');

INSERT INTO `system_config` (`id`, `config_key`, `config_value`, `config_desc`, `create_time`, `update_time`)
SELECT lower(hex(randomblob(16))), 'opsObsSourceMigratedTrace', '1', '链路源一次性迁移标记', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP
WHERE NOT EXISTS (SELECT 1 FROM `system_config` WHERE `config_key` = 'opsObsSourceMigratedTrace');