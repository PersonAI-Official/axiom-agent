---
name: codegraph
description: 代码知识图谱——符号级代码检索与索引管理；已知符号名称定位定义/签名/文件结构、或用户要求重建代码图谱时使用
---

# 代码知识图谱（CodeGraph）

## 概述

代码知识图谱把当前工作区的代码结构化为「符号节点 + 关系边」，落到本地 SQLite，支持符号级语义检索（名称 + 签名 + 文档）与文件符号树查询。本技能指导你何时使用 codeGraph 工具分类、何时回退到 `searchCode` 文本搜索。

## 何时使用 codeGraph

满足以下任一条件时，**优先**使用 codeGraph 工具：

- 已知函数/类/方法/模块的**大致名称**，需要定位定义位置、查看签名或文档
- 需要快速了解**某个文件的结构**（有哪些函数/类/方法、各自行范围）
- 需要按符号名精确检索（如「查找名为 `parse_config` 的函数」）
- 用户明确要求「重建/重新生成代码图谱」「rebuild codegraph」

## 何时使用 searchCode 而非 codeGraph

满足以下任一条件时，**改用** `searchCode`（基于 ripgrep 的文本/语义搜索）：

- 模糊文本搜索（不确定符号名，只记得代码片段或关键字）
- 查找字符串字面量、配置项、注释内容
- 查找非符号目标（如某个 TODO 注释、某个字符串常量）
- codeGraph 返回「未建立代码索引」且用户未要求重建时

简单判断：**符号级定位用 codeGraph，模糊文本用 searchCode**。

## 可用工具

| 工具 | 用途 |
|------|------|
| `codeSearchSymbols` | 符号级检索：按关键词搜索函数/类/方法等符号（匹配名称、全限定名、签名、文档） |
| `codeGetSymbol` | 按符号 ID 获取详情（含签名、文档、源位置） |
| `codeGetFileSymbols` | 获取指定文件内的全部符号（按行号有序，快速了解文件结构） |
| `codeRebuildGraph` | 清空并全量重建当前工作区的代码索引（耗时操作，用户要求重建时使用） |

## 典型工作流

### 流程 1：定位函数定义

1. 调 `codeSearchSymbols`，传入符号名关键词（如 `parse_config`）
2. 从返回结果中识别目标符号的 `id` 与 `filePath`
3. 如需完整签名/文档，调 `codeGetSymbol` 传 `symbolId`
4. 如需读取函数体，再用 `readFileRange` 按 `start_line`-`end_line` 读取

### 流程 2：了解文件结构

1. 调 `codeGetFileSymbols` 传入 `filePath`
2. 从返回的符号列表判断文件职责与关键入口
3. 按需用 `readFileRange` 读取感兴趣符号的代码片段

### 流程 3：用户要求重建代码图谱

1. 确认用户意图（重建是耗时操作）
2. 调 `codeRebuildGraph`（默认 `Ask` 权限，会请求用户确认）
3. 工具返回「已触发全量重建」后告知用户：索引在后台异步构建，完成后即可使用符号检索
4. 不要在重建后立即反复调 `codeSearchSymbols` 探测进度，让用户主动询问

## 索引未建立时的处理

- `codeSearchSymbols` / `codeGetFileSymbols` 返回「未建立代码索引」时：
  - 若用户明确要求检索代码符号，可建议先用 `codeRebuildGraph` 建立索引
  - 若用户只是模糊查找，**改用 `searchCode`**，不要阻塞等待索引构建
- 新建工作区时会自动派发后台全量索引，无需手动触发

## 注意事项

- 首期仅支持 **Rust** 文件索引（`.rs`）；其他语言文件不会被索引，需用 `searchCode`
- 索引在后台异步构建，新建工作区或手动重建后需要一些时间才可检索
- 符号 ID 为确定性哈希，重解析后稳定不变，可放心引用
- 调用链/引用链查询（`codeGetCallers`/`codeGetCallees` 等）为后续阶段能力，当前不可用
