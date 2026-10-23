import type { MermaidThemeVariables } from './theme'

/**
 * 从 Codex 客户端提取的图表 CSS 模板（仅参数化，未改规则）。
 *
 * 这些规则决定节点圆角、字号字重、连线标签尺寸、判断节点虚线边框等
 * 「看起来像 Codex」的关键细节，由 `themeCSS` 注入 SVG 内部。
 */
export function createThemeCSS(theme: MermaidThemeVariables): string {
    return `
.node text {
  font-size: 14px;
  font-weight: 600;
  letter-spacing: normal;
  fill: ${theme.flowchartTextColor ?? theme.nodeTextColor ?? 'currentColor'};
}
.edgeLabels text {
  font-size: 13px;
  font-weight: 600;
  letter-spacing: -0.08px;
  fill: ${theme.flowchartTextColor ?? theme.nodeTextColor ?? 'currentColor'};
}
.node tspan[font-weight="normal"],
.edgeLabels tspan[font-weight="normal"] {
  font-weight: 600;
}
.edgeLabel .label rect {
  opacity: 1;
  rx: 13px;
  ry: 13px;
  fill: ${theme.flowchartEdgeLabelColor ?? theme.edgeLabelBackground ?? 'transparent'};
  stroke: ${theme.flowchartEdgeLabelBorderColor ?? theme.nodeBorder ?? 'currentColor'};
  stroke-width: 1px;
}
.node rect,
.node circle,
.node ellipse,
.node polygon,
.node path {
  fill: ${theme.flowchartNodeColor ?? theme.mainBkg ?? 'transparent'};
  stroke: ${theme.flowchartNodeBorderColor ?? theme.nodeBorder ?? 'currentColor'};
  stroke-width: 1px;
}
.node rect {
  rx: 16px;
  ry: 16px;
}
.node.mermaid-decision .label-container {
  fill: ${theme.flowchartDecisionColor ?? theme.edgeLabelBackground ?? 'transparent'};
  stroke: ${theme.flowchartLineColor ?? theme.nodeBorder ?? 'currentColor'};
  stroke-dasharray: 2 2;
}
.edgePaths .flowchart-link {
  stroke: ${theme.lineColor ?? theme.flowchartLineColor ?? 'currentColor'};
  stroke-width: 1px;
  stroke-linecap: round;
  stroke-linejoin: round;
}
.marker {
  fill: ${theme.lineColor ?? theme.flowchartLineColor ?? 'currentColor'};
  stroke: ${theme.lineColor ?? theme.flowchartLineColor ?? 'currentColor'};
}
`
}