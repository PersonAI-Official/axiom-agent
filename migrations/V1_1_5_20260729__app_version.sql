-- ============================================
-- 系统配置新增：当前系统版本号 (appVersion)
-- ============================================
INSERT OR IGNORE INTO `system_config` (`id`, `config_key`, `config_value`, `config_desc`, `create_time`, `update_time`) VALUES
('24', 'appVersion', '1.0.0', '当前系统版本号', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP);
