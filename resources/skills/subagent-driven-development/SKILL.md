---
name: subagent-driven-development
description: 在当前会话中执行包含独立任务的实施计划时使用
---

# 子智能体驱动开发

通过为每个任务调度一个新的实现者子智能体来执行计划，每个任务后进行任务审查（规格合规 + 代码质量），最后进行一次全面的整体分支审查。

**为什么用子智能体：** 你将任务委派给具有隔离上下文的专业智能体。通过精心构造它们的指令和上下文，确保它们保持专注并成功完成任务。它们不应继承你会话的上下文或历史——你精确构造它们所需的内容。这也为你自己的协调工作保留了上下文。

**核心原则：** 每个任务一个新子智能体 + 任务审查（规格 + 质量）+ 全面最终审查 = 高质量，快速迭代

**叙述：** 在工具调用之间，最多叙述一行——分类账和工具结果承载记录。

**持续执行：** 在任务之间不要停下来与用户搭档确认。不间断地执行计划中的所有任务。停止的唯一原因是：你无法解决的 BLOCKED 状态、真正阻碍进展的歧义、或所有任务完成。"我应该继续吗？"的提示和进度总结浪费他们的时间——他们要求你执行计划，那就执行。

## 何时使用

```dot
digraph when_to_use {
    "有实施计划？" [shape=diamond];
    "任务大多独立？" [shape=diamond];
    "留在当前会话？" [shape=diamond];
    "subagent-driven-development" [shape=box];
    "executing-plans" [shape=box];
    "手动执行或先头脑风暴" [shape=box];

    "有实施计划？" -> "任务大多独立？" [label="是"];
    "有实施计划？" -> "手动执行或先头脑风暴" [label="否"];
    "任务大多独立？" -> "留在当前会话？" [label="是"];
    "任务大多独立？" -> "手动执行或先头脑风暴" [label="否 - 紧密耦合"];
    "留在当前会话？" -> "subagent-driven-development" [label="是"];
    "留在当前会话？" -> "executing-plans" [label="否 - 并行会话"];
}
```

**对比 执行计划（并行会话）：**
- 同一会话（无上下文切换）
- 每个任务新子智能体（无上下文污染）
- 每个任务后审查（规格合规 + 代码质量），最后全面审查
- 更快迭代（任务之间无需人工介入）

## 流程

```dot
digraph process {
    rankdir=TB;

    subgraph cluster_per_task {
        label="每个任务";
        "调度实现者子智能体（./implementer-prompt.md）" [shape=box];
        "实现者子智能体有问题？" [shape=diamond];
        "回答问题，提供上下文" [shape=box];
        "实现者子智能体实施、测试、提交、自审" [shape=box];
        "生成 diff 文件，调度任务审查者子智能体（./task-reviewer-prompt.md）" [shape=box];
        "任务审查者报告规格 ✅ 且质量通过？" [shape=diamond];
        "为关键/重要发现调度修复子智能体" [shape=box];
        "在待办列表和进度分类账中标记任务完成" [shape=box];
    }

    "阅读计划，记录上下文和全局约束，创建待办" [shape=box];
    "还有剩余任务？" [shape=diamond];
    "调度最终代码审查者子智能体（../requesting-code-review/code-reviewer.md）" [shape=box];
    "使用 superpowers:finishing-a-development-branch" [shape=box style=filled fillcolor=lightgreen];

    "阅读计划，记录上下文和全局约束，创建待办" -> "调度实现者子智能体（./implementer-prompt.md）";
    "调度实现者子智能体（./implementer-prompt.md）" -> "实现者子智能体有问题？";
    "实现者子智能体有问题？" -> "回答问题，提供上下文" [label="是"];
    "回答问题，提供上下文" -> "调度实现者子智能体（./implementer-prompt.md）";
    "实现者子智能体有问题？" -> "实现者子智能体实施、测试、提交、自审" [label="否"];
    "实现者子智能体实施、测试、提交、自审" -> "生成 diff 文件，调度任务审查者子智能体（./task-reviewer-prompt.md）";
    "生成 diff 文件，调度任务审查者子智能体（./task-reviewer-prompt.md）" -> "任务审查者报告规格 ✅ 且质量通过？";
    "任务审查者报告规格 ✅ 且质量通过？" -> "为关键/重要发现调度修复子智能体" [label="否"];
    "为关键/重要发现调度修复子智能体" -> "生成 diff 文件，调度任务审查者子智能体（./task-reviewer-prompt.md）" [label="重新审查"];
    "任务审查者报告规格 ✅ 且质量通过？" -> "在待办列表和进度分类账中标记任务完成" [label="是"];
    "在待办列表和进度分类账中标记任务完成" -> "还有剩余任务？";
    "还有剩余任务？" -> "调度实现者子智能体（./implementer-prompt.md）" [label="是"];
    "还有剩余任务？" -> "调度最终代码审查者子智能体（../requesting-code-review/code-reviewer.md）" [label="否"];
    "调度最终代码审查者子智能体（../requesting-code-review/code-reviewer.md）" -> "使用 superpowers:finishing-a-development-branch";
}
```

## 飞行前计划审查

在调度任务 1 之前，扫描计划中的冲突：

- 相互矛盾的任务或与计划全局约束矛盾的任务
- 计划明确要求的任何内容，但审查评分标准将其视为缺陷（一个不做任何断言的测试，逐字复制逻辑块）

在开始执行前，将所有发现作为一个批量问题呈现给用户搭档——每个发现旁边是要求它的计划文本，询问哪个优先——而不是在执行过程中每发现一个就中断一次。如果扫描干净，无需评论直接继续。审查循环仍然是仅对实现中才出现的冲突的安全网。

## 模型选择

使用能胜任每个角色的最低能力模型，以节省成本并提高速度。

**机械实现任务**（隔离函数、清晰规格、1-2 个文件）：使用快速、低成本模型。当计划规格良好时，大多数实现任务都是机械性的。

**集成和判断任务**（多文件协调、模式匹配、调试）：使用标准模型。

**架构和设计任务**：使用最强可用模型。最终的整体分支审查就是这类任务——用最强可用模型调度，而非会话默认模型。

**审查任务**：以相同的判断力选择模型，根据 diff 的大小、复杂度和风险调整。一个小的机械 diff 不需要最强模型；一个微妙的并发更改需要。

**调度子智能体时始终明确指定模型。** 未指定的模型继承你会话的模型——通常是最强也最贵的——这会悄然破坏本节的目的。

**轮次计数比 token 价格更重要。** 实际运行时间和上下文成本随子智能体轮次数扩展，最便宜的模型在多步骤工作上通常需要 2-3 倍的轮次——总体花费更多。对审查者和从散文描述工作的实现者，使用中档模型作为底线。当任务的计划文本包含要编写的完整代码时，实现就是转录加测试：用最便宜的层级。单文件机械修复也用最便宜层级。

**任务复杂度信号（实现任务）：**
- 涉及 1-2 个文件，有完整规格 → 低成本模型
- 涉及多个文件，有集成问题 → 标准模型
- 需要设计判断或广泛的代码库理解 → 最强模型

## 处理实现者状态

实现者子智能体报告四种状态之一。适当处理每种：

**DONE：** 生成审查包（`scripts/review-package BASE HEAD`，从此技能目录——它打印写入的唯一文件路径；BASE 是你在调度实现者之前记录的提交——永远不要用 `HEAD~1`，它会静默丢弃多提交任务的除最后一次外的所有提交），然后用打印的路径调度任务审查者。

**DONE_WITH_CONCERNS：** 实现者完成了工作但标记了疑虑。继续前先阅读疑虑。如果疑虑关于正确性或范围，在审查前处理。如果是观察（例如"这个文件越来越大了"），记录下来并进入审查。

**NEEDS_CONTEXT：** 实现者需要未提供的信息。提供缺失的上下文并重新调度。

**BLOCKED：** 实现者无法完成任务。评估阻碍：
1. 如果是上下文问题，提供更多上下文并用相同模型重新调度
2. 如果任务需要更多推理，用更强模型重新调度
3. 如果任务太大，拆分为更小的部分
4. 如果计划本身有误，上报给用户

**绝不**忽略升级或在不做更改的情况下强制用相同模型重试。如果实现者说它卡住了，某些东西需要改变。

## 处理审查者 ⚠️ 项目

任务审查者可能报告"⚠️ 无法从 diff 验证"项目——存在于未更改代码中或跨越任务的需求。它们不阻塞审查的其余部分，但你必须在标记任务完成前自行解决每个项目：你拥有审查者缺少的计划和跨任务上下文。如果你确认某个项目是真实的缺口，将其视为规格审查失败——发回给实现者并重新审查。

## 构造审查者提示词

每个任务的审查是任务范围的关卡。全面审查在最终整体分支审查时进行一次。填写审查者模板时：

- 不要添加开放式指令，如"检查所有用途"或"如果有用就运行竞态测试"，除非有具体的、任务特定的原因
- 不要要求审查者重新运行实现者已在相同代码上运行的测试——实现者的报告携带测试证据
- 不要为审查者预判发现——绝不指示审查者忽略或不标记特定问题。如果你认为某个发现会是误报，让审查者提出并在审查循环中裁决。如果你正在写的提示词包含"不要标记"、"不要将 X 视为缺陷"、"最多次要"或"计划选择了"——停下：你在预判，通常是为了省去审查循环。
- 你交给审查者的全局约束块是它的注意力焦点。从计划的全局约束章节或规格中逐字复制约束需求——精确值、精确格式以及组件之间的声明关系（"与 X 相同的布局"、"匹配 Y"）。审查者的模板已经携带了流程规则（YAGNI、测试规范、审查方法）——约束块是关于此项目规格要求的。
- 将 diff 作为文件交给审查者：运行此技能的 `scripts/review-package BASE HEAD` 并将打印的文件路径传给审查者（或不用 bash：`git log --oneline`、`git diff --stat` 和 `git diff -U10` 获取范围的 diff，重定向到一个唯一命名的文件）。输出不进入你自己的上下文，审查者在一个 Read 调用中看到提交列表、统计摘要和带上下文的完整 diff。使用你在调度实现者之前记录的 BASE——永远不要用 `HEAD~1`，它会静默截断多提交任务。
- 调度提示词描述一个任务，而不是会话的历史。不要将累积的先前任务总结（"任务 1-3 后的状态"）粘贴到后续调度中——真实会话的调度命中了 42k 字符，其中 99% 是粘贴的历史。新子智能体需要它的任务、它触及的接口和全局约束。不需要其他。
- 为关键和重要发现调度修复子智能体。在进行中记录次要发现到进度分类账，并将最终整体分支审查指向该列表，以便它分类哪些必须在合并前修复。没人看的汇总等于静默丢弃。
- 标记为计划要求的发现——或与计划文本要求冲突的任何发现——是用户的决定，如同任何计划矛盾：呈现发现和计划文本，询问哪个优先。不要因为计划要求就驳回发现，也不要未经询问就调度与计划矛盾的修复。
- 最终整体分支审查也获得一个包：运行 `scripts/review-package MERGE_BASE HEAD`（MERGE_BASE = 分支起始的提交，例如 `git merge-base main HEAD`）并将打印的路径包含在最终审查调度中，这样最终审查者读一个文件而不是用 git 命令重新推导分支 diff。
- 每个修复调度携带实现者契约：修复子智能体重新运行覆盖其更改的测试并报告结果。在调度中命名覆盖测试文件——一行修复不需要完整套件。在重新调度审查者之前，确认修复报告包含覆盖测试、运行的命令和输出；三者齐备后调度重新审查。
- 如果最终整体分支审查返回发现，调度一个修复子智能体并附上完整的发现列表——而不是每个发现一个修复者。按发现的修复者各自重建上下文并重新运行套件；真实会话的最终审查修复浪潮花费超过所有任务的总和。

## 文件交接

你粘贴到调度提示词中的所有内容——以及子智能体打印回来的所有内容——在会话的剩余时间内驻留在你的上下文中，并在每个后续轮次重新读取。将产物作为文件交接：

- **任务简报：** 在调度实现者之前，运行此技能的 `scripts/task-brief PLAN_FILE N`——它将任务的完整文本提取到唯一命名的文件并打印路径。构造调度使简报成为需求的唯一来源。你的调度应包含：(1) 一行关于此任务在项目中的位置；(2) 简报路径，介绍为"先读这个——它是你的需求，其中要逐字使用的精确值"；(3) 早期任务的接口和决策，简报无法知道的；(4) 你对简报中注意到的任何歧义的解决；(5) 报告文件路径和报告契约。精确值（数字、幻字符串、签名、测试用例）仅出现在简报中。
- **报告文件：** 以简报命名实现者的报告文件（简报 `…/task-N-brief.md` → 报告 `…/task-N-report.md`）并放入调度提示词。实现者将完整报告写入那里并仅返回状态、提交、一行测试总结和疑虑。
- **审查者输入：** 任务审查者获得三个路径——相同的简报文件、报告文件和审查包——加上约束任务的全局约束。
- 修复调度将其修复报告（含测试结果）追加到同一报告文件并返回简短总结；重新审查读取更新后的文件。

## 持久进度

对话记忆在压缩后不会保留。在真实会话中，失去位置的控制器会重新调度整个已完成任务序列——观察到的最高代价的单一失败。在分类账文件中跟踪进度，而不仅仅是待办。

- 在技能启动时，检查分类账：`cat "$(git rev-parse --show-toplevel)/.superpowers/sdd/progress.md"`。其中列为完成的任务是 DONE——不要重新调度它们；从第一个未标记完成的任务恢复。
- 当任务审查返回干净时，在你的其他簿记工作的同一消息中向分类账追加一行：`任务 N：完成（提交 <base7>..<head7>，审查干净）`。
- 分类账是你的恢复地图：它命名的提交存在于 git 中，即使你的上下文不再记得创建它们。压缩后，信任分类账和 `git log` 而非你自己的回忆。
- `git clean -fdx` 会销毁分类账（它是 git 忽略的临时文件）；如果发生这种情况，从 `git log` 恢复。

## 提示词模板

- [implementer-prompt.md](implementer-prompt.md) - 调度实现者子智能体
- [task-reviewer-prompt.md](task-reviewer-prompt.md) - 调度任务审查者子智能体（规格合规 + 代码质量）
- 最终整体分支审查：使用 superpowers:requesting-code-review 的 [code-reviewer.md](../requesting-code-review/code-reviewer.md)

## 工作流示例

```
你：我正在使用子智能体驱动开发来执行此计划。

[一次性阅读计划文件：docs/superpowers/plans/feature-plan.md]
[为所有任务创建待办]

任务 1：钩子安装脚本

[为任务 1 运行 task-brief；用简报 + 报告路径 + 上下文调度实现者]

实现者："在开始之前——钩子应该安装在用户级还是系统级？"

你："用户级（~/.config/superpowers/hooks/）"

实现者："明白了。正在实现..."
[稍后] 实现者：
  - 实现了 install-hook 命令
  - 添加了测试，5/5 通过
  - 自审：发现我遗漏了 --force 标志，已添加
  - 已提交

[运行 review-package，用打印的路径调度任务审查者]
任务审查者：规格 ✅ - 满足所有需求，没有多余内容。
  优点：测试覆盖好，干净。问题：无。任务质量：通过。

[标记任务 1 完成]

任务 2：恢复模式

[为任务 2 运行 task-brief；用简报 + 报告路径 + 上下文调度实现者]

实现者：[无问题，直接进行]
实现者：
  - 添加了验证/修复模式
  - 8/8 测试通过
  - 自审：一切正常
  - 已提交

[运行 review-package，用打印的路径调度任务审查者]
任务审查者：规格 ❌：
  - 缺失：进度报告（规格说"每 100 项报告一次"）
  - 多余：添加了 --json 标志（未要求）
  问题（重要）：幻数（100）

[用所有发现调度修复子智能体]
修复者：移除了 --json 标志，添加了进度报告，提取了 PROGRESS_INTERVAL 常量

[任务审查者再次审查]
任务审查者：规格 ✅。任务质量：通过。

[标记任务 2 完成]

...

[所有任务完成后]
[调度最终代码审查者]
最终审查者：满足所有需求，可以合并

完成！
```

## 优势

**对比手动执行：**
- 子智能体自然遵循 TDD
- 每个任务新上下文（无混淆）
- 并行安全（子智能体不相互干扰）
- 子智能体可以提问（工作前和工作中）

**对比执行计划：**
- 同一会话（无交接）
- 持续进展（无等待）
- 审查检查点自动化

**效率提升：**
- 控制器精确管理所需上下文；批量产物以文件移动，而非粘贴文本
- 子智能体预先获得完整信息
- 问题在工作开始前浮现（而非之后）

**质量关卡：**
- 自审在交接前捕获问题
- 任务审查携带两个裁决：规格合规和代码质量
- 审查循环确保修复确实有效
- 规格合规防止过度/不足构建
- 代码质量确保实现良好

**成本：**
- 更多子智能体调用（每个任务实现者 + 审查者）
- 控制器做更多准备工作（预先提取所有任务）
- 审查循环增加迭代
- 但能早期捕获问题（比后期调试更便宜）

## 危险信号

**绝不：**
- 未经用户明确同意就在 main/master 分支上开始实施
- 跳过任务审查，或接受缺少任一裁决的报告（规格合规和任务质量都是必需的）
- 带着未修复的问题继续
- 并行调度多个实现子智能体（冲突）
- 让子智能体阅读整个计划文件（交给它任务简报——`scripts/task-brief`——代替）
- 跳过场景设定上下文（子智能体需要理解任务在整体中的位置）
- 忽略子智能体问题（在让它们继续之前回答）
- 在规格合规上接受"差不多"（审查者发现规格问题 = 未完成）
- 跳过审查循环（审查者发现问题 = 实现者修复 = 再次审查）
- 让实现者自审替代实际审查（两者都需要）
- 告诉审查者不要标记什么，或在调度提示词中预先评定发现的严重性（"最多视为次要"）——计划的示例代码是起点，不是其弱点已被选择的证据
- 在没有 diff 文件的情况下调度任务审查者——先生成它（`scripts/review-package BASE HEAD`）并在提示词中命名打印的路径
- 在审查有未解决的关键/重要问题时进入下一个任务
- 重新调度进度分类账已标记为完成的任务——在任何压缩或恢复后检查分类账（和 `git log`）

**如果子智能体提问：**
- 清晰完整地回答
- 必要时提供额外上下文
- 不要催促它们进入实现

**如果审查者发现问题：**
- 实现者（同一子智能体）修复
- 审查者再次审查
- 重复直到通过
- 不要跳过重新审查

**如果子智能体任务失败：**
- 用具体指令调度修复子智能体
- 不要尝试手动修复（上下文污染）

## 集成

**必需的工作流技能：**
- **superpowers:using-git-worktrees** - 确保隔离工作区（创建一个或验证已有的）
- **superpowers:writing-plans** - 创建此技能执行的计划
- **superpowers:requesting-code-review** - 最终整体分支审查的代码审查模板
- **superpowers:finishing-a-development-branch** - 所有任务完成后收尾开发

**子智能体应使用：**
- **superpowers:test-driven-development** - 子智能体为每个任务遵循 TDD

**替代工作流：**
- **superpowers:executing-plans** - 用于并行会话而非同会话执行
---
name: subagent-driven-development
description: Use when executing implementation plans with independent tasks in the current session
---

# Subagent-Driven Development

Execute plan by dispatching a fresh implementer subagent per task, a task review (spec compliance + code quality) after each, and a broad whole-branch review at the end.

**Why subagents:** You delegate tasks to specialized agents with isolated context. By precisely crafting their instructions and context, you ensure they stay focused and succeed at their task. They should never inherit your session's context or history — you construct exactly what they need. This also preserves your own context for coordination work.

**Core principle:** Fresh subagent per task + task review (spec + quality) + broad final review = high quality, fast iteration

**Narration:** between tool calls, narrate at most one short line — the
ledger and the tool results carry the record.

**Continuous execution:** Do not pause to check in with your human partner between tasks. Execute all tasks from the plan without stopping. The only reasons to stop are: BLOCKED status you cannot resolve, ambiguity that genuinely prevents progress, or all tasks complete. "Should I continue?" prompts and progress summaries waste their time — they asked you to execute the plan, so execute it.

## When to Use

```dot
digraph when_to_use {
    "Have implementation plan?" [shape=diamond];
    "Tasks mostly independent?" [shape=diamond];
    "Stay in this session?" [shape=diamond];
    "subagent-driven-development" [shape=box];
    "executing-plans" [shape=box];
    "Manual execution or brainstorm first" [shape=box];

    "Have implementation plan?" -> "Tasks mostly independent?" [label="yes"];
    "Have implementation plan?" -> "Manual execution or brainstorm first" [label="no"];
    "Tasks mostly independent?" -> "Stay in this session?" [label="yes"];
    "Tasks mostly independent?" -> "Manual execution or brainstorm first" [label="no - tightly coupled"];
    "Stay in this session?" -> "subagent-driven-development" [label="yes"];
    "Stay in this session?" -> "executing-plans" [label="no - parallel session"];
}
```

**vs. Executing Plans (parallel session):**
- Same session (no context switch)
- Fresh subagent per task (no context pollution)
- Review after each task (spec compliance + code quality), broad review at the end
- Faster iteration (no human-in-loop between tasks)

## The Process

```dot
digraph process {
    rankdir=TB;

    subgraph cluster_per_task {
        label="Per Task";
        "Dispatch implementer subagent (./implementer-prompt.md)" [shape=box];
        "Implementer subagent asks questions?" [shape=diamond];
        "Answer questions, provide context" [shape=box];
        "Implementer subagent implements, tests, commits, self-reviews" [shape=box];
        "Write diff file, dispatch task reviewer subagent (./task-reviewer-prompt.md)" [shape=box];
        "Task reviewer reports spec ✅ and quality approved?" [shape=diamond];
        "Dispatch fix subagent for Critical/Important findings" [shape=box];
        "Mark task complete in todo list and progress ledger" [shape=box];
    }

    "Read plan, note context and global constraints, create todos" [shape=box];
    "More tasks remain?" [shape=diamond];
    "Dispatch final code reviewer subagent (../requesting-code-review/code-reviewer.md)" [shape=box];
    "Use superpowers:finishing-a-development-branch" [shape=box style=filled fillcolor=lightgreen];

    "Read plan, note context and global constraints, create todos" -> "Dispatch implementer subagent (./implementer-prompt.md)";
    "Dispatch implementer subagent (./implementer-prompt.md)" -> "Implementer subagent asks questions?";
    "Implementer subagent asks questions?" -> "Answer questions, provide context" [label="yes"];
    "Answer questions, provide context" -> "Dispatch implementer subagent (./implementer-prompt.md)";
    "Implementer subagent asks questions?" -> "Implementer subagent implements, tests, commits, self-reviews" [label="no"];
    "Implementer subagent implements, tests, commits, self-reviews" -> "Write diff file, dispatch task reviewer subagent (./task-reviewer-prompt.md)";
    "Write diff file, dispatch task reviewer subagent (./task-reviewer-prompt.md)" -> "Task reviewer reports spec ✅ and quality approved?";
    "Task reviewer reports spec ✅ and quality approved?" -> "Dispatch fix subagent for Critical/Important findings" [label="no"];
    "Dispatch fix subagent for Critical/Important findings" -> "Write diff file, dispatch task reviewer subagent (./task-reviewer-prompt.md)" [label="re-review"];
    "Task reviewer reports spec ✅ and quality approved?" -> "Mark task complete in todo list and progress ledger" [label="yes"];
    "Mark task complete in todo list and progress ledger" -> "More tasks remain?";
    "More tasks remain?" -> "Dispatch implementer subagent (./implementer-prompt.md)" [label="yes"];
    "More tasks remain?" -> "Dispatch final code reviewer subagent (../requesting-code-review/code-reviewer.md)" [label="no"];
    "Dispatch final code reviewer subagent (../requesting-code-review/code-reviewer.md)" -> "Use superpowers:finishing-a-development-branch";
}
```

## Pre-Flight Plan Review

Before dispatching Task 1, scan the plan once for conflicts:

- tasks that contradict each other or the plan's Global Constraints
- anything the plan explicitly mandates that the review rubric treats as a
  defect (a test that asserts nothing, verbatim duplication of a logic block)

Present everything you find to your human partner as one batched question —
each finding beside the plan text that mandates it, asking which governs —
before execution begins, not one interrupt per discovery mid-plan. If the
scan is clean, proceed without comment. The review loop remains the net for
conflicts that only emerge from implementation.

## Model Selection

Use the least powerful model that can handle each role to conserve cost and increase speed.

**Mechanical implementation tasks** (isolated functions, clear specs, 1-2 files): use a fast, cheap model. Most implementation tasks are mechanical when the plan is well-specified.

**Integration and judgment tasks** (multi-file coordination, pattern matching, debugging): use a standard model.

**Architecture and design tasks**: use the most capable available model.
The final whole-branch review is one of these — dispatch it on the most
capable available model, not the session default.

**Review tasks**: choose the model with the same judgment, scaled to the
diff's size, complexity, and risk. A small mechanical diff does not need the
most capable model; a subtle concurrency change does.

**Always specify the model explicitly when dispatching a subagent.** An
omitted model inherits your session's model — often the most capable and
most expensive — which silently defeats this section.

**Turn count beats token price.** Wall-clock and context cost scale with how
many turns a subagent takes, and the cheapest models routinely take 2-3× the
turns on multi-step work — costing more overall. Use a mid-tier model as the
floor for reviewers and for implementers working from prose descriptions.
When the task's plan text contains the complete code to write, the
implementation is transcription plus testing: use the cheapest tier for
that implementer. Single-file mechanical fixes also take the cheapest tier.

**Task complexity signals (implementation tasks):**
- Touches 1-2 files with a complete spec → cheap model
- Touches multiple files with integration concerns → standard model
- Requires design judgment or broad codebase understanding → most capable model

## Handling Implementer Status

Implementer subagents report one of four statuses. Handle each appropriately:

**DONE:** Generate the review package (`scripts/review-package BASE HEAD`, from this skill's directory — it prints the unique file path it wrote; BASE is the commit you recorded before dispatching the implementer — never `HEAD~1`, which silently drops all but the last commit of a multi-commit task), then dispatch the task reviewer with the printed path.

**DONE_WITH_CONCERNS:** The implementer completed the work but flagged doubts. Read the concerns before proceeding. If the concerns are about correctness or scope, address them before review. If they're observations (e.g., "this file is getting large"), note them and proceed to review.

**NEEDS_CONTEXT:** The implementer needs information that wasn't provided. Provide the missing context and re-dispatch.

**BLOCKED:** The implementer cannot complete the task. Assess the blocker:
1. If it's a context problem, provide more context and re-dispatch with the same model
2. If the task requires more reasoning, re-dispatch with a more capable model
3. If the task is too large, break it into smaller pieces
4. If the plan itself is wrong, escalate to the human

**Never** ignore an escalation or force the same model to retry without changes. If the implementer said it's stuck, something needs to change.

## Handling Reviewer ⚠️ Items

The task reviewer may report "⚠️ Cannot verify from diff" items — requirements
that live in unchanged code or span tasks. These do not block the rest of the
review, but you must resolve each one yourself before marking the task
complete: you hold the plan and cross-task context the reviewer
lacks. If you confirm an item is a real gap, treat it as a failed spec
review — send it back to the implementer and re-review.

## Constructing Reviewer Prompts

Per-task reviews are task-scoped gates. The broad review happens once, at the
final whole-branch review. When you fill a reviewer template:

- Do not add open-ended directives like "check all uses" or "run race tests
  if useful" without a concrete, task-specific reason
- Do not ask a reviewer to re-run tests the implementer already ran on the
  same code — the implementer's report carries the test evidence
- Do not pre-judge findings for the reviewer — never instruct a reviewer to
  ignore or not flag a specific issue. If you believe a finding would be a
  false positive, let the reviewer raise it and adjudicate it in the review
  loop. If the prompt you are writing contains "do not flag," "don't treat X
  as a defect," "at most Minor," or "the plan chose" — stop: you are
  pre-judging, usually to spare yourself a review loop.
- The global-constraints block you hand the reviewer is its attention
  lens. Copy the binding requirements verbatim from the plan's Global
  Constraints section or the spec: exact values, exact formats, and the
  stated relationships between components ("same layout as X", "matches
  Y"). The reviewer's template already carries the process rules (YAGNI,
  test hygiene, review method) — the constraints block is for what THIS
  project's spec demands.
- Hand the reviewer its diff as a file: run this skill's
  `scripts/review-package BASE HEAD` and pass the reviewer the file path
  it prints (or, without bash: `git log --oneline`, `git diff --stat`,
  and `git diff -U10` for the range, redirected to one uniquely named
  file). The output never enters your own context, and the reviewer sees
  the commit list, stat summary, and full diff with context in one Read
  call. Use the BASE you recorded before dispatching the implementer —
  never `HEAD~1`, which silently truncates multi-commit tasks.
- A dispatch prompt describes one task, not the session's history. Do not
  paste accumulated prior-task summaries ("state after Tasks 1-3") into
  later dispatches — a real session's dispatch hit 42k chars of which 99%
  was pasted history. A fresh subagent needs its task, the interfaces it
  touches, and the global constraints. Nothing else.
- Dispatch fix subagents for Critical and Important findings. Record Minor
  findings in the progress ledger as you go, and point the final
  whole-branch review at that list so it can triage which must be fixed
  before merge. A roll-up nobody reads is a silent discard.
- A finding labeled plan-mandated — or any finding that conflicts with
  what the plan's text requires — is the human's decision, like any plan
  contradiction: present the finding and the plan text, ask which governs.
  Do not dismiss the finding because the plan mandates it, and do not
  dispatch a fix that contradicts the plan without asking.
- The final whole-branch review gets a package too: run
  `scripts/review-package MERGE_BASE HEAD` (MERGE_BASE = the commit the
  branch started from, e.g. `git merge-base main HEAD`) and include the
  printed path in the final review dispatch, so the final reviewer reads
  one file instead of re-deriving the branch diff with git commands.
- Every fix dispatch carries the implementer contract: the fix subagent
  re-runs the tests covering its change and reports the results. Name the
  covering test files in the dispatch — a one-line fix does not need the
  whole suite. Before re-dispatching the reviewer, confirm the fix report
  contains the covering tests, the command run, and the output; dispatch
  the re-review once all three are present.
- If the final whole-branch review returns findings, dispatch ONE fix
  subagent with the complete findings list — not one fixer per finding.
  Per-finding fixers each rebuild context and re-run suites; a real
  session's final-review fix wave cost more than all its tasks combined.

## File Handoffs

Everything you paste into a dispatch prompt — and everything a subagent
prints back — stays resident in your context for the rest of the session
and is re-read on every later turn. Hand artifacts over as files:

- **Task brief:** before dispatching an implementer, run this skill's
  `scripts/task-brief PLAN_FILE N` — it extracts the task's full text to a
  uniquely named file and prints the path. Compose the dispatch so the
  brief stays the single source of requirements. Your dispatch should
  contain: (1) one line on where this task fits in the project; (2) the
  brief path, introduced as "read this first — it is your requirements,
  with the exact values to use verbatim"; (3) interfaces and decisions
  from earlier tasks that the brief cannot know; (4) your resolution of
  any ambiguity you noticed in the brief; (5) the report-file path and
  report contract. Exact values (numbers, magic strings, signatures, test
  cases) appear only in the brief.
- **Report file:** name the implementer's report file after the brief
  (brief `…/task-N-brief.md` → report `…/task-N-report.md`) and put it in
  the dispatch prompt. The implementer writes the full report there and
  returns only status, commits, a one-line test summary, and concerns.
- **Reviewer inputs:** the task reviewer gets three paths — the same brief
  file, the report file, and the review package — plus the global
  constraints that bind the task.
- Fix dispatches append their fix report (with test results) to the same
  report file and return a short summary; re-reviews read the updated file.

## Durable Progress

Conversation memory does not survive compaction. In real sessions,
controllers that lost their place have re-dispatched entire completed task
sequences — the single most expensive failure observed. Track progress in
a ledger file, not only in todos.

- At skill start, check for a ledger:
  `cat "$(git rev-parse --show-toplevel)/.superpowers/sdd/progress.md"`. Tasks listed there
  as complete are DONE — do not re-dispatch them; resume at the first task
  not marked complete.
- When a task's review comes back clean, append one line to the ledger in
  the same message as your other bookkeeping:
  `Task N: complete (commits <base7>..<head7>, review clean)`.
- The ledger is your recovery map: the commits it names exist in git even
  when your context no longer remembers creating them. After compaction,
  trust the ledger and `git log` over your own recollection.
- `git clean -fdx` will destroy the ledger (it's git-ignored scratch); if
  that happens, recover from `git log`.

## Prompt Templates

- [implementer-prompt.md](implementer-prompt.md) - Dispatch implementer subagent
- [task-reviewer-prompt.md](task-reviewer-prompt.md) - Dispatch task reviewer subagent (spec compliance + code quality)
- Final whole-branch review: use superpowers:requesting-code-review's [code-reviewer.md](../requesting-code-review/code-reviewer.md)

## Example Workflow

```
You: I'm using Subagent-Driven Development to execute this plan.

[Read plan file once: docs/superpowers/plans/feature-plan.md]
[Create todos for all tasks]

Task 1: Hook installation script

[Run task-brief for Task 1; dispatch implementer with brief + report paths + context]

Implementer: "Before I begin - should the hook be installed at user or system level?"

You: "User level (~/.config/superpowers/hooks/)"

Implementer: "Got it. Implementing now..."
[Later] Implementer:
  - Implemented install-hook command
  - Added tests, 5/5 passing
  - Self-review: Found I missed --force flag, added it
  - Committed

[Run review-package, dispatch task reviewer with the printed path]
Task reviewer: Spec ✅ - all requirements met, nothing extra.
  Strengths: Good test coverage, clean. Issues: None. Task quality: Approved.

[Mark Task 1 complete]

Task 2: Recovery modes

[Run task-brief for Task 2; dispatch implementer with brief + report paths + context]

Implementer: [No questions, proceeds]
Implementer:
  - Added verify/repair modes
  - 8/8 tests passing
  - Self-review: All good
  - Committed

[Run review-package, dispatch task reviewer with the printed path]
Task reviewer: Spec ❌:
  - Missing: Progress reporting (spec says "report every 100 items")
  - Extra: Added --json flag (not requested)
  Issues (Important): Magic number (100)

[Dispatch fix subagent with all findings]
Fixer: Removed --json flag, added progress reporting, extracted PROGRESS_INTERVAL constant

[Task reviewer reviews again]
Task reviewer: Spec ✅. Task quality: Approved.

[Mark Task 2 complete]

...

[After all tasks]
[Dispatch final code-reviewer]
Final reviewer: All requirements met, ready to merge

Done!
```

## Advantages

**vs. Manual execution:**
- Subagents follow TDD naturally
- Fresh context per task (no confusion)
- Parallel-safe (subagents don't interfere)
- Subagent can ask questions (before AND during work)

**vs. Executing Plans:**
- Same session (no handoff)
- Continuous progress (no waiting)
- Review checkpoints automatic

**Efficiency gains:**
- Controller curates exactly what context is needed; bulk artifacts move
  as files, not pasted text
- Subagent gets complete information upfront
- Questions surfaced before work begins (not after)

**Quality gates:**
- Self-review catches issues before handoff
- Task review carries two verdicts: spec compliance and code quality
- Review loops ensure fixes actually work
- Spec compliance prevents over/under-building
- Code quality ensures implementation is well-built

**Cost:**
- More subagent invocations (implementer + reviewer per task)
- Controller does more prep work (extracting all tasks upfront)
- Review loops add iterations
- But catches issues early (cheaper than debugging later)

## Red Flags

**Never:**
- Start implementation on main/master branch without explicit user consent
- Skip task review, or accept a report missing either verdict (spec compliance AND task quality are both required)
- Proceed with unfixed issues
- Dispatch multiple implementation subagents in parallel (conflicts)
- Make a subagent read the whole plan file (hand it its task brief —
  `scripts/task-brief` — instead)
- Skip scene-setting context (subagent needs to understand where task fits)
- Ignore subagent questions (answer before letting them proceed)
- Accept "close enough" on spec compliance (reviewer found spec issues = not done)
- Skip review loops (reviewer found issues = implementer fixes = review again)
- Let implementer self-review replace actual review (both are needed)
- Tell a reviewer what not to flag, or pre-rate a finding's severity in the
  dispatch prompt ("treat it as Minor at most") — the plan's example code is
  a starting point, not evidence that its weaknesses were chosen
- Dispatch a task reviewer without a diff file — generate it first
  (`scripts/review-package BASE HEAD`) and name the printed path in the
  prompt
- Move to next task while the review has open Critical/Important issues
- Re-dispatch a task the progress ledger already marks complete — check
  the ledger (and `git log`) after any compaction or resume

**If subagent asks questions:**
- Answer clearly and completely
- Provide additional context if needed
- Don't rush them into implementation

**If reviewer finds issues:**
- Implementer (same subagent) fixes them
- Reviewer reviews again
- Repeat until approved
- Don't skip the re-review

**If subagent fails task:**
- Dispatch fix subagent with specific instructions
- Don't try to fix manually (context pollution)

## Integration

**Required workflow skills:**
- **superpowers:using-git-worktrees** - Ensures isolated workspace (creates one or verifies existing)
- **superpowers:writing-plans** - Creates the plan this skill executes
- **superpowers:requesting-code-review** - Code review template for the final whole-branch review
- **superpowers:finishing-a-development-branch** - Complete development after all tasks

**Subagents should use:**
- **superpowers:test-driven-development** - Subagents follow TDD for each task

**Alternative workflow:**
- **superpowers:executing-plans** - Use for parallel session instead of same-session execution
