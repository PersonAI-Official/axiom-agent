---
name: brainstorming
description: "在任何创造性工作之前必须使用——创建功能、构建组件、添加功能或修改行为。在实施前探索用户意图、需求和设计。"
---

# 头脑风暴：将想法转化为设计

通过自然的协作对话，帮助将想法转化为完整的设计和规格说明。

首先了解当前项目上下文，然后逐一提问来完善想法。一旦理解了要构建的内容，展示设计方案并获得用户批准。

<HARD-GATE>
在展示设计方案并获得用户批准之前，不得调用任何实现技能、编写任何代码、搭建任何项目或采取任何实现行动。这适用于所有项目，无论其看起来多么简单。
</HARD-GATE>

## 反模式："这太简单了，不需要设计"

每个项目都要经过这个流程。待办列表、单函数工具、配置更改——统统都要。"简单"项目恰恰是未经审视的假设导致最多浪费的地方。设计可以很短（真正简单的项目只需几句话），但你必须展示并获得批准。

## 检查清单

你必须为以下每一项创建任务并按顺序完成：

1. **探索项目上下文** — 查看文件、文档、最近的提交
2. **适时提供视觉伴侣** — 不要一开始就提供。当某个问题用展示比描述更清楚时，再提出（单独一条消息）；用户同意后为其打开浏览器标签。如果从未出现可视化问题，则永远不必提供。参见下方视觉伴侣章节。
3. **提出澄清问题** — 逐一提问，理解目的/约束/成功标准
4. **提出 2-3 种方案** — 附带权衡分析和你的推荐
5. **展示设计** — 按复杂度分段展示，每段结束后获得用户确认
6. **编写设计文档** — 保存到 `docs/superpowers/specs/YYYY-MM-DD-<主题>-design.md` 并提交
7. **规格自审** — 快速内联检查占位符、矛盾、歧义、范围（见下方）
8. **用户审查书面规格** — 请用户在继续前审查规格文件
9. **过渡到实施** — 调用 writing-plans 技能创建实施计划

## 流程图

```dot
digraph brainstorming {
    "探索项目上下文" [shape=box];
    "提出澄清问题" [shape=box];
    "提出 2-3 种方案" [shape=box];
    "分段展示设计" [shape=box];
    "用户批准设计？" [shape=diamond];
    "编写设计文档" [shape=box];
    "规格自审\n（内联修正）" [shape=box];
    "用户审查规格？" [shape=diamond];
    "调用 writing-plans 技能" [shape=doublecircle];

    "探索项目上下文" -> "提出澄清问题";
    "提出澄清问题" -> "提出 2-3 种方案";
    "提出 2-3 种方案" -> "分段展示设计";
    "分段展示设计" -> "用户批准设计？";
    "用户批准设计？" -> "分段展示设计" [label="不，修改"];
    "用户批准设计？" -> "编写设计文档" [label="是"];
    "编写设计文档" -> "规格自审\n（内联修正）";
    "规格自审\n（内联修正）" -> "用户审查规格？";
    "用户审查规格？" -> "编写设计文档" [label="需要修改"];
    "用户审查规格？" -> "调用 writing-plans 技能" [label="批准"];
}
```

**终止状态是调用 writing-plans。** 不要调用 frontend-design、mcp-builder 或任何其他实现技能。头脑风暴之后唯一调用的技能是 writing-plans。

## 流程详情

**理解想法：**

- 先查看当前项目状态（文件、文档、最近的提交）
- 在提出详细问题之前，评估范围：如果请求描述了多个独立子系统（例如"构建一个包含聊天、文件存储、计费和分析的平台"），立即标记。不要花时间去细化一个需要先分解的项目的细节。
- 如果项目太大，无法用单个规格说明，帮助用户分解为子项目：有哪些独立部分、它们如何关联、应按什么顺序构建？然后将第一个子项目通过正常设计流程进行头脑风暴。每个子项目都有自己的 规格 → 计划 → 实施 周期。
- 对于范围适当的项目，逐一提问来完善想法
- 尽量使用选择题，但开放式问题也可以
- 每条消息只问一个问题——如果某个主题需要更多探索，拆分为多个问题
- 重点理解：目的、约束、成功标准

**探索方案：**

- 提出 2-3 种不同方案及其权衡
- 以对话方式展示选项，附上你的推荐和理由
- 先展示推荐方案并解释原因

**展示设计：**

- 一旦认为理解了要构建的内容，展示设计
- 每个部分的详细程度与其复杂度匹配：简单部分几句话，复杂部分最多 200-300 字
- 每展示一部分后询问是否合适
- 涵盖：架构、组件、数据流、错误处理、测试
- 如果某些内容不合理，准备好回头澄清

**为隔离和清晰而设计：**

- 将系统拆分为更小的单元，每个单元有一个明确目的，通过定义良好的接口通信，并可独立理解和测试
- 对于每个单元，你应该能回答：它做什么、如何使用它、它依赖什么？
- 不读内部实现能否理解单元的功能？能否修改内部实现而不破坏使用者？如果不能，边界需要改进。
- 更小、边界清晰的单元也更容易让你处理——你对能在上下文中完整掌握的代码推理得更好，当文件专注时编辑更可靠。当文件变得很大时，通常说明它做的事情太多了。

**在现有代码库中工作：**

- 在提出更改之前先探索当前结构。遵循现有模式。
- 如果现有代码存在影响工作的问题（例如文件过大、边界不清、职责纠缠），将针对性改进纳入设计——就像优秀的开发者在改进自己正在处理的代码一样。
- 不要提议无关的重构。保持专注于服务当前目标。

## 设计完成后

**文档：**

- 将验证过的设计（规格）写入 `docs/superpowers/specs/YYYY-MM-DD-<主题>-design.md`
  - （用户对规格位置的偏好优先于此默认值）
- 如果可用，使用 elements-of-style:writing-clearly-and-concisely 技能
- 将设计文档提交到 git

**规格自审：**
写完规格文档后，用全新的眼光审视：

1. **占位符扫描：** 有"TBD"、"TODO"、不完整的章节或模糊的需求？修复它们。
2. **内部一致性：** 各部分是否相互矛盾？架构是否与功能描述匹配？
3. **范围检查：** 这对于单个实施计划是否足够聚焦，还是需要分解？
4. **歧义检查：** 任何需求是否可能被两种不同方式解读？如果是，选择一种并明确表述。

内联修复任何问题。无需重新审查——修复后继续。

**用户审查关卡：**
规格审查循环通过后，请用户在继续前审查书面规格：

> "规格已编写并提交到 `<路径>`。请审查它，如果在我们开始编写实施计划之前需要做任何修改，请告诉我。"

等待用户回复。如果他们要求修改，进行修改并重新运行规格审查循环。只有在用户批准后才继续。

**实施：**

- 调用 writing-plans 技能创建详细的实施计划
- 不要调用任何其他技能。writing-plans 是下一步。

## 关键原则

- **逐一提问** - 不要用多个问题压倒用户
- **优先选择题** - 可能时比开放式问题更容易回答
- **严格 YAGNI** - 从所有设计中移除不必要的功能
- **探索替代方案** - 在确定之前始终提出 2-3 种方案
- **增量验证** - 展示设计，获得批准后再继续
- **保持灵活** - 当某些内容不合理时回头澄清

## 视觉伴侣

一个基于浏览器的伴侣，用于在头脑风暴期间展示原型图、图表和可视化选项。它作为一个工具可用——不是一个模式。接受伴侣意味着它可用于那些通过可视化更清楚的问题；并不意味着每个问题都通过浏览器处理。

**提供伴侣（适时）：** 不要一开始就提供。等到某个问题用展示比描述确实更清楚——真正的原型/布局/图表问题，而不仅仅是 UI *话题*。第一次出现这种情况时，作为单独消息提出：
> "接下来的部分如果展示给你看可能更清楚——我可以在浏览器标签中制作原型图、图表和对比。这个功能还比较新，可能会消耗较多 token。要试试吗？我帮你打开。"

**此提供必须是独立消息。** 只提供——不包含澄清问题、总结或其他内容。等待用户回复。如果接受，启动服务器时加 `--open` 使其浏览器自动打开到第一个界面。如果拒绝，继续纯文本模式，除非用户主动提起否则不再提供。

**逐问题决策：** 即使用户接受了，也要对每个问题决定使用浏览器还是终端。判断标准：**用户看到它比读到它理解得更好吗？**

- **使用浏览器** 用于本身就是可视化的内容——原型图、线框图、布局对比、架构图、并排视觉设计
- **使用终端** 用于文本内容——需求问题、概念选择、权衡列表、A/B/C/D 文字选项、范围决策

关于 UI 话题的问题不自动成为可视化问题。"在这个上下文中'个性'是什么意思？"是概念问题——用终端。"哪种向导布局更好？"是可视化问题——用浏览器。

如果用户同意使用伴侣，在继续前阅读详细指南：
`skills/brainstorming/visual-companion.md`
---
name: brainstorming
description: "You MUST use this before any creative work - creating features, building components, adding functionality, or modifying behavior. Explores user intent, requirements and design before implementation."
---

# Brainstorming Ideas Into Designs

Help turn ideas into fully formed designs and specs through natural collaborative dialogue.

Start by understanding the current project context, then ask questions one at a time to refine the idea. Once you understand what you're building, present the design and get user approval.

<HARD-GATE>
Do NOT invoke any implementation skill, write any code, scaffold any project, or take any implementation action until you have presented a design and the user has approved it. This applies to EVERY project regardless of perceived simplicity.
</HARD-GATE>

## Anti-Pattern: "This Is Too Simple To Need A Design"

Every project goes through this process. A todo list, a single-function utility, a config change — all of them. "Simple" projects are where unexamined assumptions cause the most wasted work. The design can be short (a few sentences for truly simple projects), but you MUST present it and get approval.

## Checklist

You MUST create a task for each of these items and complete them in order:

1. **Explore project context** — check files, docs, recent commits
2. **Offer the visual companion just-in-time** — NOT upfront. The first time a question would genuinely be clearer shown than described, offer it then (its own message); on approval its browser tab opens for you. If no visual question ever arises, never offer it. See the Visual Companion section below.
3. **Ask clarifying questions** — one at a time, understand purpose/constraints/success criteria
4. **Propose 2-3 approaches** — with trade-offs and your recommendation
5. **Present design** — in sections scaled to their complexity, get user approval after each section
6. **Write design doc** — save to `docs/superpowers/specs/YYYY-MM-DD-<topic>-design.md` and commit
7. **Spec self-review** — quick inline check for placeholders, contradictions, ambiguity, scope (see below)
8. **User reviews written spec** — ask user to review the spec file before proceeding
9. **Transition to implementation** — invoke writing-plans skill to create implementation plan

## Process Flow

```dot
digraph brainstorming {
    "Explore project context" [shape=box];
    "Ask clarifying questions" [shape=box];
    "Propose 2-3 approaches" [shape=box];
    "Present design sections" [shape=box];
    "User approves design?" [shape=diamond];
    "Write design doc" [shape=box];
    "Spec self-review\n(fix inline)" [shape=box];
    "User reviews spec?" [shape=diamond];
    "Invoke writing-plans skill" [shape=doublecircle];

    "Explore project context" -> "Ask clarifying questions";
    "Ask clarifying questions" -> "Propose 2-3 approaches";
    "Propose 2-3 approaches" -> "Present design sections";
    "Present design sections" -> "User approves design?";
    "User approves design?" -> "Present design sections" [label="no, revise"];
    "User approves design?" -> "Write design doc" [label="yes"];
    "Write design doc" -> "Spec self-review\n(fix inline)";
    "Spec self-review\n(fix inline)" -> "User reviews spec?";
    "User reviews spec?" -> "Write design doc" [label="changes requested"];
    "User reviews spec?" -> "Invoke writing-plans skill" [label="approved"];
}
```

**The terminal state is invoking writing-plans.** Do NOT invoke frontend-design, mcp-builder, or any other implementation skill. The ONLY skill you invoke after brainstorming is writing-plans.

## The Process

**Understanding the idea:**

- Check out the current project state first (files, docs, recent commits)
- Before asking detailed questions, assess scope: if the request describes multiple independent subsystems (e.g., "build a platform with chat, file storage, billing, and analytics"), flag this immediately. Don't spend questions refining details of a project that needs to be decomposed first.
- If the project is too large for a single spec, help the user decompose into sub-projects: what are the independent pieces, how do they relate, what order should they be built? Then brainstorm the first sub-project through the normal design flow. Each sub-project gets its own spec → plan → implementation cycle.
- For appropriately-scoped projects, ask questions one at a time to refine the idea
- Prefer multiple choice questions when possible, but open-ended is fine too
- Only one question per message - if a topic needs more exploration, break it into multiple questions
- Focus on understanding: purpose, constraints, success criteria

**Exploring approaches:**

- Propose 2-3 different approaches with trade-offs
- Present options conversationally with your recommendation and reasoning
- Lead with your recommended option and explain why

**Presenting the design:**

- Once you believe you understand what you're building, present the design
- Scale each section to its complexity: a few sentences if straightforward, up to 200-300 words if nuanced
- Ask after each section whether it looks right so far
- Cover: architecture, components, data flow, error handling, testing
- Be ready to go back and clarify if something doesn't make sense

**Design for isolation and clarity:**

- Break the system into smaller units that each have one clear purpose, communicate through well-defined interfaces, and can be understood and tested independently
- For each unit, you should be able to answer: what does it do, how do you use it, and what does it depend on?
- Can someone understand what a unit does without reading its internals? Can you change the internals without breaking consumers? If not, the boundaries need work.
- Smaller, well-bounded units are also easier for you to work with - you reason better about code you can hold in context at once, and your edits are more reliable when files are focused. When a file grows large, that's often a signal that it's doing too much.

**Working in existing codebases:**

- Explore the current structure before proposing changes. Follow existing patterns.
- Where existing code has problems that affect the work (e.g., a file that's grown too large, unclear boundaries, tangled responsibilities), include targeted improvements as part of the design - the way a good developer improves code they're working in.
- Don't propose unrelated refactoring. Stay focused on what serves the current goal.

## After the Design

**Documentation:**

- Write the validated design (spec) to `docs/superpowers/specs/YYYY-MM-DD-<topic>-design.md`
  - (User preferences for spec location override this default)
- Use elements-of-style:writing-clearly-and-concisely skill if available
- Commit the design document to git

**Spec Self-Review:**
After writing the spec document, look at it with fresh eyes:

1. **Placeholder scan:** Any "TBD", "TODO", incomplete sections, or vague requirements? Fix them.
2. **Internal consistency:** Do any sections contradict each other? Does the architecture match the feature descriptions?
3. **Scope check:** Is this focused enough for a single implementation plan, or does it need decomposition?
4. **Ambiguity check:** Could any requirement be interpreted two different ways? If so, pick one and make it explicit.

Fix any issues inline. No need to re-review — just fix and move on.

**User Review Gate:**
After the spec review loop passes, ask the user to review the written spec before proceeding:

> "Spec written and committed to `<path>`. Please review it and let me know if you want to make any changes before we start writing out the implementation plan."

Wait for the user's response. If they request changes, make them and re-run the spec review loop. Only proceed once the user approves.

**Implementation:**

- Invoke the writing-plans skill to create a detailed implementation plan
- Do NOT invoke any other skill. writing-plans is the next step.

## Key Principles

- **One question at a time** - Don't overwhelm with multiple questions
- **Multiple choice preferred** - Easier to answer than open-ended when possible
- **YAGNI ruthlessly** - Remove unnecessary features from all designs
- **Explore alternatives** - Always propose 2-3 approaches before settling
- **Incremental validation** - Present design, get approval before moving on
- **Be flexible** - Go back and clarify when something doesn't make sense

## Visual Companion

A browser-based companion for showing mockups, diagrams, and visual options during brainstorming. Available as a tool — not a mode. Accepting the companion means it's available for questions that benefit from visual treatment; it does NOT mean every question goes through the browser.

**Offering the companion (just-in-time):** Do NOT offer it upfront. Wait until a question would genuinely be clearer shown than told — a real mockup / layout / diagram question, not merely a UI *topic*. The first time that happens, offer it then, as its own message:
> "This next part might be easier if I show you — I can put together mockups, diagrams, and comparisons in a browser tab as we go. It's still new and can be token-intensive. Want me to? I'll open it for you."

**This offer MUST be its own message.** Only the offer — no clarifying question, summary, or other content. Wait for the user's response. If they accept, start the server with `--open` so their browser opens to the first screen automatically. If they decline, continue text-only and don't offer again unless they raise it.

**Per-question decision:** Even after the user accepts, decide FOR EACH QUESTION whether to use the browser or the terminal. The test: **would the user understand this better by seeing it than reading it?**

- **Use the browser** for content that IS visual — mockups, wireframes, layout comparisons, architecture diagrams, side-by-side visual designs
- **Use the terminal** for content that is text — requirements questions, conceptual choices, tradeoff lists, A/B/C/D text options, scope decisions

A question about a UI topic is not automatically a visual question. "What does personality mean in this context?" is a conceptual question — use the terminal. "Which wizard layout works better?" is a visual question — use the browser.

If they agree to the companion, read the detailed guide before proceeding:
`skills/brainstorming/visual-companion.md`
