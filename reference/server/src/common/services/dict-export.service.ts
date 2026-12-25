import { Injectable } from '@nestjs/common';
import { StyledExcelService } from './styled-excel.service';

/**
 * 列驱动的「字典翻译 + 导出」器（2026-12 共享层审计）。
 *
 * 背景：`export*` 已走 `StyledExcelService.exportTable` 渲染底座，但每个导出仍手写
 * 「列定义 → rows.map(用 dict.nameMap 把 code 翻成名称) → 调 exportTable」，`dict.nameMap`
 * 出现 22 处 / 9 文件。这里把「单 sheet 表格导出 + 指定列的字典翻译」封装成一步。
 *
 * ⚠️ 只覆盖**单 sheet 表格导出**。多 sheet 定制报表（月度盈亏 / 劳务领用盘点 / 财务封面）
 * 有合并单元格/多表/封面，不属于本器——那些仍直接用 StyledExcelService 或 ExcelJS。
 *
 * 用法：
 *   return this.dictExport.exportWithDict({
 *     sheetName: '物资基础库',
 *     title: '物资基础库',
 *     columns: [...],                       // StyledColumn[]
 *     rows,
 *     dictColumns: { unit: 'measurement_unit' }, // 列 key → 字典类型，自动 code→name
 *     totalsKeys: ['amount'],
 *   }, (t) => this.dict.nameMap(t), logoColumn);
 */
@Injectable()
export class DictExportService {
  constructor(private readonly styled: StyledExcelService) {}

  /**
   * @param opts.columns     列定义（StyledColumn[]）
   * @param opts.rows        原始行
   * @param opts.dictColumns 需要字典翻译的列：列 key → 字典类型编码
   * @param loadNameMap      `(typeCode) => Promise<Record<code, {name}>>`（一般传 dict.nameMap 的绑定）
   * @param logoColumn       表头是否用 logo 块布局
   */
  async exportWithDict(
    opts: {
      sheetName: string;
      title: string;
      brand?: string;
      columns: any[];
      rows: Record<string, any>[];
      dictColumns?: Record<string, string>;
      totalsKeys?: string[];
      totalsValues?: Record<string, number>;
      totalsLabel?: string;
    },
    loadNameMap: (typeCode: string) => Promise<Record<string, { name: string }>>,
    logoColumn = true,
  ): Promise<Buffer> {
    const { dictColumns = {}, rows, ...rest } = opts;
    let translated = rows;
    const keys = Object.keys(dictColumns);
    if (keys.length) {
      // 按「字典类型」去重后再取，避免两列共用同一字典时重复请求（2026-12 审计 P3）；
      // nameMap 本身由 DictService 缓存兜底，这里只省一次多余往返。
      const maps: Record<string, Record<string, { name: string }>> = {};
      const byType: Record<string, string[]> = {};
      for (const k of keys) (byType[dictColumns[k]] ??= []).push(k);
      await Promise.all(Object.keys(byType).map(async (t) => {
        const m = await loadNameMap(t);
        for (const k of byType[t]) maps[k] = m;
      }));
      translated = rows.map((r) => {
        const out = { ...r };
        for (const k of keys) {
          const raw = r[k];
          if (raw === null || raw === undefined || raw === '') continue;
          // 已命中字典则翻成名称，未命中保留原值（不臆造）
          out[k] = maps[k]?.[String(raw)]?.name ?? raw;
        }
        return out;
      });
    }
    return this.styled.exportTable({ ...rest, rows: translated, logoColumn });
  }
}
