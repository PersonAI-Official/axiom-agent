-- 升版 V1_1_4（2026-09-25）：新增看板组件表 ops_widget
-- AI 对话生成的自包含 HTML 组件，保存于看板（BoardPage）或固定到桌面独立窗口。
-- 新库 init.sql 已含该表；本迁移幂等建表，覆盖存量库升级，随每次启动重复执行安全。
CREATE TABLE IF NOT EXISTS `ops_widget` (
    `id` VARCHAR(60) PRIMARY KEY,
    `name` VARCHAR(100) NOT NULL,
    `description` VARCHAR(500),
    `html` TEXT NOT NULL,
    `pinned` INTEGER NOT NULL DEFAULT 0,
    `win_x` INTEGER,
    `win_y` INTEGER,
    `win_w` INTEGER,
    `win_h` INTEGER,
    `sort_order` INTEGER NOT NULL DEFAULT 0,
    `quest_id` VARCHAR(60) DEFAULT NULL,
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
    `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP
);
