/**
 * CSV 解析（零依赖纯函数，可被 `.mts` 单测直接加载）。
 *
 * 为什么要它（第 23 轮优化）：导出侧早已有 CSV 出口（`csv.ts`，带公式注入防护），
 * 「导出 → 改 → 导回」是用户最常用的一条链路，但**导入侧只认 xlsx**——`ExcelService.parse`
 * 走 ExcelJS，喂进来一个 .csv 直接抛 "not a valid zip" 之类，用户以为文件坏了。
 * 这里补齐导入侧的 CSV 解析，使 14 个导入域自然获得 CSV 导入能力，无需各模块改。
 *
 * 口径对齐成熟实现（RFC 4180 / Python csv / PapaParse 的默认行为）：
 * - `"` 包裹的字段内可含逗号、换行；`""` 表示一个字面双引号；
 * - 行分隔兼容 `\r\n` / `\n` / `\r`；
 * - 文件头的 UTF-8 BOM（`\uFEFF`）剥掉，否则第一列表头会带一个不可见字符、匹配不到中文列名；
 * - 末尾空行忽略；**字段内**的换行不算行结束。
 */

/** 去掉 UTF-8 BOM（Excel 导出的 CSV 几乎总是带 BOM） */
function stripBom(text: string): string {
  return text.charCodeAt(0) === 0xfeff ? text.slice(1) : text;
}

/**
 * 把 CSV 文本解析成二维字符串数组。
 *
 * 采用**状态机**逐字符扫描（而非正则/split）：只有这样才能正确处理
 * 「引号字段内含逗号/换行」——用 `split(',')` 会把一句 `"甲,乙"` 拆成两列。
 */
export function parseCsv(text: string): string[][] {
  const src = stripBom(String(text ?? ''));
  const rows: string[][] = [];
  let row: string[] = [];
  let field = '';
  let inQuotes = false;
  let i = 0;

  const pushField = () => {
    row.push(field);
    field = '';
  };
  const pushRow = () => {
    pushField();
    rows.push(row);
    row = [];
  };

  while (i < src.length) {
    const ch = src[i];
    if (inQuotes) {
      if (ch === '"') {
        // 引号内的 `""` = 一个字面双引号；单个 `"` = 结束引用
        if (src[i + 1] === '"') {
          field += '"';
          i += 2;
          continue;
        }
        inQuotes = false;
        i += 1;
        continue;
      }
      field += ch;
      i += 1;
      continue;
    }
    if (ch === '"') {
      // 字段以引号开头才进入引用态；出现在中间时按字面字符处理（宽松解析）
      if (field === '') {
        inQuotes = true;
        i += 1;
        continue;
      }
      field += ch;
      i += 1;
      continue;
    }
    if (ch === ',') {
      pushField();
      i += 1;
      continue;
    }
    if (ch === '\r' || ch === '\n') {
      pushRow();
      // 吞掉 CRLF 的第二个字符
      if (ch === '\r' && src[i + 1] === '\n') i += 2;
      else i += 1;
      continue;
    }
    field += ch;
    i += 1;
  }

  // 收尾：最后一个字段/行（除非文件以换行结束，此时 row 为空要丢弃）
  if (field !== '' || row.length > 0) pushRow();

  // 去掉完全空白的行（末尾空行、以及只有逗号的空行），但不改行内空字段
  return rows.filter((r) => r.some((c) => String(c ?? '').trim() !== ''));
}
