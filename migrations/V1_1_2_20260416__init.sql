-- ============================================
-- Axiom Agent 数据库基线（合并版）
-- 单运维智能体架构：无多智能体/多工作空间维度，无 codegraph
-- 含：记忆体系（raw/short_term/kg）、技能、渠道、定时任务、待办、
--     MCP、事件记录、脚本执行记录、服务器运维（ops）16 张表
-- 由 src-tauri run_migrations 在首启时执行（sqlite-vec/libsimple 扩展加载后）
-- ============================================

-- 系统配置表 (System Config)
CREATE TABLE IF NOT EXISTS `system_config` (
    `id` VARCHAR(60) PRIMARY KEY,
    `config_key` VARCHAR(300) NOT NULL UNIQUE,
    `config_value` TEXT,
    `config_desc` VARCHAR(500),
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
    `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP
);

-- 应用元数据表：记录 embedding 模型身份（模型名:维度），
-- 防止模型变更后静默写入不同维度的向量导致召回退化
CREATE TABLE IF NOT EXISTS `app_metadata` (
    `key`   TEXT PRIMARY KEY,
    `value` TEXT
);

-- ============================================
-- 记忆体系
-- ============================================

-- 原始记忆表 (Raw Memory)：未经处理的原始对话记录
CREATE TABLE IF NOT EXISTS `raw_memory` (
    `id` VARCHAR(60) PRIMARY KEY,
    `upload_file_content` TEXT, -- 上传文件信息(JSON对象数组)
    `role` VARCHAR(30) NOT NULL DEFAULT 'ai', -- 存储角色(user/ai)
    `content` TEXT, -- 消息内容(JSON字符串)
    `agent_type` VARCHAR(30) NOT NULL DEFAULT 'main', -- 智能体类型(main/search/skill/memory/ontology/local/virtual)
    `conversation_id` VARCHAR(60), -- 会话ID
    `input_token` INTEGER DEFAULT 0,
    `cached_input_token` INTEGER DEFAULT 0,
    `output_token` INTEGER DEFAULT 0,
    `is_summary` INTEGER DEFAULT 0, -- 是否已摘要(0-否, 1-是)
    `sequence_no` INTEGER DEFAULT 0, -- 排序序号
    `quest_id` VARCHAR(60), -- 任务ID
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP
);

CREATE INDEX IF NOT EXISTS `idx_raw_memory_sequence_no` ON `raw_memory` (`sequence_no`, `create_time`);
CREATE INDEX IF NOT EXISTS `idx_raw_memory_quest_id` ON `raw_memory` (`quest_id`);

-- 短期记忆表 (Short Term Memory)：当前对话会话的临时信息
CREATE TABLE IF NOT EXISTS `short_term_memory` (
    `id` VARCHAR(60) PRIMARY KEY,
    `upload_file_content` TEXT,
    `role` VARCHAR(30) NOT NULL DEFAULT 'ai',
    `content` TEXT,
    `agent_type` VARCHAR(30) NOT NULL DEFAULT 'main',
    `conversation_id` VARCHAR(60),
    `input_token` INTEGER DEFAULT 0,
    `cached_input_token` INTEGER DEFAULT 0,
    `output_token` INTEGER DEFAULT 0,
    `answer_score` DECIMAL(4, 2), -- 回答质量评分(0-10分)
    `sequence_no` INTEGER DEFAULT 0,
    `quest_id` VARCHAR(60),
    `parent_conversation_id` VARCHAR(60), -- 父会话ID（子智能体委派，主智能体为NULL）
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP
);

CREATE INDEX IF NOT EXISTS `idx_short_term_memory_sequence_no` ON `short_term_memory` (`sequence_no`, `create_time`);
CREATE INDEX IF NOT EXISTS `idx_short_term_memory_quest_id` ON `short_term_memory` (`quest_id`);
CREATE INDEX IF NOT EXISTS `idx_short_term_memory_parent_conversation_id` ON `short_term_memory` (`parent_conversation_id`);

-- 知识图谱结构化记忆-实体表
CREATE TABLE IF NOT EXISTS `kg_entities` (
    `id` VARCHAR(60) PRIMARY KEY,
    `label` VARCHAR(300) NOT NULL, -- 实体标签
    `description` VARCHAR(1000), -- 实体描述
    `type` VARCHAR(100), -- 实体类型
    `attributes` TEXT, -- 实体属性集合(JSON对象)
    `fts_content` TEXT, -- 分词后的检索内容 (用于 FTS)
    `embedding` TEXT, -- 实体向量数据(JSON数组格式，用于sqlite-vec)
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
    `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
    `source_ref` TEXT, -- 摘要节点原文回溯指针（raw_memory id 列表，格式: raw:id1,id2,...）
    `server_ids` TEXT, -- 来源主机资源 ID 列表（逗号分隔；空 = 通用记忆）
    `quest_ids` TEXT, -- 来源会话（quest）ID 列表（逗号分隔；溯源与同会话加权）
    `valid_from` TEXT, -- 事实生效时间
    `valid_to` TEXT, -- 事实失效时间
    `deleted_at` TEXT, -- 逻辑删除标记
    `strength` REAL DEFAULT 1.0, -- 记忆强度
    `access_count` INTEGER DEFAULT 0, -- 访问次数
    `last_accessed_at` TEXT -- 最近访问时间
);

CREATE TABLE IF NOT EXISTS `kg_entity_content` (
    `id` VARCHAR(60) PRIMARY KEY,
    `content` TEXT,
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
    `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
    FOREIGN KEY (`id`) REFERENCES `kg_entities`(`id`) ON DELETE CASCADE
);

-- 知识图谱实体表 FTS 虚拟表
CREATE VIRTUAL TABLE IF NOT EXISTS `kg_entities_fts` USING fts5(id UNINDEXED, fts_content, tokenize = 'trigram');

-- 知识图谱结构化记忆-关系表
CREATE TABLE IF NOT EXISTS `kg_relations` (
    `id` VARCHAR(60) PRIMARY KEY,
    `source_id` VARCHAR(60) NOT NULL,
    `target_id` VARCHAR(60) NOT NULL,
    `relation_label` VARCHAR(300) NOT NULL,
    `path` VARCHAR(1000), -- 目标节点的层级路径，格式如 /1/6/10/
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP
);

CREATE INDEX IF NOT EXISTS `idx_kg_relations_path` ON `kg_relations` (`path`);

-- ============================================
-- 向量检索支持 (sqlite-vec)
-- ============================================

-- 实体向量表
CREATE VIRTUAL TABLE IF NOT EXISTS `entities_vec` USING vec0(
    id TEXT PRIMARY KEY,
    embedding float[1024]
);

-- ============================================
-- 密钥 / 待办 / 定时任务 / 技能 / 渠道
-- ============================================

-- 多工作密钥表
CREATE TABLE IF NOT EXISTS `mutil_work_secret_key` (
    `id` VARCHAR(60) PRIMARY KEY,
    `name` VARCHAR(300) NOT NULL,
    `content` TEXT NOT NULL,
    `description` VARCHAR(500),
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
    `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
    UNIQUE (`name`)
);

CREATE INDEX IF NOT EXISTS `idx_mutil_work_secret_key_name` ON `mutil_work_secret_key` (`name`);

-- 待办事项表
CREATE TABLE IF NOT EXISTS `todo_item` (
    `id` VARCHAR(60) PRIMARY KEY,
    `title` VARCHAR(300) NOT NULL,
    `description` VARCHAR(1000),
    `status` VARCHAR(20) NOT NULL DEFAULT 'pending', -- pending/in_progress/completed
    `sort_order` INTEGER DEFAULT 0,
    `quest_id` VARCHAR(60) DEFAULT NULL,
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
    `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP
);

CREATE INDEX IF NOT EXISTS `idx_todo_item_quest_id` ON `todo_item` (`quest_id`);

-- 定时任务表
CREATE TABLE IF NOT EXISTS `schedule_task` (
    `id` VARCHAR(60) PRIMARY KEY,
    `name` VARCHAR(300) NOT NULL,
    `description` VARCHAR(1000),
    `cron_expression` VARCHAR(100) NOT NULL,
    `task_content` TEXT, -- 任务内容（要执行的指令）
    `quest_id` VARCHAR(60) DEFAULT NULL,
    `target_type` VARCHAR(20) NOT NULL DEFAULT 'server', -- 巡检目标类型：server/database
    `target_ids` VARCHAR(2000) NOT NULL DEFAULT '', -- 巡检目标ID列表（逗号分隔，空=该类型全部）
    `task_type` VARCHAR(20) NOT NULL DEFAULT 'dialog', -- 任务类型：dialog-对话任务 / script-脚本任务（先执行脚本，输出命中匹配值才触发）
    `script_content` TEXT, -- 脚本内容（仅脚本任务）
    `match_value` VARCHAR(500) DEFAULT '', -- 脚本输出匹配值（仅脚本任务）
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
    `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP
);

CREATE INDEX IF NOT EXISTS `idx_schedule_task_quest_id` ON `schedule_task` (`quest_id`);

-- 技能表
CREATE TABLE IF NOT EXISTS `skill` (
    `id` VARCHAR(60) PRIMARY KEY,
    `name` VARCHAR(300) NOT NULL,
    `description` VARCHAR(1000),
    `content` TEXT,
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
    `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP
);

-- 技能全文检索虚拟表（trigram，运行时由 libsimple jieba 增强中文分词）
CREATE VIRTUAL TABLE IF NOT EXISTS `skill_fts` USING fts5(
    id UNINDEXED, fts_content,
    tokenize = 'trigram'
);

-- 技能资源表
CREATE TABLE IF NOT EXISTS `skill_resource` (
    `id` VARCHAR(60) PRIMARY KEY,
    `skill_id` VARCHAR(60) NOT NULL,
    `name` VARCHAR(300) NOT NULL, -- 资源名称（如果type=1，需包含文件后缀）
    `type` INTEGER DEFAULT 0, -- 资源类型(0-目录, 1-文件)
    `content` TEXT, -- 资源内容（小型资源可直接存储）
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
    `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP
);

CREATE INDEX IF NOT EXISTS `idx_skill_resource_skill_id` ON `skill_resource` (`skill_id`);
CREATE INDEX IF NOT EXISTS `idx_skill_resource_type` ON `skill_resource` (`skill_id`, `type`);

-- 技能向量表
CREATE VIRTUAL TABLE IF NOT EXISTS `skill_vec` USING vec0(
    id TEXT PRIMARY KEY,
    embedding float[1024]
);

-- 多通道表
CREATE TABLE IF NOT EXISTS `channel` (
    `id` VARCHAR(60) PRIMARY KEY,
    `name` VARCHAR(300) NOT NULL,
    `type` VARCHAR(100) NOT NULL, -- web/wechat/discord/telegram/slack/email/sms/wecom/feishu/weixin
    `description` VARCHAR(1000),
    `config` TEXT, -- 通道配置(JSON格式)
    `enabled` INTEGER DEFAULT 1,
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
    `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP
);

CREATE INDEX IF NOT EXISTS `idx_channel_type` ON `channel` (`type`);
CREATE INDEX IF NOT EXISTS `idx_channel_enabled` ON `channel` (`enabled`);

-- ============================================
-- 任务 / 事件 / MCP / 脚本执行
-- ============================================

-- 任务信息表（运维会话）
CREATE TABLE IF NOT EXISTS `quest_info` (
    `id` VARCHAR(60) PRIMARY KEY,
    `name` VARCHAR(300) NOT NULL,
    `quest_type` VARCHAR(30) DEFAULT '',
    `model_code` VARCHAR(200) DEFAULT NULL,
    `model_type` VARCHAR(20) DEFAULT NULL,
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP
);

-- 事件记录表：智能体执行过程产生的 AGUI 事件（JSON 完整事件数据）
CREATE TABLE IF NOT EXISTS `event_record` (
    `id` VARCHAR(60) PRIMARY KEY,
    `event_type` VARCHAR(60) NOT NULL, -- RUN_STARTED/TEXT_MESSAGE_CONTENT/TOOL_CALL_START等
    `agent_type` VARCHAR(30) NOT NULL DEFAULT 'main',
    `conversation_id` VARCHAR(60),
    `agent_phase` VARCHAR(30), -- INPUT/THINKING/TOOL_EXECUTION/OUTPUT
    `visibility` VARCHAR(30), -- SHOW/COLLAPSED/HIDDEN/NA
    `payload` TEXT, -- 完整 AguiEvent 对象
    `sequence_no` INTEGER DEFAULT 0,
    `quest_id` VARCHAR(60),
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP
);

CREATE INDEX IF NOT EXISTS `idx_event_record_conversation_id` ON `event_record` (`conversation_id`, `sequence_no`);
CREATE INDEX IF NOT EXISTS `idx_event_record_quest_id` ON `event_record` (`quest_id`);
CREATE INDEX IF NOT EXISTS `idx_event_record_quest_time` ON `event_record` (`quest_id`, `create_time`, `sequence_no`);

-- MCP Server 配置表（raw_config 模式）
CREATE TABLE IF NOT EXISTS `mcp_server` (
    `id` VARCHAR(60) PRIMARY KEY,
    `name` VARCHAR(300) NOT NULL,
    `enabled` INTEGER DEFAULT 1,
    `raw_config` TEXT NOT NULL DEFAULT '', -- 完整配置 JSON
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
    `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP
);

CREATE INDEX IF NOT EXISTS `idx_mcp_server_enabled` ON `mcp_server` (`enabled`);

-- 脚本执行记录表（本地脚本执行，仅用于记录展示）
CREATE TABLE IF NOT EXISTS `script_exec_record` (
    `id` TEXT PRIMARY KEY,
    `quest_id` TEXT NOT NULL DEFAULT '',
    `script_content` TEXT NOT NULL DEFAULT '',
    `script_desc` TEXT NOT NULL DEFAULT '',
    `risk_level` TEXT NOT NULL DEFAULT '', -- critical/high/medium/low/safe 或空
    `exec_status` TEXT NOT NULL DEFAULT '', -- running/success/failed/cancelled
    `exec_permission` TEXT NOT NULL DEFAULT '', -- ALLOW/ASK
    `error_content` TEXT NOT NULL DEFAULT '',
    `cancel_reason` TEXT NOT NULL DEFAULT '',
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP
);

CREATE INDEX IF NOT EXISTS `idx_script_exec_record_quest` ON `script_exec_record` (`quest_id`, `create_time`);

-- ============================================
-- 服务器运维（ops）表
-- ============================================

-- ops_server（服务器资产表）
CREATE TABLE IF NOT EXISTS `ops_server` (
    `id` VARCHAR(60) PRIMARY KEY,
    `name` VARCHAR(300) NOT NULL,              -- 主机名，如 prod-web-01
    `host` VARCHAR(300) NOT NULL,              -- 连接地址（IP 或域名）
    `port` INTEGER NOT NULL DEFAULT 22,        -- SSH 端口
    `username` VARCHAR(100) NOT NULL,          -- SSH 登录用户
    `auth_type` VARCHAR(20) NOT NULL DEFAULT 'password', -- password / private_key
    `credential` TEXT,                       -- SSH 凭证（密码或私钥明文，按 auth_type 解释；对外接口返回前脱敏置空）
    `distro` VARCHAR(200) NOT NULL DEFAULT '', -- 系统发行版（连接后自动识别）
    `tags` VARCHAR(500) NOT NULL DEFAULT '',   -- 标签，逗号分隔
    `location` VARCHAR(200) NOT NULL DEFAULT '',
    `status` VARCHAR(20) NOT NULL DEFAULT 'offline', -- online / warning / offline
    `last_connected_at` DATETIME,              -- 最近连接成功时间
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
    `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
    `group_id` VARCHAR(60) NOT NULL DEFAULT '',       -- 所属分组（空=未分组）
    `notify_channel_ids` TEXT NOT NULL DEFAULT '',    -- 通知渠道ID列表(JSON数组字符串，空=继承全局)
    `metric_source` VARCHAR(20) NOT NULL DEFAULT 'ssh', -- 指标来源模式：ssh / prometheus / mixed
    `metric_instance` VARCHAR(500) NOT NULL DEFAULT ''    -- Prometheus 实例标签（空=继承 host:port）
);

CREATE INDEX IF NOT EXISTS `idx_ops_server_status` ON `ops_server` (`status`);

-- ops_server_group（服务器分组表）
CREATE TABLE IF NOT EXISTS `ops_server_group` (
    `id` VARCHAR(60) PRIMARY KEY,
    `name` VARCHAR(300) NOT NULL,
    `parent_id` VARCHAR(60) NOT NULL DEFAULT '',      -- 父分组ID（空=根分组）
    `sort` INTEGER NOT NULL DEFAULT 0,
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
    `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX IF NOT EXISTS `idx_ops_server_group_parent` ON `ops_server_group` (`parent_id`);

-- ops_dynamic_group_rule（动态分组规则）
CREATE TABLE IF NOT EXISTS `ops_dynamic_group_rule` (
    `id` VARCHAR(60) PRIMARY KEY,
    `group_id` VARCHAR(60) NOT NULL,
    `rule_json` TEXT NOT NULL,
    `last_match_count` INTEGER NOT NULL DEFAULT 0,
    `last_match_at` DATETIME,
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
    `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP
);

-- ops_server_metric（指标采样表，仅保留近 24 小时明细）
CREATE TABLE IF NOT EXISTS `ops_server_metric` (
    `id` VARCHAR(60) PRIMARY KEY,
    `server_id` VARCHAR(60) NOT NULL,
    `cpu` REAL NOT NULL DEFAULT 0,             -- CPU 使用率 %
    `memory` REAL NOT NULL DEFAULT 0,          -- 内存使用率 %
    `disk` REAL NOT NULL DEFAULT 0,            -- 磁盘使用率 %（根分区）
    `net_in` REAL NOT NULL DEFAULT 0,          -- 网络入速率 KB/s
    `net_out` REAL NOT NULL DEFAULT 0,         -- 网络出速率 KB/s
    `disk_read` REAL NOT NULL DEFAULT 0,       -- 磁盘读速率 KB/s
    `disk_write` REAL NOT NULL DEFAULT 0,      -- 磁盘写速率 KB/s
    `net_latency` REAL NOT NULL DEFAULT 0,     -- 网络延迟 ms（ping 目标均值，不可用时为 0）
    `net_loss` REAL NOT NULL DEFAULT 0,        -- 网络丢包率 %（ping 目标，不可用/全丢为 100）
    `load_avg` VARCHAR(50) NOT NULL DEFAULT '',-- 负载 "0.42, 0.58, 0.71"
    `uptime_seconds` INTEGER NOT NULL DEFAULT 0,-- 系统运行时间（秒）
    `cpu_cores` INTEGER NOT NULL DEFAULT 0,       -- CPU 核心数
    `memory_total_mb` REAL NOT NULL DEFAULT 0,   -- 内存总量（MB）
    `disk_total_mb` REAL NOT NULL DEFAULT 0,     -- 磁盘总量（MB，根分区）
    `connections` INTEGER NOT NULL DEFAULT 0,    -- TCP 连接总数
    `tcp_time_wait` INTEGER NOT NULL DEFAULT 0,  -- TCP TIME_WAIT 连接数
    `max_conns` INTEGER NOT NULL DEFAULT 0,      -- 服务器配置的最大连接数（ulimit -n，0 表示不可用）
    `thread_count` INTEGER NOT NULL DEFAULT 0,   -- 系统线程总数（/proc/PID/task 目录计数，0 表示不可用）
    `max_threads` INTEGER NOT NULL DEFAULT 0,    -- 内核线程上限（/proc/sys/kernel/threads-max，0 表示不可用）
    `max_bandwidth` REAL NOT NULL DEFAULT 0,     -- 网络最大带宽 KB/s（up 状态物理网卡速率之和，0 表示不可用）
    `source` VARCHAR(20) NOT NULL DEFAULT 'ssh', -- 指标来源（ssh / prometheus / ...）
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP -- 采样时间
);

CREATE INDEX IF NOT EXISTS `idx_ops_metric_server_time` ON `ops_server_metric` (`server_id`, `create_time`);

-- ops_metric_hourly（小时级指标聚合表，保留 30 天）
CREATE TABLE IF NOT EXISTS `ops_metric_hourly` (
    `id` VARCHAR(60) PRIMARY KEY,
    `server_id` VARCHAR(60) NOT NULL,
    `metric` VARCHAR(30) NOT NULL,                    -- cpu / memory / disk / net_in / net_out / disk_read / disk_write / net_latency / net_loss
    `hour` VARCHAR(20) NOT NULL,                      -- "yyyy-MM-dd HH:00:00"
    `avg` REAL NOT NULL DEFAULT 0,
    `min` REAL NOT NULL DEFAULT 0,
    `max` REAL NOT NULL DEFAULT 0,
    `p95` REAL NOT NULL DEFAULT 0,
    `sample_count` INTEGER NOT NULL DEFAULT 0,
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX IF NOT EXISTS `idx_ops_metric_hourly` ON `ops_metric_hourly` (`server_id`, `metric`, `hour`);

-- ops_metric_daily（日级指标聚合表，保留 1 年）
CREATE TABLE IF NOT EXISTS `ops_metric_daily` (
    `id` VARCHAR(60) PRIMARY KEY,
    `server_id` VARCHAR(60) NOT NULL,
    `metric` VARCHAR(30) NOT NULL,
    `day` VARCHAR(20) NOT NULL,                       -- "yyyy-MM-dd"
    `avg` REAL NOT NULL DEFAULT 0,
    `min` REAL NOT NULL DEFAULT 0,
    `max` REAL NOT NULL DEFAULT 0,
    `p95` REAL NOT NULL DEFAULT 0,
    `sample_count` INTEGER NOT NULL DEFAULT 0,
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX IF NOT EXISTS `idx_ops_metric_daily` ON `ops_metric_daily` (`server_id`, `metric`, `day`);

-- ops_alert（告警表）
CREATE TABLE IF NOT EXISTS `ops_alert` (
    `id` VARCHAR(60) PRIMARY KEY,
    `server_id` VARCHAR(60) NOT NULL,
    `level` VARCHAR(20) NOT NULL,              -- critical / warning / info
    `message` TEXT NOT NULL,                   -- 告警原文，完整保存不省略（扫描聚合告警标题全量列出，不截断）
    `resolved` INTEGER NOT NULL DEFAULT 0,
    `analyze_status` VARCHAR(20) NOT NULL DEFAULT 'pending', -- pending/analyzing/done/failed/skipped
    `analysis` TEXT,                           -- 智能体排查结论
    `analyze_quest_id` VARCHAR(60),            -- 排查会话 quest id（重启中断后续跑原会话）
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
    `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
    `resolved_at` DATETIME                            -- 恢复时间（SLA/MTTR 统计）
);

CREATE INDEX IF NOT EXISTS `idx_ops_alert_server` ON `ops_alert` (`server_id`, `resolved`);

-- ops_audit_log（审计日志表）
CREATE TABLE IF NOT EXISTS `ops_audit_log` (
    `id` VARCHAR(60) PRIMARY KEY,
    `session_id` VARCHAR(60),                  -- 来源会话（ops_chat_session.id），手动操作为空
    `server_id` VARCHAR(60) NOT NULL,
    `server_name` VARCHAR(300) NOT NULL DEFAULT '', -- 冗余，便于列表展示
    `operator` VARCHAR(100) NOT NULL DEFAULT '',    -- 操作人（agent / agent-auto / agent-cron / user）
    `intent` VARCHAR(300) NOT NULL DEFAULT '',      -- 命令意图（AI 生成）
    `explanation` TEXT,                          -- 命令解释（low 档模型生成，与风险等级同源）
    `command` TEXT NOT NULL,                     -- 实际执行命令
    `risk` VARCHAR(20) NOT NULL,               -- 五级风险：safe / low / medium / high / critical
    `status` VARCHAR(20) NOT NULL,             -- success / failed / blocked（系统拦截） / cancelled（用户取消或确认超时） / pending
    `output` TEXT,                             -- 执行输出（截断存储，上限 64KB）
    `exit_code` INTEGER,
    `duration` INTEGER NOT NULL DEFAULT 0,     -- 耗时 ms
    `confirmed_by` VARCHAR(100),               -- 命令确认人，系统内置自动流程为空
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
    `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP
);

CREATE INDEX IF NOT EXISTS `idx_ops_audit_server` ON `ops_audit_log` (`server_id`, `create_time`);
CREATE INDEX IF NOT EXISTS `idx_ops_audit_risk` ON `ops_audit_log` (`risk`, `status`);

-- ops_notify_channel（通知渠道表）
CREATE TABLE IF NOT EXISTS `ops_notify_channel` (
    `id` VARCHAR(60) PRIMARY KEY,
    `name` VARCHAR(300) NOT NULL,
    `channel_type` VARCHAR(30) NOT NULL,              -- desktop / webhook / email
    `config` TEXT,                                     -- 渠道配置 JSON（URL/密钥/SMTP 等）
    `enabled` INTEGER NOT NULL DEFAULT 1,
    `rate_limit_per_min` INTEGER NOT NULL DEFAULT 10,
    `silent_periods` TEXT,                             -- 静默时段 JSON
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
    `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP
);

-- ops_notify_log（通知发送日志表）
CREATE TABLE IF NOT EXISTS `ops_notify_log` (
    `id` VARCHAR(60) PRIMARY KEY,
    `alert_id` VARCHAR(60),
    `channel_id` VARCHAR(60) NOT NULL,
    `channel_type` VARCHAR(30) NOT NULL,
    `level` VARCHAR(20) NOT NULL,                     -- critical / warning / info
    `status` VARCHAR(20) NOT NULL,                    -- success / failed
    `error` TEXT,
    `send_time` DATETIME DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX IF NOT EXISTS `idx_ops_notify_log_channel` ON `ops_notify_log` (`channel_id`, `send_time`);

-- ops_chat_session（运维会话绑定表，id 与 quest_info.id 一致）
CREATE TABLE IF NOT EXISTS `ops_chat_session` (
    `id` VARCHAR(60) PRIMARY KEY,
    `title` VARCHAR(300) NOT NULL DEFAULT '新会话',
    `server_ids` VARCHAR(2000) NOT NULL DEFAULT '', -- 目标服务器 id，逗号分隔
    `archived` INTEGER NOT NULL DEFAULT 0,
    `is_favorite` INTEGER NOT NULL DEFAULT 0,
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
    `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP
);

-- ops_prediction_result（预测结果表）
CREATE TABLE IF NOT EXISTS `ops_prediction_result` (
    `id` VARCHAR(60) PRIMARY KEY,
    `server_id` VARCHAR(60) NOT NULL,
    `metric` VARCHAR(30) NOT NULL,
    `predicted_at` DATETIME,
    `trend` VARCHAR(30) NOT NULL,                     -- rising / falling / stable / anomaly
    `forecast_days` REAL,                             -- 预计耗尽天数（趋势型指标）
    `confidence` REAL NOT NULL DEFAULT 0,
    `detail` TEXT,                                    -- 详细参数 JSON
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX IF NOT EXISTS `idx_ops_prediction_result` ON `ops_prediction_result` (`server_id`, `metric`, `create_time`);

-- ops_report（运维报表表）
CREATE TABLE IF NOT EXISTS `ops_report` (
    `id` VARCHAR(60) PRIMARY KEY,
    `type` VARCHAR(20) NOT NULL,                      -- daily / weekly / monthly
    `period_start` VARCHAR(20) NOT NULL,
    `period_end` VARCHAR(20) NOT NULL,
    `data_json` TEXT,
    `created_at` DATETIME DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX IF NOT EXISTS `idx_ops_report_type` ON `ops_report` (`type`, `period_start`);

-- ops_server_status_log（服务器状态变更日志）
CREATE TABLE IF NOT EXISTS `ops_server_status_log` (
    `id` VARCHAR(60) PRIMARY KEY,
    `server_id` VARCHAR(60) NOT NULL,
    `from_status` VARCHAR(20),
    `to_status` VARCHAR(20) NOT NULL,
    `change_time` DATETIME DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX IF NOT EXISTS `idx_ops_server_status_log` ON `ops_server_status_log` (`server_id`, `change_time`);

-- ops_server_service（运行软件/服务状态基线表，采集器周期对比发现挂掉/异常/频繁变更）
CREATE TABLE IF NOT EXISTS `ops_server_service` (
    `id` VARCHAR(60) PRIMARY KEY,
    `server_id` VARCHAR(60) NOT NULL,
    `name` VARCHAR(300) NOT NULL,              -- 服务名/容器名（systemd unit 如 nginx.service，容器如 my-app）
    `install_type` VARCHAR(20) NOT NULL DEFAULT 'direct', -- 安装类型：direct 直接安装 / docker / podman
    `status` VARCHAR(20) NOT NULL,             -- running / failed / stopped
    `status_text` VARCHAR(200) NOT NULL DEFAULT '', -- 原始状态文案（active running / Up 2 hours / Exited (0) ...）
    `probe_url` TEXT,                          -- 绑定的 URL 探测地址（http/https，空 = 不探测；采集器周期探测可访问性并告警）
    `first_seen_at` DATETIME,                  -- 首次采集发现时间
    `last_seen_at` DATETIME,                   -- 最近采集发现时间
    `last_change_at` DATETIME,                 -- 最近状态变更时间
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
    `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
    UNIQUE (`server_id`, `name`, `install_type`)
);
CREATE INDEX IF NOT EXISTS `idx_ops_server_service_server` ON `ops_server_service` (`server_id`);

-- ============================================
-- Triggers for FTS / Vector Synchronization
-- ============================================

-- 知识图谱实体 FTS
CREATE TRIGGER IF NOT EXISTS `kg_entities_ai` AFTER INSERT ON `kg_entities` BEGIN
    INSERT INTO `kg_entities_fts` (id, fts_content) VALUES (new.id, new.fts_content);
END;
CREATE TRIGGER IF NOT EXISTS `kg_entities_ad` AFTER DELETE ON `kg_entities` BEGIN
    DELETE FROM `kg_entities_fts` WHERE id = old.id;
END;
CREATE TRIGGER IF NOT EXISTS `kg_entities_au` AFTER UPDATE ON `kg_entities` BEGIN
    DELETE FROM `kg_entities_fts` WHERE id = old.id;
    INSERT INTO `kg_entities_fts` (id, fts_content) VALUES (new.id, new.fts_content);
END;

CREATE TRIGGER IF NOT EXISTS `kg_entities_content_ad` AFTER DELETE ON `kg_entities` BEGIN
    DELETE FROM `kg_entity_content` WHERE id = old.id;
END;

-- 实体向量同步（含 NULL 守卫：embedding 异步回填）
CREATE TRIGGER IF NOT EXISTS `entities_vec_ai` AFTER INSERT ON `kg_entities`
WHEN new.embedding IS NOT NULL BEGIN
    INSERT INTO `entities_vec` (id, embedding) VALUES (new.id, vec_f32(new.embedding));
END;
CREATE TRIGGER IF NOT EXISTS `entities_vec_ad` AFTER DELETE ON `kg_entities` BEGIN
    DELETE FROM `entities_vec` WHERE id = old.id;
END;
CREATE TRIGGER IF NOT EXISTS `entities_vec_au` AFTER UPDATE ON `kg_entities`
WHEN new.embedding IS NOT NULL BEGIN
    DELETE FROM `entities_vec` WHERE id = old.id;
    INSERT INTO `entities_vec` (id, embedding) VALUES (new.id, vec_f32(new.embedding));
END;

-- 技能 FTS 同步
CREATE TRIGGER IF NOT EXISTS `skill_fts_ai` AFTER INSERT ON `skill` BEGIN
    INSERT INTO `skill_fts` (id, fts_content)
    VALUES (new.id, new.name || ' ' || IFNULL(new.description, ''));
END;
CREATE TRIGGER IF NOT EXISTS `skill_fts_ad` AFTER DELETE ON `skill` BEGIN
    DELETE FROM `skill_fts` WHERE id = old.id;
END;
CREATE TRIGGER IF NOT EXISTS `skill_fts_au` AFTER UPDATE ON `skill` BEGIN
    DELETE FROM `skill_fts` WHERE id = old.id;
    INSERT INTO `skill_fts` (id, fts_content)
    VALUES (new.id, new.name || ' ' || IFNULL(new.description, ''));
END;

-- ============================================
-- 系统配置初始数据
-- ============================================
INSERT OR IGNORE INTO `system_config` (`id`, `config_key`, `config_value`, `config_desc`, `create_time`, `update_time`) VALUES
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
('16', 'sessionMinOriWindowSize', '5', '会话历史窗口原始记录最小值', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('17', 'sessionShortSize', '10', '短期记忆会话个数', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('19', 'serverurl', 'https://personai.chat/person-ai-index', '服务端基础地址', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('23', 'modelMultimodal', 'false', '自定义模型是否支持多模态（图片理解）', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP);

-- 运维相关配置
INSERT OR IGNORE INTO `system_config` (`id`, `config_key`, `config_value`, `config_desc`, `create_time`, `update_time`) VALUES
('25', 'opsCollectIntervalSec', '60', '运维指标采集间隔（秒，10-3600）', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('26', 'workspacePath', '', '运维助手工作空间路径（启动初始化时填充）', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('27', 'soulContent', '', '运维助手灵魂内容（启动初始化时从 resources/ai/ops/soul.txt 填充）', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('28', 'agentInitialized', 'false', '运维助手是否已完成初始化', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('29', 'opsMetricRetentionHours', '24', '服务器指标明细保留时长（小时）', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('30', 'opsAlertCpuThreshold', '90', 'CPU告警阈值（%），达到触发critical', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('31', 'opsAlertMemoryThreshold', '85', '内存告警阈值（%），达到触发critical', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('32', 'opsAlertDiskThreshold', '85', '磁盘告警阈值（%），达到触发warning', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('46', 'opsAlertConnThreshold', '85', '连接数占比告警阈值（%，实际连接数/最大连接数），达到触发warning', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('100', 'opsAlertThreadThreshold', '85', '线程数占比告警阈值（%，系统线程总数/内核线程上限 threads-max），达到触发warning', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('101', 'opsUrlProbeEnabled', '1', '服务/容器 URL 可访问性探测开关（1 开启 / 0 关闭），对绑定了探测地址的服务周期 GET 探测', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('102', 'opsUrlProbeTimeoutSec', '5', 'URL 可访问性探测超时（秒，1-60）', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('66', 'opsAlertBandwidthThreshold', '85', '带宽占比告警阈值（%，网络入/出速率/最大带宽），达到触发warning', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('67', 'opsAlertNetLatencyMs', '200', '网络延迟告警阈值（ms），达到触发warning', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('68', 'opsAlertNetLossPct', '5', '网络丢包率告警阈值（%），达到触发warning', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('69', 'opsAlertCriticalPorts', '', '关键端口列表（TCP监听端口，逗号分隔），未监听即告警', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('70', 'opsAlertCriticalProcesses', '', '关键进程列表（进程名，逗号分隔），消失即告警', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('33', 'opsAlertOfflineFailCount', '3', '连续采样失败次数，达到判定主机失联', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('34', 'opsAnalyzeDebounceMin', '120', '告警自动排查防抖窗口（分钟）', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('35', 'opsAnalyzeConcurrency', '2', '告警自动排查并发上限', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('37', 'opsInspectionTimeoutMin', '30', '巡检任务执行超时时间（分钟）', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('43', 'opsScriptConfirmLevel', 'low', '脚本执行确认等级阈值（auto/safe/low/medium/high/critical），达到该等级需人工确认', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('44', 'opsPredictionRetentionDays', '90', '预测结果保留时长（天）', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('45', 'opsAlertAutoHandle', 'false', '定时报表任务是否自动处理告警（false 则仅分析）', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('65', 'opsAlertAutoFixScope', '以下是可以自动修复的场景：
磁盘空间不足：自动清理过期日志、临时文件、回收站或缓存目录，必要时对增长过快的日志执行 logrotate 强制轮转或压缩归档。
文件句柄/inode耗尽：自动清理无用句柄，重启或隔离句柄泄漏的进程，释放文件描述符与 inode 资源。
CPU/内存资源耗尽：自动杀掉消耗 CPU/内存最高的进程，重启“僵尸”进程，或对异常占用资源的进程进行隔离与限制；杀进程前可先尝试回收页缓存、整理 swap 等温和手段。
服务/进程未响应：自动重启因OOM（内存溢出）或被系统终止的关键服务进程；若服务因近期配置变更导致启动失败，自动回滚到上一个可用配置后重启。
节点故障：配合容器编排平台，自动将故障节点上的业务实例迁移至健康节点。
异常流量/攻击：自动触发防火墙策略，封锁恶意IP，或对异常来源执行限流。
系统时间漂移：自动重启校时服务（chronyd/ntpd）并强制同步系统时间。
DNS解析故障：自动刷新 DNS 缓存，必要时切换备用 DNS 服务器。
端口/连接耗尽（如TIME_WAIT堆积）：自动调整内核连接复用参数，或重启泄漏连接的应用进程。
证书即将过期：自动执行证书续期并重载依赖该证书的服务。
修复完成后需重新检查相关指标确认告警已恢复，未恢复时停止重复修复并给出人工处理建议。
其他情况的问题或故障，只需要分析原因即可。', '告警分析处理LLM允许自动修复的场景说明（注入处理提示词；opsAlertAutoHandle=true 时生效）', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP);

-- 内置运维智能体与渠道默认配置
INSERT OR IGNORE INTO `system_config` (`id`, `config_key`, `config_value`, `config_desc`, `create_time`, `update_time`) VALUES
('50', 'agentName', '运维智能体', '内置运维智能体名称', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('51', 'agentRole', 'ops', '内置运维智能体角色', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('54', 'toolPermissions', '{"remoteRunCommand":{"permission":"ask","confirmLevel":"high"},"localRunCommand":{"permission":"ask","confirmLevel":"high"}}', '工具权限配置(JSON，远程/本地脚本默认每次询问+高门槛)', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('55', 'toolCategories', '', '工具分类配置(JSON)', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('56', 'wecomConfig', '{"enabled":"false","agentId":"","secret":""}', '企业微信渠道配置', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('57', 'feishuConfig', '{"enabled":"false","appId":"","appSecret":"","verificationToken":"","encryptKey":"","receiveIdType":"chat_id","receiveId":""}', '飞书渠道配置', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('58', 'weixinConfig', '{"enabled":"false","baseUrl":"https://ilinkai.weixin.qq.com","botToken":"","accountId":"","userId":"","cursor":""}', '微信渠道配置', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP);

-- 内置运维后台任务周期配置（各引擎主循环每轮重读 system_config，修改后即时生效无需重启；
-- 引擎侧均有代码内默认值回退，即使种子缺失也能正常工作）
INSERT OR IGNORE INTO `system_config` (`id`, `config_key`, `config_value`, `config_desc`, `create_time`, `update_time`) VALUES
('59', 'opsAggregateHourlyIntervalSec', '3600', '指标小时聚合周期（秒，300-86400）', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('60', 'opsAggregateDailyIntervalSec', '86400', '指标日聚合周期（秒，3600-604800）', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('61', 'opsPredictionIntervalSec', '86400', '智能预测周期（秒，3600-604800）', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('62', 'opsReportDailyTime', '00:05', '日报生成时刻（HH:MM，24小时制）', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('63', 'opsReportWeeklyTime', '00:10', '周报生成时刻（HH:MM，每周一）', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
('64', 'opsReportMonthlyTime', '00:15', '月报生成时刻（HH:MM，每月1日）', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP);


-- ============================================
-- 自动扫描：扫描任务 + 统一隐患（§3.2）
-- ============================================
CREATE TABLE IF NOT EXISTS `ops_scan_task` (
    `id` VARCHAR(60) PRIMARY KEY,
    `name` VARCHAR(200) NOT NULL,
    -- 目标范围：all 或逗号分隔 server_id 列表
    `server_scope` TEXT NOT NULL DEFAULT 'all',
    -- 启用的规则 id 列表（逗号分隔，空串 = 全部内置规则）
    `rule_ids` TEXT NOT NULL DEFAULT '',
    `interval_secs` INTEGER NOT NULL DEFAULT 300,
    -- 每日定点执行时刻（HH:MM，本地时区；NULL = 按 interval_secs 周期执行）
    `daily_time` VARCHAR(5),
    `enabled` INTEGER NOT NULL DEFAULT 1,
    `last_run_at` DATETIME,
    `last_status` VARCHAR(20),
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
    `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP
);

CREATE TABLE IF NOT EXISTS `ops_finding` (
    `id` VARCHAR(60) PRIMARY KEY,
    `server_id` VARCHAR(60) NOT NULL,
    `task_id` VARCHAR(60),
    `rule_id` VARCHAR(60) NOT NULL,
    -- security / fault / anomaly
    `category` VARCHAR(20) NOT NULL,
    -- info / warning / critical
    `level` VARCHAR(20) NOT NULL,
    `title` VARCHAR(300) NOT NULL,
    `detail` TEXT,
    `evidence` TEXT,
    -- open / resolved / ignored
    `status` VARCHAR(20) NOT NULL DEFAULT 'open',
    `first_seen` DATETIME DEFAULT CURRENT_TIMESTAMP,
    `last_seen` DATETIME DEFAULT CURRENT_TIMESTAMP,
    `resolved_at` DATETIME
);
CREATE INDEX IF NOT EXISTS `idx_ops_finding_server_status` ON `ops_finding` (`server_id`, `status`);
CREATE INDEX IF NOT EXISTS `idx_ops_finding_rule_server` ON `ops_finding` (`rule_id`, `server_id`);

-- ============================================
-- 告警分析报告与来源告警关联（一份报告汇总多条告警）
-- ============================================
CREATE TABLE IF NOT EXISTS `ops_alert_report` (
    `report_id` VARCHAR(60) NOT NULL,          -- ops_report.id（type='alert'）
    `alert_id` VARCHAR(60) NOT NULL,           -- ops_alert.id
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
    PRIMARY KEY (`report_id`, `alert_id`)
);
CREATE INDEX IF NOT EXISTS `idx_ops_alert_report_alert` ON `ops_alert_report` (`alert_id`);

-- ============================================
-- 看板组件（AI 对话生成的自包含 HTML 组件，保存于看板或固定到桌面）
-- ============================================
CREATE TABLE IF NOT EXISTS `ops_widget` (
    `id` VARCHAR(60) PRIMARY KEY,
    `name` VARCHAR(100) NOT NULL,
    `description` VARCHAR(500),
    `html` TEXT NOT NULL,                      -- 自包含 HTML 组件（内联 CSS/JS，运行于沙箱 iframe）
    `pinned` INTEGER NOT NULL DEFAULT 0,       -- 0 看板内 / 1 固定到桌面独立窗口
    `always_on_top` INTEGER NOT NULL DEFAULT 0, -- 桌面窗口是否置顶
    `win_x` INTEGER,                           -- 固定窗口位置与尺寸（持久化，重启恢复）
    `win_y` INTEGER,
    `win_w` INTEGER,
    `win_h` INTEGER,
    `sort_order` INTEGER NOT NULL DEFAULT 0,   -- 看板内排列顺序
    `quest_id` VARCHAR(60) DEFAULT NULL,       -- 来源会话（quest）
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
    `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP
);

-- ============================================
-- 可观测数据源清单（指标源 / 链路源；工具与看板按 code 指定源查询；不参与服务器采集）
-- ============================================
CREATE TABLE IF NOT EXISTS `ops_obs_source` (
    `id` INTEGER PRIMARY KEY AUTOINCREMENT,
    `code` TEXT NOT NULL,                          -- 唯一编码（大小写不敏感、去空格后唯一）
    `kind` TEXT NOT NULL,                          -- 'metric' 指标源 / 'trace' 链路源
    `name` TEXT NOT NULL DEFAULT '',               -- 显示名
    `tags` TEXT NOT NULL DEFAULT '',               -- 逗号分隔标签
    `api_type` TEXT NOT NULL DEFAULT 'prometheus', -- prometheus 原生 / custom 业务封装 / jaeger
    `base_url` TEXT NOT NULL DEFAULT '',
    `series_path` TEXT NOT NULL DEFAULT '',        -- 业务封装信封路径（如 data）
    `tag_queries` TEXT NOT NULL DEFAULT '',        -- 标签发现查询（一行一个 PromQL；空 = 内置默认 up）
    `auth_scheme` TEXT NOT NULL DEFAULT 'bearer',  -- none / bearer
    `token` TEXT NOT NULL DEFAULT '',              -- 密文（v1: 前缀），禁止明文
    `allowlist` TEXT NOT NULL DEFAULT '',          -- 出网白名单，每行一条
    `allow_intranet` INTEGER NOT NULL DEFAULT 1,
    `remark` TEXT NOT NULL DEFAULT '',
    `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
    `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP
);

CREATE UNIQUE INDEX IF NOT EXISTS `uq_ops_obs_source_kind_code`
    ON `ops_obs_source` (`kind`, lower(trim(`code`)));
