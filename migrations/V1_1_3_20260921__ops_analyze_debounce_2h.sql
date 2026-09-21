-- 升版 V1_1_3（2026-09-21）：告警自动排查防抖窗口默认值 30 分钟 → 2 小时
-- init.sql 种子已同步改为 120；本迁移仅矫正仍为旧默认值 '30' 的存量库行，
-- 用户已自定义的其他值（如 60）保持不动；语句幂等，随每次启动重复执行安全。
UPDATE `system_config`
SET `config_value` = '120',
    `update_time`  = CURRENT_TIMESTAMP
WHERE `config_key` = 'opsAnalyzeDebounceMin'
  AND `config_value` = '30';
