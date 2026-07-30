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

-- A2A 智能体信息表
-- 用于存储智能体的基础信息与接入信息（本地/naocs/remote）。
CREATE TABLE IF NOT EXISTS `a2a_agent_info` (
    `id` VARCHAR(60) PRIMARY KEY, -- 智能体ID
    `name` VARCHAR(300) NOT NULL, -- 智能体名称
    `description` VARCHAR(1000), -- 智能体描述
    `skills` TEXT, -- 技能信息(JSON)
    `source_type` VARCHAR(30) NOT NULL DEFAULT 'local', -- 来源类型(local、naocs、remote)
    `agent_card_url` VARCHAR(1000), -- 智能体卡片URL
    `chat_url` VARCHAR(1000), -- 对话URL
    `api_key` TEXT, -- API Key
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP, -- 创建时间
    `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP -- 修改时间
);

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
    `skills_content` TEXT, -- 技能内容
    `tool_categories` TEXT, -- 工具集编码(JSON数组格式，如 ["SKILL_READ", "GRAPH_READ"])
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

-- 待办事项表 (Todo Item)
-- 存储智能体的待办事项信息
CREATE TABLE IF NOT EXISTS `todo_item` (
    `id` VARCHAR(60) PRIMARY KEY, -- 主键ID
    `agent_id` VARCHAR(60) NOT NULL DEFAULT 'default', -- 智能体ID
    `title` VARCHAR(300) NOT NULL, -- 待办标题
    `description` VARCHAR(1000), -- 描述
    `status` VARCHAR(20) NOT NULL DEFAULT 'pending', -- 状态：pending/in_progress/completed
    `sort_order` INTEGER DEFAULT 0, -- 排序号
    `workspace_id` VARCHAR(60) DEFAULT NULL, -- 工作空间ID
    `quest_id` VARCHAR(60) DEFAULT NULL, -- 任务ID
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP, -- 创建时间
    `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP -- 更新时间
);

CREATE INDEX IF NOT EXISTS `idx_todo_item_agent_id` ON `todo_item` (`agent_id`);
CREATE INDEX IF NOT EXISTS `idx_todo_item_workspace_id` ON `todo_item` (`workspace_id`);
CREATE INDEX IF NOT EXISTS `idx_todo_item_quest_id` ON `todo_item` (`quest_id`);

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

-- 技能表 (Skill)
-- 存储智能体可用的技能信息
CREATE TABLE IF NOT EXISTS `skill` (
    `id` VARCHAR(60) PRIMARY KEY, -- 主键ID
    `agent_id` VARCHAR(60) NOT NULL DEFAULT 'default', -- 智能体ID
    `name` VARCHAR(300) NOT NULL, -- 技能名称
    `description` VARCHAR(1000), -- 技能描述
    `content` TEXT, -- 技能内容
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP, -- 创建时间
    `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP -- 更新时间
);

CREATE INDEX IF NOT EXISTS `idx_skill_agent_id` ON `skill` (`agent_id`);

-- 技能全文检索虚拟表（trigram，运行时由 libsimple jieba 增强中文分词）
CREATE VIRTUAL TABLE IF NOT EXISTS `skill_fts` USING fts5(
    id UNINDEXED, agent_id UNINDEXED, fts_content,
    tokenize = 'trigram'
);

-- 技能资源表 (Skill Resource)
-- 存储技能关联的资源文件信息
CREATE TABLE IF NOT EXISTS `skill_resource` (
    `id` VARCHAR(60) PRIMARY KEY, -- 主键ID
    `skill_id` VARCHAR(60) NOT NULL, -- 关联技能ID
    `name` VARCHAR(300) NOT NULL, -- 资源名称（如果type=1，需包含文件后缀）
    `type` INTEGER DEFAULT 0, -- 资源类型(0-目录, 1-文件)
    `content` TEXT, -- 资源内容（小型资源可直接存储）
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP, -- 创建时间
    `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP -- 更新时间
);

CREATE INDEX IF NOT EXISTS `idx_skill_resource_skill_id` ON `skill_resource` (`skill_id`);
CREATE INDEX IF NOT EXISTS `idx_skill_resource_type` ON `skill_resource` (`skill_id`, `type`);

-- 技能向量表
CREATE VIRTUAL TABLE IF NOT EXISTS `skill_vec` USING vec0(
    id TEXT PRIMARY KEY,
    embedding float[1024]
);

-- 多通道表 (Channel)
-- 存储智能体的多通道配置信息
CREATE TABLE IF NOT EXISTS `channel` (
    `id` VARCHAR(60) PRIMARY KEY, -- 主键ID
    `agent_id` VARCHAR(60) NOT NULL DEFAULT 'default', -- 智能体ID
    `name` VARCHAR(300) NOT NULL, -- 通道名称
    `type` VARCHAR(100) NOT NULL, -- 通道类型(web/wechat/discord/telegram/slack/email/sms)
    `description` VARCHAR(1000), -- 通道描述
    `config` TEXT, -- 通道配置(JSON格式)
    `enabled` INTEGER DEFAULT 1, -- 是否启用(0-禁用, 1-启用)
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP, -- 创建时间
    `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP -- 更新时间
);

CREATE INDEX IF NOT EXISTS `idx_channel_agent_id` ON `channel` (`agent_id`);
CREATE INDEX IF NOT EXISTS `idx_channel_type` ON `channel` (`agent_id`, `type`);
CREATE INDEX IF NOT EXISTS `idx_channel_enabled` ON `channel` (`agent_id`, `enabled`);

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
-- MCP Server 配置表
-- 存储 MCP (Model Context Protocol) 外部服务器连接配置
-- ============================================
CREATE TABLE IF NOT EXISTS `mcp_server` (
    `id` VARCHAR(60) PRIMARY KEY, -- 主键ID
    `name` VARCHAR(300) NOT NULL, -- 服务器名称
    `description` VARCHAR(1000), -- 服务器描述
    `transport_type` VARCHAR(20) NOT NULL DEFAULT 'stdio', -- 传输类型(stdio/http)
    `command` VARCHAR(1000), -- 启动命令(stdio 类型)
    `args_json` TEXT, -- 命令参数(JSON 数组, stdio 类型)
    `env_json` TEXT, -- 环境变量(JSON 对象, stdio 类型)
    `url` VARCHAR(1000), -- 服务地址(http 类型)
    `headers_json` TEXT, -- 请求头(JSON 对象, http 类型)
    `enabled` INTEGER DEFAULT 1, -- 是否启用(0-禁用, 1-启用)
    `oauth_enabled` INTEGER NOT NULL DEFAULT 0, -- 是否启用 OAuth 授权(0-否, 1-是, http 类型)
    `timeout_secs` INTEGER DEFAULT 60, -- 调用超时时间(秒)
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP, -- 创建时间
    `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP -- 更新时间
);

CREATE INDEX IF NOT EXISTS `idx_mcp_server_enabled` ON `mcp_server` (`enabled`);

-- ============================================
-- 代码知识图谱（CodeGraph）表结构
-- 设计文档：docs/代码知识图谱实施计划.md v1.3 第 4.1 / 4.2 节
-- 表名前缀 code_graph_；符号/关系 id 为确定性 sha256 哈希（由调用方生成，见文档 4.0）
-- 依赖扩展：FTS5（内置）、sqlite-vec（vec0）、libsimple（jieba 分词），须在扩展加载后执行
-- ============================================

-- 文件索引：记录每个文件的解析状态与指纹
CREATE TABLE IF NOT EXISTS `code_graph_files` (
    `id`            TEXT PRIMARY KEY,
    `workspace_id`  TEXT NOT NULL,
    `file_path`     TEXT NOT NULL,          -- 相对 workspace 的路径
    `language`      TEXT,                   -- rust/typescript/vue/...
    `content_hash`  TEXT,                   -- 文件内容 sha256，增量去重
    `mtime`         INTEGER,                -- 文件修改时间（秒；低精度仅用于粗筛，最终以 content_hash 为准）
    `symbol_count`  INTEGER DEFAULT 0,
    `status`        TEXT DEFAULT 'indexed',  -- indexed / dirty / stale / failed
    `error_msg`     TEXT,
    `indexed_at`    TEXT,
    `updated_at`    TEXT,
    UNIQUE(`workspace_id`, `file_path`)
);
CREATE INDEX IF NOT EXISTS `idx_code_graph_files_workspace` ON `code_graph_files` (`workspace_id`);
CREATE INDEX IF NOT EXISTS `idx_code_graph_files_dirty` ON `code_graph_files` (`workspace_id`, `status`);

-- 符号节点：函数/类/方法/字段/模块/文件
-- id 为确定性哈希：sha256(workspace_id : file_path : qualified_name : symbol_type) 前 32 位 hex
CREATE TABLE IF NOT EXISTS `code_graph_symbols` (
    `id`             TEXT PRIMARY KEY,
    `workspace_id`   TEXT NOT NULL,
    `file_id`        TEXT NOT NULL,
    `file_path`      TEXT NOT NULL,
    `symbol_type`    TEXT NOT NULL,          -- file/module/class/function/method/field
    `name`           TEXT NOT NULL,          -- 短名
    `qualified_name` TEXT NOT NULL,          -- 全限定名（含模块/类路径）
    `start_line`     INTEGER NOT NULL,
    `end_line`       INTEGER NOT NULL,
    `start_col`      INTEGER,
    `end_col`        INTEGER,
    `signature`      TEXT,                   -- 函数签名 / 类声明头
    `doc`            TEXT,                   -- 文档注释
    `fts_content`    TEXT,                   -- 供 FTS 索引的拼接文本
    `embedding`      TEXT,                   -- JSON 数组字符串，异步回填，触发器同步到 vec
    `updated_at`     TEXT,
    FOREIGN KEY (`file_id`) REFERENCES `code_graph_files`(`id`) ON DELETE CASCADE,
    UNIQUE(`workspace_id`, `file_path`, `qualified_name`, `symbol_type`)
);
CREATE INDEX IF NOT EXISTS `idx_code_graph_symbols_workspace` ON `code_graph_symbols` (`workspace_id`);
CREATE INDEX IF NOT EXISTS `idx_code_graph_symbols_file` ON `code_graph_symbols` (`workspace_id`, `file_path`);
CREATE INDEX IF NOT EXISTS `idx_code_graph_symbols_name` ON `code_graph_symbols` (`workspace_id`, `name`);
CREATE INDEX IF NOT EXISTS `idx_code_graph_symbols_qualified` ON `code_graph_symbols` (`workspace_id`, `qualified_name`);

-- 关系边：调用/引用/导入/实现/包含
-- contain 仅表示 module→class→method 这类结构嵌套；文件→符号的归属直接用 code_graph_symbols.file_id，不写 contain 边
-- id 为确定性哈希：sha256(workspace_id : source_symbol_id : ref_type : target_name : line) 前 32 位 hex
CREATE TABLE IF NOT EXISTS `code_graph_refs` (
    `id`                 TEXT PRIMARY KEY,
    `workspace_id`       TEXT NOT NULL,
    `source_symbol_id`   TEXT NOT NULL,       -- 引用发起方符号
    `target_symbol_id`   TEXT,                -- 解析后的目标符号（可空=未解析，回填机制见设计文档 4.0 / 5.2）
    `target_name`        TEXT NOT NULL,       -- 原始引用名（用于回填解析）
    `ref_type`           TEXT NOT NULL,       -- call/import/use/implement/contain
    `file_path`          TEXT NOT NULL,
    `line`               INTEGER NOT NULL,
    `col`                INTEGER,
    `updated_at`         TEXT,
    FOREIGN KEY (`source_symbol_id`) REFERENCES `code_graph_symbols`(`id`) ON DELETE CASCADE,
    UNIQUE(`workspace_id`, `source_symbol_id`, `ref_type`, `target_name`, `line`)
);
CREATE INDEX IF NOT EXISTS `idx_code_graph_refs_source` ON `code_graph_refs` (`workspace_id`, `source_symbol_id`);
CREATE INDEX IF NOT EXISTS `idx_code_graph_refs_target` ON `code_graph_refs` (`workspace_id`, `target_symbol_id`);
CREATE INDEX IF NOT EXISTS `idx_code_graph_refs_type` ON `code_graph_refs` (`workspace_id`, `ref_type`);

-- 全文检索虚拟表（trigram，运行时由 libsimple jieba 增强中文分词）
CREATE VIRTUAL TABLE IF NOT EXISTS `code_graph_symbols_fts` USING fts5(
    id UNINDEXED, workspace_id UNINDEXED, fts_content,
    tokenize = 'trigram'
);

-- 向量检索虚拟表（1024 维，id 拼接 workspace_id:symbol_id）
-- 注意：维度与 system_config 的 embeddingDimension 耦合，见设计文档 10.2 风险表
CREATE VIRTUAL TABLE IF NOT EXISTS `code_graph_symbols_vec` USING vec0(
    id TEXT PRIMARY KEY, embedding FLOAT[1024]
);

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

-- 技能 FTS 同步触发器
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

-- FTS 同步触发器（对齐 kg_*）
CREATE TRIGGER IF NOT EXISTS `code_graph_symbols_fts_ai` AFTER INSERT ON `code_graph_symbols` BEGIN
    INSERT INTO `code_graph_symbols_fts` (id, workspace_id, fts_content)
    VALUES (new.id, new.workspace_id, new.fts_content);
END;
CREATE TRIGGER IF NOT EXISTS `code_graph_symbols_fts_ad` AFTER DELETE ON `code_graph_symbols` BEGIN
DELETE FROM `code_graph_symbols_fts` WHERE id = old.id AND workspace_id = old.workspace_id;
END;
CREATE TRIGGER IF NOT EXISTS `code_graph_symbols_fts_au` AFTER UPDATE ON `code_graph_symbols` BEGIN
DELETE FROM `code_graph_symbols_fts` WHERE id = old.id AND workspace_id = old.workspace_id;
INSERT INTO `code_graph_symbols_fts` (id, workspace_id, fts_content)
VALUES (new.id, new.workspace_id, new.fts_content);
END;

-- vec 同步触发器（含 NULL 守卫：embedding 为解析入库后异步回填，INSERT 时必为 NULL）
CREATE TRIGGER IF NOT EXISTS `code_graph_symbols_vec_ai` AFTER INSERT ON `code_graph_symbols`
WHEN new.embedding IS NOT NULL BEGIN
    INSERT INTO `code_graph_symbols_vec` (id, embedding)
    VALUES (new.workspace_id || ':' || new.id, vec_f32(new.embedding));
END;
CREATE TRIGGER IF NOT EXISTS `code_graph_symbols_vec_ad` AFTER DELETE ON `code_graph_symbols` BEGIN
DELETE FROM `code_graph_symbols_vec` WHERE id = old.workspace_id || ':' || old.id;
END;
CREATE TRIGGER IF NOT EXISTS `code_graph_symbols_vec_au` AFTER UPDATE ON `code_graph_symbols`
                                                                   WHEN new.embedding IS NOT NULL BEGIN
DELETE FROM `code_graph_symbols_vec` WHERE id = old.workspace_id || ':' || old.id;
INSERT INTO `code_graph_symbols_vec` (id, embedding)
VALUES (new.workspace_id || ':' || new.id, vec_f32(new.embedding));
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
('21', 'a2aEnabled', 'false', '是否启用A2A功能', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('22', 'reactMaxLoopToken', '10000', 'ReAct 循环中上下文最大 token 数', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('23', 'modelMultimodal', 'false', '自定义模型是否支持多模态（图片理解）', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('24', 'appVersion', '1.0.0', '当前系统版本号', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP);
