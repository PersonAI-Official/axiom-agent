//! # 定时任务模块
//!
//! 对应 Java: `schedule/ScheduleEngine.java` + `schedule/ScheduleTask.java`
//!
//! 提供 Cron 表达式驱动的定时任务调度引擎。
//!
//! 核心组件:
//! - [`ScheduleTask`] - 定时任务实体
//! - [`ScheduleEngine`] - 定时任务调度引擎，基于 tokio 异步运行时

use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Datelike, Local, Timelike};
use parking_lot::{Mutex, RwLock};
use serde::{Deserialize, Serialize};
use tracing::{error, info, warn};

// ─── 定时任务实体 ──────────────────────────────────────────────

/// 定时任务实体
///
/// 对应 Java: `ScheduleTask`
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ScheduleTask {
    /// 任务ID
    pub id: String,
    /// Cron 表达式 (标准 5 字段: 分 时 日 月 周)
    pub cron: String,
    /// 任务名称
    pub name: String,
    /// 任务描述
    pub description: String,
    /// 任务内容（触发时作为智能体输入的指令）
    pub task_content: String,
    /// 任务类型：2-AI自维护任务, 3-清空短期记忆
    pub task_type: i32,
    /// 智能体ID
    pub agent_id: String,
    /// 工作空间ID
    pub workspace_id: String,
    /// 会话ID
    pub quest_id: String,
    /// 巡检目标类型：server/database
    pub target_type: String,
    /// 巡检目标ID列表（逗号分隔，空=该类型全部目标）
    pub target_ids: String,
    /// 脚本内容（脚本任务专用：触发前先执行脚本，输出命中匹配值才下发指令；空=普通对话任务）
    #[serde(default)]
    pub script_content: String,
    /// 脚本输出匹配值（脚本任务专用：脚本执行结果包含该字符串才触发）
    #[serde(default)]
    pub match_value: String,
}

// ─── Cron 表达式解析 ──────────────────────────────────────────

/// Cron 表达式单个字段
struct CronField {
    /// 允许的值集合
    values: Vec<u32>,
    /// 是否为通配符 (* 或 ?)
    is_wildcard: bool,
}

/// Cron 表达式
///
/// 支持标准 5 字段格式: `分 时 日 月 周`
///
/// 支持的语法:
/// - `*` 或 `?` - 通配符，匹配所有值
/// - `n` - 单个值
/// - `n-m` - 范围
/// - `n,m,k` - 列表
/// - `*/s` - 从最小值开始每隔 s 个单位
/// - `n-m/s` - 范围内每隔 s 个单位
/// - `n/s` - 从 n 开始到最大值每隔 s 个单位
struct CronExpression {
    minute: CronField,
    hour: CronField,
    day_of_month: CronField,
    month: CronField,
    day_of_week: CronField,
}

impl CronExpression {
    /// 解析 Cron 表达式
    ///
    /// # 错误
    /// 表达式字段数不为 5 或包含无效语法时返回错误信息
    fn parse(expr: &str) -> Result<Self, String> {
        let parts: Vec<&str> = expr.trim().split_whitespace().collect();
        if parts.len() != 5 {
            return Err(format!(
                "Cron 表达式必须为 5 个字段 (分 时 日 月 周), 当前字段数: {}",
                parts.len()
            ));
        }

        Ok(Self {
            minute: Self::parse_field(parts[0], 0, 59)?,
            hour: Self::parse_field(parts[1], 0, 23)?,
            day_of_month: Self::parse_field(parts[2], 1, 31)?,
            month: Self::parse_field(parts[3], 1, 12)?,
            // 0 和 7 均表示周日
            day_of_week: Self::parse_field(parts[4], 0, 7)?,
        })
    }

    /// 解析单个 Cron 字段
    fn parse_field(pattern: &str, min: u32, max: u32) -> Result<CronField, String> {
        let trimmed = pattern.trim();
        // 通配符 * 和 ? 均表示匹配所有值
        let is_wildcard = trimmed == "*" || trimmed == "?";
        let mut values = Vec::new();

        for part in trimmed.split(',') {
            let part = part.trim();
            if part.is_empty() {
                continue;
            }

            if part == "*" || part == "?" {
                values.extend(min..=max);
            } else if let Some((range_part, step_str)) = part.split_once('/') {
                // 步长语法: */s, n-m/s, n/s
                let step: u32 = step_str
                    .parse()
                    .map_err(|_| format!("无效步长: {}", step_str))?;
                if step == 0 {
                    return Err("步长不能为 0".to_string());
                }

                let (start, end) = if range_part == "*" || range_part == "?" {
                    (min, max)
                } else if let Some((s, e)) = range_part.split_once('-') {
                    let s: u32 = s.parse().map_err(|_| format!("无效范围起始: {}", s))?;
                    let e: u32 = e.parse().map_err(|_| format!("无效范围结束: {}", e))?;
                    (s, e)
                } else {
                    let s: u32 = range_part
                        .parse()
                        .map_err(|_| format!("无效值: {}", range_part))?;
                    (s, max)
                };

                if start > end {
                    return Err(format!("范围起始 {} 大于结束 {}", start, end));
                }

                let mut v = start;
                while v <= end {
                    values.push(v);
                    v += step;
                }
            } else if let Some((s, e)) = part.split_once('-') {
                // 范围语法: n-m
                let s: u32 = s.parse().map_err(|_| format!("无效范围起始: {}", s))?;
                let e: u32 = e.parse().map_err(|_| format!("无效范围结束: {}", e))?;
                if s > e {
                    return Err(format!("范围起始 {} 大于结束 {}", s, e));
                }
                values.extend(s..=e);
            } else {
                // 单个值
                let v: u32 = part
                    .parse()
                    .map_err(|_| format!("无效值: {}", part))?;
                values.push(v);
            }
        }

        // 校验值范围
        for &v in &values {
            if v < min || v > max {
                return Err(format!("值 {} 超出范围 [{}, {}]", v, min, max));
            }
        }

        // day_of_week: 将 7 (周日) 归一化为 0
        if max == 7 {
            values = values.iter().map(|&v| if v == 7 { 0 } else { v }).collect();
            values.sort_unstable();
            values.dedup();
        }

        Ok(CronField { values, is_wildcard })
    }

    /// 检查给定时间是否匹配 Cron 表达式
    ///
    /// 遵循标准 Cron 语义:
    /// - 分、时、月必须同时匹配
    /// - 日(day-of-month)和周(day-of-week)遵循 OR 逻辑:
    ///   - 两者均为通配符时匹配任意日期
    ///   - 仅一个受限时只检查受限字段
    ///   - 两者均受限时任一匹配即可
    fn matches(&self, now: &chrono::DateTime<Local>) -> bool {
        let minute = now.minute();
        let hour = now.hour();
        let day = now.day();
        let month = now.month();
        // chrono: num_days_from_sunday() 返回 0=周日, 1=周一, ..., 6=周六
        let weekday = now.weekday().num_days_from_sunday();

        // 分、时、月必须同时匹配
        if !self.minute.values.contains(&minute) {
            return false;
        }
        if !self.hour.values.contains(&hour) {
            return false;
        }
        if !self.month.values.contains(&month) {
            return false;
        }

        // 日和周的处理遵循标准 Cron 语义 (OR 逻辑)
        let dom_match = self.day_of_month.values.contains(&day);
        let dow_match = self.day_of_week.values.contains(&weekday);

        match (self.day_of_month.is_wildcard, self.day_of_week.is_wildcard) {
            (true, true) => true,
            (false, true) => dom_match,
            (true, false) => dow_match,
            (false, false) => dom_match || dow_match,
        }
    }
}

// ─── Cron 表达式校验 ─────────────────────────────────────────

/// 定时任务允许的最小触发间隔（分钟）
///
/// 创建/更新定时任务时强制校验：任意相邻两次触发间隔低于该值的高频任务一律拒绝，
/// 调度引擎注册时以此为兜底（最快每半小时执行一次）。
pub const MIN_SCHEDULE_INTERVAL_MINUTES: u32 = 30;

/// 校验 Cron 表达式语法与最小触发间隔
///
/// 语法非法，或任意相邻两次触发的间隔低于 [`MIN_SCHEDULE_INTERVAL_MINUTES`] 时返回错误。
pub fn validate_cron_interval(expr: &str) -> Result<(), String> {
    validate_cron_min_interval(expr, MIN_SCHEDULE_INTERVAL_MINUTES)
}

/// 校验 Cron 表达式语法，并要求任意相邻两次触发间隔不小于 `min_minutes` 分钟
///
/// 通过逐分钟模拟未来触发点检查相邻间隔：扫描窗口 63 天，保证
/// 「31 日→次月 1 日」等跨日/跨月的小间隔组合必然在窗口内完整出现
/// （任意相邻两个自然月末的 31 日相距不超过 61 天）。
/// 高频表达式在首个违规间隔处即提前返回，扫描开销可忽略。
pub fn validate_cron_min_interval(expr: &str, min_minutes: u32) -> Result<(), String> {
    let cron = CronExpression::parse(expr)?;
    let min_gap = i64::from(min_minutes);
    let start = Local::now();
    let window_minutes: i64 = 63 * 24 * 60;
    let mut last_fire: Option<DateTime<Local>> = None;
    for offset in 1..=window_minutes {
        let t = start + chrono::Duration::minutes(offset);
        if !cron.matches(&t) {
            continue;
        }
        if let Some(last) = last_fire {
            let gap = (t - last).num_minutes();
            if gap < min_gap {
                return Err(format!(
                    "定时任务触发频率过高: cron 表达式 \"{}\" 相邻两次触发的最小间隔为 {} 分钟，低于系统限制的 {} 分钟（最快每半小时执行一次）。请将触发间隔调整为至少 {} 分钟，例如每 30 分钟一次用 \"*/30 * * * *\"",
                    expr.trim(),
                    gap,
                    min_minutes,
                    min_minutes
                ));
            }
        }
        last_fire = Some(t);
    }
    Ok(())
}

// ─── 定时任务引擎 ─────────────────────────────────────────────

/// 定时任务引擎
///
/// 对应 Java: `ScheduleEngine`
///
/// 基于 Cron 表达式的定时任务调度引擎，使用 tokio 异步运行时。
/// 引擎启动后会每分钟检查一次所有任务，匹配 Cron 表达式后触发回调。
///
/// # 线程安全
///
/// 内部使用 `Arc<RwLock<_>>` 和 `Arc<AtomicBool>` 实现线程安全，
/// 所有公开方法均接受 `&self`，可安全地在多线程环境中共享。
pub struct ScheduleEngine {
    /// 任务列表
    tasks: Arc<RwLock<Vec<ScheduleTask>>>,
    /// 关闭标志
    shutdown: Arc<AtomicBool>,
    /// 后台调度任务句柄
    join_handle: Mutex<Option<tokio::task::JoinHandle<()>>>,
}

impl ScheduleEngine {
    /// 创建定时任务引擎
    ///
    /// 对应 Java: `ScheduleEngine(Function<ScheduleTask, Boolean>)` 构造方法
    pub fn new() -> Self {
        Self {
            tasks: Arc::new(RwLock::new(Vec::new())),
            shutdown: Arc::new(AtomicBool::new(false)),
            join_handle: Mutex::new(None),
        }
    }

    /// 启动引擎
    ///
    /// 对应 Java: `ScheduleEngine` 调度逻辑
    ///
    /// 启动后台 tokio 任务，每 60 秒检查一次所有定时任务。
    /// 当任务的 Cron 表达式匹配当前时间时，调用回调函数。
    ///
    /// 若引擎已在运行，将先中止旧的调度任务再启动新的。
    /// 回调执行中的 panic 会被捕获并记录日志，不会中断调度循环。
    ///
    /// # 参数
    /// - `callback`: 任务匹配时的回调函数，接收任务引用
    pub fn start(&self, callback: Arc<dyn Fn(&ScheduleTask) + Send + Sync>) {
        // 若已有后台任务在运行, 先中止
        {
            let mut handle = self.join_handle.lock();
            if let Some(h) = handle.take() {
                h.abort();
            }
        }

        // 重置关闭标志
        self.shutdown.store(false, Ordering::SeqCst);

        let tasks = self.tasks.clone();
        let shutdown = self.shutdown.clone();

        let handle = tokio::spawn(async move {
            info!("定时任务引擎已启动");

            loop {
                // 检查关闭标志
                if shutdown.load(Ordering::SeqCst) {
                    info!("定时任务引擎收到停止信号, 退出调度循环");
                    break;
                }

                // 每分钟检查一次
                tokio::time::sleep(Duration::from_secs(60)).await;

                // 休眠后再次检查关闭标志
                if shutdown.load(Ordering::SeqCst) {
                    break;
                }

                // 获取当前时间
                let now = Local::now();

                // 克隆任务列表, 避免长时间持锁
                let task_list: Vec<ScheduleTask> = tasks.read().clone();

                for task in &task_list {
                    // 解析 Cron 表达式
                    let cron = match CronExpression::parse(&task.cron) {
                        Ok(c) => c,
                        Err(e) => {
                            warn!(
                                "任务 {} 的 Cron 表达式无效: {} (cron=\"{}\")",
                                task.id, e, task.cron
                            );
                            continue;
                        }
                    };

                    // 检查是否匹配当前时间
                    if cron.matches(&now) {
                        info!("执行定时任务: {} (cron=\"{}\")", task.id, task.cron);

                        // 调用回调, 捕获 panic 防止中断调度循环
                        let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
                            callback(task);
                        }));
                        if let Err(e) = result {
                            error!("定时任务 {} 执行时 panic: {:?}", task.id, e);
                        }
                    }
                }
            }

            info!("定时任务引擎调度循环已退出");
        });

        *self.join_handle.lock() = Some(handle);
    }

    /// 添加定时任务
    ///
    /// 对应 Java: `ScheduleEngine.addScheduleTask(ScheduleTask)`
    ///
    /// 若已存在相同 ID 的任务, 将先移除旧任务再添加新任务。
    /// 引擎已停止时将拒绝添加；Cron 表达式语法非法或触发间隔低于
    /// [`MIN_SCHEDULE_INTERVAL_MINUTES`] 的高频任务同样拒绝注册
    /// （创建/更新入口已前置校验，此处为运行期兜底，历史遗留任务在启动加载时被拦下）。
    ///
    /// # 参数
    /// - `task`: 要添加的定时任务
    pub fn add_task(&self, task: ScheduleTask) {
        if task.id.trim().is_empty() || task.cron.trim().is_empty() {
            warn!("任务 ID 或 Cron 表达式为空, 跳过添加");
            return;
        }

        if let Err(e) = validate_cron_interval(&task.cron) {
            warn!("任务 {} 触发间隔低于最小限制, 拒绝添加: {}", task.id, e);
            return;
        }

        if self.shutdown.load(Ordering::SeqCst) {
            warn!("定时任务引擎已停止, 无法添加任务: {}", task.id);
            return;
        }

        let mut tasks = self.tasks.write();
        // 移除已存在的同 ID 任务
        tasks.retain(|t| t.id != task.id);
        // 添加新任务
        info!("添加定时任务: {} (cron=\"{}\")", task.id, task.cron);
        tasks.push(task);
    }

    /// 移除任务
    ///
    /// 对应 Java: `ScheduleEngine.removeTask(String)`
    ///
    /// # 参数
    /// - `id`: 要移除的任务 ID
    pub fn remove_task(&self, id: &str) {
        let mut tasks = self.tasks.write();
        let before = tasks.len();
        tasks.retain(|t| t.id != id);
        if tasks.len() < before {
            info!("移除定时任务: {}", id);
        }
    }

    /// 获取所有任务
    ///
    /// 对应 Java: `ScheduleEngine.getTaskMap()`
    ///
    /// # 返回
    /// 返回所有定时任务的克隆列表
    pub fn get_tasks(&self) -> Vec<ScheduleTask> {
        self.tasks.read().clone()
    }

    /// 停止引擎
    ///
    /// 对应 Java: `ScheduleEngine.stop()`
    ///
    /// 设置关闭标志, 中止后台调度任务, 并清空所有任务列表。
    /// 重复调用是安全的, 仅首次调用生效。
    pub fn stop(&self) {
        // CAS 保证停止操作只执行一次
        if self
            .shutdown
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return;
        }

        // 中止后台任务
        {
            let mut handle = self.join_handle.lock();
            if let Some(h) = handle.take() {
                h.abort();
            }
        }

        // 清空任务列表
        self.tasks.write().clear();

        info!("定时任务引擎已停止");
    }
}

impl Default for ScheduleEngine {
    fn default() -> Self {
        Self::new()
    }
}
