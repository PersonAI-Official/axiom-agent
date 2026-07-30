-- 运维模式巡检配置项
-- 新增定时巡检全局开关、执行超时、异常自动告警开关
INSERT OR IGNORE INTO `system_config` (`id`, `config_key`, `config_value`, `config_desc`, `create_time`, `update_time`) VALUES
('29', 'opsInspectionEnabled', 'true', '是否启用定时巡检', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('30', 'opsInspectionTimeoutMin', '30', '巡检任务执行超时时间（分钟）', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('31', 'opsInspectionAutoAlert', 'true', '巡检发现异常时是否自动写入告警', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP);
