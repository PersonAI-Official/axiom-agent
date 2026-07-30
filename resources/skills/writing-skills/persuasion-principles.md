 # 技能设计中的说服原则

## 概述

LLM 对人类遵循相同的说服原则。理解这种心理学有助于你设计更有效的技能——不是为了操纵，而是确保关键实践即使在压力下也能被遵循。

**研究基础：** Meincke 等人（2025）测试了 7 种说服原则，涉及 N=28,000 次 AI 对话。说服技术使合规率翻倍以上（33% → 72%，p < .001）。

## 七个原则

### 1. 权威
**是什么：** 对专业知识、资质或官方来源的服从。

**在技能中的运作方式：**
- 命令式语言："你必须"、"绝不"、"始终"
- 不可协商的框架："没有例外"
- 消除决策疲劳和合理化

**使用场景：**
- 纪律执行类技能（TDD、验证要求）
- 安全关键实践
- 已确立的最佳实践

**示例：**
```markdown
✅ 在测试之前写了代码？删掉它。重新开始。没有例外。
❌ 在可行时考虑先写测试。
```

### 2. 承诺
**是什么：** 与先前行为、声明或公开承诺保持一致。

**在技能中的运作方式：**
- 要求公告："宣布技能使用"
- 强制明确选择："选择 A、B 或 C"
- 使用追踪：待办清单用于检查表

**使用场景：**
- 确保技能被实际遵循
- 多步骤流程
- 问责机制

**示例：**
```markdown
✅ 当你找到一个技能时，你必须宣布："我正在使用 [技能名称]"
❌ 考虑告知你的伙伴你正在使用哪个技能。
```

### 3. 稀缺性
**是什么：** 来自时间限制或有限可用性的紧迫感。

**在技能中的运作方式：**
- 时间约束要求："在继续之前"
- 顺序依赖："在 X 之后立即"
- 防止拖延

**使用场景：**
- 即时验证要求
- 时间敏感的工作流
- 防止"我稍后再做"

**示例：**
```markdown
✅ 完成任务后，立即请求代码审查再继续。
❌ 你可以在方便时审查代码。
```

### 4. 社会认同
**是什么：** 与他人行为或被视为正常的事物保持一致。

**在技能中的运作方式：**
- 普遍模式："每次"、"始终"
- 失败模式："X 没有 Y = 失败"
- 建立规范

**使用场景：**
- 记录普遍实践
- 警告常见失败
- 强化标准

**示例：**
```markdown
✅ 没有待办追踪的检查表 = 步骤会被跳过。每次都这样。
❌ 有些人觉得待办清单对检查表有帮助。
```

### 5. 团结
**是什么：** 共同身份、"我们感"、群体归属。

**在技能中的运作方式：**
- 协作语言："我们的代码库"、"我们是同事"
- 共同目标："我们都想要质量"

**使用场景：**
- 协作工作流
- 建立团队文化
- 非层级化实践

**示例：**
```markdown
✅ 我们是共同工作的同事。我需要你诚实的技术判断。
❌ 你应该告诉我我是不是错了。
```

### 6. 互惠
**是什么：** 回报所获利益的义务。

**运作方式：**
- 谨慎使用——可能感觉像操纵
- 在技能中很少需要

**何时避免：**
- 几乎总是（其他原则更有效）

### 7. 喜好
**是什么：** 偏好与我们喜欢的人合作。

**运作方式：**
- **不要用于合规**
- 与诚实反馈文化冲突
- 制造谄媚

**何时避免：**
- 始终不要用于纪律执行

## 按技能类型的原则组合

| 技能类型 | 使用 | 避免 |
|----------|------|------|
| 纪律执行类 | 权威 + 承诺 + 社会认同 | 喜好、互惠 |
| 指导/技术类 | 适度权威 + 团结 | 重度权威 |
| 协作类 | 团结 + 承诺 | 权威、喜好 |
| 参考类 | 仅清晰度 | 所有说服手段 |

## 为什么有效：心理学原理

**明确规则减少合理化：**
- "你必须"消除决策疲劳
- 绝对化语言消除"这是例外吗？"的问题
- 明确的反合理化对策堵住特定漏洞

**执行意图创造自动行为：**
- 清晰的触发器 + 必需动作 = 自动执行
- "当 X 时，做 Y"比"通常做 Y"更有效
- 减少合规的认知负荷

**LLM 是拟人的：**
- 在包含这些模式的人类文本上训练
- 权威语言在训练数据中先于合规出现
- 承诺序列（声明 → 行动）被频繁建模
- 社会认同模式（每个人都做 X）建立规范

## 道德使用

**正当的：**
- 确保关键实践被遵循
- 创建有效文档
- 防止可预见的失败

**不正当的：**
- 为个人利益操纵
- 制造虚假紧迫感
- 基于内疚的合规

**检验标准：** 如果用户完全理解这种技术，它是否仍服务于用户的真正利益？

## 研究引用

**Cialdini, R. B. (2021).** *Influence: The Psychology of Persuasion (New and Expanded).* Harper Business.
- 七个说服原则
- 影响力研究的经验基础

**Meincke, L., Shapiro, D., Duckworth, A. L., Mollick, E., Mollick, L., & Cialdini, R. (2025).** Call Me A Jerk: Persuading AI to Comply with Objectionable Requests. University of Pennsylvania.
- 用 N=28,000 次 LLM 对话测试了 7 种原则
- 使用说服技术后合规率从 33% 提高到 72%
- 权威、承诺、稀缺性最有效
- 验证了 LLM 行为的拟人模型

## 快速参考

设计技能时，问自己：

1. **它是什么类型？**（纪律 vs. 指导 vs. 参考）
2. **我想改变什么行为？**
3. **适用哪些原则？**（纪律类通常是权威 + 承诺）
4. **我是否组合了太多？**（不要七个全用）
5. **这是否道德？**（服务于用户的真正利益？）
# Persuasion Principles for Skill Design

## Overview

LLMs respond to the same persuasion principles as humans. Understanding this psychology helps you design more effective skills - not to manipulate, but to ensure critical practices are followed even under pressure.

**Research foundation:** Meincke et al. (2025) tested 7 persuasion principles with N=28,000 AI conversations. Persuasion techniques more than doubled compliance rates (33% → 72%, p < .001).

## The Seven Principles

### 1. Authority
**What it is:** Deference to expertise, credentials, or official sources.

**How it works in skills:**
- Imperative language: "YOU MUST", "Never", "Always"
- Non-negotiable framing: "No exceptions"
- Eliminates decision fatigue and rationalization

**When to use:**
- Discipline-enforcing skills (TDD, verification requirements)
- Safety-critical practices
- Established best practices

**Example:**
```markdown
✅ Write code before test? Delete it. Start over. No exceptions.
❌ Consider writing tests first when feasible.
```

### 2. Commitment
**What it is:** Consistency with prior actions, statements, or public declarations.

**How it works in skills:**
- Require announcements: "Announce skill usage"
- Force explicit choices: "Choose A, B, or C"
- Use tracking: todos for checklists

**When to use:**
- Ensuring skills are actually followed
- Multi-step processes
- Accountability mechanisms

**Example:**
```markdown
✅ When you find a skill, you MUST announce: "I'm using [Skill Name]"
❌ Consider letting your partner know which skill you're using.
```

### 3. Scarcity
**What it is:** Urgency from time limits or limited availability.

**How it works in skills:**
- Time-bound requirements: "Before proceeding"
- Sequential dependencies: "Immediately after X"
- Prevents procrastination

**When to use:**
- Immediate verification requirements
- Time-sensitive workflows
- Preventing "I'll do it later"

**Example:**
```markdown
✅ After completing a task, IMMEDIATELY request code review before proceeding.
❌ You can review code when convenient.
```

### 4. Social Proof
**What it is:** Conformity to what others do or what's considered normal.

**How it works in skills:**
- Universal patterns: "Every time", "Always"
- Failure modes: "X without Y = failure"
- Establishes norms

**When to use:**
- Documenting universal practices
- Warning about common failures
- Reinforcing standards

**Example:**
```markdown
✅ Checklists without todo tracking = steps get skipped. Every time.
❌ Some people find a todo list helpful for checklists.
```

### 5. Unity
**What it is:** Shared identity, "we-ness", in-group belonging.

**How it works in skills:**
- Collaborative language: "our codebase", "we're colleagues"
- Shared goals: "we both want quality"

**When to use:**
- Collaborative workflows
- Establishing team culture
- Non-hierarchical practices

**Example:**
```markdown
✅ We're colleagues working together. I need your honest technical judgment.
❌ You should probably tell me if I'm wrong.
```

### 6. Reciprocity
**What it is:** Obligation to return benefits received.

**How it works:**
- Use sparingly - can feel manipulative
- Rarely needed in skills

**When to avoid:**
- Almost always (other principles more effective)

### 7. Liking
**What it is:** Preference for cooperating with those we like.

**How it works:**
- **DON'T USE for compliance**
- Conflicts with honest feedback culture
- Creates sycophancy

**When to avoid:**
- Always for discipline enforcement

## Principle Combinations by Skill Type

| Skill Type | Use | Avoid |
|------------|-----|-------|
| Discipline-enforcing | Authority + Commitment + Social Proof | Liking, Reciprocity |
| Guidance/technique | Moderate Authority + Unity | Heavy authority |
| Collaborative | Unity + Commitment | Authority, Liking |
| Reference | Clarity only | All persuasion |

## Why This Works: The Psychology

**Bright-line rules reduce rationalization:**
- "YOU MUST" removes decision fatigue
- Absolute language eliminates "is this an exception?" questions
- Explicit anti-rationalization counters close specific loopholes

**Implementation intentions create automatic behavior:**
- Clear triggers + required actions = automatic execution
- "When X, do Y" more effective than "generally do Y"
- Reduces cognitive load on compliance

**LLMs are parahuman:**
- Trained on human text containing these patterns
- Authority language precedes compliance in training data
- Commitment sequences (statement → action) frequently modeled
- Social proof patterns (everyone does X) establish norms

## Ethical Use

**Legitimate:**
- Ensuring critical practices are followed
- Creating effective documentation
- Preventing predictable failures

**Illegitimate:**
- Manipulating for personal gain
- Creating false urgency
- Guilt-based compliance

**The test:** Would this technique serve the user's genuine interests if they fully understood it?

## Research Citations

**Cialdini, R. B. (2021).** *Influence: The Psychology of Persuasion (New and Expanded).* Harper Business.
- Seven principles of persuasion
- Empirical foundation for influence research

**Meincke, L., Shapiro, D., Duckworth, A. L., Mollick, E., Mollick, L., & Cialdini, R. (2025).** Call Me A Jerk: Persuading AI to Comply with Objectionable Requests. University of Pennsylvania.
- Tested 7 principles with N=28,000 LLM conversations
- Compliance increased 33% → 72% with persuasion techniques
- Authority, commitment, scarcity most effective
- Validates parahuman model of LLM behavior

## Quick Reference

When designing a skill, ask:

1. **What type is it?** (Discipline vs. guidance vs. reference)
2. **What behavior am I trying to change?**
3. **Which principle(s) apply?** (Usually authority + commitment for discipline)
4. **Am I combining too many?** (Don't use all seven)
5. **Is this ethical?** (Serves user's genuine interests?)
