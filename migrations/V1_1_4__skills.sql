-- 技能管理表结构（skill / skill_fts / skill_resource / skill_vec）
-- 全部 CREATE TABLE IF NOT EXISTS / CREATE VIRTUAL TABLE IF NOT EXISTS，新库老库幂等执行。

-- ─── skill：技能主表 ──────────────────────────────────────────
CREATE TABLE IF NOT EXISTS `skill` (
    `id` VARCHAR(60) PRIMARY KEY,
    `agent_id` VARCHAR(60) NOT NULL DEFAULT 'default',
    `name` VARCHAR(300) NOT NULL,
    `description` VARCHAR(1000),
    `content` TEXT,
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
    `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP
);

-- ─── skill_fts：FTS5 全文检索虚拟表（trigram 分词） ──────────
CREATE VIRTUAL TABLE IF NOT EXISTS `skill_fts` USING fts5(
    id UNINDEXED, agent_id UNINDEXED, fts_content,
    tokenize = 'trigram'
);

-- 存量回填：迁移前已存在的 skill 行同步写入 FTS 索引
INSERT INTO `skill_fts` (id, agent_id, fts_content)
SELECT id, agent_id, name || ' ' || IFNULL(description, '') FROM `skill`
WHERE id NOT IN (SELECT id FROM `skill_fts`);

-- 触发器：INSERT/DELETE/UPDATE 自动同步 FTS 索引
CREATE TRIGGER IF NOT EXISTS `skill_fts_ai` AFTER INSERT ON `skill` BEGIN
    INSERT INTO `skill_fts` (id, agent_id, fts_content)
    VALUES (new.id, new.agent_id, new.name || ' ' || IFNULL(new.description, ''));
END;

CREATE TRIGGER IF NOT EXISTS `skill_fts_ad` AFTER DELETE ON `skill` BEGIN
    DELETE FROM `skill_fts` WHERE id = old.id AND agent_id = old.agent_id;
END;

CREATE TRIGGER IF NOT EXISTS `skill_fts_au` AFTER UPDATE ON `skill` BEGIN
    DELETE FROM `skill_fts` WHERE id = old.id AND agent_id = old.agent_id;
    INSERT INTO `skill_fts` (id, agent_id, fts_content)
    VALUES (new.id, new.agent_id, new.name || ' ' || IFNULL(new.description, ''));
END;

-- ─── skill_resource：技能资源文件表 ──────────────────────────
CREATE TABLE IF NOT EXISTS `skill_resource` (
    `id` VARCHAR(60) PRIMARY KEY,
    `skill_id` VARCHAR(60) NOT NULL,
    `name` VARCHAR(300) NOT NULL,
    `type` INTEGER DEFAULT 0,
    `content` TEXT,
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
    `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP
);

-- ─── skill_vec：vec0 向量检索虚拟表（1024 维） ───────────────
CREATE VIRTUAL TABLE IF NOT EXISTS `skill_vec` USING vec0(
    id TEXT PRIMARY KEY,
    embedding float[1024]
);
