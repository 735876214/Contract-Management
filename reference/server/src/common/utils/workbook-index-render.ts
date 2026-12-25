import * as ExcelJS from 'exceljs';
import { WORKBOOK_INDEX_SHEET, type WorkbookIndexModel } from './workbook-index';

/**
 * 把「目录 / 索引」页写进已存在的 ExcelJS 工作簿（第 23 轮优化）。
 *
 * 独立函数而非注入 service：成本类 service 本来就 `await import('exceljs')` 直接建 Workbook，
 * 这里只追加一张表，不引入新的依赖注入。**必须在其它 sheet 之前调用**（ExcelJS 按顺序排 tab）。
 */
export function renderIndexSheet(wb: ExcelJS.Workbook, model: WorkbookIndexModel): ExcelJS.Worksheet {
  const thin: Partial<ExcelJS.Borders> = {
    top: { style: 'thin', color: { argb: 'FF000000' } },
    left: { style: 'thin', color: { argb: 'FF000000' } },
    bottom: { style: 'thin', color: { argb: 'FF000000' } },
    right: { style: 'thin', color: { argb: 'FF000000' } },
  };
  const ws = wb.addWorksheet(WORKBOOK_INDEX_SHEET);
  ws.columns = [{ width: 8 }, { width: 34 }, { width: 52 }, { width: 12 }];

  const titleCell = ws.getCell('A1');
  titleCell.value = model.title;
  titleCell.font = { bold: true, size: 16, name: '微软雅黑' };
  titleCell.alignment = { horizontal: 'left', vertical: 'middle' };
  ws.mergeCells('A1:D1');
  ws.getRow(1).height = 30;

  let r = 2;
  for (const m of model.meta) {
    ws.getCell(r, 1).value = m.label;
    ws.getCell(r, 1).font = { bold: true, size: 11, name: '微软雅黑' };
    ws.mergeCells(r, 1, r, 2);
    ws.getCell(r, 3).value = m.value;
    ws.getCell(r, 3).font = { size: 11, name: '微软雅黑' };
    ws.mergeCells(r, 3, r, 4);
    r += 1;
  }
  r += 1;

  const headerRow = ws.getRow(r);
  headerRow.values = ['序号', '工作表', '说明', '数据行数'];
  headerRow.font = { bold: true, size: 11, name: '微软雅黑' };
  headerRow.alignment = { horizontal: 'center', vertical: 'middle' };
  headerRow.eachCell((c) => {
    c.fill = { type: 'pattern', pattern: 'solid', fgColor: { argb: 'FFF0F0F0' } };
    c.border = thin;
  });
  headerRow.height = 22;
  ws.views = [{ state: 'frozen', ySplit: r }];
  r += 1;

  model.entries.forEach((e, i) => {
    const row = ws.getRow(r);
    row.values = [i + 1, e.name, e.desc, e.rowCount == null ? '' : e.rowCount];
    row.eachCell((c) => {
      c.font = { size: 10.5, name: '微软雅黑' };
      c.border = thin;
      c.alignment = { vertical: 'middle', wrapText: true };
    });
    r += 1;
  });

  if (model.footer) {
    r += 1;
    const footCell = ws.getCell(r, 1);
    footCell.value = model.footer;
    footCell.font = { size: 10, italic: true, name: '微软雅黑', color: { argb: 'FF808080' } };
    ws.mergeCells(r, 1, r, 4);
    footCell.alignment = { vertical: 'middle', wrapText: true };
  }

  ws.pageSetup = { paperSize: 9, orientation: 'portrait', fitToPage: true, fitToWidth: 1, fitToHeight: 0 };
  return ws;
}
