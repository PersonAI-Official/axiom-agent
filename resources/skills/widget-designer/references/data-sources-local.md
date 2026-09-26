# 数据源契约 · 本地分组与禁用清单

## theme — 当前主题（宿主本地提供，不走后端）

- 参数：无
- 返回 `{ dark: boolean, colors: Record<string, string> }`：`dark` 为当前明暗模式，`colors` 为应用当前皮肤的关键 CSS 变量值
- 示例：
  ```js
  const theme = await window.axiom.getData('theme')
  document.body.style.color = theme.colors['--el-text-color-primary'] || 'inherit'
  ```
- 注意：组件默认应做到深浅色自适应（`prefers-color-scheme`），仅在需要精确对齐应用配色时使用本数据源

## clock — 宿主本地时间

- 参数：无
- 返回 `{ now: string, timestamp: number }`（本地时间 ISO 文本与毫秒时间戳）
- 用途：倒计时/纪念日建议直接用 `new Date()`，无需请求数据源；仅当需要与宿主时钟对齐时使用

## 禁用清单（宿主白名单之外的数据源一律拒绝）

以下能力刻意不开放给组件，请勿在 getData 中请求，也不要试图绕过：

- 凭证类：服务器/数据源导出（明文凭据）、密钥列表、主密钥状态
- 执行类：SQL 执行、命令执行、刷新采集、扫描任务运行、备份恢复、报告生成、各类写操作
- 配置类：系统配置整体读取（含模型 Key）；资源阈值需要时可向用户说明，由后续版本单独开放
- 通知渠道配置（webhook 密钥）

组件是**只读展示**形态：所有修改、执行、操作类需求，组件内引导用户回到对话完成。
