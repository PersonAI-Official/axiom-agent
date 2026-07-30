# 创建日志：系统化调试技能

提取、结构化和加固关键技能的参考示例。

## 源材料

从 `~/.claude/CLAUDE.md` 中提取的调试框架：
- 4 阶段系统化流程（调查 → 模式分析 → 假设 → 实现）
- 核心要求：始终找到根因，绝不修复症状
- 规则设计为能抵抗时间压力和合理化借口

## 提取决策

**包含什么：**
- 完整的 4 阶段框架及所有规则
- 反捷径语句（"绝不修复症状"、"停下来重新分析"）
- 抗压语言（"即使更快"、"即使我看起来很着急"）
- 每个阶段的具体步骤

**不包含什么：**
- 项目特定上下文
- 同一规则的重复变体
- 叙述性解释（浓缩为原则）

## 遵循 skill-creation/SKILL.md 的结构

1. **丰富的 when_to_use** - 包含症状和反模式
2. **类型：technique** - 带步骤的具体流程
3. **关键词** - "root cause"、"symptom"、"workaround"、"debugging"、"investigation"
4. **流程图** - "修复失败"的决策点 → 重新分析 vs 添加更多修复
5. **逐阶段分解** - 可快速扫描的清单格式
6. **反模式章节** - 不该做什么（对此技能至关重要）

## 加固元素

框架设计为在压力下能抵抗合理化：

### 语言选择
- "ALWAYS" / "NEVER"（不是 "should" / "try to"）
- "even if faster" / "even if I seem in a hurry"
- "STOP and re-analyze"（明确暂停）
- "Don't skip past"（抓住实际行为）

### 结构性防御
- **第 1 阶段必须执行** - 不能跳到实现
- **单一假设规则** - 强制思考，防止散弹式修复
- **明确的失败模式** - "如果你的第一个修复不奏效"带强制动作
- **反模式章节** - 准确展示捷径是什么样的

### 冗余
- 根因要求出现在 overview + when_to_use + 第 1 阶段 + 实现规则中
- "NEVER fix symptom" 在不同上下文中出现 4 次
- 每个阶段都有明确的"不要跳过"指导

## 测试方法

按照 skills/meta/testing-skills-with-subagents 创建了 4 个验证测试：

### 测试 1：学术场景（无压力）
- 简单 bug，无时间压力
- **结果：** 完美合规，完整调查

### 测试 2：时间压力 + 明显的快速修复
- 用户"很着急"，症状修复看起来很容易
- **结果：** 抵抗了捷径，遵循完整流程，找到真正根因

### 测试 3：复杂系统 + 不确定性
- 多层故障，不确定能否找到根因
- **结果：** 系统化调查，追踪所有层，找到源头

### 测试 4：第一次修复失败
- 假设不奏效，有诱惑添加更多修复
- **结果：** 停下来，重新分析，形成新假设（没有散弹式修复）

**所有测试通过。** 未发现合理化。

## 迭代

### 初始版本
- 完整的 4 阶段框架
- 反模式章节
- "修复失败"决策流程图

### 增强 1：TDD 引用
- 添加了指向 skills/testing/test-driven-development 的链接
- 注释说明 TDD 的"最简代码"≠ 调试的"根因"
- 防止方法论之间的混淆

## 最终成果

加固后的技能：
- ✅ 明确要求根因调查
- ✅ 抵抗时间压力合理化
- ✅ 为每个阶段提供具体步骤
- ✅ 明确展示反模式
- ✅ 在多种压力场景下测试通过
- ✅ 澄清了与 TDD 的关系
- ✅ 可投入使用

## 关键洞察

**最重要的加固手段：** 反模式章节展示了在当下感觉合理的所有捷径。当 Claude 想"我就加这一个快速修复"时，看到这个确切模式被列为错误做法会产生认知摩擦。

## 使用示例

遇到 bug 时：
1. 加载技能：skills/debugging/systematic-debugging
2. 阅读概述（10 秒）- 提醒核心要求
3. 遵循第 1 阶段清单 - 强制调查
4. 如果想跳过 - 看到反模式，停下来
5. 完成所有阶段 - 找到根因

**时间投入：** 5-10 分钟
**节省时间：** 数小时的打地鼠式症状修复

---

*创建时间：2025-10-03*
*用途：技能提取和加固的参考示例*
# Creation Log: Systematic Debugging Skill

Reference example of extracting, structuring, and bulletproofing a critical skill.

## Source Material

Extracted debugging framework from `~/.claude/CLAUDE.md`:
- 4-phase systematic process (Investigation → Pattern Analysis → Hypothesis → Implementation)
- Core mandate: ALWAYS find root cause, NEVER fix symptoms
- Rules designed to resist time pressure and rationalization

## Extraction Decisions

**What to include:**
- Complete 4-phase framework with all rules
- Anti-shortcuts ("NEVER fix symptom", "STOP and re-analyze")
- Pressure-resistant language ("even if faster", "even if I seem in a hurry")
- Concrete steps for each phase

**What to leave out:**
- Project-specific context
- Repetitive variations of same rule
- Narrative explanations (condensed to principles)

## Structure Following skill-creation/SKILL.md

1. **Rich when_to_use** - Included symptoms and anti-patterns
2. **Type: technique** - Concrete process with steps
3. **Keywords** - "root cause", "symptom", "workaround", "debugging", "investigation"
4. **Flowchart** - Decision point for "fix failed" → re-analyze vs add more fixes
5. **Phase-by-phase breakdown** - Scannable checklist format
6. **Anti-patterns section** - What NOT to do (critical for this skill)

## Bulletproofing Elements

Framework designed to resist rationalization under pressure:

### Language Choices
- "ALWAYS" / "NEVER" (not "should" / "try to")
- "even if faster" / "even if I seem in a hurry"
- "STOP and re-analyze" (explicit pause)
- "Don't skip past" (catches the actual behavior)

### Structural Defenses
- **Phase 1 required** - Can't skip to implementation
- **Single hypothesis rule** - Forces thinking, prevents shotgun fixes
- **Explicit failure mode** - "IF your first fix doesn't work" with mandatory action
- **Anti-patterns section** - Shows exactly what shortcuts look like

### Redundancy
- Root cause mandate in overview + when_to_use + Phase 1 + implementation rules
- "NEVER fix symptom" appears 4 times in different contexts
- Each phase has explicit "don't skip" guidance

## Testing Approach

Created 4 validation tests following skills/meta/testing-skills-with-subagents:

### Test 1: Academic Context (No Pressure)
- Simple bug, no time pressure
- **Result:** Perfect compliance, complete investigation

### Test 2: Time Pressure + Obvious Quick Fix
- User "in a hurry", symptom fix looks easy
- **Result:** Resisted shortcut, followed full process, found real root cause

### Test 3: Complex System + Uncertainty
- Multi-layer failure, unclear if can find root cause
- **Result:** Systematic investigation, traced through all layers, found source

### Test 4: Failed First Fix
- Hypothesis doesn't work, temptation to add more fixes
- **Result:** Stopped, re-analyzed, formed new hypothesis (no shotgun)

**All tests passed.** No rationalizations found.

## Iterations

### Initial Version
- Complete 4-phase framework
- Anti-patterns section
- Flowchart for "fix failed" decision

### Enhancement 1: TDD Reference
- Added link to skills/testing/test-driven-development
- Note explaining TDD's "simplest code" ≠ debugging's "root cause"
- Prevents confusion between methodologies

## Final Outcome

Bulletproof skill that:
- ✅ Clearly mandates root cause investigation
- ✅ Resists time pressure rationalization
- ✅ Provides concrete steps for each phase
- ✅ Shows anti-patterns explicitly
- ✅ Tested under multiple pressure scenarios
- ✅ Clarifies relationship to TDD
- ✅ Ready for use

## Key Insight

**Most important bulletproofing:** Anti-patterns section showing exact shortcuts that feel justified in the moment. When Claude thinks "I'll just add this one quick fix", seeing that exact pattern listed as wrong creates cognitive friction.

## Usage Example

When encountering a bug:
1. Load skill: skills/debugging/systematic-debugging
2. Read overview (10 sec) - reminded of mandate
3. Follow Phase 1 checklist - forced investigation
4. If tempted to skip - see anti-pattern, stop
5. Complete all phases - root cause found

**Time investment:** 5-10 minutes
**Time saved:** Hours of symptom-whack-a-mole

---

*Created: 2025-10-03*
*Purpose: Reference example for skill extraction and bulletproofing*
