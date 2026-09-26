-- 升版 V1_1_5（2026-09-26）：ops_widget 增加桌面窗口置顶列 always_on_top
-- 新库 init.sql 已含该列；本迁移幂等加列（仅当列缺失时执行），随每次启动重复执行安全。
-- 注意：SQLite 不支持 ALTER TABLE ADD COLUMN IF NOT EXISTS，幂等判断由调用方
-- （lib.rs migrate_widget_always_on_top）通过 pragma_table_info 完成后才会执行本文件。
ALTER TABLE `ops_widget` ADD COLUMN `always_on_top` INTEGER NOT NULL DEFAULT 0;
