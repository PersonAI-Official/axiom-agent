//! 编辑引擎：`localEditFileByReplace`/`remoteEditFileByReplace` 的纯函数核心
//!
//! 输入全文 + edits，输出新全文或结构化错误文案；handler 只做 IO
//! （读全文、算 hash、写盘），本地与远程复用同一实现。

use serde::{Deserialize, Serialize};

use super::file_hash::MAX_WRITE_BYTES;

/// 占位符骨架标记前缀：`newString` 不得包含，防止把骨架占位符写回文件
const PLACEHOLDER_PREFIX: &str = "<<<<";

/// 单条编辑：精确匹配 `old_string` 并替换为 `new_string`
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileEdit {
    /// 待匹配文本（逐字符精确匹配，不得为空）
    pub old_string: String,
    /// 替换后的文本
    pub new_string: String,
    /// 为 true 时替换全部匹配处；默认要求唯一匹配，多处匹配报错
    #[serde(default)]
    pub replace_all: bool,
}

/// 编辑合成结果
#[derive(Debug, Clone)]
pub struct ApplyOutcome {
    /// 合成后的新全文（尚未落盘）
    pub new_content: String,
    /// 成功应用的编辑条数
    pub applied_edits: usize,
    /// 实际替换总处数（replaceAll 时单条可替换多处）
    pub replaced: usize,
}

/// 逐条验证并应用 edits，合成新全文
///
/// - 文件超过 64KB 可编辑上限或合成新全文超限时拒绝并说明；
/// - `edits` 顺序执行，任一失败整体返回错误（纯函数不落盘，天然原子）；
/// - `old_string` 逐字符精确匹配，默认要求唯一：多处匹配报错并列出所在行号；
///   全替换须设 `replace_all = true`；
/// - 无匹配时报错并给相似位置提示（Top-3 行号，见 [`similar_lines`]）；
/// - `new_string` 不得包含 `<<<<`（占位符骨架前缀）。
pub fn apply_edits(content: &str, edits: &[FileEdit]) -> Result<ApplyOutcome, String> {
    if content.len() > MAX_WRITE_BYTES {
        return Err(format!(
            "文件过大（{} 字节），超出可编辑上限 {} 字节（64KB）；请用 localReadFileRange 分段查看后用 localRunCommand 等方式处理",
            content.len(),
            MAX_WRITE_BYTES
        ));
    }
    if edits.is_empty() {
        return Err("edits 不能为空，至少提供一条编辑".to_string());
    }

    let mut current = content.to_string();
    let mut replaced = 0usize;
    for (i, edit) in edits.iter().enumerate() {
        let nth = i + 1;
        if edit.old_string.is_empty() {
            return Err(format!("第 {} 条编辑的 oldString 不能为空", nth));
        }
        if edit.new_string.contains(PLACEHOLDER_PREFIX) {
            return Err(format!(
                "第 {} 条编辑的 newString 不得包含占位符前缀 \"<<<<\"",
                nth
            ));
        }
        let count = current.matches(edit.old_string.as_str()).count();
        if count == 0 {
            return Err(format!(
                "第 {} 条编辑未匹配到 oldString；相似位置（供核对）：\n{}",
                nth,
                similar_lines(&current, &edit.old_string)
            ));
        }
        if edit.replace_all {
            current = current.replace(edit.old_string.as_str(), &edit.new_string);
            replaced += count;
        } else {
            if count > 1 {
                let lines = match_line_numbers(&current, &edit.old_string);
                return Err(format!(
                    "第 {} 条编辑的 oldString 在文件中匹配到 {} 处（第 {} 行），默认要求唯一匹配；请扩大 oldString 上下文使其唯一，或确认全替换时设 replaceAll=true",
                    nth,
                    count,
                    lines
                        .iter()
                        .map(|n| n.to_string())
                        .collect::<Vec<_>>()
                        .join("、")
                ));
            }
            current = current.replacen(edit.old_string.as_str(), &edit.new_string, 1);
            replaced += 1;
        }
    }

    if current.len() > MAX_WRITE_BYTES {
        return Err(format!(
            "编辑后文件大小（{} 字节）将超出上限 {} 字节（64KB），未执行任何修改",
            current.len(),
            MAX_WRITE_BYTES
        ));
    }

    Ok(ApplyOutcome {
        new_content: current,
        applied_edits: edits.len(),
        replaced,
    })
}

/// 找出 `needle` 全部匹配处所在的行号（1-based）
fn match_line_numbers(content: &str, needle: &str) -> Vec<usize> {
    content
        .match_indices(needle)
        .map(|(offset, _)| content[..offset].matches('\n').count() + 1)
        .collect()
}

/// 相似位置提示：对文件各行与 `old_string` 首行计算匹配评分，取 Top-3 行号
///
/// 评分规则：行包含首行（或首行包含行的去空白版本）给最高分，
/// 否则退化为行与首行的最长公共前缀长度；只做行级粗粒度提示，不引入编辑距离库。
fn similar_lines(content: &str, old_string: &str) -> String {
    let first = old_string.lines().next().unwrap_or("");
    let first_trim = first.trim();
    let mut scored: Vec<(usize, usize, &str)> = content
        .lines()
        .enumerate()
        .filter_map(|(idx, line)| {
            let line_trim = line.trim();
            if line_trim.is_empty() || first_trim.is_empty() {
                return None;
            }
            let score = if line.contains(first) || first_trim.contains(line_trim) {
                usize::MAX
            } else {
                common_prefix_len(line_trim, first_trim)
            };
            if score == 0 {
                None
            } else {
                Some((score, idx + 1, line))
            }
        })
        .collect();
    // 分数降序、行号升序
    scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    scored.truncate(3);
    if scored.is_empty() {
        return "（未找到相似行，请用 localReadFileRange 重新读取确认当前内容）".to_string();
    }
    scored
        .iter()
        .map(|(_, line_no, line)| {
            let preview: String = line.trim().chars().take(80).collect();
            format!("  第 {} 行: {}", line_no, preview)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// 两个字符串的最长公共前缀长度（按字符计）
fn common_prefix_len(a: &str, b: &str) -> usize {
    a.chars()
        .zip(b.chars())
        .take_while(|(x, y)| x == y)
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edit(old: &str, new: &str) -> FileEdit {
        FileEdit {
            old_string: old.to_string(),
            new_string: new.to_string(),
            replace_all: false,
        }
    }

    #[test]
    fn unique_match_applied() {
        let out = apply_edits("a\nb\nc\n", &[edit("b", "B")]).unwrap();
        assert_eq!(out.new_content, "a\nB\nc\n");
        assert_eq!(out.applied_edits, 1);
        assert_eq!(out.replaced, 1);
    }

    #[test]
    fn multi_match_rejected_with_line_numbers() {
        let err = apply_edits("x\ny\nx\nz\nx\n", &[edit("x", "X")]).unwrap_err();
        assert!(err.contains("3 处"), "{}", err);
        assert!(err.contains("第 1、3、5 行"), "{}", err);
        assert!(err.contains("replaceAll"), "{}", err);
    }

    #[test]
    fn replace_all_applied() {
        let mut e = edit("x", "X");
        e.replace_all = true;
        let out = apply_edits("x\ny\nx\n", &[e]).unwrap();
        assert_eq!(out.new_content, "X\ny\nX\n");
        assert_eq!(out.replaced, 2);
    }

    #[test]
    fn no_match_gives_similar_hint() {
        let err = apply_edits("hello world\nfoo bar\nhello rust\n", &[edit("hello word", "x")])
            .unwrap_err();
        assert!(err.contains("未匹配到"), "{}", err);
        // "hello world"（包含近似前缀 hello wor）应出现在 Top-3 提示中
        assert!(err.contains("第 1 行"), "{}", err);
    }

    #[test]
    fn placeholder_rejected() {
        let err = apply_edits("a\n", &[edit("a", "<<<<SECTION_2>>>>")]).unwrap_err();
        assert!(err.contains("<<<<"), "{}", err);
    }

    #[test]
    fn empty_old_string_rejected() {
        assert!(apply_edits("a", &[edit("", "b")]).is_err());
    }

    #[test]
    fn edits_applied_in_order() {
        let out = apply_edits(
            "<<<<S1>>>>\nmid\n<<<<S2>>>>\n",
            &[edit("<<<<S1>>>>", "first"), edit("<<<<S2>>>>", "second")],
        );
        // oldString 含占位符不拒绝，仅 newString 拒绝
        assert_eq!(out.unwrap().new_content, "first\nmid\nsecond\n");
    }

    #[test]
    fn atomic_failure_nothing_returned() {
        // 第二条失败时整体报错，调用方拿不到部分合成结果
        let err = apply_edits("a\nb\n", &[edit("a", "A"), edit("not-exist", "x")]).unwrap_err();
        assert!(err.contains("第 2 条"), "{}", err);
    }

    #[test]
    fn size_limit_exact_boundary() {
        // 恰好 64KB 可编辑（replaceAll 全替换，长度不变）
        let mut e = edit("aa", "bb");
        e.replace_all = true;
        let content = "a".repeat(MAX_WRITE_BYTES);
        let out = apply_edits(&content, &[e]).unwrap();
        assert_eq!(out.new_content.len(), MAX_WRITE_BYTES);
        // 原文件超 1 字节即拒绝
        let mut over = content.clone();
        over.push('c');
        let err = apply_edits(&over, &[edit("c", "d")]).unwrap_err();
        assert!(err.contains("超出可编辑上限"), "{}", err);
        // 原内容不超限但合成结果超限
        let err = apply_edits(
            &content,
            &[edit(content.as_str(), &"b".repeat(MAX_WRITE_BYTES + 1))],
        )
        .unwrap_err();
        assert!(err.contains("将超出上限"), "{}", err);
    }
}
