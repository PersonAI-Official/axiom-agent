//! 使用等级（usageLevel）读取
//!
//! 三档递进等级（basic/intermediate/advanced）同时裁剪前端页面入口、智能体工具分类与
//! 后台周期引擎；等级定义与裁剪矩阵见 `docs/服务器运维智能体设计文档/13-使用等级功能设计.md`。

use std::sync::Arc;

use crab_chatagent::UsageLevel;
use crab_storage::SystemConfigMapper;

/// 从 system_config 读取使用等级（`usageLevel`）；
/// 缺省行或非法值回退 [`UsageLevel::Advanced`]，保证存量用户行为不变
pub async fn read_usage_level(mapper: &Arc<dyn SystemConfigMapper>) -> UsageLevel {
    let value = mapper
        .select_by_key("usageLevel")
        .await
        .ok()
        .flatten()
        .and_then(|po| po.config_value)
        .unwrap_or_default();
    UsageLevel::from_config_value(&value)
}
