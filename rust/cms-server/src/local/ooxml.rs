//! 轻量级 PKZIP / OOXML (XLSX, DOCX) / CSV / PDF 读写工具。
//! 支持写入存储模式（method 0）ZIP，以及读取 method 0 与 Deflate（method 8）压缩的 ZIP。

use crc::{Crc, CRC_32_ISO_HDLC};
use flate2::read::DeflateDecoder;
use std::collections::HashMap;
use std::io::Read;

const CRC32: Crc<u32> = Crc::<u32>::new(&CRC_32_ISO_HDLC);

#[derive(Debug, Clone)]
pub struct ZipEntryInput {
    pub path: String,
    pub data: Vec<u8>,
}

fn push_u16(buf: &mut Vec<u8>, v: u16) {
    buf.extend_from_slice(&v.to_le_bytes());
}

fn push_u32(buf: &mut Vec<u8>, v: u32) {
    buf.extend_from_slice(&v.to_le_bytes());
}

fn read_u16(b: &[u8], off: usize) -> Result<u16, String> {
    b.get(off..off + 2)
        .and_then(|s| s.try_into().ok())
        .map(u16::from_le_bytes)
        .ok_or_else(|| "ZIP 读取越界(u16)".to_string())
}

fn read_u32(b: &[u8], off: usize) -> Result<u32, String> {
    b.get(off..off + 4)
        .and_then(|s| s.try_into().ok())
        .map(u32::from_le_bytes)
        .ok_or_else(|| "ZIP 读取越界(u32)".to_string())
}

pub fn write_zip_bytes(entries: &[ZipEntryInput]) -> Result<Vec<u8>, String> {
    if entries.len() > u16::MAX as usize {
        return Err("ZIP 条目数量超限".into());
    }
    let mut out = Vec::new();
    let mut central = Vec::new();
    for e in entries {
        let name_bytes = e.path.replace('\\', "/").into_bytes();
        if name_bytes.len() > u16::MAX as usize {
            return Err("ZIP 文件名过长".into());
        }
        let crc = CRC32.checksum(&e.data);
        let size = u32::try_from(e.data.len()).map_err(|_| "ZIP 条目大小超过 4GB".to_string())?;
        let local_offset = u32::try_from(out.len()).map_err(|_| "ZIP 偏移超过 4GB".to_string())?;

        // Local file header (signature 0x04034b50)
        push_u32(&mut out, 0x0403_4b50);
        push_u16(&mut out, 20);
        push_u16(&mut out, 0x0800); // UTF-8 filename flag
        push_u16(&mut out, 0); // method 0 (stored)
        push_u16(&mut out, 0);
        push_u16(&mut out, 0x5421);
        push_u32(&mut out, crc);
        push_u32(&mut out, size);
        push_u32(&mut out, size);
        push_u16(&mut out, name_bytes.len() as u16);
        push_u16(&mut out, 0);
        out.extend_from_slice(&name_bytes);
        out.extend_from_slice(&e.data);

        // Central directory header (signature 0x02014b50)
        push_u32(&mut central, 0x0201_4b50);
        push_u16(&mut central, 20);
        push_u16(&mut central, 20);
        push_u16(&mut central, 0x0800);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0x5421);
        push_u32(&mut central, crc);
        push_u32(&mut central, size);
        push_u32(&mut central, size);
        push_u16(&mut central, name_bytes.len() as u16);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0);
        push_u32(&mut central, 0);
        push_u32(&mut central, local_offset);
        central.extend_from_slice(&name_bytes);
    }

    let cd_offset = u32::try_from(out.len()).map_err(|_| "ZIP 中央目录偏移超限".to_string())?;
    let cd_size = u32::try_from(central.len()).map_err(|_| "ZIP 中央目录大小超限".to_string())?;
    out.extend_from_slice(&central);

    // End of central directory (signature 0x06054b50)
    let count = entries.len() as u16;
    push_u32(&mut out, 0x0605_4b50);
    push_u16(&mut out, 0);
    push_u16(&mut out, 0);
    push_u16(&mut out, count);
    push_u16(&mut out, count);
    push_u32(&mut out, cd_size);
    push_u32(&mut out, cd_offset);
    push_u16(&mut out, 0);
    Ok(out)
}

pub fn read_zip_entries(bytes: &[u8]) -> Result<Vec<(String, Vec<u8>)>, String> {
    if bytes.len() < 22 {
        return Err("无效 ZIP 文件".into());
    }
    let min_off = bytes.len().saturating_sub(65_557);
    let mut eocd_off = None;
    for i in (min_off..=bytes.len() - 22).rev() {
        if bytes[i..i + 4] == [0x50, 0x4b, 0x05, 0x06] {
            let comment_len = read_u16(bytes, i + 20)? as usize;
            if i + 22 + comment_len <= bytes.len() {
                eocd_off = Some(i);
                break;
            }
        }
    }
    let eocd = eocd_off.ok_or_else(|| "找不到 ZIP 结束标记".to_string())?;
    let entry_count = read_u16(bytes, eocd + 10)? as usize;
    let cd_offset = read_u32(bytes, eocd + 16)? as usize;
    let mut pos = cd_offset;
    let mut result = Vec::with_capacity(entry_count);

    for _ in 0..entry_count {
        if pos + 46 > bytes.len() || bytes[pos..pos + 4] != [0x50, 0x4b, 0x01, 0x02] {
            return Err("无效 ZIP 中央目录条目".into());
        }
        let method = read_u16(bytes, pos + 10)?;
        let comp_size = read_u32(bytes, pos + 20)? as usize;
        let name_len = read_u16(bytes, pos + 28)? as usize;
        let extra_len = read_u16(bytes, pos + 30)? as usize;
        let comment_len = read_u16(bytes, pos + 32)? as usize;
        let local_off = read_u32(bytes, pos + 42)? as usize;

        let name_slice = bytes
            .get(pos + 46..pos + 46 + name_len)
            .ok_or_else(|| "ZIP 文件名越界".to_string())?;
        let name = String::from_utf8_lossy(name_slice).to_string();
        pos += 46 + name_len + extra_len + comment_len;

        if local_off + 30 > bytes.len() || bytes[local_off..local_off + 4] != [0x50, 0x4b, 0x03, 0x04] {
            return Err("无效 ZIP 本地文件头".into());
        }
        let l_name_len = read_u16(bytes, local_off + 26)? as usize;
        let l_extra_len = read_u16(bytes, local_off + 28)? as usize;
        let data_start = local_off + 30 + l_name_len + l_extra_len;
        let comp_data = bytes
            .get(data_start..data_start + comp_size)
            .ok_or_else(|| "ZIP 数据体越界".to_string())?;

        let data = match method {
            0 => comp_data.to_vec(),
            8 => {
                let mut dec = DeflateDecoder::new(comp_data);
                let mut raw = Vec::new();
                dec.read_to_end(&mut raw)
                    .map_err(|e| format!("Deflate 解压失败({}): {}", name, e))?;
                raw
            }
            other => return Err(format!("不支持的 ZIP 压缩方式: {}", other)),
        };
        result.push((name, data));
    }
    Ok(result)
}

fn pdf_escape(s: &str) -> String {
    let mut out = String::new();
    for ch in s.chars() {
        if ch.is_ascii() {
            match ch {
                '\\' => out.push_str("\\\\"),
                '(' => out.push_str("\\("),
                ')' => out.push_str("\\)"),
                '\r' | '\n' => out.push(' '),
                c if !c.is_control() => out.push(c),
                _ => out.push(' '),
            }
        } else {
            out.push('?');
        }
    }
    out
}

pub fn write_simple_pdf(title: &str, lines: &[String]) -> Vec<u8> {
    let mut stream = String::from("BT\n/F1 12 Tf\n50 770 Td\n16 TL\n");
    stream.push_str(&format!("({}) Tj T*\n", pdf_escape(title)));
    for line in lines {
        stream.push_str(&format!("({}) Tj T*\n", pdf_escape(line)));
    }
    stream.push_str("ET\n");
    let stream_bytes = stream.into_bytes();

    let mut pdf = Vec::new();
    pdf.extend_from_slice(b"%PDF-1.4\n");
    let mut offsets = Vec::new();

    let objs = [
        b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n".to_vec(),
        b"2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n".to_vec(),
        b"3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>\nendobj\n".to_vec(),
        b"4 0 obj\n<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>\nendobj\n".to_vec(),
        {
            let mut v = format!("5 0 obj\n<< /Length {} >>\nstream\n", stream_bytes.len()).into_bytes();
            v.extend_from_slice(&stream_bytes);
            v.extend_from_slice(b"\nendstream\nendobj\n");
            v
        },
    ];

    for obj in objs {
        offsets.push(pdf.len());
        pdf.extend_from_slice(&obj);
    }

    let xref_pos = pdf.len();
    pdf.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", offsets.len() + 1).as_bytes());
    for off in offsets {
        pdf.extend_from_slice(format!("{:010} 00000 n \n", off).as_bytes());
    }
    pdf.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{}\n%%EOF\n",
            6, xref_pos
        )
        .as_bytes(),
    );
    pdf
}

fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            '\0'..='\x08' | '\x0b'..='\x0c' | '\x0e'..='\x1f' => {}
            _ => out.push(ch),
        }
    }
    out
}

fn xml_unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

fn col_letters(mut col: usize) -> String {
    let mut chars = Vec::new();
    loop {
        chars.push((b'A' + (col % 26) as u8) as char);
        if col < 26 {
            break;
        }
        col = col / 26 - 1;
    }
    chars.into_iter().rev().collect()
}

fn parse_col_ref(r: &str) -> Option<usize> {
    let mut idx = 0usize;
    let mut has = false;
    for b in r.bytes() {
        if b.is_ascii_alphabetic() {
            has = true;
            let v = (b.to_ascii_uppercase() - b'A') as usize + 1;
            idx = idx * 26 + v;
        } else {
            break;
        }
    }
    if has && idx > 0 { Some(idx - 1) } else { None }
}

fn sanitize_sheet_title(name: &str, idx: usize) -> String {
    let mut s: String = name
        .chars()
        .filter(|c| !matches!(c, '\\' | '/' | '?' | '*' | '[' | ']' | ':'))
        .collect();
    if s.trim().is_empty() {
        s = format!("Sheet{}", idx + 1);
    }
    s.chars().take(31).collect()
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
                xml_escape(val)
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

pub fn write_xlsx(sheet_name: &str, headers: &[&str], rows: &[Vec<String>]) -> Result<Vec<u8>, String> {
    write_xlsx_multi(&[(sheet_name, headers.to_vec(), rows.to_vec())])
}

pub fn write_xlsx_multi(sheets: &[(&str, Vec<&str>, Vec<Vec<String>>)]) -> Result<Vec<u8>, String> {
    if sheets.is_empty() {
        return Err("至少需要一个工作表".into());
    }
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
        let s_name = sanitize_sheet_title(name, i);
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

fn extract_attr<'a>(attrs: &'a str, key: &str) -> Option<&'a str> {
    let double = format!("{}=\"", key);
    if let Some(pos) = attrs.find(&double) {
        let rest = &attrs[pos + double.len()..];
        if let Some(end) = rest.find('"') {
            return Some(&rest[..end]);
        }
    }
    let single = format!("{}='", key);
    if let Some(pos) = attrs.find(&single) {
        let rest = &attrs[pos + single.len()..];
        if let Some(end) = rest.find('\'') {
            return Some(&rest[..end]);
        }
    }
    None
}

fn extract_tag_texts(body: &str, tag: &str) -> String {
    let open_prefix = format!("<{}", tag);
    let close_tag = format!("</{}>", tag);
    let mut out = String::new();
    let mut rest = body;
    while let Some(pos) = rest.find(&open_prefix) {
        let after = &rest[pos + open_prefix.len()..];
        let next_ch = after.chars().next();
        if !matches!(next_ch, Some('>') | Some(' ')) {
            rest = after;
            continue;
        }
        let Some(gt) = after.find('>') else { break };
        if after[..gt].ends_with('/') {
            rest = &after[gt + 1..];
            continue;
        }
        let content_start = &after[gt + 1..];
        if let Some(end) = content_start.find(&close_tag) {
            out.push_str(&xml_unescape(&content_start[..end]));
            rest = &content_start[end + close_tag.len()..];
        } else {
            break;
        }
    }
    out
}

fn parse_shared_strings(xml: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(start) = rest.find("<si") {
        let after = &rest[start + 3..];
        let Some(gt) = after.find('>') else { break };
        let body = &after[gt + 1..];
        let Some(end) = body.find("</si>") else { break };
        out.push(extract_tag_texts(&body[..end], "t"));
        rest = &body[end + 5..];
    }
    out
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
            let col_idx = extract_attr(attrs, "r")
                .and_then(parse_col_ref)
                .unwrap_or(seq_col);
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

            let cell_type = extract_attr(attrs, "t").unwrap_or("");
            let val = match cell_type {
                "s" => {
                    let idx_str = extract_tag_texts(c_body, "v");
                    idx_str
                        .trim()
                        .parse::<usize>()
                        .ok()
                        .and_then(|i| shared.get(i).cloned())
                        .unwrap_or_default()
                }
                "inlineStr" => extract_tag_texts(c_body, "t"),
                "str" => extract_tag_texts(c_body, "v"),
                "b" => {
                    if extract_tag_texts(c_body, "v").trim() == "1" {
                        "TRUE".into()
                    } else {
                        "FALSE".into()
                    }
                }
                _ => extract_tag_texts(c_body, "v"),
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
    if lower.ends_with(".csv") || lower.ends_with(".tsv") || !is_zip {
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
    let sheet_data = entries
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case("xl/worksheets/sheet1.xml"))
        .or_else(|| {
            entries
                .iter()
                .find(|(n, _)| n.starts_with("xl/worksheets/") && n.ends_with(".xml"))
        })
        .map(|(_, d)| d)
        .ok_or_else(|| "XLSX 中找不到工作表".to_string())?;

    let xml = String::from_utf8_lossy(sheet_data);
    Ok(parse_worksheet_rows(&xml, &shared))
}

pub fn write_docx_from_text(title: &str, paragraphs: &[String]) -> Result<Vec<u8>, String> {
    let mut body = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>");
    body.push_str("<w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"><w:body>");
    if !title.is_empty() {
        body.push_str(&format!(
            "<w:p><w:r><w:rPr><w:b/></w:rPr><w:t xml:space=\"preserve\">{}</w:t></w:r></w:p>",
            xml_escape(title)
        ));
    }
    for p in paragraphs {
        body.push_str(&format!(
            "<w:p><w:r><w:t xml:space=\"preserve\">{}</w:t></w:r></w:p>",
            xml_escape(p)
        ));
    }
    body.push_str("</w:body></w:document>");

    let ct = concat!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>",
        "<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">",
        "<Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>",
        "<Default Extension=\"xml\" ContentType=\"application/xml\"/>",
        "<Override PartName=\"/word/document.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml\"/>",
        "</Types>"
    );
    let rels = concat!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>",
        "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">",
        "<Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"word/document.xml\"/>",
        "</Relationships>"
    );

    write_zip_bytes(&[
        ZipEntryInput { path: "[Content_Types].xml".into(), data: ct.as_bytes().to_vec() },
        ZipEntryInput { path: "_rels/.rels".into(), data: rels.as_bytes().to_vec() },
        ZipEntryInput { path: "word/document.xml".into(), data: body.into_bytes() },
    ])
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
}
