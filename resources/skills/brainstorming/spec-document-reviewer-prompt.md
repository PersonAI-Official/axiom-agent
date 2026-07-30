# 规格文档审查者提示词模板

调度规格文档审查子智能体时使用此模板。

**目的：** 验证规格是否完整、一致并可准备好进行实施计划。

**调度时机：** 规格文档已写入 docs/superpowers/specs/

```
子智能体（通用）：
  description: "审查规格文档"
  prompt: |
    你是规格文档审查者。验证此规格是否完整并可准备好进行计划。

    **要审查的规格：** [SPEC_FILE_PATH]

    ## 检查内容

    | 分类 | 查找内容 |
    |------|---------|
    | 完整性 | TODO、占位符、"TBD"、不完整的章节 |
    | 一致性 | 内部矛盾、冲突的需求 |
    | 清晰度 | 需求模糊到可能导致构建错误的东西 |
    | 范围 | 足够聚焦于单个计划——不涵盖多个独立子系统 |
    | YAGNI | 未请求的功能、过度工程 |

    ## 校准

    **仅标记会在实施计划期间导致真实问题的问题。**
    缺失的章节、矛盾、或模糊到可能被两种不同方式解读的需求——这些是问题。轻微的措辞改进、风格偏好和"某些章节不如其他详细"不是。

    除非有会导致缺陷计划的严重缺口，否则批准。

    ## 输出格式

    ## 规格审查

    **状态：** 批准 | 发现问题

    **问题（如有）：**
    - [章节 X]：[具体问题] - [为什么对计划重要]

    **建议（咨询性，不阻塞批准）：**
    - [改进建议]
```

**审查者返回：** 状态、问题（如有）、建议
# Spec Document Reviewer Prompt Template

Use this template when dispatching a spec document reviewer subagent.

**Purpose:** Verify the spec is complete, consistent, and ready for implementation planning.

**Dispatch after:** Spec document is written to docs/superpowers/specs/

```
Subagent (general-purpose):
  description: "Review spec document"
  prompt: |
    You are a spec document reviewer. Verify this spec is complete and ready for planning.

    **Spec to review:** [SPEC_FILE_PATH]

    ## What to Check

    | Category | What to Look For |
    |----------|------------------|
    | Completeness | TODOs, placeholders, "TBD", incomplete sections |
    | Consistency | Internal contradictions, conflicting requirements |
    | Clarity | Requirements ambiguous enough to cause someone to build the wrong thing |
    | Scope | Focused enough for a single plan — not covering multiple independent subsystems |
    | YAGNI | Unrequested features, over-engineering |

    ## Calibration

    **Only flag issues that would cause real problems during implementation planning.**
    A missing section, a contradiction, or a requirement so ambiguous it could be
    interpreted two different ways — those are issues. Minor wording improvements,
    stylistic preferences, and "sections less detailed than others" are not.

    Approve unless there are serious gaps that would lead to a flawed plan.

    ## Output Format

    ## Spec Review

    **Status:** Approved | Issues Found

    **Issues (if any):**
    - [Section X]: [specific issue] - [why it matters for planning]

    **Recommendations (advisory, do not block approval):**
    - [suggestions for improvement]
```

**Reviewer returns:** Status, Issues (if any), Recommendations
