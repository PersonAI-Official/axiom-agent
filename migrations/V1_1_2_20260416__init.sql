-- ============================================================
-- 纯服务器运维（ops）转型基线
-- 本迁移为转型后的基线 schema：A2A / 多通道 / MCP / CodeGraph /
-- 技能 / 待办 等非运维功能的表与种子已移除。
-- 由旧版本（free 模式）升级的数据库不在本基线兼容范围内，
-- 请使用全新数据目录初始化。
-- ============================================================

-- 智能体基础信息表
CREATE TABLE IF NOT EXISTS `ai_agent` (
    `id` VARCHAR(60) PRIMARY KEY,
    `name` VARCHAR(300) NOT NULL DEFAULT '',
    `role_name` VARCHAR(300) NOT NULL,
    `description` VARCHAR(1000),
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
    `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP
);

-- 智能体配置表
CREATE TABLE IF NOT EXISTS `ai_agent_config` (
    `id` VARCHAR(60) PRIMARY KEY,
    `agent_id` VARCHAR(60) NOT NULL,
    `config_key` VARCHAR(300) NOT NULL,
    `config_value` TEXT,
    `config_desc` VARCHAR(500),
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
    `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP
);

-- 智能体关系表
CREATE TABLE IF NOT EXISTS `ai_agent_relation` (
    `id` VARCHAR(60) PRIMARY KEY,
    `source_agent_id` VARCHAR(60) NOT NULL,
    `target_agent_id` VARCHAR(60) NOT NULL,
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP
);

CREATE INDEX IF NOT EXISTS `idx_ai_agent_relation_source` ON `ai_agent_relation` (`source_agent_id`);

-- 原始记忆表 (Raw Memory)
-- 存储未经处理的原始对话记录，包含完整的对话信息和元数据。
CREATE TABLE IF NOT EXISTS `raw_memory` (
    `id` VARCHAR(60) PRIMARY KEY, -- 主键ID (字符串)
    `agent_id` VARCHAR(60) NOT NULL DEFAULT 'default',
    `upload_file_content` TEXT, -- 上传文件信息(JSON对象数组)
    `role` VARCHAR(30) NOT NULL DEFAULT 'ai', -- 存储角色(user/ai)
    `content` TEXT, -- 消息内容(JSON字符串)
    `agent_type` VARCHAR(30) NOT NULL DEFAULT 'main', -- 智能体类型(main/search/skill/memory/ontology/local/virtual)
    `conversation_id` VARCHAR(60), -- 会话ID (字符串)
    `input_token` INTEGER DEFAULT 0, -- 输入token数量
    `cached_input_token` INTEGER DEFAULT 0,
    `output_token` INTEGER DEFAULT 0, -- 输出token数量
    `is_summary` INTEGER DEFAULT 0, -- 是否已摘要(0-否, 1-是)
    `sequence_no` INTEGER DEFAULT 0, -- 排序序号
    `workspace_id` VARCHAR(60), -- 工作空间ID
    `quest_id` VARCHAR(60), -- 任务ID
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP -- 创建时间
);

CREATE INDEX IF NOT EXISTS `idx_raw_memory_agent_id` ON `raw_memory` (`agent_id`);
CREATE INDEX IF NOT EXISTS `idx_raw_memory_sequence_no` ON `raw_memory` (`agent_id`, `sequence_no`, `create_time`);
CREATE INDEX IF NOT EXISTS `idx_raw_memory_workspace_id` ON `raw_memory` (`workspace_id`);
CREATE INDEX IF NOT EXISTS `idx_raw_memory_quest_id` ON `raw_memory` (`quest_id`);

-- 短期记忆表 (Short Term Memory)
-- 存储当前对话会话中的临时信息，用于维护对话上下文。
CREATE TABLE IF NOT EXISTS `short_term_memory` (
    `id` VARCHAR(60) PRIMARY KEY, -- 主键ID (字符串)
    `agent_id` VARCHAR(60) NOT NULL DEFAULT 'default',
    `upload_file_content` TEXT, -- 上传文件信息(JSON对象数组)
    `role` VARCHAR(30) NOT NULL DEFAULT 'ai', -- 存储角色(user/ai)
    `content` TEXT, -- 消息内容(JSON字符串)
    `agent_type` VARCHAR(30) NOT NULL DEFAULT 'main', -- 智能体类型(main/search/skill/memory/ontology/local/virtual)
    `conversation_id` VARCHAR(60), -- 会话ID (字符串)
    `input_token` INTEGER DEFAULT 0, -- 输入token数量
    `cached_input_token` INTEGER DEFAULT 0,
    `output_token` INTEGER DEFAULT 0, -- 输出token数量
    `answer_score` DECIMAL(4, 2), -- 回答质量评分(0-10分)
    `sequence_no` INTEGER DEFAULT 0, -- 排序序号
    `workspace_id` VARCHAR(60), -- 工作空间ID
    `quest_id` VARCHAR(60), -- 任务ID
    `parent_conversation_id` VARCHAR(60), -- 父会话ID（子智能体委派，主智能体为NULL）
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP -- 创建时间
);

CREATE INDEX IF NOT EXISTS `idx_short_term_memory_agent_id` ON `short_term_memory` (`agent_id`);
CREATE INDEX IF NOT EXISTS `idx_short_term_memory_sequence_no` ON `short_term_memory` (`agent_id`, `sequence_no`, `create_time`);
CREATE INDEX IF NOT EXISTS `idx_short_term_memory_workspace_id` ON `short_term_memory` (`workspace_id`);
CREATE INDEX IF NOT EXISTS `idx_short_term_memory_quest_id` ON `short_term_memory` (`quest_id`);
CREATE INDEX IF NOT EXISTS `idx_short_term_memory_parent_conversation_id` ON `short_term_memory` (`parent_conversation_id`);

-- 知识图谱结构化记忆-实体表 (Knowledge Graph - Entities)
-- 存储重要的实体信息。
CREATE TABLE IF NOT EXISTS `kg_entities` (
    `id` VARCHAR(60) NOT NULL, -- 实体唯一标识符 (字符串)
    `agent_id` VARCHAR(60) NOT NULL DEFAULT 'default',
    `label` VARCHAR(300) NOT NULL, -- 实体标签
    `description` VARCHAR(1000), -- 实体描述
    `type` VARCHAR(100), -- 实体类型
    `attributes` TEXT, -- 实体属性集合(JSON对象)
    `fts_content` TEXT, -- 分词后的检索内容 (用于 FTS)
    `embedding` TEXT, -- 实体向量数据(JSON数组格式，用于sqlite-vec)
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP, -- 创建时间
    `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP, -- 更新时间
    PRIMARY KEY (`agent_id`, `id`)
);

CREATE TABLE IF NOT EXISTS `kg_entity_content` (
    `id` VARCHAR(60) NOT NULL,
    `agent_id` VARCHAR(60) NOT NULL DEFAULT 'default',
    `content` TEXT,
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
    `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
    PRIMARY KEY (`agent_id`, `id`),
    FOREIGN KEY (`agent_id`, `id`) REFERENCES `kg_entities`(`agent_id`, `id`) ON DELETE CASCADE
);

-- 知识图谱实体表 FTS 虚拟表
CREATE VIRTUAL TABLE IF NOT EXISTS `kg_entities_fts` USING fts5(id UNINDEXED, agent_id UNINDEXED, fts_content, tokenize = 'trigram');

CREATE INDEX IF NOT EXISTS `idx_kg_entities_agent_id` ON `kg_entities` (`agent_id`);
CREATE INDEX IF NOT EXISTS `idx_kg_entity_content_agent_id` ON `kg_entity_content` (`agent_id`);

-- 知识图谱结构化记忆-关系表 (Knowledge Graph - Relations)
-- 存储实体之间的关系信息。
CREATE TABLE IF NOT EXISTS `kg_relations` (
    `id` VARCHAR(60) PRIMARY KEY, -- 关系唯一标识符 (字符串)
    `agent_id` VARCHAR(60) NOT NULL DEFAULT 'default',
    `source_id` VARCHAR(60) NOT NULL, -- 起始实体ID
    `target_id` VARCHAR(60) NOT NULL, -- 目标实体ID
    `relation_label` VARCHAR(300) NOT NULL, -- 关系标签/类型
    `path` VARCHAR(1000), -- 目标节点的层级路径，格式如 /1/6/10/
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP -- 创建时间
);

CREATE INDEX IF NOT EXISTS `idx_kg_relations_agent_id` ON `kg_relations` (`agent_id`);
CREATE INDEX IF NOT EXISTS `idx_kg_relations_agent_path` ON `kg_relations` (`agent_id`, `path`);

-- 系统配置表 (System Config)
-- 存储系统的全局配置项。
CREATE TABLE IF NOT EXISTS `system_config` (
    `id` VARCHAR(60) PRIMARY KEY, -- 主键ID (字符串)
    `config_key` VARCHAR(300) NOT NULL UNIQUE, -- 配置项键名
    `config_value` TEXT, -- 配置项值
    `config_desc` VARCHAR(500), -- 配置项描述
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP, -- 创建时间
    `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP -- 更新时间
);

-- 多工作密钥表
CREATE TABLE IF NOT EXISTS `mutil_work_secret_key` (
    `id` VARCHAR(60) PRIMARY KEY,
    `agent_id` VARCHAR(60) NOT NULL DEFAULT 'default',
    `name` VARCHAR(300) NOT NULL,
    `content` TEXT NOT NULL,
    `description` VARCHAR(500),
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
    `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
    UNIQUE (`agent_id`, `name`)
);

CREATE INDEX IF NOT EXISTS `idx_mutil_work_secret_key_name` ON `mutil_work_secret_key` (`name`);
CREATE INDEX IF NOT EXISTS `idx_mutil_work_secret_key_agent_id` ON `mutil_work_secret_key` (`agent_id`);

-- 子智能体表 (Sub Agent)
-- 存储子智能体信息，支持本地和远程智能体
CREATE TABLE IF NOT EXISTS `sub_agent` (
    `id` VARCHAR(60) PRIMARY KEY, -- 主键ID（即子智能体ID）
    `type` VARCHAR(30) NOT NULL DEFAULT 'local', -- 类型(local、remote、virtual)
    `agent_id` VARCHAR(60) NOT NULL DEFAULT 'default', -- 智能体ID
    `sub_agent_name` VARCHAR(300), -- 子智能体名称
    `sub_agent_role` VARCHAR(300), -- 子智能体角色
    `sub_agent_description` VARCHAR(1000), -- 子智能体描述
    `chat_url` VARCHAR(1000), -- 对话URL（远程使用）
    `agent_card_url` VARCHAR(1000), -- 智能体卡片URL（远程使用）
    `friend_impression` VARCHAR(1000), -- 好友印象
    `skills_content` TEXT, -- 技能内容（历史字段，保留兼容）
    `tool_categories` TEXT, -- 工具集编码(JSON数组格式，如 ["GRAPH_READ", "OPS_SERVER"])
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP, -- 创建时间
    `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP -- 更新时间
);

CREATE INDEX IF NOT EXISTS `idx_sub_agent_agent_id` ON `sub_agent` (`agent_id`);
CREATE INDEX IF NOT EXISTS `idx_sub_agent_type` ON `sub_agent` (`type`);

-- ============================================
-- 向量检索支持 (sqlite-vec)
-- ============================================

-- 实体向量表
CREATE VIRTUAL TABLE IF NOT EXISTS `entities_vec` USING vec0(
    id TEXT PRIMARY KEY,
    embedding float[1024]
);

-- 定时任务表 (Schedule Task)
-- 存储智能体的定时任务信息
CREATE TABLE IF NOT EXISTS `schedule_task` (
    `id` VARCHAR(60) PRIMARY KEY, -- 主键ID
    `agent_id` VARCHAR(60) NOT NULL DEFAULT 'default', -- 智能体ID
    `name` VARCHAR(300) NOT NULL, -- 任务名称
    `description` VARCHAR(1000), -- 任务描述
    `cron_expression` VARCHAR(100) NOT NULL, -- Cron表达式
    `task_content` TEXT, -- 任务内容（要执行的指令）
    `workspace_id` VARCHAR(60) DEFAULT NULL, -- 工作空间ID
    `quest_id` VARCHAR(60) DEFAULT NULL, -- 任务ID
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP, -- 创建时间
    `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP -- 更新时间
);

CREATE INDEX IF NOT EXISTS `idx_schedule_task_agent_id` ON `schedule_task` (`agent_id`);
CREATE INDEX IF NOT EXISTS `idx_schedule_task_workspace_id` ON `schedule_task` (`workspace_id`);
CREATE INDEX IF NOT EXISTS `idx_schedule_task_quest_id` ON `schedule_task` (`quest_id`);

-- ============================================
-- 工作空间信息表
-- 存储智能体的工作空间信息，支持多工作空间隔离
-- ============================================
CREATE TABLE IF NOT EXISTS `workspace_info` (
    `id` VARCHAR(60) PRIMARY KEY,
    `agent_id` VARCHAR(60) NOT NULL,
    `name` VARCHAR(300) NOT NULL,
    `absolute_path` VARCHAR(1000),
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX IF NOT EXISTS `idx_workspace_info_agent_id` ON `workspace_info` (`agent_id`);

-- ============================================
-- 任务信息表
-- 存储工作空间下的任务信息，支持任务状态管理
-- ============================================
CREATE TABLE IF NOT EXISTS `quest_info` (
    `id` VARCHAR(60) PRIMARY KEY,
    `workspace_id` VARCHAR(60) NOT NULL,
    `name` VARCHAR(300) NOT NULL,
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX IF NOT EXISTS `idx_quest_info_workspace_id` ON `quest_info` (`workspace_id`);

-- 事件记录表 (Event Record)
-- 存储智能体执行过程中产生的 AGUI 事件，以 JSON 字符串形式保存完整事件数据。
CREATE TABLE IF NOT EXISTS `event_record` (
    `id` VARCHAR(60) PRIMARY KEY, -- 主键ID (字符串)
    `agent_id` VARCHAR(60) NOT NULL DEFAULT 'default', -- 智能体ID
    `event_type` VARCHAR(60) NOT NULL, -- 事件类型(RUN_STARTED/TEXT_MESSAGE_CONTENT/TOOL_CALL_START等)
    `agent_type` VARCHAR(30) NOT NULL DEFAULT 'main', -- 智能体类型(main/search/skill/memory/ontology/local/virtual)
    `conversation_id` VARCHAR(60), -- 会话ID
    `agent_phase` VARCHAR(30), -- Agent执行阶段(INPUT/THINKING/TOOL_EXECUTION/OUTPUT)
    `visibility` VARCHAR(30), -- 事件可见性(SHOW/COLLAPSED/HIDDEN/NA)
    `payload` TEXT, -- 事件载荷(JSON字符串)，存放完整 AguiEvent 对象
    `sequence_no` INTEGER DEFAULT 0, -- 排序序号
    `workspace_id` VARCHAR(60), -- 工作空间ID
    `quest_id` VARCHAR(60), -- 任务ID
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP -- 创建时间
);

CREATE INDEX IF NOT EXISTS `idx_event_record_agent_id` ON `event_record` (`agent_id`);
CREATE INDEX IF NOT EXISTS `idx_event_record_conversation_id` ON `event_record` (`agent_id`, `conversation_id`, `sequence_no`);
CREATE INDEX IF NOT EXISTS `idx_event_record_workspace_id` ON `event_record` (`workspace_id`);
CREATE INDEX IF NOT EXISTS `idx_event_record_quest_id` ON `event_record` (`quest_id`);

-- ============================================
-- Triggers for FTS Synchronization
-- ============================================

-- Knowledge Graph Entities
CREATE TRIGGER IF NOT EXISTS `kg_entities_ai` AFTER INSERT ON `kg_entities` BEGIN
    INSERT INTO `kg_entities_fts` (id, agent_id, fts_content) VALUES (new.id, new.agent_id, new.fts_content);
END;
CREATE TRIGGER IF NOT EXISTS `kg_entities_ad` AFTER DELETE ON `kg_entities` BEGIN
    DELETE FROM `kg_entities_fts` WHERE id = old.id AND agent_id = old.agent_id;
END;
CREATE TRIGGER IF NOT EXISTS `kg_entities_au` AFTER UPDATE ON `kg_entities` BEGIN
    DELETE FROM `kg_entities_fts` WHERE id = old.id AND agent_id = old.agent_id;
    INSERT INTO `kg_entities_fts` (id, agent_id, fts_content) VALUES (new.id, new.agent_id, new.fts_content);
END;

CREATE TRIGGER IF NOT EXISTS `kg_entities_content_ad` AFTER DELETE ON `kg_entities` BEGIN
    DELETE FROM `kg_entity_content` WHERE id = old.id AND agent_id = old.agent_id;
END;

-- Triggers for Vector Synchronization (知识图谱实体)
CREATE TRIGGER IF NOT EXISTS `entities_vec_ai` AFTER INSERT ON `kg_entities`
WHEN new.embedding IS NOT NULL BEGIN
    INSERT INTO `entities_vec` (id, embedding) VALUES (new.agent_id || ':' || new.id, vec_f32(new.embedding));
END;
CREATE TRIGGER IF NOT EXISTS `entities_vec_ad` AFTER DELETE ON `kg_entities` BEGIN
    DELETE FROM `entities_vec` WHERE id = old.agent_id || ':' || old.id;
END;
CREATE TRIGGER IF NOT EXISTS `entities_vec_au` AFTER UPDATE ON `kg_entities`
WHEN new.embedding IS NOT NULL BEGIN
    DELETE FROM `entities_vec` WHERE id = old.agent_id || ':' || old.id;
    INSERT INTO `entities_vec` (id, embedding) VALUES (new.agent_id || ':' || new.id, vec_f32(new.embedding));
END;

-- ============================================
-- 系统配置初始数据 (System Config)
-- ============================================
INSERT INTO `system_config` (`id`, `config_key`, `config_value`, `config_desc`, `create_time`, `update_time`) VALUES
('1', 'apiKey', '', 'OpenAI API密钥', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('2', 'modelVendor', 'server_remote', '模型厂商(kimi, qwen, openai等)', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('3', 'modelName', 'default', '使用的AI模型名称', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('4', 'modelUrl', '', '模型API基础地址', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('5', 'embeddingApiKey', '', '嵌入模型API密钥', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('6', 'embeddingVendor', 'server_remote', '嵌入模型模型厂商(kimi, qwen, openai等)', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('7', 'embeddingModelCode', 'default', '使用的嵌入模型模型名称', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('8', 'embeddingDimension', '1024', '使用的嵌入模型模型维度', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('9', 'embeddingModelUrl', '', '嵌入模型模型API基础地址', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('10', 'baseUrl', '', '项目基础访问地址', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('11', 'reactMaxIterations', '100', 'ReAct迭代次数上限', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('14', 'userAgreementAccepted', 'false', '是否已同意用户协议', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('16', 'sessionMinOriWindowSize', '3', '会话历史窗口原始记录最小值', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('17', 'sessionShortSize', '10', '短期记忆会话个数', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('18', 'sessionMaxWindowToken', '50000', '会话最大 token 数', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('19', 'serverurl', 'https://personai.chat/person-ai-index', '服务端基础地址', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('22', 'reactMaxLoopToken', '10000', 'ReAct 循环中上下文最大 token 数', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('23', 'modelMultimodal', 'false', '自定义模型是否支持多模态（图片理解）', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('24', 'appVersion', '1.0.0', '当前系统版本号', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP);
