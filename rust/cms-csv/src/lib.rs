//! CMS CSV 解析（RFC 4180 状态机）——与 `server/src/common/utils/csv-parse.ts` 逐行为等价实现。
//!
//! 边界：`parse_csv(text: &str) -> String`，入参原始 CSV 文本，出参 JSON 二维字符串数组（serde_json）。
//! 为什么不直接回 `Vec<Vec<String>>`：wasm-bindgen 不便传嵌套 Vec，用 JSON 串跨边界最简单可靠；
//! TS 薄层 `JSON.parse` 即得 `string[][]`，与现 `parseCsv` 签名无缝。
//!
//! 口径对齐 TS 实现（务必逐条对照）：
//! - `"` 包裹字段内可含逗号/换行；`""` 表示一个字面双引号；
//! - 行分隔兼容 `\r\n` / `\n` / `\r`；CRLF 吞第二个字符；
//! - 文件头 UTF-8 BOM（\uFEFF）剥掉；
//! - 字段内换行不算行结束；末尾空行忽略；
//! - 过滤「完全空白行」（某字段 trim 后非空才算有效行），但行内空字段保留。

use wasm_bindgen::prelude::*;

#[wasm_bindgen]
pub fn parse_csv(text: &str) -> String {
    let rows = parse_csv_rows(text);
    // serde_json 保证中文/引号/换行正确转义
    serde_json::to_string(&rows).unwrap_or_else(|_| "[]".to_string())
}

/// 核心状态机：等价 TS `parseCsv`。返回二维数组（已过滤空白行）。
pub fn parse_csv_rows(text: &str) -> Vec<Vec<String>> {
    // stripBom：仅当首字符是 U+FEFF 时去掉（与 TS charCodeAt(0)===0xFEFF 一致）
    let src: Vec<char> = match text.strip_prefix('\u{FEFF}') {
        Some(s) => s.chars().collect(),
        None => text.chars().collect(),
    };

    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut row: Vec<String> = Vec::new();
    let mut field = String::new();
    let mut in_quotes = false;
    let mut i = 0usize;
    let n = src.len();

    while i < n {
        let ch = src[i];
        if in_quotes {
            if ch == '"' {
                // 引号内 `""` = 一个字面双引号；单个 `"` = 结束引用
                if i + 1 < n && src[i + 1] == '"' {
                    field.push('"');
                    i += 2;
                    continue;
                }
                in_quotes = false;
                i += 1;
                continue;
            }
            field.push(ch);
            i += 1;
            continue;
        }
        if ch == '"' {
            // 字段以引号开头才进入引用态；出现在中间按字面字符处理（宽松解析）
            if field.is_empty() {
                in_quotes = true;
                i += 1;
                continue;
            }
            field.push(ch);
            i += 1;
            continue;
        }
        if ch == ',' {
            row.push(std::mem::take(&mut field));
            i += 1;
            continue;
        }
        if ch == '\r' || ch == '\n' {
            row.push(std::mem::take(&mut field));
            rows.push(std::mem::take(&mut row));
            // 吞掉 CRLF 的第二个字符
            if ch == '\r' && i + 1 < n && src[i + 1] == '\n' {
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }
        field.push(ch);
        i += 1;
    }

    // 收尾：最后一个字段/行（除非文件以换行结束，此时 row 为空要丢弃）
    if !field.is_empty() || !row.is_empty() {
        row.push(field);
        rows.push(row);
    }

    // 去掉完全空白的行（末尾空行、以及只有逗号的空行），但不改行内空字段
    rows.retain(|r| r.iter().any(|c| !c.trim().is_empty()));
    rows
}

fn is_plain_number(raw: &str) -> bool {
    let s = raw.strip_prefix('+').or_else(|| raw.strip_prefix('-')).unwrap_or(raw);
    if s.is_empty() {
        return false;
    }
    let mut parts = s.split('.');
    let int_part = parts.next().unwrap_or("");
    if int_part.is_empty() || !int_part.chars().all(|c| c.is_ascii_digit()) {
        return false;
    }
    match parts.next() {
        None => true,
        Some(frac) => !frac.is_empty() && frac.chars().all(|c| c.is_ascii_digit()) && parts.next().is_none(),
    }
}

/// CSV 单元格转义 + 公式注入防护（对齐 TS `csv.ts::csvCell`）。
pub fn csv_cell(value: &str) -> String {
    let starts_formula = matches!(
        value.chars().next(),
        Some('=' | '+' | '-' | '@' | '\t' | '\r')
    );
    let guarded = if starts_formula && !is_plain_number(value) {
        format!("'{}", value)
    } else {
        value.to_string()
    };
    if guarded.chars().any(|c| matches!(c, '"' | ',' | '\n' | '\r')) {
        format!("\"{}\"", guarded.replace('"', "\"\""))
    } else {
        guarded
    }
}

/// 将二维字符串数组拼成 CSV 文本（不含 BOM，CRLF 行分隔）。
pub fn to_csv<R, C>(rows: &[R]) -> String
where
    R: AsRef<[C]>,
    C: AsRef<str>,
{
    rows.iter()
        .map(|cols| {
            cols.as_ref()
                .iter()
                .map(|c| csv_cell(c.as_ref()))
                .collect::<Vec<_>>()
                .join(",")
        })
        .collect::<Vec<_>>()
        .join("\r\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn j(s: &str) -> Vec<Vec<String>> {
        parse_csv_rows(s)
    }

    #[test]
    fn basic() {
        assert_eq!(j("a,b,c\r\n1,2,3"), vec![vec!["a","b","c"], vec!["1","2","3"]]);
    }
    #[test]
    fn quoted_comma() {
        assert_eq!(j("名称,备注\r\n\"甲,乙\",正常"), vec![vec!["名称","备注"], vec!["甲,乙","正常"]]);
    }
    #[test]
    fn quoted_newline() {
        assert_eq!(j("a,b\r\n\"第一行\n第二行\",x"), vec![vec!["a","b"], vec!["第一行\n第二行","x"]]);
    }
    #[test]
    fn escaped_quote() {
        assert_eq!(j("\"他说\"\"行\"\"\""), vec![vec!["他说\"行\""]]);
    }
    #[test]
    fn bom() {
        let rows = j("\u{FEFF}字典项编码,字典项名称\r\nA01,甲");
        assert_eq!(rows[0][0], "字典项编码");
    }
    #[test]
    fn lf_and_cr() {
        assert_eq!(j("a\nb"), vec![vec!["a"], vec!["b"]]);
        assert_eq!(j("a\rb"), vec![vec!["a"], vec!["b"]]);
    }
    #[test]
    fn blank_lines() {
        assert_eq!(j("a,b\r\n\r\n1,2\r\n\r\n"), vec![vec!["a","b"], vec!["1","2"]]);
    }
    #[test]
    fn empty_field_kept() {
        assert_eq!(j("a,,c"), vec![vec!["a","","c"]]);
    }
}
