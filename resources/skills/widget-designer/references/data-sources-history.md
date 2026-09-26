# 数据源契约 · 历史与分析分组

metricDailySeries、predictions、capacity。全部只读。

## metricDailySeries — 历史指标曲线

- 参数：`{ serverId: string, metric: string, fromDay: string, toDay: string }`
  - `metric`：`cpu` / `memory` / `disk` 等指标名
  - `fromDay` / `toDay`：`YYYY-MM-DD`
- 另有月/年粒度：同参数（宿主按日期跨度自动选择粒度时无需组件关心）
- 返回 `MetricSeriesPoint[]`：

| 字段 | 类型 | 说明 |
|------|------|------|
| day | string | 日期 |
| value | number | 当日聚合值 |
| peak | number | 峰值 |

- 示例：`const hist = await window.axiom.getData('metricDailySeries', { serverId, metric: 'cpu', fromDay: '2026-09-01', toDay: '2026-09-30' })`
- 用途：周/月报卡的历史曲线；x 轴为日期，注意组件高度自适应

## predictions — 容量预测

- 参数：无
- 返回 `OpsPredictionResult[]`，常用字段：

| 字段 | 类型 | 说明 |
|------|------|------|
| serverId | string | 服务器 ID |
| metric | string | 预测的指标 |
| predictedValue | number | 预测值 |
| daysUntilThreshold | number | 距达到阈值的预估天数 |
| suggestion | string | 建议文案 |

- 示例：`const preds = await window.axiom.getData('predictions')`
- 用途：「磁盘预计 N 天后写满」类预警卡

## capacity — 容量建议

- 参数：无
- 返回 `CapacityAdvice`（摘要对象）：各资源维度的使用概况与扩容/清理建议文案
- 示例：`const advice = await window.axiom.getData('capacity')`
- 注意：返回为一次性分析文本+条目，组件做只读展示与适度排版截断
