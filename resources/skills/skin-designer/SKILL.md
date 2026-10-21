---
name: skin-designer
description: 设计并生成 axiom运维智能体 应用皮肤。当用户想创建、定制、修改或生成应用界面皮肤/主题（如"赛博朋克风格深色主题"、"护眼绿色主题"、"把当前皮肤调亮一点"）时使用本技能，通过专用皮肤工具 createSkin/updateSkin/applySkin/listSkins/getSkin 完成创建、修改与激活，立即热更新生效。并保证 hover/选中/填充等交互态（含菜单钉子 `--app-pin-*`）配色与主题成套适配，避免深色主题露出近白药丸底。
---

# 皮肤设计器

此技能指导生成 axiom运维智能体 皮肤：构造一份合法的 `skin.json`，调用 `createSkin` 创建皮肤、`updateSkin` 修改皮肤、`applySkin` 激活皮肤，前端立即热更新生效，无需重启应用，也无需直接操作皮肤目录文件。

## 专用工具

| 工具 | 参数 | 说明 |
|------|------|------|
| `listSkins` | 无 | 返回已安装皮肤列表（id/name/version/active 标记）与当前激活 id，用于查找目标皮肤 |
| `getSkin` | `id` (string) | 返回指定皮肤的完整 skin.json 内容，用于在现有皮肤基础上修改 |
| `createSkin` | `name` (string)、`skinJson` (string, 可选) | 创建新皮肤，id 自动生成；可选传入初始 skin.json 定义样式。创建后用 `applySkin` 激活 |
| `updateSkin` | `id` (string)、`skinJson` (string) | 修改指定皮肤的 skin.json 内容（id 保持不变）。建议先用 `getSkin` 获取原内容再修改 |
| `deleteSkin` | `id` (string) | 删除指定皮肤（内置皮肤不可删除）；若删除的是当前激活皮肤，自动回退到默认皮肤 |
| `applySkin` | `id` (string) | 激活指定皮肤，设为当前皮肤并立即热更新生效 |

校验（必填字段、CSS 值安全、资源路径规范等）由 `createSkin`/`updateSkin` 工具统一完成，校验失败时按返回的错误信息修正后重试即可。

## 工作流

### 创建新皮肤

1. 与用户确认风格方向（色调、明暗、圆角偏好）
2. 调用 `listSkins` 查看已安装皮肤。`default` 为内置皮肤，不可删除
3. 按下方格式构造完整 `skin.json`，自查：必填字段齐全、`schemaVersion` 为 1、CSS 变量名以 `--` 开头且值不含禁用内容
4. 调用 `createSkin`，`name` 传皮肤名称，`skinJson` 传完整 JSON 字符串（id 无需指定，系统自动生成）
5. 调用 `applySkin` 激活新创建的皮肤（传入 `createSkin` 返回的 id），皮肤立即生效
6. 若返回校验失败，按错误原因修正后重新调用 `createSkin`

### 修改现有皮肤

1. 调用 `listSkins` 找到目标皮肤 id（用户说"当前皮肤"时取 active 标记的那个）
2. 调用 `getSkin` 获取其完整 skin.json
3. 在原内容基础上修改（无需保留 id，系统会强制保持不变），调用 `updateSkin` 写回。若该皮肤是用户手动安装或修改过的，先与用户确认再覆盖
4. 建议递增 `version` 字段（如 `1.0.0` -> `1.1.0`）
5. 若需立即生效，调用 `applySkin` 激活该皮肤

## skin.json 完整格式

```json
{
  "schemaVersion": 1,
  "id": "dark-night",
  "name": "暗夜之夜",
  "version": "1.0.0",
  "author": "AI Generated",
  "description": "深色主题皮肤",
  "tags": ["暗色", "简约", "护眼"],
  "preview": "https://example.com/previews/dark-night.png",
  "colors": {
    "--el-color-primary": "#7c3aed",
    "--el-bg-color": "#1a1a2e",
    "--el-text-color-primary": "#e0e0e0"
  },
  "layout": {
    "--el-border-radius-base": "14px",
    "--el-border-radius-round": "999px"
  },
  "resources": {
    "backgrounds": {
      "chat": "https://example.com/images/chat-bg.png",
      "sidebar": "resources/images/sidebar-bg.png"
    },
    "fonts": [
      { "name": "custom", "file": "resources/fonts/custom.ttf", "target": "body" }
    ],
    "sounds": {
      "messageIn": "resources/sounds/message-in.mp3",
      "click": "resources/sounds/click.mp3"
    }
  }
}
```

## 字段规则

| 字段 | 必填 | 说明 |
|------|------|------|
| `schemaVersion` | 否 | 固定为 `1`（整数），更高版本会被拒绝 |
| `id` | 是 | 唯一标识，仅允许字母、数字、下划线、中划线，长度 1-64（正则 `^[a-zA-Z0-9_-]{1,64}$`）；不得使用 `default` |
| `name` | 是 | 显示名称，支持中文 |
| `version` | 是 | 语义化版本，如 `1.0.0` |
| `preview` | 否 | 预览图 http/https URL；未设置时回退本地 `preview.png`，再缺失则以主色色块占位 |
| `author` / `description` / `tags` | 否 | 元信息 |
| `colors` | 否 | 色彩 CSS 变量键值对，注入 `:root`；变量名必须以 `--` 开头，值禁止包含 `url(`、`@import`、`expression(`、`javascript:` |
| `layout` | 否 | 布局 CSS 变量（圆角、阴影等），同样受 `colors` 的值校验约束 |
| `resources` | 否 | 背景图 / 字体 / 音效资源映射 |

`id` 命名建议：用风格英文名小写加中划线，如 `dark-night`、`cyberpunk-2077`、`fresh-green`。

## 可用 CSS 变量

`colors`/`layout` 可注入任意以 `--` 开头的 CSS 变量。应用样式已全面变量化，皮肤有两套变量可覆盖：

### 应用语义变量 `--app-*`（推荐优先覆盖）

定义于 `front/src/assets/style/app-vars.scss`（约 50 个），覆盖应用自身全部界面（页面、卡片、聊天气泡、面板、弹层）。常用变量：

**文字**
- `--app-text`（主要文字，默认 `#1d1d1f`）+ `--app-text-rgb`（分量 `29,29,31`，供 rgba() 拼接，大量文字/边框/阴影由它派生，**深色皮肤必改**）
- `--app-text-secondary` / `--app-text-tertiary` / `--app-text-placeholder`

**背景与表面**
- `--app-white`（表面色，默认 `#fff`，卡片/侧边栏/下拉菜单/消息提示等大量组件使用，**深色皮肤必改**）
- `--app-bg`（页面底，默认 `#f8f8fa`）+ `--app-bg-rgb`
- `--app-bg-page`（次级页面底）/ `--app-bg-muted` / `--app-bg-hover` / `--app-bg-fill` / `--app-bg-fill-2` / `--app-bg-subtle`
- `--app-bubble-bg` / `--app-bubble-text`（聊天气泡，独立变量便于单控；浅色皮肤也可改 `--app-fill-rgb` 分量微调气泡底色）

**边框与线条**
- `--app-border`（由 `--app-text-rgb` 派生，改 rgb 分量即全局跟随；仅限 divider 类元素使用）
- `--app-divider` / `--app-line` / `--app-line-dark`

**状态色**
- `--app-accent`（强调色，默认与主色一致）、`--app-success` / `--app-warning` / `--app-danger` / `--app-info`（各带 `-rgb` 分量变量）

**交互态 / 菜单钉子**
- `--app-pin-color`（钉子图标常态，默认由 `--app-text-tertiary` 派生）
- `--app-pin-color-hover`（钉子图标 hover，默认由 `--app-text` 派生）
- `--app-pin-color-active`（已固定钉子，默认由 `--app-accent` 派生）
- `--app-pin-bg-hover`（钉子 hover 底色，默认 `rgba(var(--app-text-rgb), 0.08)`；**深色皮肤建议显式覆盖为约 0.14**）

**不要用 `--app-fill` / `--app-fill-rgb` 做 hover/浮层填充**：两个深色内置皮肤（`dark-night` / `gilded-stage`）均未覆盖这两个变量，其默认值恒为浅色 `242, 242, 246`（`--app-fill: rgba(var(--app-fill-rgb), 0.98)`），深色主题下会露出近白色药丸底。需要半透明填充时一律从 `--app-text-rgb`（中性）或 `--app-accent-rgb`（强调/选中）派生。

完整清单以 `front/src/assets/style/app-vars.scss` 为准，可用 `readFileRange` 查看（路径 `front/src/assets/style/app-vars.scss`）。

### Element Plus 变量 `--el-*`

控制组件库（按钮、输入框、弹窗等）：

**主色**
- `--el-color-primary`（主色，默认 `#2b2b2f`）
- `--el-color-primary-rgb`（主色 RGB 分量，默认 `43, 43, 47`，供 rgba() 拼接）
- `--el-color-primary-light-3` / `-light-5` / `-light-7` / `-light-8` / `-light-9`（主色由深到浅的阶梯）
- `--el-color-primary-dark-2`（主色加深）

**背景**
- `--el-bg-color`（组件背景）
- `--el-bg-color-page`（页面背景）
- `--el-bg-color-overlay`（浮层背景）

**填充**
- `--el-fill-color-blank` / `--el-fill-color-light` / `--el-fill-color-lighter` / `--el-fill-color-dark`

**文字**
- `--el-text-color-primary`（主要文字）
- `--el-text-color-regular`（常规文字）
- `--el-text-color-secondary`（次要文字）
- `--el-text-color-placeholder`（占位文字）

**边框与布局**
- `--el-border-color` / `--el-border-color-light` / `--el-border-color-lighter`
- `--el-border-radius-base`（基础圆角，默认 `14px`）
- `--el-border-radius-round`（全圆角，默认 `999px`）
- `--el-mask-color`（遮罩层颜色）

### 深色皮肤要点

深色皮肤需成套覆盖，缺一组都会出现"白块"违和感。**必改清单**（优先级从高到低）：

1. **`--app-white`**（最关键！卡片、侧边栏、下拉菜单、消息提示、对话框等大量组件使用，不覆盖直接露白）
2. **`--app-text-rgb` + `--app-text`**（文字主色，`--app-border` 等变量由它派生透明度，改 rgb 即全局跟随）
3. **`--el-bg-color` + `--el-bg-color-page` + `--el-bg-color-overlay`**（Element Plus 组件背景）
4. **`--el-text-color-*`** 全套（primary / regular / secondary / placeholder）
5. **`--el-fill-color-*`** 全套（blank / light / lighter / dark）
6. **`--el-border-color-*`** 全套
7. **`--app-bg` + `--app-bg-rgb` + `--app-bg-page` + `--app-bg-muted`**（页面级背景）
8. **`--app-bubble-bg` + `--app-bubble-text`**（聊天气泡）
9. **交互态填充（hover / 钉子）**：`--app-pin-bg-hover`（建议 `rgba(<你的 text-rgb>, 0.14)`）；如自行使用 `--app-fill` / `--app-bg-fill` / `--app-bg-hover` 做悬停底色，必须一并覆盖成深色版本
10. **`--el-color-primary` 全套**（主色 + light-3/5/7/8/9 + dark-2 + rgb 分量），注意 light 系列是"越浅越亮"，数值越大越接近白色
11. **状态色**（`--app-success` / `--app-warning` / `--app-danger` 及其 rgb 分量），浅色默认值在深色背景上通常也可读，但建议同步调整为更深沉的版本

只改 `--el-*` 组件变量是最常见的错误——应用自绘的顶部栏、侧边栏、卡片、气泡等仍会是浅色。务必确认 `--app-white` 已覆盖。

### 交互态（hover / 选中 / 填充）配色规则

交互态最易漏改（钉子 hover 露白即典型事故），按以下量化约定执行：

- **中性 hover 填充**：`rgba(var(--app-text-rgb), α)`；浅色主题 α≈0.06–0.10，深色主题 α≈0.10–0.16（如 `dark-night` 取 0.14）；深色皮肤建议显式覆盖 `--app-pin-bg-hover: rgba(<你的 text-rgb>, 0.14)`
- **选中/激活底色**：`rgba(var(--app-accent-rgb), 0.10–0.16)`，文字与图标用 `--app-accent`
- **对比度**：非文本图形（图标、描边）与被叠加底色 ≥ 3:1（WCAG 1.4.11）；正文文字 ≥ 4.5:1
- **校验方式**：在深浅两档主题下分别确认"hover 底色相对常态底色有可感知台阶"，且**不出现深色主题下的浅色药丸**（典型反例：误用 `--app-fill` 做 hover 底色）

## 资源说明

资源值支持两种形态（`backgrounds`/`fonts`/`sounds` 通用）：

- **http/https URL**（推荐）：直接引用远程图片/字体/音效，无需写入任何文件，AI 生成的皮肤可即装即用
- **本地路径**：以 `resources/` 开头的相对路径，资源文件须由用户手动放入 `data/skin/<id>/resources/` 对应路径

其他规则：

- `backgrounds` 支持的 key：`app`（应用整体）、`chat`（聊天区域）、`sidebar`（侧边栏）、`titlebar`（标题栏）、`input`（输入框区域）
- **背景图比例与尺寸**：所有背景统一按 `background-size: cover` + 居中定位填充，比例不匹配会被居中裁切，尺寸过小会被放大模糊。推荐：
  - `app` / `chat`（主区域）：横屏大图，比例 ≥ 16:9，建议 1920×1080 以上
  - `sidebar`（竖向窄条）：竖构图，或纯色、低对比纹理
  - `titlebar` / `input`（高度很小的横向窄条）：`cover` 下只保留中间一条带，用纯色或极浅纹理，避免复杂图案
  - 背景之上仍叠加文字与卡片，整体宜低对比、低饱和，避免喧宾夺主
- `sounds` 当前已接通的 key：`messageIn`（收到助手新消息时播放）、`click`（发送消息时播放）
- `fonts` 的 `target` 为 `body` 时应用于全局字体
- **预览图**：skin.json 支持可选顶层字段 `"preview": "<https?://url>"`，设置后皮肤列表直接显示该远程预览图；未设置时回退本地 `preview.png`（AI 无法写入），再缺失则以主色色块占位
- 本地路径规范（供用户手动放置时参考）：不允许绝对路径、`..`、盘符；资源 scheme 仅允许 http/https，`javascript:`、`data:`、`file:` 等会被拒绝

## 配色指南

1. **先定基调**：深色主题背景用 `#0f0f23`~`#1d1d2e` 区间，浅色主题背景用 `#f5f5f8`~`#ffffff` 区间
2. **文字对比度**：深底浅字、浅底深字，主要文字与背景的对比度建议 ≥ 7:1，次要文字 ≥ 4.5:1
3. **主色阶梯一致性**：`light-3/5/7/8/9` 必须是主色向背景色方向递进的渐浅阶梯，`dark-2` 是主色加深一档；只改 `primary` 不改阶梯会导致悬停/禁用态颜色错乱
4. **透明度叠加**：浮层、填充、边框色推荐用 `rgba()` 并贴近背景基色，保证叠加在任何背景上都自然
5. **成套覆盖**：至少成套覆盖 `colors` 中的主色系、背景系、文字系三组变量；`layout` 仅在需要改变圆角/阴影风格时覆盖
6. **常见风格锚点**：赛博朋克（紫/青霓虹 + 深蓝黑底）、护眼绿（低饱和绿 + 米白底）、暗夜（中性灰蓝 + 近黑底）
