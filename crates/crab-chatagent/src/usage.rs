//! 使用等级（usageLevel）
//!
//! 系统配置页提供三档递进等级（basic/intermediate/advanced），同时裁剪前端页面入口、
//! 智能体工具分类与后台周期引擎；裁剪矩阵见
//! `docs/服务器运维智能体设计文档/13-使用等级功能设计.md`。

/// 使用等级：三档严格递进（`Basic` < `Intermediate` < `Advanced`），高档完全包含低档能力
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum UsageLevel {
    /// 初级：管理 + 对话 + 备份 + 记忆（无自动化、无指标采集、无监控告警）
    Basic,
    /// 中级：初级 + 定时任务、技能与工具、审计
    Intermediate,
    /// 高级：全功能（缺省档，存量用户行为不变）
    #[default]
    Advanced,
}

impl UsageLevel {
    /// 解析 system_config 的 `usageLevel` 值；缺省或非法值回退高级
    pub fn from_config_value(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "basic" => Self::Basic,
            "intermediate" => Self::Intermediate,
            _ => Self::Advanced,
        }
    }

    /// 当前等级是否不低于 `min`（高档包含低档全部能力）
    pub fn at_least(&self, min: UsageLevel) -> bool {
        *self >= min
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn from_config_value_parses_levels() {
        assert_eq!(UsageLevel::from_config_value("basic"), UsageLevel::Basic);
        assert_eq!(
            UsageLevel::from_config_value("intermediate"),
            UsageLevel::Intermediate
        );
        assert_eq!(UsageLevel::from_config_value("advanced"), UsageLevel::Advanced);
    }

    #[test]
    fn from_config_value_falls_back_to_advanced() {
        assert_eq!(UsageLevel::from_config_value(""), UsageLevel::Advanced);
        assert_eq!(UsageLevel::from_config_value("whatever"), UsageLevel::Advanced);
        assert_eq!(
            UsageLevel::from_config_value("  BASIC \n"),
            UsageLevel::Basic
        );
    }

    #[test]
    fn levels_are_ordered_and_default_is_advanced() {
        assert!(UsageLevel::Basic < UsageLevel::Intermediate);
        assert!(UsageLevel::Intermediate < UsageLevel::Advanced);
        assert!(UsageLevel::Intermediate.at_least(UsageLevel::Basic));
        assert!(!UsageLevel::Basic.at_least(UsageLevel::Intermediate));
        assert_eq!(UsageLevel::default(), UsageLevel::Advanced);
    }
}
