-- ============================================
-- V1.1.4 2026-07-24 长期记忆改造（阶段 3：生命周期与冲突处理）
-- kg_entities 增加事实时间区间（valid_from/valid_to）、逻辑删除标记（deleted_at）
-- 与显著性字段（strength/access_count/last_accessed_at）
-- ============================================

ALTER TABLE `kg_entities` ADD COLUMN `valid_from` TEXT;
ALTER TABLE `kg_entities` ADD COLUMN `valid_to` TEXT;
ALTER TABLE `kg_entities` ADD COLUMN `deleted_at` TEXT;
ALTER TABLE `kg_entities` ADD COLUMN `strength` REAL DEFAULT 1.0;
ALTER TABLE `kg_entities` ADD COLUMN `access_count` INTEGER DEFAULT 0;
ALTER TABLE `kg_entities` ADD COLUMN `last_accessed_at` TEXT;
