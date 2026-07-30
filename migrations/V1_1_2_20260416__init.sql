-- ============================================================
-- 纯服务器运维（ops）模式基线 schema
-- 本迁移为唯一基线：包含全部业务表、ops 表、FTS/向量触发器与种子数据。
-- 历史功能（A2A / 多通道 / MCP / CodeGraph / 技能 / 待办 /
-- 多智能体关系）的表与字段已移除；由旧版本升级的数据库不在
-- 兼容范围内，请使用全新数据目录初始化。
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

-- 原始记忆表 (Raw Memory)
-- 存储未经处理的原始对话记录，包含完整的对话信息和元数据。
CREATE TABLE IF NOT EXISTS `raw_memory` (
    `id` VARCHAR(60) PRIMARY KEY, -- 主键ID (字符串)
    `agent_id` VARCHAR(60) NOT NULL DEFAULT 'default',
    `role` VARCHAR(30) NOT NULL DEFAULT 'ai', -- 存储角色(user/ai)
    `content` TEXT, -- 消息内容(JSON字符串)
    `agent_type` VARCHAR(30) NOT NULL DEFAULT 'main', -- 智能体类型(main/local/virtual)
    `conversation_id` VARCHAR(60), -- 会话ID (字符串)
    `input_token` INTEGER DEFAULT 0, -- 输入token数量
    `cached_input_token` INTEGER DEFAULT 0, -- 缓存命中token数量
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
    `role` VARCHAR(30) NOT NULL DEFAULT 'ai', -- 存储角色(user/ai)
    `content` TEXT, -- 消息内容(JSON字符串)
    `agent_type` VARCHAR(30) NOT NULL DEFAULT 'main', -- 智能体类型(main/local/virtual)
    `conversation_id` VARCHAR(60), -- 会话ID (字符串)
    `input_token` INTEGER DEFAULT 0, -- 输入token数量
    `cached_input_token` INTEGER DEFAULT 0, -- 缓存命中token数量
    `output_token` INTEGER DEFAULT 0, -- 输出token数量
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
-- 存储重要的实体信息；含摘要回溯指针、事实时间区间、逻辑删除与显著性字段。
CREATE TABLE IF NOT EXISTS `kg_entities` (
    `id` VARCHAR(60) NOT NULL, -- 实体唯一标识符 (字符串)
    `agent_id` VARCHAR(60) NOT NULL DEFAULT 'default',
    `label` VARCHAR(300) NOT NULL, -- 实体标签
    `description` VARCHAR(1000), -- 实体描述
    `type` VARCHAR(100), -- 实体类型
    `attributes` TEXT, -- 实体属性集合(JSON对象)
    `fts_content` TEXT, -- 分词后的检索内容 (用于 FTS)
    `embedding` TEXT, -- 实体向量数据(JSON数组格式，用于sqlite-vec)
    `source_ref` TEXT, -- 摘要节点原文回溯指针（raw_memory id 列表，格式: raw:id1,id2,...）
    `valid_from` TEXT, -- 事实生效时间
    `valid_to` TEXT, -- 事实失效时间
    `deleted_at` TEXT, -- 逻辑删除标记
    `strength` REAL DEFAULT 1.0, -- 记忆显著性强度
    `access_count` INTEGER DEFAULT 0, -- 访问次数
    `last_accessed_at` TEXT, -- 最近访问时间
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

-- 应用元数据表
-- 记录 embedding 模型身份（模型名:维度），防止模型变更后静默写入
-- 不同维度的向量导致召回退化
CREATE TABLE IF NOT EXISTS `app_metadata` (
    `key`   TEXT PRIMARY KEY,
    `value` TEXT
);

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
-- 存储虚拟子智能体信息（运维模式仅使用 virtual 类型）
CREATE TABLE IF NOT EXISTS `sub_agent` (
    `id` VARCHAR(60) PRIMARY KEY, -- 主键ID（即子智能体ID）
    `type` VARCHAR(30) NOT NULL DEFAULT 'virtual', -- 类型(virtual)
    `agent_id` VARCHAR(60) NOT NULL DEFAULT 'default', -- 智能体ID
    `sub_agent_name` VARCHAR(300), -- 子智能体名称
    `sub_agent_role` VARCHAR(300), -- 子智能体角色
    `sub_agent_description` VARCHAR(1000), -- 子智能体描述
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
    `agent_type` VARCHAR(30) NOT NULL DEFAULT 'main', -- 智能体类型(main/local/virtual)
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
-- 服务器运维（ops）表
-- 服务器资产、指标采样、告警、运维会话绑定、审计日志
-- ============================================

-- ─── ops_server（服务器资产表）───────────────────────────────
CREATE TABLE IF NOT EXISTS `ops_server` (
    `id` VARCHAR(60) PRIMARY KEY,
    `name` VARCHAR(300) NOT NULL,              -- 主机名，如 prod-web-01
    `host` VARCHAR(300) NOT NULL,              -- 连接地址（IP 或域名）
    `port` INTEGER NOT NULL DEFAULT 22,        -- SSH 端口
    `username` VARCHAR(100) NOT NULL,          -- SSH 登录用户
    `auth_type` VARCHAR(20) NOT NULL DEFAULT 'password', -- password / private_key
    `secret_key_id` VARCHAR(60),               -- 凭证引用 mutil_work_secret_key.id，密码/私钥不落本表
    `distro` VARCHAR(200) NOT NULL DEFAULT '', -- 系统发行版（连接后自动识别）
    `tags` VARCHAR(500) NOT NULL DEFAULT '',   -- 标签，逗号分隔
    `location` VARCHAR(200) NOT NULL DEFAULT '',
    `status` VARCHAR(20) NOT NULL DEFAULT 'offline', -- online / warning / offline
    `last_connected_at` DATETIME,              -- 最近连接成功时间
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
    `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP
);

CREATE INDEX IF NOT EXISTS `idx_ops_server_status` ON `ops_server` (`status`);

-- ─── ops_server_metric（指标采样表，仅保留近 24 小时明细）─────
CREATE TABLE IF NOT EXISTS `ops_server_metric` (
    `id` VARCHAR(60) PRIMARY KEY,
    `server_id` VARCHAR(60) NOT NULL,
    `cpu` REAL NOT NULL DEFAULT 0,             -- CPU 使用率 %
    `memory` REAL NOT NULL DEFAULT 0,          -- 内存使用率 %
    `disk` REAL NOT NULL DEFAULT 0,            -- 磁盘使用率 %（根分区）
    `net_in` REAL NOT NULL DEFAULT 0,          -- 网络入速率 KB/s
    `net_out` REAL NOT NULL DEFAULT 0,         -- 网络出速率 KB/s
    `load_avg` VARCHAR(50) NOT NULL DEFAULT '',-- 负载 "0.42, 0.58, 0.71"
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP -- 采样时间
);

CREATE INDEX IF NOT EXISTS `idx_ops_metric_server_time` ON `ops_server_metric` (`server_id`, `create_time`);

-- ─── ops_alert（告警表）──────────────────────────────────────
CREATE TABLE IF NOT EXISTS `ops_alert` (
    `id` VARCHAR(60) PRIMARY KEY,
    `server_id` VARCHAR(60) NOT NULL,
    `level` VARCHAR(20) NOT NULL,              -- critical / warning / info
    `message` VARCHAR(1000) NOT NULL,
    `resolved` INTEGER NOT NULL DEFAULT 0,     -- 0 未恢复 / 1 已恢复
    `analyze_status` VARCHAR(20) NOT NULL DEFAULT 'pending', -- 智能体排查状态：pending / analyzing / done / failed / skipped（防抖跳过）
    `analysis` TEXT,                           -- 智能体排查结论（原因分析与建议）
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
    `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP
);

CREATE INDEX IF NOT EXISTS `idx_ops_alert_server` ON `ops_alert` (`server_id`, `resolved`);

-- ─── ops_chat_session（运维会话绑定表，id 与 quest_info.id 一致）
CREATE TABLE IF NOT EXISTS `ops_chat_session` (
    `id` VARCHAR(60) PRIMARY KEY,              -- 与 quest_info.id 一致
    `title` VARCHAR(300) NOT NULL DEFAULT '新会话',
    `server_ids` VARCHAR(2000) NOT NULL DEFAULT '', -- 目标服务器 id，逗号分隔
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
    `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP
);

-- ─── ops_audit_log（审计日志表）──────────────────────────────
CREATE TABLE IF NOT EXISTS `ops_audit_log` (
    `id` VARCHAR(60) PRIMARY KEY,
    `session_id` VARCHAR(60),                  -- 来源会话（ops_chat_session.id），手动操作为空
    `server_id` VARCHAR(60) NOT NULL,
    `server_name` VARCHAR(300) NOT NULL DEFAULT '', -- 冗余，便于列表展示
    `operator` VARCHAR(100) NOT NULL DEFAULT '',    -- 操作人（agent / 用户名）
    `intent` VARCHAR(300) NOT NULL DEFAULT '',      -- 命令意图（AI 生成）
    `explanation` TEXT,                          -- 命令解释（low 档模型生成，与风险等级同源）
    `command` TEXT NOT NULL,                     -- 实际执行命令
    `risk` VARCHAR(20) NOT NULL,               -- 五级风险：safe / low / medium / high / critical
    `status` VARCHAR(20) NOT NULL,             -- success / failed / blocked / pending
    `output` TEXT,                             -- 执行输出（截断存储，上限 64KB）
    `exit_code` INTEGER,
    `duration` INTEGER NOT NULL DEFAULT 0,     -- 耗时 ms
    `confirmed_by` VARCHAR(100),               -- 命令确认人，系统内置自动流程（采集/自动排查）为空
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
    `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP
);

CREATE INDEX IF NOT EXISTS `idx_ops_audit_server` ON `ops_audit_log` (`server_id`, `create_time`);
CREATE INDEX IF NOT EXISTS `idx_ops_audit_risk` ON `ops_audit_log` (`risk`, `status`);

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
('16', 'sessionMinOriWindowSize', '3', '会话历史窗口原始记录最小值', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('17', 'sessionShortSize', '10', '短期记忆会话个数', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('18', 'sessionMaxWindowToken', '50000', '会话最大 token 数', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('19', 'serverurl', 'https://personai.chat/person-ai-index', '服务端基础地址', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('22', 'reactMaxLoopToken', '10000', 'ReAct 循环中上下文最大 token 数', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('23', 'modelMultimodal', 'false', '自定义模型是否支持多模态（图片理解）', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('24', 'appVersion', '1.0.0', '当前系统版本号', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP);
