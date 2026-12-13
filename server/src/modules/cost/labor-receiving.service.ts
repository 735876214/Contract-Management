import { BadRequestException, Injectable, NotFoundException } from '@nestjs/common';
import { PrismaClient } from '@prisma/client';
import { num } from '@cms/calc/numeric';
import { assertInProject, assertVersion, buildResult, paginate, versionedUpdate } from '../../common/utils/helpers';
import { pickFields } from '../../common/pick-fields';
import { round2 } from '@cms/calc/money';
import { LABOR_RECEIVING_DOC_STATUS } from '../../constants/statuses';
import {
  averageUnitPrice,
  deriveReceivingRow,
  laborMaterialKey,
  laborReceivingReceiptWhere,
  laborRowKey,
  parseLaborRowKey,
  type DeriveReceivingInput,
} from './labor-receiving';
import { periodKeyOf, startDayOf, periodLabel } from '../../domain/settlement-period';
import { keywordWhere } from '../../common/utils/list-where';

/**
 * 分包单位领用**单据**（附件需求 2026-10-17 第二批单据化；一单 = 分包单位 × 结算期）。
 *
 * - 头表 `LaborReceivingDoc`（docNo 自动生成、劳务合同名称、状态）；明细行 `LaborReceivingSummary`
 *   挂 `docId`（落库的只有手填字段：退库/盘点/设计量开累/损耗率/备注）。
 * - **本期领用数量与平均单价每次读取时从收领单明细实时聚合**（按 `subcontractorId` 关联 +
 *   收领单**领用单位** = 该分包商；平均单价取**截至该期末**的加权均价，后续期补录不会追溯
 *   改写已生成期）——「上期末累计」按期链式推出（首期 0）。
 * - **平均单价只读**：落库行不保存单价，客户端回传的 `unitPrice` 一律忽略。
 * - 派生列全部走 `deriveReceivingRow()`，不许就地写算式。
 */

/** 明细行可写字段（自动聚合字段不接受直传；平均单价由收领单聚合派生，故不在白名单） */
const DETAIL_FIELDS = [
  'materialName', 'spec', 'unit',
  'designQtyCum', 'lossRate', 'returnQty', 'stockTakeQty', 'remark',
];

@Injectable()
export class LaborReceivingService {
  constructor(private prisma: PrismaClient) {}

  /** 分包单位下拉（分包商库主数据）+ 已有单据的结算期列表（月度盈亏「新增」用） */
  async options(projectId: string) {
    const [subcontractors, docs, summaries] = await Promise.all([
      // @no-limit: 分包商下拉=本项目 + 全局共享主数据，选择项必须全量
      this.prisma.subcontractor.findMany({
        where: { OR: [{ projectId }, { projectId: null }] },
        select: { id: true, name: true },
        orderBy: { name: 'asc' },
      }),
      // @no-limit: distinct 结算期，量级=月数
      this.prisma.laborReceivingDoc.findMany({
        where: { projectId },
        distinct: ['period'],
        select: { period: true },
      }),
      // 兼容单据化之前直接落 Summary 的历史数据（若有）
      // @no-limit: 同上：兼容单据化之前的历史 Summary，distinct 结算期
      this.prisma.laborReceivingSummary.findMany({
        where: { projectId },
        distinct: ['period'],
        select: { period: true },
      }),
    ]);
    const periods = Array.from(new Set([...docs, ...summaries].map((p) => p.period)))
      .filter(Boolean)
      .sort()
      .reverse();
    return { subcontractors, periods };
  }

  // ==================== 单据 ====================

  /** 单据列表（keyword：单号/分包商/合同名；period 过滤；updatedAt 倒序） */
  async listDocs(query: any = {}, projectId: string) {
    const { skip, take } = paginate(query);
    const where: any = { projectId };
    if (query.period) where.period = query.period;
    if (query.status) where.status = query.status;
    const kw = keywordWhere(['docNo', 'subcontractorName', 'contractName'], query.keyword);
    if (kw) where.OR = kw.OR;
    const [rows, total] = await Promise.all([
      this.prisma.laborReceivingDoc.findMany({
        where, skip, take,
        orderBy: { updatedAt: 'desc' },
        include: { _count: { select: { details: true } } },
      }),
      this.prisma.laborReceivingDoc.count({ where }),
    ]);
    return buildResult(
      rows.map((r) => this.serializeDoc(r, (r as any)._count?.details ?? 0)),
      total,
      query,
    );
  }

  /** 新建单据：校验台账存在 + 同分包单位同期防重；docNo 自动生成 */
  async createDoc(data: any, projectId: string, user: any) {
    const subcontractorId = String(data?.subcontractorId || '');
    const period = String(data?.period || '').trim();
    if (!subcontractorId) throw new BadRequestException('请选择分包单位');
    if (!/^\d{4}-\d{2}$/.test(period)) throw new BadRequestException('请选择结算期（YYYY-MM）');
    // 分包单位取自「分包商库」主数据（本项目 + 全局共享），不再取自劳务授权台账
    const sub = await this.prisma.subcontractor.findFirst({
      where: { id: subcontractorId, OR: [{ projectId }, { projectId: null }] },
    });
    if (!sub || sub.status !== 1) throw new BadRequestException('所选分包单位不存在或已停用');
    const dup = await this.prisma.laborReceivingDoc.findUnique({
      where: { projectId_subcontractorId_period: { projectId, subcontractorId, period } },
    });
    if (dup) throw new BadRequestException(`该分包单位 ${period} 期已有领用单据（${dup.docNo}）`);
    // 并发下两人同时开单会拿到同一流水号：靠 @@unique([projectId, docNo]) 挡下后重取号
    for (let attempt = 0; attempt < 3; attempt += 1) {
      const docNo = await this.nextDocNo(projectId, period);
      try {
        const created = await this.prisma.laborReceivingDoc.create({
          data: {
            projectId,
            docNo,
            subcontractorId,
            subcontractorName: sub.name,
            period,
            contractName: String(data?.contractName || '').trim() || null,
            // JwtUser 只有 userId（第 13/14 轮审计：原来写 user?.id，创建人恒为 null）
        createdBy: user?.userId || user?.id || null,
          },
        });
        return this.serializeDoc(created);
      } catch (e: any) {
        if (e?.code !== 'P2002') throw e;
        if (attempt === 2) {
          // 并发下也可能是「同分包单位同期」被别人抢先建了：给出可读原因，而不是 Prisma 原文
          const dupNow = await this.prisma.laborReceivingDoc.findUnique({
            where: { projectId_subcontractorId_period: { projectId, subcontractorId, period } },
          });
          if (dupNow) throw new BadRequestException(`该分包单位 ${period} 期已有领用单据（${dupNow.docNo}）`);
          throw new BadRequestException('单据编号生成失败，请稍后重试');
        }
      }
    }
    throw new BadRequestException('单据编号生成失败，请稍后重试');
  }

  /** 单据详情：头 + 明细（含收领单自动聚合列与派生列） */
  async docDetail(id: string, projectId?: string) {
    const doc = assertInProject(
      await this.prisma.laborReceivingDoc.findUnique({ where: { id } }),
      projectId,
      '领用单据不存在',
    );
    const rows = await this.mergeDocRows(doc);
    return { ...this.serializeDoc(doc), details: rows };
  }

  /** 更新单据：头字段 + 明细批量 upsert（乐观锁在头记录上） */
  async updateDoc(id: string, data: any, projectId?: string) {
    const doc = assertInProject(
      await this.prisma.laborReceivingDoc.findUnique({ where: { id } }),
      projectId,
      '领用单据不存在',
    );
    assertVersion(doc, data);
    const payload: any = pickFields(data, ['contractName', 'status', 'remark'], { label: '领用单据' });
    if (payload.contractName !== undefined) {
      payload.contractName = String(payload.contractName || '').trim() || null;
    }
    if (payload.status !== undefined && !Object.values(LABOR_RECEIVING_DOC_STATUS).includes(payload.status)) {
      throw new BadRequestException('单据状态不合法（仅支持 DRAFT / COMPLETED）');
    }
    // version 由 versionedUpdate 原子 +1（条件写入），不再手算
    /**
     * 头 + 明细同一事务（第 6 轮审计）：原来是「先更新头（version 已 +1）再逐行 upsert」，
     * 中途失败会留下「头改了、明细只写一半」，而 version 已经推进 → 用户重试直接 409，
     * 只能手工修数据。
     */
    await this.prisma.$transaction(async (tx) => {
      await versionedUpdate(tx.laborReceivingDoc, id, doc.version, payload);
      if (Array.isArray(data?.details)) {
        if (data.details.length > 500) throw new BadRequestException('单次最多保存 500 行明细');
        for (const d of data.details) {
          await this.upsertDetail(doc, d, tx);
        }
      }
    }, { timeout: 60000 });
    return this.docDetail(id, projectId);
  }

  async removeDoc(id: string, projectId?: string) {
    assertInProject(await this.prisma.laborReceivingDoc.findUnique({ where: { id } }), projectId, '领用单据不存在');
    await this.prisma.laborReceivingDoc.delete({ where: { id } });
    return true;
  }

  /** 明细行 upsert（按 docId+材料+规格 定位；spec 空串与唯一键同口径） */
  private async upsertDetail(
    doc: {
      id: string;
      projectId: string;
      subcontractorId: string;
      subcontractorName: string;
      period: string;
      createdBy?: string | null;
    },
    d: any,
    /** 事务客户端：与头记录更新同生共死 */
    db: any = this.prisma,
  ) {
    const row: any = pickFields(d, DETAIL_FIELDS, { label: '领用明细行' });
    // 与聚合侧同一规范化：不 trim 会让「钢筋」与「钢筋 」拆成两行（唯一键按名称+规格+单位）
    row.materialName = String(row.materialName ?? '').trim();
    if (!row.materialName) throw new BadRequestException('物资名称不能为空');
    row.spec = String(row.spec ?? '').trim();
    row.unit = String(row.unit ?? '').trim();
    ['designQtyCum', 'lossRate', 'returnQty', 'stockTakeQty'].forEach((f) => {
      if (row[f] !== undefined) row[f] = num(row[f]);
    });
    // 单位是行身份的一部分：换单位会让旧行（连同手填值）孤立，必须拒绝而不是静默新建
    if (d?.id) {
      const byId = await db.laborReceivingSummary.findUnique({ where: { id: String(d.id) } });
      if (!byId || byId.docId !== doc.id) throw new NotFoundException('领用明细行不存在');
      if (String(byId.unit ?? '').trim() !== row.unit) {
        throw new BadRequestException('计量单位不可修改；如需按新单位登记，请新增一行');
      }
    }
    const where = {
      docId_materialName_spec_unit: {
        docId: doc.id,
        materialName: row.materialName,
        spec: row.spec,
        unit: row.unit,
      },
    } as any;
    const existing = await db.laborReceivingSummary.findUnique({ where });
    if (existing) {
      if (d?.version != null) assertVersion(existing, d);
      const { materialName, spec, unit, ...editable } = row;
      void materialName; void spec; void unit;
      await db.laborReceivingSummary.update({
        where,
        data: { ...editable, version: existing.version + 1 },
      });
    } else {
      await db.laborReceivingSummary.create({
        data: {
          ...row,
          docId: doc.id,
          projectId: doc.projectId,
          subcontractorId: doc.subcontractorId,
          subcontractorName: doc.subcontractorName,
          period: doc.period,
          // 明细行的创建人跟随表头（原来写 `undefined`，等于恒为空；第 13/14 轮审计）
          createdBy: doc.createdBy ?? null,
        },
      });
    }
  }

  /**
   * 单据编号：LRD-YYYYMM-4 位流水（按项目+月份取 max+1）。
   * 按字符串倒序取 max 只在定长序号成立，流水破 9999 后 5 位编号会排到 4 位前面，
   * 于是反复分配到已达上限的号 → 这里取回全部同前缀编号、按数值取 max。
   */
  private async nextDocNo(projectId: string, period: string): Promise<string> {
    const ym = period.replace('-', '');
    const prefix = `LRD-${ym}-`;
    // @no-limit: 只取本项目当月的领用单编号（单月单据数），用于算下一个流水号
    const rows = await this.prisma.laborReceivingDoc.findMany({
      where: { projectId, docNo: { startsWith: prefix } },
      select: { docNo: true },
    });
    const seq =
      rows.reduce((max, r) => {
        const n = parseInt(String(r.docNo).slice(prefix.length), 10);
        return Number.isFinite(n) && n > max ? n : max;
      }, 0) + 1;
    return `${prefix}${String(seq).padStart(4, '0')}`;
  }

  /**
   * 合并读取单据明细：已存行 + 收领单自动聚合（本期领用/单价）+ 派生列。
   * 聚合与「上期末累计」链与单据化前完全同口径。
   */
  private async mergeDocRows(doc: {
    id: string; projectId: string; subcontractorId: string; period: string;
  }) {
    const startDay = await this.projectStartDay(doc.projectId);
    const agg = await this.aggregateReceipts(doc.projectId, doc.subcontractorId, startDay);
    const saved = await this.prisma.laborReceivingSummary.findMany({
      where: { docId: doc.id },
      orderBy: [{ materialName: 'asc' }, { spec: 'asc' }],
    });
    // 上期末累计链需要**该分包单位全部期间**的已存行（含其他单据的）
    const history = await this.prisma.laborReceivingSummary.findMany({
      where: { projectId: doc.projectId, subcontractorId: doc.subcontractorId },
      orderBy: [{ period: 'asc' }, { materialName: 'asc' }],
    });
    return this.buildRows(doc.period, saved, agg, history);
  }

  /**
   * 由已取好的聚合/历史数据算某一期的行（`mergeDocRows` 的内核）。
   *
   * 抽出来是为了「导出时把以前各期扣款累加」只查一次库：
   * 逐期调 `mergeDocRows` 会让每期都重跑 `aggregateReceipts` 与历史查询，
   * 导出第 N 期就多付 N 次全量扫表（导出/归档开销随期数平方增长）。
   */
  private buildRows(period: string, saved: any[], agg: any, allHistory: any[]): any[] {
    // `buildPrevCumMap` 内部只取 < period 的期，故这里传全量历史即可
    const history = allHistory.filter((r) => String(r.period) < period);
    const prevCumByMat = this.buildPrevCumMap(history, agg.receivedByPeriod, period);
    const periodRows = agg.receivedByPeriod.get(period) ?? new Map();
    const avgPriceByKey = this.avgPriceThrough(agg.priceByPeriod, period);
    const unitByMaterial = this.unitByMaterial(agg.receivedByPeriod);
    const savedByKey = this.pickPreferredByKey(saved, unitByMaterial);
    const keys = new Set<string>([...periodRows.keys(), ...savedByKey.keys()]);
    const list: any[] = [];
    let sort = 0;
    for (const key of keys) {
      const { materialName, spec, unit } = parseLaborRowKey(key);
      const savedRow = savedByKey.get(key);
      const auto = periodRows.get(key);
      const receivedQty = auto?.qty ?? null;
      // 平均单价只读：截至该期末的加权均价（后续期补录不追溯改写历史期）
      const unitPrice = avgPriceByKey.get(key) ?? null;
      const input: DeriveReceivingInput = {
        prevCum: prevCumByMat.get(key) ?? 0,
        receivedQty,
        returnQty: savedRow?.returnQty != null ? Number(savedRow.returnQty) : null,
        stockTakeQty: savedRow?.stockTakeQty != null ? Number(savedRow.stockTakeQty) : null,
        designQtyCum: savedRow?.designQtyCum != null ? Number(savedRow.designQtyCum) : null,
        lossRate: savedRow?.lossRate != null ? Number(savedRow.lossRate) : null,
        unitPrice,
      };
      const derived = deriveReceivingRow(input);
      list.push({
        key,
        sort: sort++,
        id: savedRow?.id ?? null,
        version: savedRow?.version ?? 0,
        prevCum: prevCumByMat.get(key) ?? 0,
        materialName,
        spec,
        unit: unit || auto?.unit || savedRow?.unit || null,
        receivedQty, // 本期领用（自动，只读）
        unitPrice,
        designQtyCum: input.designQtyCum,
        lossRate: input.lossRate,
        returnQty: input.returnQty,
        stockTakeQty: input.stockTakeQty,
        remark: savedRow?.remark ?? '',
        ...derived,
      });
    }
    return list;
  }

  // ==================== 导出（三张 sheet：盘点 / 月度汇总 / 节超分析，按表样） ====================

  /** 导出文件名（controller 用；避免直接读 service 私有 prisma） */
  async exportMeta(docId: string, projectId?: string) {
    const doc = assertInProject(
      await this.prisma.laborReceivingDoc.findUnique({
        where: { id: docId },
        select: { projectId: true, subcontractorName: true, period: true },
      }),
      projectId,
      '领用单据不存在',
    );
    return { fileName: `${doc.subcontractorName || '分包单位'}-${doc.period || ''}-盘点领用表.xlsx` };
  }

  async exportWorkbook(docId: string, projectId?: string): Promise<Buffer> {
    const ExcelJS = await import('exceljs');
    const doc: any = assertInProject(
      await this.prisma.laborReceivingDoc.findUnique({
        where: { id: docId },
      }),
      projectId,
      '领用单据不存在',
    );
    const rows: any[] = await this.mergeDocRows(doc);
    const project = await this.prisma.project.findUnique({ where: { id: doc.projectId } });
    const periodLabelText = periodLabel(doc.period);

    const wb = new ExcelJS.Workbook();

    // ---- Sheet0 目录（第 23 轮优化）：三表工作簿开头放索引页，先算好各表名再写目录页（必须最先 addWorksheet） ----
    const { buildWorkbookIndex } = await import('../../common/utils/workbook-index');
    const { renderIndexSheet } = await import('../../common/utils/workbook-index-render');
    renderIndexSheet(
      wb,
      buildWorkbookIndex({
        title: `分包单位领用汇总表 · 目录（${doc.subcontractorName || '-'}｜${periodLabelText}）`,
        meta: [
          { label: '项目', value: project?.name },
          { label: '劳务队', value: doc.subcontractorName },
          { label: '劳务合同', value: doc.contractName },
          { label: '结算期', value: periodLabelText },
          { label: '物资行数', value: String(rows.length) },
        ],
        entries: [
          { name: '月度库存盘点表', desc: '劳务队本月库存实盘数量（CSCEC-SW-B40807）', rowCount: rows.length },
          { name: '领用物资月度汇总表', desc: '本期领用/退库/净领数量（CSCEC-SW-B40805）', rowCount: rows.length },
          { name: '甲供材节超分析表', desc: '设计量/损耗/实耗/节超与结算扣款（图三）', rowCount: rows.length },
        ],
        footer: '本工作簿由「成本管理 · 分包单位领用汇总」生成；表格为系统导出时最新数据。',
      }),
    );

    // ---- Sheet1 图四：劳务队月度库存盘点表 ----
    const ws1 = wb.addWorksheet('月度库存盘点表');
    ws1.mergeCells('A1:D1');
    ws1.getCell('A1').value = '中国建筑项目管理表格';
    ws1.getCell('A1').font = { size: 16, bold: true };
    ws1.getCell('A1').alignment = { horizontal: 'center' };
    ws1.mergeCells('A2:D2');
    ws1.getCell('A2').value = '劳务队月度库存盘点表';
    ws1.getCell('A2').font = { size: 14, bold: true };
    ws1.getCell('A2').alignment = { horizontal: 'center' };
    ws1.getCell('E2').value = '表格编号';
    ws1.getCell('F2').value = 'CSCEC-SW-B40807';
    ws1.getRow(3).values = ['项目名称', project?.name ?? '', `${periodLabelText}1日11时`];
    ws1.getRow(4).values = ['劳务队名称', doc.subcontractorName];
    ws1.getRow(5).values = ['序号', '物资名称', '规格型号', '单位', '本月库存', '备注'];
    ws1.getRow(5).font = { bold: true };
    rows.forEach((r, i) => {
      ws1.getRow(i + 6).values = [
        i + 1, r.materialName, r.spec ?? '', r.unit ?? '',
        r.stockTakeQty == null ? null : Number(r.stockTakeQty), r.remark ?? '',
      ];
    });
    const foot1 = rows.length + 7;
    ws1.getRow(foot1).values = ['分包商材料员：', '', '', '', '', '日期：'];
    ws1.getRow(foot1 + 2).values = ['项目盘点小组成员：', '', '', '', '', '日期：'];
    ws1.columns.forEach((c) => (c.width = 16));

    // ---- Sheet2 图二：劳务队领用物资月度汇总表 ----
    const ws2 = wb.addWorksheet('领用物资月度汇总表');
    ws2.mergeCells('A1:F1');
    ws2.getCell('A1').value = '中国建筑 项目管理表格';
    ws2.getCell('A1').font = { size: 16, bold: true };
    ws2.getCell('A1').alignment = { horizontal: 'center' };
    ws2.mergeCells('A2:F2');
    ws2.getCell('A2').value = '劳务队领用物资月度汇总表';
    ws2.getCell('A2').font = { size: 14, bold: true };
    ws2.getCell('A2').alignment = { horizontal: 'center' };
    ws2.getCell('G2').value = '表格编号';
    ws2.getCell('H2').value = 'CSCEC-SW-B40805';
    ws2.getRow(3).values = ['项目名称', project?.name ?? '', '', `${periodLabelText}`, '', ''];
    ws2.getRow(4).values = ['劳务队名称', doc.subcontractorName, '', '劳务合同名称', doc.contractName ?? '', ''];
    ws2.getRow(5).values = ['序号', '物资名称', '规格型号', '单位', '上期末累计-数量', '本期领用数量', '本期退库数量', '净领数量', '备注'];
    ws2.getRow(5).font = { bold: true };
    rows.forEach((r, i) => {
      ws2.getRow(i + 6).values = [
        i + 1, r.materialName, r.spec ?? '', r.unit ?? '',
        r.prevCum, r.receivedQty, r.returnQty, r.netQty, r.remark ?? '',
      ];
    });
    const foot2 = rows.length + 7;
    ws2.getRow(foot2).values = ['合计'];
    ws2.getRow(foot2 + 2).values = [
      `以上数据为分包商 ${doc.subcontractorName} 在 ${periodLabelText} 期间与本项目部发生的所有领用业务。`,
    ];
    ws2.getRow(foot2 + 4).values = ['分包商名称（盖章）', '', '项目部级', '', '审签栏', '日期'];
    ws2.getRow(foot2 + 5).values = ['', '', '', '材料工程师', '', ''];
    ws2.getRow(foot2 + 6).values = ['', '', '', '物资部经理', '', ''];
    ws2.getRow(foot2 + 7).values = ['', '', '', '商务经理', '', ''];
    ws2.getRow(foot2 + 8).values = ['分包商核权材料员：', '', '', '项目经理', '', ''];
    ws2.getRow(foot2 + 9).values = ['日期', '', '', '', '', ''];
    ws2.columns.forEach((c) => (c.width = 15));

    // ---- Sheet3 图三：甲方供应材料节超统计表 ----
    const ws3 = wb.addWorksheet('甲供材节超分析表');
    ws3.getCell('A1').value = '甲方供应材料节超统计表';
    ws3.getCell('A1').font = { size: 16, bold: true };
    ws3.getCell('A1').alignment = { horizontal: 'center' };
    ws3.getRow(2).values = [`日期：${periodLabelText}1日`];
    ws3.getRow(3).values = ['工程名称', project?.name ?? '', '', '合同编号', doc.contractName ?? ''];
    ws3.getRow(4).values = ['劳务单位', doc.subcontractorName];
    ws3.getRow(5).values = [
      '序号', '材料名称', '规格型号', '单位', '单价(元)', '扣款单价(元)',
      '设计量-至本期末开累', '损耗率%', '小计(含损耗)',
      '至本期末开累用量', '库存', '实耗', '节(-)超(+)量', '结算扣款(元)', '实际损耗率%', '备注',
    ];
    ws3.getRow(5).font = { bold: true };
    rows.forEach((r, i) => {
      ws3.getRow(i + 6).values = [
        i + 1, r.materialName, r.spec ?? '', r.unit ?? '',
        r.unitPrice, r.deductPrice, r.designQtyCum, r.lossRate, r.designSubtotal,
        r.usedCum, r.stockTakeQty, r.actualUse, r.saveOver, r.deductAmount,
        r.actualLossRate == null ? null : r.actualLossRate * 100, r.remark ?? '',
      ];
    });
    // 底部三行扣款合计（本期 = Σ扣款；上期 = 上一期同分包单位单据；开累 = 上期开累 + 本期）
    const deductThis = rows.reduce((s, r) => s + (r.deductAmount ?? 0), 0);
    // 「至上期末开累」= 以前**全部**结算期的扣款之和（只取紧邻上一张会把第三期起的开累算少）
    const prevDocs = await this.prisma.laborReceivingDoc.findMany({
      where: { projectId: doc.projectId, subcontractorId: doc.subcontractorId, period: { lt: doc.period } },
      orderBy: { period: 'asc' },
    });
    let deductPrev = 0;
    if (prevDocs.length) {
      // 一次取库：聚合（含全部收领单）与历史已存行只查一次，逐期只做内存计算
      const startDay = await this.projectStartDay(doc.projectId);
      const agg = await this.aggregateReceipts(doc.projectId, doc.subcontractorId, startDay);
      const allSaved = await this.prisma.laborReceivingSummary.findMany({
        where: { projectId: doc.projectId, subcontractorId: doc.subcontractorId },
        orderBy: [{ period: 'asc' }, { materialName: 'asc' }],
      });
      for (const p of prevDocs) {
        const savedForPeriod = allSaved.filter((r) => r.period === p.period);
        const prevRows = this.buildRows(p.period, savedForPeriod, agg, allSaved);
        deductPrev += prevRows.reduce((sum, r) => sum + (r.deductAmount ?? 0), 0);
      }
    }
    const foot3 = rows.length + 6;
    ws3.getRow(foot3).values = ['至本期末开累扣款（元）', '', '', '', '', '', '', '', '', '', '', '', '', round2(deductPrev + deductThis)];
    ws3.getRow(foot3).font = { bold: true };
    ws3.getRow(foot3 + 1).values = ['至上期末开累扣款（元）', '', '', '', '', '', '', '', '', '', '', '', '', round2(deductPrev)];
    ws3.getRow(foot3 + 1).font = { bold: true };
    ws3.getRow(foot3 + 2).values = ['本期扣款（元）', '', '', '', '', '', '', '', '', '', '', '', '', round2(deductThis)];
    ws3.getRow(foot3 + 2).font = { bold: true };
    ws3.getRow(foot3 + 4).values = ['劳务单位负责人：'];
    ws3.getRow(foot3 + 6).values = ['项目部', '物资设备部：', '', '合约部：', '', '财务部：'];
    ws3.columns.forEach((c) => (c.width = 15));

    return Buffer.from(await wb.xlsx.writeBuffer());
  }

  /**
   * 某分包单位某结算期的**节超快照行**（月度盈亏分析明细的取数入口；
   * 与 mergeDocRows 同源的派生口径，只是返回精简结构）。
   */
  async periodSnapshotRows(subcontractorId: string, period: string, projectId: string) {
    const startDay = await this.projectStartDay(projectId);
    const agg = await this.aggregateReceipts(projectId, subcontractorId, startDay);
    const saved = await this.prisma.laborReceivingSummary.findMany({
      where: { projectId, subcontractorId: subcontractorId },
      orderBy: [{ period: 'asc' }, { materialName: 'asc' }],
    });
    const prevCumByMat = this.buildPrevCumMap(saved, agg.receivedByPeriod, period);
    const periodRows = agg.receivedByPeriod.get(period) ?? new Map();
    const avgPriceByKey = this.avgPriceThrough(agg.priceByPeriod, period);
    const savedPeriodRows = saved.filter((r) => r.period === period);
    // 本期的行键统一用**材料+规格+单位**：自动聚合桶与已存行同形状，
    // 含期的三段键只用于查「上期末累计」，不能混进 rows/keys（否则 parseLaborRowKey 会把期间当材料名）
    const savedByMat = this.pickPreferredByKey(savedPeriodRows, this.unitByMaterial(agg.receivedByPeriod));
    const keys = new Set<string>([...periodRows.keys(), ...savedByMat.keys()]);
    const out: any[] = [];
    for (const key of keys) {
      const { materialName, spec, unit } = parseLaborRowKey(key);
      const savedRow = savedByMat.get(key);
      const auto = periodRows.get(key);
      const receivedQty = auto?.qty ?? null;
      // 平均单价只读：截至该期末的加权均价（后续期补录不追溯改写历史期）
      const unitPrice = avgPriceByKey.get(key) ?? null;
      const derived = deriveReceivingRow({
        prevCum: prevCumByMat.get(key) ?? 0,
        receivedQty,
        returnQty: savedRow?.returnQty != null ? Number(savedRow.returnQty) : null,
        stockTakeQty: savedRow?.stockTakeQty != null ? Number(savedRow.stockTakeQty) : null,
        designQtyCum: savedRow?.designQtyCum != null ? Number(savedRow.designQtyCum) : null,
        lossRate: savedRow?.lossRate != null ? Number(savedRow.lossRate) : null,
        unitPrice,
      });
      out.push({
        subcontractorId: subcontractorId,
        materialName,
        spec: spec ?? '',
        unit: unit || auto?.unit || savedRow?.unit || null,
        unitPrice,
        entryQty: derived.usedCum, // 进场量 = 至本期末累计领用
        designQty: savedRow?.designQtyCum != null ? Number(savedRow.designQtyCum) : null,
        lossRate: savedRow?.lossRate != null ? Number(savedRow.lossRate) : null,
        theoryUseQty: derived.designSubtotal,
        actualUseQty: derived.actualUse,
        stockQty: savedRow?.stockTakeQty != null ? Number(savedRow.stockTakeQty) : null,
        saveOverQty: derived.saveOver,
        remark: savedRow?.remark ?? '',
      });
    }
    return out;
  }

  // ==================== 私有 ====================

  private async projectStartDay(projectId: string): Promise<number> {
    const project = await this.prisma.project.findUnique({
      where: { id: projectId },
      select: { settlementStartDate: true },
    });
    return startDayOf(project?.settlementStartDate ?? null);
  }

  /**
   * 收领单明细聚合（按 `subcontractorId` 关联——不按名称）：
   * - `receivedByPeriod`：期标签 → (材料key → 本期领用数量/单位)；
   * - `priceByPeriod`：期标签 → (材料key → Σ税前总价 / Σ数量)，由 `avgPriceThrough()` 按目标期累加。
   *
   * ⚠️ 只认**领用单位 = 该分包商**的收领单（见 `laborReceivingReceiptWhere()`）：
   * 分包商出现在供应侧时它是供货方，不是领用方，不能算进它的领用。
   */
  private async aggregateReceipts(projectId: string, subcontractorId: string, startDay: number) {
    // @no-limit: 月度汇总要扫该分包商全部领用单再按期聚合（where 由 laborReceivingReceiptWhere 组装）
    const orders = await this.prisma.receiptOrder.findMany({
      where: laborReceivingReceiptWhere(projectId, subcontractorId),
      select: {
        id: true, orderDate: true,
        details: { select: { materialName: true, specModel: true, unit: true, receivedQty: true, priceBeforeTax: true } },
      },
    });
    const receivedByPeriod = new Map<string, Map<string, { qty: number; unit: string | null }>>();
    const priceByPeriod = new Map<string, Map<string, { total: number; qty: number; unit: string | null }>>();
    for (const o of orders) {
      const period = o.orderDate ? periodKeyOf(startDay, o.orderDate) : null;
      if (!period) continue;
      let bucket = receivedByPeriod.get(period);
      if (!bucket) receivedByPeriod.set(period, (bucket = new Map()));
      let priceBucket = priceByPeriod.get(period);
      if (!priceBucket) priceByPeriod.set(period, (priceBucket = new Map()));
      for (const d of o.details) {
        const name = String(d.materialName || '').trim();
        if (!name) continue;
        const specKey = String(d.specModel ?? '').trim();
        const unitKey = String(d.unit ?? '').trim();
        const key = laborRowKey(name, specKey, unitKey);
        // 未填实收 ≠ 0（三态契约）：不参与数量桶，也不参与加权平均
        const qty = num(d.receivedQty);
        if (qty == null) continue;
        const price = num(d.priceBeforeTax);
        const hit = bucket.get(key);
        if (hit) hit.qty += qty;
        else bucket.set(key, { qty, unit: d.unit ?? null });
        if (price != null) {
          const p = priceBucket.get(key) ?? { total: 0, qty: 0, unit: d.unit ?? null };
          p.total += qty * price;
          p.qty += qty;
          priceBucket.set(key, p);
        }
      }
    }
    return { receivedByPeriod, priceByPeriod };
  }

  /**
   * 截至 `throughPeriod`（含）的材料平均单价：只累加 ≤ 该期的收领单。
   *
   * 为什么不是「全期间」：后期补录的收领单会把已生成期的单价、扣款**追溯改写**，
   * 与「单据一经生成口径不变」相抵。用截至本期累计既保留历史稳定性，又比只看本期更稳
   * （本期没有有价领用的材料仍能取到历史均价）。
   */
  private avgPriceThrough(
    priceByPeriod: Map<string, Map<string, { total: number; qty: number }>>,
    throughPeriod: string,
  ): Map<string, number> {
    const totals = new Map<string, { total: number; qty: number }>();
    for (const [period, byKey] of priceByPeriod) {
      if (period > throughPeriod) continue;
      for (const [key, p] of byKey) {
        const acc = totals.get(key) ?? { total: 0, qty: 0 };
        acc.total += p.total;
        acc.qty += p.qty;
        totals.set(key, acc);
      }
    }
    const out = new Map<string, number>();
    for (const [key, p] of totals) {
      const avg = averageUnitPrice(p.total, p.qty);
      if (avg != null) out.set(key, avg);
    }
    return out;
  }

  /**
   * 目标期期初开累：J(目标期) = Σ 历史期（领用 − 退库），首期 0。
   *
   * ⚠️ 返回的键是**材料键 rowKey(materialName, spec, unit)**（不含期间），与 `mergeDocRows()` /
   * `periodSnapshotRows()` 的行键同形状。此前这里用含期的三段键建 map、调用方却用两段键查，
   * 导致上期开累恒为 0（跨期只累加了上一期退库）；同时 `aggregateReceipts()` 的桶一直是
   * 两段键，旧代码却按三段键去取自动领用量，也同样取不到。
   *
   * 历史期同时遍历「已存行」与「收领单自动聚合」，保证没有手填行的历史期领用也计入开累；
   * 期间标签为 `YYYY-MM`，字符串序即时间序。
   */
  private buildPrevCumMap(
    saved: any[],
    receivedByPeriod: Map<string, Map<string, { qty: number; unit?: string | null }>>,
    targetPeriod: string,
  ): Map<string, number> {
    const cumByMat = new Map<string, number>();
    const unitByMaterial = this.unitByMaterial(receivedByPeriod);
    const periods = new Set<string>([...saved.map((r) => r.period), ...receivedByPeriod.keys()]);
    const ordered = Array.from(periods)
      .filter((p) => p && p < targetPeriod)
      .sort();
    for (const period of ordered) {
      const savedByMat = new Map<string, any>();
      for (const r of saved) {
        if (r.period !== period) continue;
        const k = this.resolvedSavedKey(r, unitByMaterial);
        const prev = savedByMat.get(k);
        if (!prev || (!String(prev.unit ?? '').trim() && String(r.unit ?? '').trim())) savedByMat.set(k, r);
      }
      const autoRows = receivedByPeriod.get(period) ?? new Map<string, { qty: number }>();
      const matKeys = new Set<string>([...savedByMat.keys(), ...autoRows.keys()]);
      for (const matKey of matKeys) {
        const received = autoRows.get(matKey)?.qty ?? 0;
        const ret = savedByMat.get(matKey)?.returnQty != null ? Number(savedByMat.get(matKey).returnQty) : 0;
        cumByMat.set(matKey, (cumByMat.get(matKey) ?? 0) + received - ret);
      }
    }
    return cumByMat;
  }

  /**
   * 聚合桶里出现过的单位（按材料+规格聚合）。
   * 历史空单位行回落到聚合单位时用：某材料只有一个聚合单位时，把 '' 行挂到该单位上，避免幽灵行。
   */
  private unitByMaterial(
    receivedByPeriod: Map<string, Map<string, { qty: number; unit?: string | null }>>,
  ): Map<string, Set<string>> {
    const out = new Map<string, Set<string>>();
    for (const bucket of receivedByPeriod.values()) {
      for (const [key, v] of bucket) {
        const { materialName, spec, unit } = parseLaborRowKey(key);
        const u = String(unit || v.unit || '').trim();
        if (!u) continue;
        const mk = laborMaterialKey(materialName, spec);
        const set = out.get(mk) ?? new Set<string>();
        set.add(u);
        out.set(mk, set);
      }
    }
    return out;
  }

  /** 已存行的实际键：空单位且聚合侧只有一个单位时回落到该单位 */
  private resolvedSavedKey(row: any, unitByMaterial: Map<string, Set<string>>): string {
    const materialName = String(row.materialName ?? '').trim();
    const spec = String(row.spec ?? '').trim();
    const unit = String(row.unit ?? '').trim();
    if (unit) return laborRowKey(materialName, spec, unit);
    const units = unitByMaterial.get(laborMaterialKey(materialName, spec));
    const only = units && units.size === 1 ? [...units][0] : '';
    return laborRowKey(materialName, spec, only);
  }

  /** 同一 key 有多行时优先保留「有单位」的行（历史 '' 行只是回填前的残留） */
  private pickPreferredByKey(rows: any[], unitByMaterial: Map<string, Set<string>>): Map<string, any> {
    const out = new Map<string, any>();
    for (const r of rows) {
      const k = this.resolvedSavedKey(r, unitByMaterial);
      const prev = out.get(k);
      if (!prev || (!String(prev.unit ?? '').trim() && String(r.unit ?? '').trim())) out.set(k, r);
    }
    return out;
  }

  /** 单据期标签为 fullKey（含期）；行内键不含期 */
  private serializeDoc(r: any, detailCount?: number) {
    return {
      id: r.id,
      docNo: r.docNo,
      subcontractorId: r.subcontractorId,
      subcontractorName: r.subcontractorName,
      period: r.period,
      contractName: r.contractName ?? '',
      status: r.status,
      remark: r.remark ?? '',
      detailCount: detailCount ?? r._count?.details ?? undefined,
      version: r.version,
      createdAt: r.createdAt,
      updatedAt: r.updatedAt,
    };
  }
}
