//! 轻量级纯 Rust PKZIP + OOXML (.xlsx / .docx) + CSV + 简易 PDF 读写器。
//!
//! - 写出采用 Stored 模式（method 0）+ CRC32（`crc` crate），零 C 依赖且 100% 兼容 Excel / Word / LibreOffice；
//! - 读入同时支持 Stored（method 0）与 Deflate（method 8，经 `flate2` 解压），支持 Central Directory 解析；
//! - 同时提供 Batch 1/3 通用导入导出（`write_xlsx` / `read_xlsx_or_csv`）与 Batch 5 AI 表单扫描/原位回填/行级填充/分析工作簿/Word 抽取能力。

use crc::{Crc, CRC_32_ISO_HDLC};
use flate2::read::DeflateDecoder;
use std::collections::{HashMap, HashSet};
use std::io::Read;

const CRC32: Crc<u32> = Crc::<u32>::new(&CRC_32_ISO_HDLC);

#[derive(Debug, Clone)]
pub struct ZipEntryInput {
    pub path: String,
    pub data: Vec<u8>,
}

fn put_u16(buf: &mut Vec<u8>, v: u16) {
    buf.extend_from_slice(&v.to_le_bytes());
}

fn put_u32(buf: &mut Vec<u8>, v: u32) {
    buf.extend_from_slice(&v.to_le_bytes());
}

fn get_u16(b: &[u8], off: usize) -> Result<u16, String> {
    let slice = b.get(off..off + 2).ok_or_else(|| "ZIP 数据截断(u16)".to_string())?;
    Ok(u16::from_le_bytes([slice[0], slice[1]]))
}

fn get_u32(b: &[u8], off: usize) -> Result<u32, String> {
    let slice = b.get(off..off + 4).ok_or_else(|| "ZIP 数据截断(u32)".to_string())?;
    Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

pub fn write_zip_bytes(entries: &[ZipEntryInput]) -> Result<Vec<u8>, String> {
    if entries.len() > u16::MAX as usize {
        return Err("ZIP 条目数量超限".into());
    }
    let mut out = Vec::new();
    struct CentralDirRec {
        path: Vec<u8>,
        crc: u32,
        size: u32,
        local_offset: u32,
    }
    let mut cd_records = Vec::with_capacity(entries.len());

    for entry in entries {
        let path_bytes = entry.path.replace('\\', "/").into_bytes();
        if path_bytes.len() > u16::MAX as usize {
            return Err("ZIP 文件名过长".into());
        }
        let size = u32::try_from(entry.data.len()).map_err(|_| "ZIP 单文件超出 4GB".to_string())?;
        let local_offset = u32::try_from(out.len()).map_err(|_| "ZIP 偏移超出 4GB".to_string())?;
        let crc = CRC32.checksum(&entry.data);

        // Local file header (PK\x03\x04)
        put_u32(&mut out, 0x0403_4b50);
        put_u16(&mut out, 20); // version needed
        put_u16(&mut out, 0x0800); // UTF-8 flag
        put_u16(&mut out, 0); // compression = stored
        put_u16(&mut out, 0); // mod time
        put_u16(&mut out, 0x5421); // mod date
        put_u32(&mut out, crc);
        put_u32(&mut out, size);
        put_u32(&mut out, size);
        put_u16(&mut out, path_bytes.len() as u16);
        put_u16(&mut out, 0); // extra len
        out.extend_from_slice(&path_bytes);
        out.extend_from_slice(&entry.data);

        cd_records.push(CentralDirRec {
            path: path_bytes,
            crc,
            size,
            local_offset,
        });
    }

    let cd_offset = u32::try_from(out.len()).map_err(|_| "ZIP 中央目录偏移超限".to_string())?;
    for rec in &cd_records {
        put_u32(&mut out, 0x0201_4b50);
        put_u16(&mut out, 20);
        put_u16(&mut out, 20);
        put_u16(&mut out, 0x0800);
        put_u16(&mut out, 0);
        put_u16(&mut out, 0);
        put_u16(&mut out, 0x5421);
        put_u32(&mut out, rec.crc);
        put_u32(&mut out, rec.size);
        put_u32(&mut out, rec.size);
        put_u16(&mut out, rec.path.len() as u16);
        put_u16(&mut out, 0);
        put_u16(&mut out, 0);
        put_u16(&mut out, 0);
        put_u16(&mut out, 0);
        put_u32(&mut out, 0);
        put_u32(&mut out, rec.local_offset);
        out.extend_from_slice(&rec.path);
    }
    let cd_size = u32::try_from(out.len() - (cd_offset as usize))
        .map_err(|_| "ZIP 中央目录大小超限".to_string())?;

    // End of central directory (PK\x05\x06)
    put_u32(&mut out, 0x0605_4b50);
    put_u16(&mut out, 0);
    put_u16(&mut out, 0);
    put_u16(&mut out, cd_records.len() as u16);
    put_u16(&mut out, cd_records.len() as u16);
    put_u32(&mut out, cd_size);
    put_u32(&mut out, cd_offset);
    put_u16(&mut out, 0);

    Ok(out)
}

pub fn read_zip_entries(bytes: &[u8]) -> Result<Vec<(String, Vec<u8>)>, String> {
    if bytes.len() < 22 {
        return Err("不是合法的 ZIP 压缩包".into());
    }
    // Locate EOCD PK\x05\x06 from end (comment up to 65535 bytes)
    let search_start = bytes.len().saturating_sub(22 + 65535);
    let mut eocd_pos = None;
    let mut pos = bytes.len() - 22;
    loop {
        if bytes.get(pos..pos + 4) == Some(&[0x50, 0x4b, 0x05, 0x06]) {
            let comment_len = get_u16(bytes, pos + 20)? as usize;
            if pos + 22 + comment_len == bytes.len() {
                eocd_pos = Some(pos);
                break;
            }
        }
        if pos <= search_start {
            break;
        }
        pos -= 1;
    }

    let Some(eocd) = eocd_pos else {
        return Err("未找到 ZIP 目录尾记录（文件可能已损坏或非 ZIP 格式）".into());
    };
    let total_entries = get_u16(bytes, eocd + 10)? as usize;
    let cd_size = get_u32(bytes, eocd + 12)? as usize;
    let cd_offset = get_u32(bytes, eocd + 16)? as usize;
    if cd_offset.saturating_add(cd_size) > bytes.len() {
        return Err("ZIP 中央目录越界".into());
    }

    const MAX_ZIP_ENTRIES: usize = 2048;
    const MAX_ZIP_ENTRY_BYTES: usize = 32 * 1024 * 1024;
    const MAX_ZIP_TOTAL_BYTES: usize = 128 * 1024 * 1024;

    if total_entries > MAX_ZIP_ENTRIES {
        return Err(format!("ZIP 条目数过多 ({} > {})", total_entries, MAX_ZIP_ENTRIES));
    }

    let mut total_uncompressed: usize = 0;
    let mut out = Vec::with_capacity(total_entries);
    let mut cur = cd_offset;
    for _ in 0..total_entries {
        if bytes.get(cur..cur + 4) != Some(&[0x50, 0x4b, 0x01, 0x02]) {
            return Err("ZIP 中央目录记录签名无效".into());
        }
        let method = get_u16(bytes, cur + 10)?;
        let comp_size = get_u32(bytes, cur + 20)? as usize;
        let _uncomp_size = get_u32(bytes, cur + 24)? as usize;
        let name_len = get_u16(bytes, cur + 28)? as usize;
        let extra_len = get_u16(bytes, cur + 30)? as usize;
        let comment_len = get_u16(bytes, cur + 32)? as usize;
        let local_offset = get_u32(bytes, cur + 42)? as usize;
        let name_start = cur + 46;
        let name_end = name_start + name_len;
        let name = String::from_utf8_lossy(
            bytes.get(name_start..name_end).ok_or_else(|| "ZIP 文件名越界".to_string())?,
        )
        .to_string();
        cur = name_end + extra_len + comment_len;

        if name.ends_with('/') {
            continue;
        }
        if bytes.get(local_offset..local_offset + 4) != Some(&[0x50, 0x4b, 0x03, 0x04]) {
            return Err(format!("ZIP 本地文件头无效: {}", name));
        }
        let lh_name_len = get_u16(bytes, local_offset + 26)? as usize;
        let lh_extra_len = get_u16(bytes, local_offset + 28)? as usize;
        let data_start = local_offset + 30 + lh_name_len + lh_extra_len;
        let data_end = data_start + comp_size;
        let raw = bytes
            .get(data_start..data_end)
            .ok_or_else(|| format!("ZIP 数据区越界: {}", name))?;

        let decoded = match method {
            0 => {
                if raw.len() > MAX_ZIP_ENTRY_BYTES {
                    return Err(format!("ZIP 条目 {} 超过单文件解压上限", name));
                }
                raw.to_vec()
            }
            8 => {
                let mut decoder = DeflateDecoder::new(raw).take((MAX_ZIP_ENTRY_BYTES + 1) as u64);
                let mut buf = Vec::new();
                decoder
                    .read_to_end(&mut buf)
                    .map_err(|e| format!("Deflate 解压 {} 失败: {}", name, e))?;
                if buf.len() > MAX_ZIP_ENTRY_BYTES {
                    return Err(format!("ZIP 条目 {} 超过单文件解压上限 ({} bytes)", name, MAX_ZIP_ENTRY_BYTES));
                }
                buf
            }
            other => return Err(format!("不支持的 ZIP 压缩方式 {}: {}", other, name)),
        };
        total_uncompressed = total_uncompressed
            .checked_add(decoded.len())
            .filter(|&sum| sum <= MAX_ZIP_TOTAL_BYTES)
            .ok_or_else(|| format!("ZIP 总解压体积超过上限 ({} bytes)", MAX_ZIP_TOTAL_BYTES))?;
        out.push((name, decoded));
    }

    Ok(out)
}

pub fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c if c < ' ' && c != '\t' && c != '\n' && c != '\r' => {}
            c => out.push(c),
        }
    }
    out
}

pub fn xml_unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'&' {
            if let Some(semi) = s[i..].find(';') {
                let ent = &s[i + 1..i + semi];
                let replaced = match ent {
                    "amp" => Some('&'),
                    "lt" => Some('<'),
                    "gt" => Some('>'),
                    "quot" => Some('"'),
                    "apos" => Some('\''),
                    _ if ent.starts_with("#x") || ent.starts_with("#X") => {
                        u32::from_str_radix(&ent[2..], 16).ok().and_then(char::from_u32)
                    }
                    _ if ent.starts_with('#') => {
                        ent[1..].parse::<u32>().ok().and_then(char::from_u32)
                    }
                    _ => None,
                };
                if let Some(ch) = replaced {
                    out.push(ch);
                    i += semi + 1;
                    continue;
                }
            }
        }
        let ch = s[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

pub fn col_letter(mut col_1based: usize) -> String {
    let mut s = String::new();
    while col_1based > 0 {
        let m = (col_1based - 1) % 26;
        s.insert(0, (b'A' + m as u8) as char);
        col_1based = (col_1based - 1) / 26;
    }
    s
}

fn col_letters(col_0based: usize) -> String {
    col_letter(col_0based + 1)
}

const MAX_XLSX_COLS: usize = 16_384;

fn parse_col_ref(r: &str) -> Option<usize> {
    let mut idx = 0usize;
    let mut has = false;
    for b in r.bytes() {
        if b.is_ascii_alphabetic() {
            has = true;
            let v = (b.to_ascii_uppercase() - b'A') as usize + 1;
            idx = idx.checked_mul(26)?.checked_add(v)?;
            if idx > MAX_XLSX_COLS {
                return None;
            }
        } else {
            break;
        }
    }
    if has && idx > 0 {
        Some(idx - 1)
    } else {
        None
    }
}

pub fn parse_cell_ref(cell_ref: &str) -> Option<(usize, usize)> {
    let s = cell_ref.trim().to_ascii_uppercase();
    let split = s.find(|c: char| c.is_ascii_digit())?;
    let (col_part, row_part) = s.split_at(split);
    if col_part.is_empty() || row_part.is_empty() {
        return None;
    }
    let mut col = 0usize;
    for b in col_part.bytes() {
        if !b.is_ascii_uppercase() {
            return None;
        }
        col = col.checked_mul(26)?.checked_add((b - b'A') as usize + 1)?;
        if col > MAX_XLSX_COLS {
            return None;
        }
    }
    const MAX_XLSX_ROWS: usize = 1_048_576;
    let row = row_part.parse::<usize>().ok()?;
    if row == 0 || row > MAX_XLSX_ROWS || col == 0 {
        return None;
    }
    Some((row, col))
}

pub fn sanitize_sheet_name(raw: &str, used: &mut HashSet<String>) -> String {
    let mut base: String = raw
        .chars()
        .map(|c| match c {
            '[' | ']' | ':' | '*' | '?' | '/' | '\\' => '_',
            _ => c,
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if base.is_empty() {
        base = "Sheet".to_string();
    }
    base = base.chars().take(31).collect();
    let mut name = base.clone();
    let mut idx = 2usize;
    while used.contains(&name) {
        let suffix = format!(" ({})", idx);
        let max_chars = 31usize.saturating_sub(suffix.chars().count());
        let prefix: String = base.chars().take(max_chars).collect();
        name = format!("{}{}", prefix, suffix);
        idx += 1;
    }
    used.insert(name.clone());
    name
}

#[derive(Debug, Clone)]
pub enum XlsxValue {
    Text(String),
    Number(f64),
    Bool(bool),
}

pub struct AnalyticsSheetInput {
    pub name: String,
    pub columns: Vec<String>,
    pub rows: Vec<Vec<XlsxValue>>,
    pub note: Option<String>,
}

fn sanitize_spreadsheet_cell_text(s: &str) -> String {
    if s.starts_with('=') || s.starts_with('+') || s.starts_with('-') || s.starts_with('@') {
        format!("'{}", s)
    } else {
        s.to_string()
    }
}

fn build_sheet_xml_with_note(
    columns: &[String],
    rows: &[Vec<XlsxValue>],
    note: Option<&str>,
) -> String {
    let mut xml = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>"#,
    );
    let mut row_num = 1usize;
    if let Some(n) = note.filter(|s| !s.trim().is_empty()) {
        xml.push_str(&format!(
            r#"<row r="{}"><c r="A{}" t="inlineStr"><is><t>{}</t></is></c></row>"#,
            row_num,
            row_num,
            xml_escape(n)
        ));
        row_num += 1;
    }

    if !columns.is_empty() {
        xml.push_str(&format!(r#"<row r="{}">"#, row_num));
        for (ci, col) in columns.iter().enumerate() {
            let cref = format!("{}{}", col_letter(ci + 1), row_num);
            xml.push_str(&format!(
                r#"<c r="{}" t="inlineStr"><is><t>{}</t></is></c>"#,
                cref,
                xml_escape(col)
            ));
        }
        xml.push_str("</row>");
        row_num += 1;
    }

    for row in rows {
        xml.push_str(&format!(r#"<row r="{}">"#, row_num));
        for (ci, cell) in row.iter().enumerate() {
            let cref = format!("{}{}", col_letter(ci + 1), row_num);
            match cell {
                XlsxValue::Number(n) if n.is_finite() => {
                    xml.push_str(&format!(r#"<c r="{}"><v>{}</v></c>"#, cref, n));
                }
                XlsxValue::Bool(b) => {
                    xml.push_str(&format!(
                        r#"<c r="{}" t="b"><v>{}</v></c>"#,
                        cref,
                        if *b { 1 } else { 0 }
                    ));
                }
                XlsxValue::Text(s) => {
                    let safe = sanitize_spreadsheet_cell_text(s);
                    xml.push_str(&format!(
                        r#"<c r="{}" t="inlineStr"><is><t>{}</t></is></c>"#,
                        cref,
                        xml_escape(&safe)
                    ));
                }
                _ => {
                    xml.push_str(&format!(r#"<c r="{}" t="inlineStr"><is><t></t></is></c>"#, cref));
                }
            }
        }
        xml.push_str("</row>");
        row_num += 1;
    }
    xml.push_str("</sheetData></worksheet>");
    xml
}

pub fn write_xlsx_analytics(sheets: &[AnalyticsSheetInput]) -> Result<Vec<u8>, String> {
    if sheets.is_empty() {
        return Err("至少需要一个工作表".into());
    }
    let mut used = HashSet::new();
    let mut entries = Vec::new();
    let mut ct_overrides = String::new();
    let mut wb_sheets = String::new();
    let mut wb_rels = String::new();

    for (idx, sheet) in sheets.iter().enumerate() {
        let sid = idx + 1;
        let name = sanitize_sheet_name(&sheet.name, &mut used);
        let sheet_path = format!("xl/worksheets/sheet{}.xml", sid);
        let xml = build_sheet_xml_with_note(&sheet.columns, &sheet.rows, sheet.note.as_deref());
        entries.push(ZipEntryInput {
            path: sheet_path,
            data: xml.into_bytes(),
        });
        ct_overrides.push_str(&format!(
            r#"<Override PartName="/xl/worksheets/sheet{}.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>"#,
            sid
        ));
        wb_sheets.push_str(&format!(
            r#"<sheet name="{}" sheetId="{}" r:id="rId{}"/>"#,
            xml_escape(&name),
            sid,
            sid
        ));
        wb_rels.push_str(&format!(
            r#"<Relationship Id="rId{}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet{}.xml"/>"#,
            sid, sid
        ));
    }

    let content_types = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
<Default Extension="xml" ContentType="application/xml"/>
<Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>
{}</Types>"#,
        ct_overrides
    );
    let root_rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/>
</Relationships>"#;
    let workbook = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
<sheets>{}</sheets>
</workbook>"#,
        wb_sheets
    );
    let workbook_rels = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{}</Relationships>"#,
        wb_rels
    );

    entries.push(ZipEntryInput {
        path: "[Content_Types].xml".into(),
        data: content_types.into_bytes(),
    });
    entries.push(ZipEntryInput {
        path: "_rels/.rels".into(),
        data: root_rels.as_bytes().to_vec(),
    });
    entries.push(ZipEntryInput {
        path: "xl/workbook.xml".into(),
        data: workbook.into_bytes(),
    });
    entries.push(ZipEntryInput {
        path: "xl/_rels/workbook.xml.rels".into(),
        data: workbook_rels.into_bytes(),
    });

    write_zip_bytes(&entries)
}

fn build_worksheet_xml(headers: &[&str], rows: &[Vec<String>]) -> Vec<u8> {
    let mut xml = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>");
    xml.push_str("<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><sheetData>");

    let mut append_row = |row_idx: usize, cells: &[String]| {
        xml.push_str(&format!("<row r=\"{}\">", row_idx));
        for (c_idx, val) in cells.iter().enumerate() {
            let cell_ref = format!("{}{}", col_letters(c_idx), row_idx);
            xml.push_str(&format!(
                "<c r=\"{}\" t=\"inlineStr\"><is><t xml:space=\"preserve\">{}</t></is></c>",
                cell_ref,
                xml_escape(&sanitize_spreadsheet_cell_text(val))
            ));
        }
        xml.push_str("</row>");
    };

    if !headers.is_empty() {
        let hdr_strings: Vec<String> = headers.iter().map(|h| h.to_string()).collect();
        append_row(1, &hdr_strings);
    }
    let start_row = if headers.is_empty() { 1 } else { 2 };
    for (i, row) in rows.iter().enumerate() {
        append_row(start_row + i, row);
    }

    xml.push_str("</sheetData></worksheet>");
    xml.into_bytes()
}

pub fn write_xlsx_multi(sheets: &[(&str, Vec<&str>, Vec<Vec<String>>)]) -> Result<Vec<u8>, String> {
    if sheets.is_empty() {
        return Err("至少需要一个工作表".into());
    }
    let mut used = HashSet::new();
    let mut entries = Vec::new();

    let mut ct = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>");
    ct.push_str("<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">");
    ct.push_str("<Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>");
    ct.push_str("<Default Extension=\"xml\" ContentType=\"application/xml\"/>");
    ct.push_str("<Override PartName=\"/xl/workbook.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml\"/>");
    for i in 0..sheets.len() {
        ct.push_str(&format!(
            "<Override PartName=\"/xl/worksheets/sheet{}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/>",
            i + 1
        ));
    }
    ct.push_str("</Types>");
    entries.push(ZipEntryInput {
        path: "[Content_Types].xml".into(),
        data: ct.into_bytes(),
    });

    let root_rels = concat!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>",
        "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">",
        "<Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"xl/workbook.xml\"/>",
        "</Relationships>"
    );
    entries.push(ZipEntryInput {
        path: "_rels/.rels".into(),
        data: root_rels.as_bytes().to_vec(),
    });

    let mut wb = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>");
    wb.push_str("<workbook xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"><sheets>");
    let mut wb_rels = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>");
    wb_rels.push_str("<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">");

    for (i, (name, headers, rows)) in sheets.iter().enumerate() {
        let s_name = sanitize_sheet_name(name, &mut used);
        let rid = format!("rId{}", i + 1);
        wb.push_str(&format!(
            "<sheet name=\"{}\" sheetId=\"{}\" r:id=\"{}\"/>",
            xml_escape(&s_name),
            i + 1,
            rid
        ));
        wb_rels.push_str(&format!(
            "<Relationship Id=\"{}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet{}.xml\"/>",
            rid,
            i + 1
        ));
        entries.push(ZipEntryInput {
            path: format!("xl/worksheets/sheet{}.xml", i + 1),
            data: build_worksheet_xml(headers, rows),
        });
    }
    wb.push_str("</sheets></workbook>");
    wb_rels.push_str("</Relationships>");

    entries.push(ZipEntryInput {
        path: "xl/workbook.xml".into(),
        data: wb.into_bytes(),
    });
    entries.push(ZipEntryInput {
        path: "xl/_rels/workbook.xml.rels".into(),
        data: wb_rels.into_bytes(),
    });

    write_zip_bytes(&entries)
}

pub fn write_xlsx(sheet_name: &str, headers: &[&str], rows: &[Vec<String>]) -> Result<Vec<u8>, String> {
    write_xlsx_multi(&[(sheet_name, headers.to_vec(), rows.to_vec())])
}

#[derive(Debug, Clone)]
pub struct XlsxCell {
    pub sheet: String,
    pub row: usize,
    pub col: usize,
    pub cell_ref: String,
    pub text: String,
    pub is_formula: bool,
    pub is_merged_slave: bool,
}

fn extract_attr(attrs: &str, name: &str) -> Option<String> {
    for quote in ['"', '\''] {
        let pat = format!("{}={}", name, quote);
        if let Some(idx) = attrs.find(&pat) {
            let start = idx + pat.len();
            if let Some(end) = attrs[start..].find(quote) {
                return Some(xml_unescape(&attrs[start..start + end]));
            }
        }
    }
    None
}

fn extract_tag_inner_texts(xml: &str, tag: &str) -> Vec<String> {
    let mut out = Vec::new();
    let open_prefix = format!("<{}", tag);
    let close_tag = format!("</{}>", tag);
    let mut pos = 0usize;
    while let Some(idx) = xml[pos..].find(&open_prefix) {
        let abs = pos + idx;
        let after = abs + open_prefix.len();
        let next_char = xml.as_bytes().get(after).copied();
        if !matches!(next_char, Some(b'>') | Some(b' ') | Some(b'\t') | Some(b'\r') | Some(b'\n')) {
            pos = after;
            continue;
        }
        let Some(gt) = xml[after..].find('>') else { break };
        if xml[after..after + gt].ends_with('/') {
            pos = after + gt + 1;
            continue;
        }
        let inner_start = after + gt + 1;
        let Some(close_rel) = xml[inner_start..].find(&close_tag) else { break };
        out.push(xml[inner_start..inner_start + close_rel].to_string());
        pos = inner_start + close_rel + close_tag.len();
    }
    out
}

fn extract_tag_texts_joined(body: &str, tag: &str) -> String {
    extract_tag_inner_texts(body, tag)
        .into_iter()
        .map(|t| xml_unescape(&t))
        .collect::<String>()
}

fn parse_shared_strings(xml: &str) -> Vec<String> {
    extract_tag_inner_texts(xml, "si")
        .into_iter()
        .map(|si| extract_tag_texts_joined(&si, "t"))
        .collect()
}

fn parse_workbook_sheets(wb_xml: &str, rels_xml: Option<&str>) -> Vec<(String, String)> {
    let mut rid_to_target: HashMap<String, String> = HashMap::new();
    if let Some(rels) = rels_xml {
        let mut pos = 0;
        while let Some(idx) = rels[pos..].find("<Relationship") {
            let abs = pos + idx;
            let Some(end) = rels[abs..].find('>') else { break };
            let tag = &rels[abs..abs + end + 1];
            if let (Some(id), Some(target)) = (extract_attr(tag, "Id"), extract_attr(tag, "Target")) {
                let normalized = target.trim().replace('\\', "/");
                let mut norm = normalized.as_str();
                loop {
                    if let Some(rest) = norm.strip_prefix('/') {
                        norm = rest;
                    } else if let Some(rest) = norm.strip_prefix("./") {
                        norm = rest;
                    } else if let Some(rest) = norm.strip_prefix("../") {
                        norm = rest;
                    } else {
                        break;
                    }
                }
                let full = if norm.to_ascii_lowercase().starts_with("xl/") {
                    norm.to_string()
                } else {
                    format!("xl/{}", norm)
                };
                rid_to_target.insert(id, full);
            }
            pos = abs + end + 1;
        }
    }

    let mut out = Vec::new();
    let mut pos = 0;
    let mut seq = 1usize;
    while let Some(idx) = wb_xml[pos..].find("<sheet ") {
        let abs = pos + idx;
        let Some(end) = wb_xml[abs..].find('>') else { break };
        let tag = &wb_xml[abs..abs + end + 1];
        if let Some(name) = extract_attr(tag, "name") {
            let rid = extract_attr(tag, "r:id").or_else(|| extract_attr(tag, "id"));
            let path = rid
                .and_then(|r| rid_to_target.get(&r).cloned())
                .unwrap_or_else(|| format!("xl/worksheets/sheet{}.xml", seq));
            out.push((name, path));
            seq += 1;
        }
        pos = abs + end + 1;
    }
    out
}

fn parse_merged_slave_ranges(sheet_xml: &str) -> Vec<(usize, usize, usize, usize)> {
    let mut ranges = Vec::new();
    let mut pos = 0;
    while let Some(idx) = sheet_xml[pos..].find("<mergeCell ") {
        let abs = pos + idx;
        let Some(end) = sheet_xml[abs..].find('>') else { break };
        let tag = &sheet_xml[abs..abs + end + 1];
        if let Some(r) = extract_attr(tag, "ref") {
            if let Some((a, b)) = r.split_once(':') {
                if let (Some((r1, c1)), Some((r2, c2))) = (parse_cell_ref(a), parse_cell_ref(b)) {
                    if r2 >= r1 && c2 >= c1 {
                        ranges.push((r1, c1, r2, c2));
                    }
                }
            }
        }
        pos = abs + end + 1;
    }
    ranges
}

fn is_merged_slave_pos(ranges: &[(usize, usize, usize, usize)], row: usize, col: usize) -> bool {
    ranges
        .iter()
        .any(|&(r1, c1, r2, c2)| row >= r1 && row <= r2 && col >= c1 && col <= c2 && (row != r1 || col != c1))
}

fn parse_sheet_cells(sheet_name: &str, sheet_xml: &str, shared: &[String]) -> Vec<XlsxCell> {
    let merged_ranges = parse_merged_slave_ranges(sheet_xml);
    let mut out = Vec::new();
    let mut pos = 0usize;
    let mut current_row = 0usize;

    while let Some(rel) = sheet_xml[pos..].find('<') {
        let abs = pos + rel;
        let rest = &sheet_xml[abs..];
        if rest.starts_with("<row ") || rest.starts_with("<row>") {
            if let Some(gt) = rest.find('>') {
                if let Some(r_str) = extract_attr(&rest[..gt + 1], "r") {
                    if let Ok(r) = r_str.parse::<usize>() {
                        current_row = r;
                    }
                } else {
                    current_row += 1;
                }
                pos = abs + gt + 1;
                continue;
            }
        }
        if rest.starts_with("<c ") || rest.starts_with("<c>") {
            let Some(gt) = rest.find('>') else { break };
            let open_tag = &rest[..gt + 1];
            let cell_ref_attr = extract_attr(open_tag, "r");
            let cell_type = extract_attr(open_tag, "t").unwrap_or_default();
            let self_closing = open_tag.ends_with("/>");

            let (inner, next_pos) = if self_closing {
                ("", abs + gt + 1)
            } else if let Some(close_rel) = rest[gt + 1..].find("</c>") {
                (&rest[gt + 1..gt + 1 + close_rel], abs + gt + 1 + close_rel + 4)
            } else {
                pos = abs + gt + 1;
                continue;
            };
            pos = next_pos;

            let Some(cref) = cell_ref_attr else { continue };
            let Some((row, col)) = parse_cell_ref(&cref) else { continue };
            let _ = current_row;
            let is_formula = inner.contains("<f") && !inner.contains("<v");
            let is_merged_slave = is_merged_slave_pos(&merged_ranges, row, col);

            let text = match cell_type.as_str() {
                "s" => {
                    let v = extract_tag_inner_texts(inner, "v").into_iter().next().unwrap_or_default();
                    v.trim()
                        .parse::<usize>()
                        .ok()
                        .and_then(|i| shared.get(i))
                        .cloned()
                        .unwrap_or_default()
                }
                "inlineStr" => extract_tag_texts_joined(inner, "t"),
                "str" => extract_tag_inner_texts(inner, "v")
                    .into_iter()
                    .next()
                    .map(|t| xml_unescape(&t))
                    .unwrap_or_default(),
                "b" => {
                    let v = extract_tag_inner_texts(inner, "v").into_iter().next().unwrap_or_default();
                    if v.trim() == "1" { "TRUE".into() } else { "FALSE".into() }
                }
                _ => extract_tag_inner_texts(inner, "v")
                    .into_iter()
                    .next()
                    .map(|t| xml_unescape(&t))
                    .unwrap_or_default(),
            };

            if is_merged_slave || text.trim().is_empty() {
                continue;
            }
            out.push(XlsxCell {
                sheet: sheet_name.to_string(),
                row,
                col,
                cell_ref: cref.to_ascii_uppercase(),
                text,
                is_formula,
                is_merged_slave,
            });
            continue;
        }
        pos = abs + 1;
    }

    out
}

pub fn read_xlsx_workbook(bytes: &[u8]) -> Result<(Vec<String>, Vec<XlsxCell>), String> {
    let entries = read_zip_entries(bytes)?;
    let map_ci: HashMap<String, Vec<u8>> = entries
        .into_iter()
        .map(|(p, b)| (p.to_ascii_lowercase(), b))
        .collect();
    let shared = map_ci
        .get("xl/sharedstrings.xml")
        .map(|b| parse_shared_strings(&String::from_utf8_lossy(b)))
        .unwrap_or_default();

    let wb_xml = map_ci
        .get("xl/workbook.xml")
        .map(|b| String::from_utf8_lossy(b).to_string())
        .ok_or_else(|| "工作簿缺少 xl/workbook.xml".to_string())?;
    let rels_xml = map_ci
        .get("xl/_rels/workbook.xml.rels")
        .map(|b| String::from_utf8_lossy(b).to_string());

    let sheet_defs = parse_workbook_sheets(&wb_xml, rels_xml.as_deref());
    let mut sheet_names = Vec::with_capacity(sheet_defs.len());
    let mut cells = Vec::new();
    for (name, path) in sheet_defs {
        sheet_names.push(name.clone());
        if let Some(raw) = map_ci.get(&path.to_ascii_lowercase()) {
            let xml = String::from_utf8_lossy(raw);
            cells.extend(parse_sheet_cells(&name, &xml, &shared));
        }
    }
    Ok((sheet_names, cells))
}

fn parse_worksheet_rows(xml: &str, shared: &[String]) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    let mut rest = xml;
    while let Some(r_start) = rest.find("<row") {
        let after_tag = &rest[r_start + 4..];
        if !matches!(after_tag.chars().next(), Some('>') | Some(' ')) {
            rest = after_tag;
            continue;
        }
        let Some(gt) = after_tag.find('>') else { break };
        if after_tag[..gt].ends_with('/') {
            rest = &after_tag[gt + 1..];
            continue;
        }
        let row_body_all = &after_tag[gt + 1..];
        let Some(r_end) = row_body_all.find("</row>") else { break };
        let row_body = &row_body_all[..r_end];
        rest = &row_body_all[r_end + 6..];

        let mut row_map: HashMap<usize, String> = HashMap::new();
        let mut max_col = 0usize;
        let mut seq_col = 0usize;

        let mut c_rest = row_body;
        while let Some(c_start) = c_rest.find("<c") {
            let c_after = &c_rest[c_start + 2..];
            if !matches!(c_after.chars().next(), Some('>') | Some(' ')) {
                c_rest = c_after;
                continue;
            }
            let Some(c_gt) = c_after.find('>') else { break };
            let attrs = &c_after[..c_gt];
            let col_idx = match extract_attr(attrs, "r") {
                Some(r) => match parse_col_ref(&r) {
                    Some(idx) => idx,
                    None => {
                        if attrs.ends_with('/') {
                            c_rest = &c_after[c_gt + 1..];
                        } else if let Some(c_end) = c_after[c_gt + 1..].find("</c>") {
                            c_rest = &c_after[c_gt + 1 + c_end + 4..];
                        } else {
                            break;
                        }
                        continue;
                    }
                },
                None => seq_col,
            };
            if col_idx >= MAX_XLSX_COLS {
                if attrs.ends_with('/') {
                    c_rest = &c_after[c_gt + 1..];
                } else if let Some(c_end) = c_after[c_gt + 1..].find("</c>") {
                    c_rest = &c_after[c_gt + 1 + c_end + 4..];
                } else {
                    break;
                }
                continue;
            }
            seq_col = col_idx + 1;
            max_col = max_col.max(col_idx);

            if attrs.ends_with('/') {
                c_rest = &c_after[c_gt + 1..];
                continue;
            }
            let c_body_all = &c_after[c_gt + 1..];
            let Some(c_end) = c_body_all.find("</c>") else { break };
            let c_body = &c_body_all[..c_end];
            c_rest = &c_body_all[c_end + 4..];

            let cell_type = extract_attr(attrs, "t").unwrap_or_default();
            let val = match cell_type.as_str() {
                "s" => {
                    let idx_str = extract_tag_texts_joined(c_body, "v");
                    idx_str
                        .trim()
                        .parse::<usize>()
                        .ok()
                        .and_then(|i| shared.get(i).cloned())
                        .unwrap_or_default()
                }
                "inlineStr" => extract_tag_texts_joined(c_body, "t"),
                "str" => extract_tag_texts_joined(c_body, "v"),
                "b" => {
                    if extract_tag_texts_joined(c_body, "v").trim() == "1" {
                        "TRUE".into()
                    } else {
                        "FALSE".into()
                    }
                }
                _ => extract_tag_texts_joined(c_body, "v"),
            };
            row_map.insert(col_idx, val);
        }

        if !row_map.is_empty() {
            let mut vec = vec![String::new(); max_col + 1];
            for (k, v) in row_map {
                vec[k] = v;
            }
            if vec.iter().any(|c| !c.trim().is_empty()) {
                rows.push(vec);
            }
        }
    }
    rows
}

pub fn read_xlsx_or_csv(bytes: &[u8], file_name: &str) -> Result<Vec<Vec<String>>, String> {
    let lower = file_name.trim().to_ascii_lowercase();
    let is_zip = bytes.len() >= 4 && bytes[0..4] == [0x50, 0x4b, 0x03, 0x04];
    if lower.ends_with(".xlsx") || lower.ends_with(".xlsm") {
        if !is_zip {
            return Err("无效的 .xlsx 文件（非 ZIP 格式）".to_string());
        }
    } else if lower.ends_with(".csv") || lower.ends_with(".tsv") || !is_zip {
        let text = String::from_utf8_lossy(bytes);
        return Ok(cms_csv::parse_csv_rows(&text));
    }

    let entries = read_zip_entries(bytes)?;
    let mut shared = Vec::new();
    for (name, data) in &entries {
        if name.eq_ignore_ascii_case("xl/sharedStrings.xml") {
            shared = parse_shared_strings(&String::from_utf8_lossy(data));
            break;
        }
    }

    let workbook_first_path = entries
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case("xl/workbook.xml"))
        .and_then(|(_, wb_bytes)| {
            let wb_xml = String::from_utf8_lossy(wb_bytes);
            let rels_xml = entries
                .iter()
                .find(|(n, _)| n.eq_ignore_ascii_case("xl/_rels/workbook.xml.rels"))
                .map(|(_, b)| String::from_utf8_lossy(b).to_string());
            parse_workbook_sheets(&wb_xml, rels_xml.as_deref())
                .into_iter()
                .next()
                .map(|(_, p)| p)
        });

    let sheet_data = workbook_first_path
        .as_deref()
        .and_then(|target| {
            entries
                .iter()
                .find(|(n, _)| n.eq_ignore_ascii_case(target))
                .map(|(_, d)| d)
        })
        .or_else(|| {
            entries
                .iter()
                .find(|(n, _)| n.eq_ignore_ascii_case("xl/worksheets/sheet1.xml"))
                .map(|(_, d)| d)
        })
        .or_else(|| {
            entries
                .iter()
                .find(|(n, _)| n.starts_with("xl/worksheets/") && n.ends_with(".xml"))
                .map(|(_, d)| d)
        })
        .ok_or_else(|| "XLSX 中找不到工作表".to_string())?;

    let xml = String::from_utf8_lossy(sheet_data);
    Ok(parse_worksheet_rows(&xml, &shared))
}

fn cell_xml_element(cell_ref: &str, value: &XlsxValue) -> String {
    match value {
        XlsxValue::Number(n) if n.is_finite() => format!(r#"<c r="{}"><v>{}</v></c>"#, cell_ref, n),
        XlsxValue::Bool(b) => format!(
            r#"<c r="{}" t="b"><v>{}</v></c>"#,
            cell_ref,
            if *b { 1 } else { 0 }
        ),
        XlsxValue::Text(s) => {
            let safe = sanitize_spreadsheet_cell_text(s);
            format!(
                r#"<c r="{}" t="inlineStr"><is><t>{}</t></is></c>"#,
                cell_ref,
                xml_escape(&safe)
            )
        }
        _ => format!(r#"<c r="{}" t="inlineStr"><is><t></t></is></c>"#, cell_ref),
    }
}

fn patch_sheet_xml(
    xml: &str,
    cell_updates: &HashMap<(usize, usize), XlsxValue>,
) -> Result<(String, Vec<(usize, usize)>), String> {
    let mut skipped_slaves_or_formulas = Vec::new();
    let merged_ranges = parse_merged_slave_ranges(xml);

    // Parse existing cells by (row, col) -> raw XML or skip if formula/slave
    let mut existing_rows: HashMap<usize, Vec<(usize, String)>> = HashMap::new();
    let mut pos = 0usize;
    while let Some(rel) = xml[pos..].find("<c ") {
        let abs = pos + rel;
        let rest = &xml[abs..];
        let Some(gt) = rest.find('>') else { break };
        let open_tag = &rest[..gt + 1];
        let (full_elem, next_pos) = if open_tag.ends_with("/>") {
            (&rest[..gt + 1], abs + gt + 1)
        } else if let Some(close_rel) = rest[gt + 1..].find("</c>") {
            (&rest[..gt + 1 + close_rel + 4], abs + gt + 1 + close_rel + 4)
        } else {
            pos = abs + gt + 1;
            continue;
        };
        pos = next_pos;
        if let Some(cref) = extract_attr(open_tag, "r") {
            if let Some((r, c)) = parse_cell_ref(&cref) {
                if cell_updates.contains_key(&(r, c)) {
                    if is_merged_slave_pos(&merged_ranges, r, c) || full_elem.contains("<f") {
                        skipped_slaves_or_formulas.push((r, c));
                        existing_rows.entry(r).or_default().push((c, full_elem.to_string()));
                    }
                    // else replaced below
                } else {
                    existing_rows.entry(r).or_default().push((c, full_elem.to_string()));
                }
            }
        }
    }

    for (&(r, c), val) in cell_updates {
        if skipped_slaves_or_formulas.contains(&(r, c)) {
            continue;
        }
        if is_merged_slave_pos(&merged_ranges, r, c) {
            skipped_slaves_or_formulas.push((r, c));
            continue;
        }
        let cref = format!("{}{}", col_letter(c), r);
        existing_rows
            .entry(r)
            .or_default()
            .push((c, cell_xml_element(&cref, val)));
    }

    let mut row_nums: Vec<usize> = existing_rows.keys().copied().collect();
    row_nums.sort_unstable();
    let mut new_sheet_data = String::from("<sheetData>");
    for r in row_nums {
        let mut cols = existing_rows.remove(&r).unwrap_or_default();
        cols.sort_by_key(|(c, _)| *c);
        new_sheet_data.push_str(&format!(r#"<row r="{}">"#, r));
        for (_, elem) in cols {
            new_sheet_data.push_str(&elem);
        }
        new_sheet_data.push_str("</row>");
    }
    new_sheet_data.push_str("</sheetData>");

    let replaced = replace_sheet_data_xml(xml, &new_sheet_data);

    Ok((replaced, skipped_slaves_or_formulas))
}

fn replace_sheet_data_xml(xml: &str, new_sheet_data: &str) -> String {
    let mut search_from = 0usize;
    while let Some(rel) = xml[search_from..].find("<sheetData") {
        let s = search_from + rel;
        let after = xml[s + "<sheetData".len()..].chars().next();
        if !matches!(after, Some(c) if c == '>' || c == '/' || c.is_ascii_whitespace()) {
            search_from = s + "<sheetData".len();
            continue;
        }
        let Some(rel_gt) = xml[s..].find('>') else {
            break;
        };
        let tag_end = s + rel_gt + 1;
        let is_self_closing = xml[s..tag_end - 1].trim_end().ends_with('/');
        if is_self_closing {
            return format!("{}{}{}", &xml[..s], new_sheet_data, &xml[tag_end..]);
        }
        if let Some(rel_close) = xml[tag_end..].find("</sheetData>") {
            let close_end = tag_end + rel_close + "</sheetData>".len();
            return format!("{}{}{}", &xml[..s], new_sheet_data, &xml[close_end..]);
        }
        break;
    }
    xml.to_string()
}

pub fn fill_xlsx_cells(
    bytes: &[u8],
    updates: &[(String, String, XlsxValue)],
) -> Result<(Vec<u8>, usize, Vec<String>), String> {
    let entries = read_zip_entries(bytes)?;
    let map_ci: HashMap<String, Vec<u8>> = entries
        .iter()
        .map(|(p, b)| (p.to_ascii_lowercase(), b.clone()))
        .collect();
    let wb_xml = map_ci
        .get("xl/workbook.xml")
        .map(|b| String::from_utf8_lossy(b).to_string())
        .ok_or_else(|| "工作簿缺少 xl/workbook.xml".to_string())?;
    let rels_xml = map_ci
        .get("xl/_rels/workbook.xml.rels")
        .map(|b| String::from_utf8_lossy(b).to_string());
    let sheet_defs = parse_workbook_sheets(&wb_xml, rels_xml.as_deref());
    let sheet_path_map: HashMap<String, String> = sheet_defs
        .into_iter()
        .map(|(n, p)| (n, p.to_ascii_lowercase()))
        .collect();

    let mut by_path: HashMap<String, HashMap<(usize, usize), XlsxValue>> = HashMap::new();
    let mut skipped = Vec::new();
    let mut attempted = 0usize;

    for (sheet, cref, val) in updates {
        let Some(path) = sheet_path_map.get(sheet) else {
            skipped.push(format!("{}!{}（工作表不存在）", sheet, cref));
            continue;
        };
        let Some((r, c)) = parse_cell_ref(cref) else {
            skipped.push(format!("{}!{}（坐标非法）", sheet, cref));
            continue;
        };
        by_path
            .entry(path.clone())
            .or_default()
            .insert((r, c), val.clone());
        attempted += 1;
    }

    let mut out_entries = Vec::with_capacity(entries.len());
    let mut blocked_count = 0usize;
    for (path, data) in entries {
        if let Some(cell_updates) = by_path.get(&path.to_ascii_lowercase()) {
            let xml = String::from_utf8_lossy(&data);
            let (patched, blocked) = patch_sheet_xml(&xml, cell_updates)?;
            for (r, c) in &blocked {
                blocked_count += 1;
                skipped.push(format!("{}{}（合并从属格或公式格不覆盖）", col_letter(*c), r));
            }
            out_entries.push(ZipEntryInput {
                path,
                data: patched.into_bytes(),
            });
        } else {
            out_entries.push(ZipEntryInput { path, data });
        }
    }

    let filled = attempted.saturating_sub(blocked_count);
    let out = write_zip_bytes(&out_entries)?;
    Ok((out, filled, skipped))
}

pub fn fill_xlsx_table(
    bytes: &[u8],
    sheet_name: &str,
    start_row: usize,
    rows: &[Vec<(usize, XlsxValue)>],
) -> Result<(Vec<u8>, usize, usize), String> {
    let entries = read_zip_entries(bytes)?;
    let map_ci: HashMap<String, Vec<u8>> = entries
        .iter()
        .map(|(p, b)| (p.to_ascii_lowercase(), b.clone()))
        .collect();
    let wb_xml = map_ci
        .get("xl/workbook.xml")
        .map(|b| String::from_utf8_lossy(b).to_string())
        .ok_or_else(|| "工作簿缺少 xl/workbook.xml".to_string())?;
    let rels_xml = map_ci
        .get("xl/_rels/workbook.xml.rels")
        .map(|b| String::from_utf8_lossy(b).to_string());
    let sheet_defs = parse_workbook_sheets(&wb_xml, rels_xml.as_deref());
    let target_path = sheet_defs
        .into_iter()
        .find(|(n, _)| n == sheet_name)
        .map(|(_, p)| p.to_ascii_lowercase())
        .ok_or_else(|| format!("工作表不存在：{}", sheet_name))?;

    let mut updates: HashMap<(usize, usize), XlsxValue> = HashMap::new();
    for (ri, r) in rows.iter().enumerate() {
        let target_r = start_row + ri;
        for (col, val) in r {
            updates.insert((target_r, *col), val.clone());
        }
    }

    let mut out_entries = Vec::with_capacity(entries.len());
    let mut blocked_count = 0usize;
    for (path, data) in entries {
        if path.to_ascii_lowercase() == target_path {
            let xml = String::from_utf8_lossy(&data);
            let (patched, blocked) = patch_sheet_xml(&xml, &updates)?;
            blocked_count = blocked.len();
            out_entries.push(ZipEntryInput {
                path,
                data: patched.into_bytes(),
            });
        } else {
            out_entries.push(ZipEntryInput { path, data });
        }
    }

    let out = write_zip_bytes(&out_entries)?;
    Ok((out, rows.len(), blocked_count))
}

pub fn read_docx_text(bytes: &[u8]) -> Result<String, String> {
    let entries = read_zip_entries(bytes)?;
    let doc_xml = entries
        .into_iter()
        .find(|(p, _)| p == "word/document.xml")
        .map(|(_, b)| String::from_utf8_lossy(&b).to_string())
        .ok_or_else(|| "DOCX 缺少 word/document.xml".to_string())?;

    let mut lines = Vec::new();
    for p in extract_tag_inner_texts(&doc_xml, "w:p") {
        let text: String = extract_tag_inner_texts(&p, "w:t")
            .into_iter()
            .map(|t| xml_unescape(&t))
            .collect();
        let trimmed = text.trim();
        if !trimmed.is_empty() {
            lines.push(trimmed.to_string());
        }
    }
    Ok(lines.join("\n"))
}

pub fn write_docx_from_text(title: &str, paragraphs: &[String]) -> Result<Vec<u8>, String> {
    let mut body = String::new();
    if !title.trim().is_empty() {
        body.push_str(&format!(
            r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:rPr><w:b/><w:sz w:val="32"/></w:rPr><w:t>{}</w:t></w:r></w:p>"#,
            xml_escape(title)
        ));
    }
    for para in paragraphs {
        let trimmed = para.trim();
        if trimmed.is_empty() {
            body.push_str("<w:p/>");
            continue;
        }
        if let Some(heading) = trimmed.strip_prefix("## ") {
            body.push_str(&format!(
                r#"<w:p><w:r><w:rPr><w:b/><w:sz w:val="28"/></w:rPr><w:t>{}</w:t></w:r></w:p>"#,
                xml_escape(heading.trim())
            ));
        } else if let Some(heading) = trimmed.strip_prefix("# ") {
            body.push_str(&format!(
                r#"<w:p><w:r><w:rPr><w:b/><w:sz w:val="32"/></w:rPr><w:t>{}</w:t></w:r></w:p>"#,
                xml_escape(heading.trim())
            ));
        } else {
            body.push_str(&format!(
                r#"<w:p><w:r><w:t xml:space="preserve">{}</w:t></w:r></w:p>"#,
                xml_escape(trimmed)
            ));
        }
    }

    let document_xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
<w:body>{}<w:sectPr/></w:body>
</w:document>"#,
        body
    );
    let content_types = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
<Default Extension="xml" ContentType="application/xml"/>
<Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>
</Types>"#;
    let rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>
</Relationships>"#;

    write_zip_bytes(&[
        ZipEntryInput {
            path: "[Content_Types].xml".into(),
            data: content_types.as_bytes().to_vec(),
        },
        ZipEntryInput {
            path: "_rels/.rels".into(),
            data: rels.as_bytes().to_vec(),
        },
        ZipEntryInput {
            path: "word/document.xml".into(),
            data: document_xml.into_bytes(),
        },
    ])
}

/// 生成合法可解析的最小 PDF（支持 ASCII 文本与 UTF-16BE Hex 字符串渲染），不依赖外部系统字体即可运行。
pub fn write_simple_pdf(title: &str, lines: &[String]) -> Vec<u8> {
    let mut all_lines = Vec::new();
    if !title.trim().is_empty() {
        all_lines.push(title.trim().to_string());
    }
    all_lines.extend(lines.iter().cloned());

    let mut stream = String::from("BT\n/F1 11 Tf\n50 780 Td\n16 TL\n");
    for (idx, line) in all_lines.iter().take(42).enumerate() {
        let hex_utf16: String = std::iter::once(0xFEFFu16)
            .chain(line.encode_utf16())
            .map(|u| format!("{:04X}", u))
            .collect();
        if idx > 0 {
            stream.push_str("T*\n");
        }
        stream.push_str(&format!("<{}> Tj\n", hex_utf16));
    }
    stream.push_str("ET\n");

    let mut pdf = Vec::<u8>::new();
    pdf.extend_from_slice(b"%PDF-1.4\n");
    let mut offsets = Vec::new();

    let push_obj = |buf: &mut Vec<u8>, offs: &mut Vec<usize>, id: usize, body: &str| {
        offs.push(buf.len());
        buf.extend_from_slice(format!("{} 0 obj\n{}\nendobj\n", id, body).as_bytes());
    };

    push_obj(&mut pdf, &mut offsets, 1, "<< /Type /Catalog /Pages 2 0 R >>");
    push_obj(&mut pdf, &mut offsets, 2, "<< /Type /Pages /Kids [3 0 R] /Count 1 >>");
    push_obj(
        &mut pdf,
        &mut offsets,
        3,
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>",
    );
    push_obj(
        &mut pdf,
        &mut offsets,
        4,
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
    );
    push_obj(
        &mut pdf,
        &mut offsets,
        5,
        &format!("<< /Length {} >>\nstream\n{}endstream", stream.len(), stream),
    );

    let xref_pos = pdf.len();
    pdf.extend_from_slice(format!("xref\n0 {}\n", offsets.len() + 1).as_bytes());
    pdf.extend_from_slice(b"0000000000 65535 f \n");
    for off in offsets {
        pdf.extend_from_slice(format!("{:010} 00000 n \n", off).as_bytes());
    }
    pdf.extend_from_slice(
        format!(
            "trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n{}\n%%EOF\n",
            xref_pos
        )
        .as_bytes(),
    );
    pdf
}

/// 合并同一 `<w:p>` 段落内跨 `<w:t>` 拆分的占位符（Word 常把 `{{合同名称}}` 拆成多个 run）。
fn merge_split_docx_runs_in_paragraph(para_xml: &str) -> String {
    if !para_xml.contains('<') || (!para_xml.contains('{') && !para_xml.contains('}')) {
        return para_xml.to_string();
    }
    // 收集所有 `<w:t...>` 到 `</w:t>` 的文本内容切片位置
    let mut spans: Vec<(usize, usize, String)> = Vec::new();
    let mut pos = 0usize;
    while let Some(open_rel) = para_xml[pos..].find("<w:t") {
        let open_idx = pos + open_rel;
        let after_tag = &para_xml[open_idx + 4..];
        let next_ch = after_tag.chars().next();
        if !matches!(next_ch, Some('>') | Some(' ')) {
            pos = open_idx + 4;
            continue;
        }
        let Some(gt_rel) = para_xml[open_idx..].find('>') else {
            break;
        };
        let content_start = open_idx + gt_rel + 1;
        // 跳过自闭合 `<w:t/>`
        if para_xml[open_idx..content_start].ends_with("/>") {
            pos = content_start;
            continue;
        }
        let Some(close_rel) = para_xml[content_start..].find("</w:t>") else {
            break;
        };
        let content_end = content_start + close_rel;
        spans.push((
            content_start,
            content_end,
            para_xml[content_start..content_end].to_string(),
        ));
        pos = content_end + 6;
    }
    if spans.len() <= 1 {
        return para_xml.to_string();
    }
    let full: String = spans.iter().map(|s| s.2.as_str()).collect();
    if !full.contains("{{") && !full.contains('{') {
        return para_xml.to_string();
    }
    // 将整个段落文本放回第一个 `<w:t>`，其余 `<w:t>` 置空（仅当存在跨 run 的 `{` 时）
    let any_unclosed_in_single = spans.iter().any(|(_, _, t)| {
        let opens = t.matches('{').count();
        let closes = t.matches('}').count();
        opens != closes
    });
    if !any_unclosed_in_single {
        return para_xml.to_string();
    }
    let mut out = String::with_capacity(para_xml.len());
    let mut cursor = 0usize;
    for (idx, (s, e, _)) in spans.iter().enumerate() {
        out.push_str(&para_xml[cursor..*s]);
        if idx == 0 {
            out.push_str(&full);
        }
        cursor = *e;
    }
    out.push_str(&para_xml[cursor..]);
    out
}

fn merge_split_docx_runs(xml: &str) -> String {
    let mut out = String::with_capacity(xml.len());
    let mut pos = 0usize;
    while let Some(p_rel) = xml[pos..].find("<w:p") {
        let p_start = pos + p_rel;
        let next_ch = xml[p_start + 4..].chars().next();
        if !matches!(next_ch, Some('>') | Some(' ')) {
            out.push_str(&xml[pos..p_start + 4]);
            pos = p_start + 4;
            continue;
        }
        let Some(end_rel) = xml[p_start..].find("</w:p>") else {
            break;
        };
        let p_end = p_start + end_rel + 6;
        out.push_str(&xml[pos..p_start]);
        out.push_str(&merge_split_docx_runs_in_paragraph(&xml[p_start..p_end]));
        pos = p_end;
    }
    out.push_str(&xml[pos..]);
    out
}

fn replace_docx_placeholders(
    mut text: String,
    replacements: &HashMap<String, String>,
    strip_unmatched: bool,
) -> String {
    for (k, v) in replacements {
        let single = format!("{{{}}}", k);
        let double = format!("{{{{{}}}}}", k);
        let spaced = format!("{{{{ {} }}}}", k);
        let escaped = xml_escape(v);
        text = text
            .replace(&spaced, &escaped)
            .replace(&double, &escaped)
            .replace(&single, &escaped);
    }
    if strip_unmatched {
        let mut cleaned = String::with_capacity(text.len());
        let mut rest = text.as_str();
        while let Some(open) = rest.find("{{") {
            cleaned.push_str(&rest[..open]);
            let after = &rest[open + 2..];
            if let Some(close) = after.find("}}") {
                let key = &after[..close];
                if !key.contains('<') && !key.contains('>') && key.len() <= 64 {
                    rest = &after[close + 2..];
                    continue;
                }
            }
            cleaned.push_str("{{");
            rest = after;
        }
        cleaned.push_str(rest);
        text = cleaned;
    }
    text
}

fn expand_docx_table_loops(
    mut xml: String,
    loops: &HashMap<String, Vec<HashMap<String, String>>>,
) -> String {
    for (array_key, items) in loops {
        let open_tag = format!("{{{{#{}}}}}", array_key);
        let close_tag = format!("{{{{/{}}}}}", array_key);
        while let Some(open_pos) = xml.find(&open_tag) {
            let Some(tr_start) = xml[..open_pos].rfind("<w:tr") else {
                break;
            };
            let Some(close_rel) = xml[open_pos..].find(&close_tag) else {
                break;
            };
            let close_pos = open_pos + close_rel;
            let Some(tr_end_rel) = xml[close_pos..].find("</w:tr>") else {
                break;
            };
            let tr_end = close_pos + tr_end_rel + 7;
            let row_tpl = xml[tr_start..tr_end]
                .replace(&open_tag, "")
                .replace(&close_tag, "");
            let mut expanded = String::new();
            for item in items {
                expanded.push_str(&replace_docx_placeholders(row_tpl.clone(), item, true));
            }
            xml.replace_range(tr_start..tr_end, &expanded);
        }
    }
    xml
}

/// 若模板本身是 `.docx`，对 `word/document.xml` 等中的 `{占位符}` / `{{占位符}}` 及 `{#array}...{/array}` 做安全 XML 转义替换。
pub fn render_docx_template_with_loops(
    template_bytes: &[u8],
    replacements: &HashMap<String, String>,
    loops: &HashMap<String, Vec<HashMap<String, String>>>,
    strip_unmatched: bool,
) -> Result<Vec<u8>, String> {
    let entries = read_zip_entries(template_bytes)?;
    let mut out = Vec::with_capacity(entries.len());
    for (path, data) in entries {
        if path == "word/document.xml"
            || path.starts_with("word/header")
            || path.starts_with("word/footer")
        {
            let raw = String::from_utf8_lossy(&data).to_string();
            let merged = merge_split_docx_runs(&raw);
            let looped = if loops.is_empty() {
                merged
            } else {
                expand_docx_table_loops(merged, loops)
            };
            let text = replace_docx_placeholders(looped, replacements, strip_unmatched);
            out.push(ZipEntryInput {
                path,
                data: text.into_bytes(),
            });
        } else {
            out.push(ZipEntryInput { path, data });
        }
    }
    write_zip_bytes(&out)
}

/// 若模板本身是 `.docx`，对 `word/document.xml` 中的 `{占位符}` 做安全 XML 转义替换。
pub fn render_docx_template_bytes(
    template_bytes: &[u8],
    replacements: &HashMap<String, String>,
) -> Result<Vec<u8>, String> {
    render_docx_template_with_loops(template_bytes, replacements, &HashMap::new(), false)
}

pub fn render_xlsx_template(
    template_bytes: &[u8],
    values: &HashMap<String, String>,
) -> Result<(Vec<u8>, Vec<String>), String> {
    let entries = read_zip_entries(template_bytes)?;
    if !entries
        .iter()
        .any(|(p, _)| p.eq_ignore_ascii_case("xl/workbook.xml") || p.to_ascii_lowercase().starts_with("xl/worksheets/"))
    {
        return Err("无效的 Excel 工作簿模板".to_string());
    }
    let mut pending = Vec::new();
    let mut out_entries = Vec::with_capacity(entries.len());

    let replace_text = |text: &str, pending_acc: &mut Vec<String>| -> String {
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        while let Some(open) = rest.find("{{") {
            out.push_str(&rest[..open]);
            let after_open = &rest[open + 2..];
            if let Some(close) = after_open.find("}}") {
                let raw_name = &after_open[..close];
                let name = raw_name.trim();
                if let Some(val) = values.get(name) {
                    out.push_str(&xml_escape(val));
                } else {
                    if !name.is_empty() && !pending_acc.iter().any(|p| p == name) {
                        pending_acc.push(name.to_string());
                    }
                    out.push_str("{{");
                    out.push_str(raw_name);
                    out.push_str("}}");
                }
                rest = &after_open[close + 2..];
            } else {
                out.push_str("{{");
                rest = after_open;
            }
        }
        out.push_str(rest);
        out
    };

    let wb_xml = entries
        .iter()
        .find(|(p, _)| p.eq_ignore_ascii_case("xl/workbook.xml"))
        .map(|(_, d)| String::from_utf8_lossy(d).into_owned());
    let rels_xml = entries
        .iter()
        .find(|(p, _)| p.eq_ignore_ascii_case("xl/_rels/workbook.xml.rels"))
        .map(|(_, d)| String::from_utf8_lossy(d).into_owned());
    let resolved_sheets: std::collections::HashSet<String> = wb_xml
        .as_deref()
        .map(|wb| {
            parse_workbook_sheets(wb, rels_xml.as_deref())
                .into_iter()
                .map(|(_, p)| p.to_ascii_lowercase())
                .collect()
        })
        .unwrap_or_default();

    for (path, data) in entries {
        let lower = path.to_ascii_lowercase();
        let is_sheet = if !resolved_sheets.is_empty() {
            resolved_sheets.contains(&lower)
        } else {
            lower.starts_with("xl/worksheets/sheet") && lower.ends_with(".xml")
        };
        if lower == "xl/sharedstrings.xml" || is_sheet {
            let xml = String::from_utf8_lossy(&data);
            let replaced = replace_text(&xml, &mut pending);
            out_entries.push(ZipEntryInput {
                path,
                data: replaced.into_bytes(),
            });
        } else {
            out_entries.push(ZipEntryInput { path, data });
        }
    }

    let bytes = write_zip_bytes(&out_entries)?;
    Ok((bytes, pending))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xlsx_roundtrip_and_csv() {
        let bytes = write_xlsx(
            "测试表",
            &["编码", "名称"],
            &[vec!["A1".into(), "螺纹钢".into()], vec!["A2".into(), "盘螺".into()]],
        )
        .unwrap();
        let rows = read_xlsx_or_csv(&bytes, "test.xlsx").unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0], vec!["编码", "名称"]);
        assert_eq!(rows[1], vec!["A1", "螺纹钢"]);

        let csv_rows = read_xlsx_or_csv("编码,名称\r\nB1,线材".as_bytes(), "test.csv").unwrap();
        assert_eq!(csv_rows, vec![vec!["编码", "名称"], vec!["B1", "线材"]]);
    }

    #[test]
    fn docx_and_pdf_generation_produce_valid_headers() {
        let docx = write_docx_from_text("测试合同", &["第一条 内容".into()]).unwrap();
        let entries = read_zip_entries(&docx).unwrap();
        assert!(entries.iter().any(|(p, _)| p == "word/document.xml"));
        let mut repl = HashMap::new();
        repl.insert("code".into(), "HT-001".into());
        let tpl = write_docx_from_text("{{code}}", &["编号：{code}".into()]).unwrap();
        let rendered = render_docx_template_bytes(&tpl, &repl).unwrap();
        let ren_entries = read_zip_entries(&rendered).unwrap();
        let doc = ren_entries
            .iter()
            .find(|(p, _)| p == "word/document.xml")
            .map(|(_, d)| String::from_utf8_lossy(d).to_string())
            .unwrap();
        assert!(doc.contains("HT-001"));
        let pdf = write_simple_pdf("Title", &["Line 1".into()]);
        assert!(pdf.starts_with(b"%PDF-1.4"));
        assert!(pdf.ends_with(b"%%EOF\n"));
    }

    #[test]
    fn render_xlsx_template_resolves_custom_sheet_via_workbook_rels() {
        let tpl = write_zip_bytes(&[
            ZipEntryInput {
                path: "xl/workbook.xml".into(),
                data: br#"<?xml version="1.0"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Summary" sheetId="1" r:id="rId1"/></sheets></workbook>"#.to_vec(),
            },
            ZipEntryInput {
                path: "xl/_rels/workbook.xml.rels".into(),
                data: br#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/custom_summary.xml"/></Relationships>"#.to_vec(),
            },
            ZipEntryInput {
                path: "xl/worksheets/custom_summary.xml".into(),
                data: br#"<worksheet><sheetData><row><c t="inlineStr"><is><t>{{projectName}} - {{missingKey}}</t></is></c></row></sheetData></worksheet>"#.to_vec(),
            },
        ])
        .unwrap();
        let mut vals = HashMap::new();
        vals.insert("projectName".into(), "示范项目".into());
        let (out, pending) = render_xlsx_template(&tpl, &vals).unwrap();
        assert_eq!(pending, vec!["missingKey".to_string()]);
        let entries = read_zip_entries(&out).unwrap();
        let sheet = entries
            .iter()
            .find(|(p, _)| p == "xl/worksheets/custom_summary.xml")
            .map(|(_, d)| String::from_utf8_lossy(d).to_string())
            .unwrap();
        assert!(sheet.contains("示范项目 - {{missingKey}}"));
    }

    #[test]
    fn parse_workbook_sheets_handles_parent_dir_and_mixed_case() {
        let wb = r#"<workbook><sheets><sheet name="S1" r:id="rId1"/><sheet name="S2" r:id="rId2"/></sheets></workbook>"#;
        let rels = r#"<Relationships><Relationship Id="rId1" Target="../xl/worksheets/sheet1.xml"/><Relationship Id="rId2" Target="./../XL/worksheets/sheet2.xml"/></Relationships>"#;
        let sheets = parse_workbook_sheets(wb, Some(rels));
        assert_eq!(sheets[0], ("S1".to_string(), "xl/worksheets/sheet1.xml".to_string()));
        assert_eq!(sheets[1], ("S2".to_string(), "XL/worksheets/sheet2.xml".to_string()));
    }

    #[test]
    fn parse_col_ref_and_worksheet_rows_reject_excessive_column_indices() {
        assert_eq!(parse_col_ref("A1"), Some(0));
        assert_eq!(parse_col_ref("XFD1"), Some(16_383));
        assert_eq!(parse_col_ref("XFE1"), None);
        assert_eq!(parse_col_ref("ZZZZZZ1"), None);
        assert_eq!(parse_cell_ref("XFD1"), Some((1, 16_384)));
        assert_eq!(parse_cell_ref("XFE1"), None);
        assert_eq!(parse_cell_ref("ZZZZZZZZZZZZZZ1"), None);

        let xml = r#"<worksheet><sheetData><row><c r="A1" t="inlineStr"><is><t>ok</t></is></c><c r="ZZZZZZ1" t="inlineStr"><is><t>oom</t></is></c></row></sheetData></worksheet>"#;
        let rows = parse_worksheet_rows(xml, &[]);
        assert_eq!(rows, vec![vec!["ok".to_string()]]);
    }
}
