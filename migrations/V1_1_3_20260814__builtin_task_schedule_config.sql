-- ============================================
-- 内置运维后台任务周期配置（V1.1.3）
-- 各引擎主循环每轮重读 system_config，修改后即时生效无需重启。
-- opsCollectIntervalSec 已有种子（id='25'），此处不重复插入。
-- 引擎侧均有代码内默认值回退，即使种子缺失也能正常工作。
-- ============================================
INSERT OR IGNORE INTO `system_config` (`id`, `config_key`, `config_value`, `config_desc`, `create_time`, `update_time`) VALUES
('59', 'opsAggregateHourlyIntervalSec', '3600', '指标小时聚合周期（秒，300-86400）', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('60', 'opsAggregateDailyIntervalSec', '86400', '指标日聚合周期（秒，3600-604800）', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('61', 'opsPredictionIntervalSec', '86400', '智能预测周期（秒，3600-604800）', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('62', 'opsReportDailyTime', '00:05', '日报生成时刻（HH:MM，24小时制）', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('63', 'opsReportWeeklyTime', '00:10', '周报生成时刻（HH:MM，每周一）', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('64', 'opsReportMonthlyTime', '00:15', '月报生成时刻（HH:MM，每月1日）', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP);
