---
name: executing-plans
description: 当你有书面实施计划需要在单独会话中执行并设置审查检查点时使用
---

# 执行计划

## 概述

加载计划、批判性审查、执行所有任务、完成后报告。

**启动时宣布：** "我正在使用 executing-plans 技能来实施此计划。"

**注意：** 告诉你的用户搭档，Superpowers 在可以访问子智能体时效果更好。如果在支持子智能体的平台上运行（Claude Code、Codex CLI、Codex App 和 Copilot CLI 都符合；参见 `../using-superpowers/references/` 中的各平台工具参考），其工作质量将显著提高。如果子智能体可用，使用 superpowers:subagent-driven-development 代替此技能。

## 流程

### 步骤 1：加载并审查计划
1. 阅读计划文件
2. 批判性审查——识别计划中的任何疑问或问题
3. 如有问题：在开始前向用户搭档提出
4. 如无问题：为计划项创建待办并继续

### 步骤 2：执行任务

对于每个任务：
1. 标记为进行中
2. 严格按照每个步骤执行（计划包含细粒度步骤）
3. 按规定运行验证
4. 标记为已完成

### 步骤 3：完成开发

所有任务完成并验证后：
- 宣布："我正在使用 finishing-a-development-branch 技能来完成这项工作。"
- **必需子技能：** 使用 superpowers:finishing-a-development-branch
- 按照该技能的指引验证测试、展示选项、执行选择

## 何时停下来寻求帮助

**立即停止执行：**
- 遇到阻碍（缺少依赖、测试失败、指令不清）
- 计划有关键空白导致无法开始
- 你不理解某条指令
- 验证反复失败

**宁可寻求澄清也不要猜测。**

## 何时重新审视早期步骤

**返回审查（步骤 1）：**
- 搭档根据你的反馈更新了计划
- 基本方法需要重新思考

**不要强行突破阻碍** - 停下来询问。

## 记住
- 先批判性审查计划
- 严格按照计划步骤执行
- 不要跳过验证
- 计划要求时引用技能
- 遇到阻碍时停下，不要猜测
- 未经用户明确同意，不要在 main/master 分支上开始实施

## 集成

**必需的工作流技能：**
- **superpowers:using-git-worktrees** - 确保隔离工作区（创建一个或验证已有的）
- **superpowers:writing-plans** - 创建此技能执行的计划
- **superpowers:finishing-a-development-branch** - 所有任务完成后收尾开发
---
name: executing-plans
description: Use when you have a written implementation plan to execute in a separate session with review checkpoints
---

# Executing Plans

## Overview

Load plan, review critically, execute all tasks, report when complete.

**Announce at start:** "I'm using the executing-plans skill to implement this plan."

**Note:** Tell your human partner that Superpowers works much better with access to subagents. The quality of its work will be significantly higher if run on a platform with subagent support (Claude Code, Codex CLI, Codex App, and Copilot CLI all qualify; see the per-platform tool refs in `../using-superpowers/references/`). If subagents are available, use superpowers:subagent-driven-development instead of this skill.

## The Process

### Step 1: Load and Review Plan
1. Read plan file
2. Review critically - identify any questions or concerns about the plan
3. If concerns: Raise them with your human partner before starting
4. If no concerns: Create todos for the plan items and proceed

### Step 2: Execute Tasks

For each task:
1. Mark as in_progress
2. Follow each step exactly (plan has bite-sized steps)
3. Run verifications as specified
4. Mark as completed

### Step 3: Complete Development

After all tasks complete and verified:
- Announce: "I'm using the finishing-a-development-branch skill to complete this work."
- **REQUIRED SUB-SKILL:** Use superpowers:finishing-a-development-branch
- Follow that skill to verify tests, present options, execute choice

## When to Stop and Ask for Help

**STOP executing immediately when:**
- Hit a blocker (missing dependency, test fails, instruction unclear)
- Plan has critical gaps preventing starting
- You don't understand an instruction
- Verification fails repeatedly

**Ask for clarification rather than guessing.**

## When to Revisit Earlier Steps

**Return to Review (Step 1) when:**
- Partner updates the plan based on your feedback
- Fundamental approach needs rethinking

**Don't force through blockers** - stop and ask.

## Remember
- Review plan critically first
- Follow plan steps exactly
- Don't skip verifications
- Reference skills when plan says to
- Stop when blocked, don't guess
- Never start implementation on main/master branch without explicit user consent

## Integration

**Required workflow skills:**
- **superpowers:using-git-worktrees** - Ensures isolated workspace (creates one or verifies existing)
- **superpowers:writing-plans** - Creates the plan this skill executes
- **superpowers:finishing-a-development-branch** - Complete development after all tasks
