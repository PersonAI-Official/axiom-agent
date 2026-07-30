-- ============================================
-- V1.1.3 2026-07-24 长期记忆改造（阶段 0+1）
-- 应用元数据表：记录 embedding 模型身份（模型名:维度），
-- 防止模型变更后静默写入不同维度的向量导致召回退化
-- ============================================

CREATE TABLE IF NOT EXISTS `app_metadata` (
    `key`   TEXT PRIMARY KEY,
    `value` TEXT
);

-- 摘要节点原文回溯指针（raw_memory id 列表，格式: raw:id1,id2,...）
ALTER TABLE `kg_entities` ADD COLUMN `source_ref` TEXT;
