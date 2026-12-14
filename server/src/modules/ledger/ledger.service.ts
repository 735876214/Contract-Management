import { Injectable } from '@nestjs/common';
import { PrismaClient } from '@prisma/client';
import { num, round4 } from '../../common/calc/calc-engine.ts';
import { sum } from '@cms/calc/numeric';
import { fmtDate } from '@cms/calc/time';
import { paginate, buildResult } from '../../common/utils/helpers';
import { pagedAll } from '../../common/utils/paged';
import { deriveLedgerAmounts, sumInvoiceTax, chainContractTotal, chainRootAmounts, isFilledNumber } from './ledger-derived';
import { groupSumByYear, settlementAmountOf } from '@cms/calc';
import { resolveChainAmounts, type ContractChainRow } from '../../domain/contract-chain';
import {
  loadComplianceScan,
  loadLedgerChainRows,
  loadLedgerContractFacts,
  loadLedgerContractPage,
  loadProjectBrief,
} from '../../query/ledger-queries';
import { DictService } from '../dict';
import { ExcelService } from '../../common/services/excel.service';
import { SysParamService } from '../../common/services/sys-param.service';
import { calcLedgerCompliance } from './ledger-compliance';
import { StyledExcelService } from '../../common/services/styled-excel.service';
import { LEDGER_COLUMNS, ledgerColumnWidthPx } from './ledger-columns';
import { keywordWhere } from '../../common/utils/list-where';

// 列定义与列宽换算已抽到 ./ledger-columns（零依赖，可单测）；此处再导出以兼容既有引用
export { LEDGER_COLUMNS, ledgerColumnWidthPx };

/**
 * `findAll()` 逐行拼装的上下文：一次性建好的分组表 + 字典名表 + 合同链。
 * 抽成参数对象是为了让行拼装可以独立成 `buildLedgerRow()`，而不必层层透传十余个局部变量。
 */
interface LedgerRowContext {
  /** 合同物资清单，按 contractId 分组 */
  itemMap: Record<string, any[]>;
  /** 日报，按 contractId 分组（取最早进场日期） */
  reportMap: Record<string, any[]>;
  /** 结算台账，按 contractId 分组 */
  ledgerMap: Record<string, any[]>;
  /** 结算单，按 contractId 分组 */
  settleMap: Record<string, any[]>;
  /** 发票，按 contractId 分组 */
  invoiceMap: Record<string, any[]>;
  /** 付款，按 contractId 分组 */
  payMap: Record<string, any[]>;
  /** 总结算书，按 contractId 分组 */
  finalSettleMap: Record<string, any[]>;
  /** 项目内全部合同的四字段（算合同链） */
  chainRows: ContractChainRow[];
  /** 字典 id → 显示名映射表 */
  dict: {
    execMap: Record<string, any>;
    payMethodMap: Record<string, any>;
    yesNoMap: Record<string, any>;
    supTypeMap: Record<string, any>;
    procMap: Record<string, any>;
    directMap: Record<string, any>;
    supCatMap: Record<string, any>;
  };
}


@Injectable()
export class LedgerService {
  constructor(
    private prisma: PrismaClient,
    private dict: DictService,
    private excel: ExcelService,
    private sysParam: SysParamService,
    private styled: StyledExcelService,
  ) {}

  /**
   * 合同台账：以合同为主表，批量聚合（避免 N+1）
   * 供应商法人/授权人/联系人等信息通过 supplierId 实时关联，不落合同表
   */
  async findAll(query: any = {}, projectId: string, maxPageSize = 500) {
    const { skip, take } = paginate(query, maxPageSize);
    const where: any = { projectId };
    const kw = keywordWhere(['code', 'name'], query.keyword);
    if (kw) where.OR = kw.OR;
    if (query.contractCode) where.code = { contains: query.contractCode };
    if (query.supplierId) where.supplierId = query.supplierId;
    if (query.typeCode) where.typeCode = query.typeCode;
    if (query.execStatus) where.execStatus = query.execStatus;
    if (query.supplierCategory) where.ext = { supplierCategory: query.supplierCategory };
    if (query.compliance) (query as any)._compliance = query.compliance;

    /**
     * 合规性（compliance）是**内存派生列**（由合同类型/进场/中标/签订日期算出来），
     * 数据库里没有这一列，无法进 SQL 的 where。若先 skip/take 再内存过滤，
     * 当页可能只剩几行甚至 0 行、而 total 仍是未过滤的总数——分页与"共 N 条"全错。
     *
     * 故有该筛选时分两步（2026-11-22「全量行取数收口」第二阶段）：
     * ① `matchComplianceIds()` 只扫**四列窄投影**，用**同一份** `calcLedgerCompliance` 算出命中 id
     *    （不写第二份 SQL 版规则——口径分两处必漏一处）；
     * ② 只对**当页命中 id** 取完整行（含 supplier/ext）与 6 张附表。
     * 改造前是「全项目合同 + 全部附表」取回内存再过滤切片：5000 份合同时一次筛选要搬运
     * 5000 行合同 + 数万行附表，而真正展示的只有 ≤ take 行。
     */
    const complianceFilter = query.compliance ? String(query.compliance) : '';
    const matchedIds = complianceFilter ? await this.matchComplianceIds(where, complianceFilter) : null;
    const pageIds = matchedIds ? matchedIds.slice(skip, skip + take) : null;

    // contracts 不再重算；total 在「合规性内存过滤」分支里会被改成命中条数，故单独用 let
    const { rows: rawContracts, total: initialTotal } = await loadLedgerContractPage(this.prisma, {
      where,
      pageIds,
      skip,
      take,
    });
    // `id: { in: [...] }` 不保证返回顺序：按命中顺序回排，保持与 orderBy 一致的稳定分页
    const contracts = pageIds
      ? pageIds
          .map((id) => rawContracts.find((c: any) => c.id === id))
          .filter((c): c is any => Boolean(c))
      : rawContracts;

    const contractIds = contracts.map((c: any) => c.id);

    // 批量聚合（一次性查询后在内存分组，避免 N+1）
    /**
     * 六个跨域侧表 + 总结算书一次批量取回（口径：排除草稿结算 / 排除失败退款付款 / 排除作废红冲发票 /
     * 总结算书只取已定案）——where 与理由都收在 `query/ledger-queries.ts`。
     */
    const { items, reports, ledgerRows, settlements, invoices, payments, finalSettlements } =
      await loadLedgerContractFacts(this.prisma, contractIds);

    const groupBy = (list: any[], key: string) =>
      list.reduce((acc: any, i: any) => {
        (acc[i[key]] = acc[i[key]] || []).push(i);
        return acc;
      }, {});

    /**
     * 合同链（业务口径 2026-10-15：**合同当前金额 = 主合同 + Σ 补充协议 changeAmount**）。
     * 一次取项目内全部合同的四个字段后在内存算链；本页只展示 500 行，但链的成员可能不在本页，
     * 故这里按项目取全（合同条数与台账行数同量级，可接受），避免逐行查库退化成 N+1。
     */
    const chainRows: ContractChainRow[] = await loadLedgerChainRows(this.prisma, projectId);

    const itemMap = groupBy(items, 'contractId');
    const reportMap = groupBy(reports, 'contractId');
    const ledgerMap = groupBy(ledgerRows, 'contractId');
    const settleMap = groupBy(settlements, 'contractId');
    const invoiceMap = groupBy(invoices, 'contractId');
    const payMap = groupBy(payments, 'contractId');
    const finalSettleMap = groupBy(finalSettlements, 'contractId');

    const [execMap, payMethodMap, yesNoMap, supTypeMap, procMap, directMap, supCatMap] = await Promise.all([
      this.dict.nameMap('contract_execution_status'),
      this.dict.nameMap('payment_method'),
      this.dict.nameMap('yes_no'),
      this.dict.nameMap('supplement_agreement_type'),
      this.dict.nameMap('procurement_source'),
      this.dict.nameMap('is_direct_purchase'),
      this.dict.nameMap('supplier_category'),
    ]);

    // 行拼装所需的全部内存视图一次性打包（分组表 + 字典名表 + 合同链），逐行拼装见 buildLedgerRow
    const ctx: LedgerRowContext = {
      itemMap,
      reportMap,
      ledgerMap,
      settleMap,
      invoiceMap,
      payMap,
      finalSettleMap,
      chainRows,
      dict: { execMap, payMethodMap, yesNoMap, supTypeMap, procMap, directMap, supCatMap },
    };

    let rows = contracts.map((c: any, idx: number) => this.buildLedgerRow(c, idx, ctx));

    let total = initialTotal;
    if (complianceFilter && matchedIds) {
      // 命中集合与当页切片都在取数前定好，这里只做兜底（去掉可能的边界漂移）并回填行号；
      // total 必须是命中条数，否则前端分页器按"未过滤总数"渲出空页
      rows = rows
        .filter((r: any) => r.compliance === complianceFilter)
        .map((r: any, i: number) => ({ ...r, index: skip + i + 1 }));
      total = matchedIds.length;
    }

    return { ...buildResult(rows, total, query, maxPageSize), columns: await this.columns() };
  }

  /**
   * 单行台账拼装（从 `findAll` 的逐行 lambda 抽出，**行为完全不变**）。
   *
   * 只做"组装"不做取数：分组表、字典名表、合同链都在 `ctx` 里一次备好；派生金额一律走
   * `deriveLedgerAmounts` / `sumInvoiceTax` 等单一实现，此处不再就地写算式。
   */
  private buildLedgerRow(c: any, idx: number, ctx: LedgerRowContext): any {
    const { itemMap, reportMap, ledgerMap, settleMap, invoiceMap, payMap, finalSettleMap, chainRows } = ctx;
    const { execMap, payMethodMap, yesNoMap, supTypeMap, procMap, directMap, supCatMap } = ctx.dict;

    const sup: any = c.supplier || {};
    const ext: any = c.ext || {};
    const taxRate = num(c.taxRatePct);
    /** 合同额：未填（NULL/空串）时留 `null`，**不要**当成 0 —— 见 ledger-derived.ts 的口径说明 */
    // 「是否已填」与全站同一判定（显式 0 算已填，空串/空白算未填）
    const amountFilled = isFilledNumber(c.amount);
    const amount = amountFilled ? num(c.amount) : null;

    // 供应材料：来自合同物资清单
    const materialNames = Array.from(new Set((itemMap[c.id] || []).map((i: any) => i.materialBase?.name).filter(Boolean))).join('、');

    // 首次进场时间：该合同下日报最早进场日期
    const entryDates = (reportMap[c.id] || []).map((r: any) => r.entryDate).filter(Boolean);
    const firstEntryDate = entryDates.length ? new Date(Math.min(...entryDates.map((d: any) => new Date(d).getTime()))) : null;

    // 开累结算金额：结算台账「本月结算额」之和
    const cumSettleAmount = (ledgerMap[c.id] || []).reduce((s: number, l: any) => s + (num(l.monthSettleAmount) || 0), 0);
    // 审定/送审金额来源优先级统一在 calc 层声明：actual ?? amount / amount ?? actual，
    // 避免审减额两端口径漂移（与台账自动抓取、合同链取数同一原语）
    const auditedSettleAmount = (settleMap[c.id] || []).reduce(
      (s: number, x: any) => s + (settlementAmountOf(x, 'actual') || 0),
      0,
    );
    const submittedSettleAmount = (settleMap[c.id] || []).reduce(
      (s: number, x: any) => s + (settlementAmountOf(x, 'submitted') || 0),
      0,
    );
    // 开累税前结算金额 / 进项税：**发票派生**（业务口径 2026-11-18）——逐张取票面税前/含税−税前，
    // 无票 → 0，有票但算不出 → null。键名沿用 cumSettleBeforeTax/cumInputTax 以兼容既有前端/导出。
    const invoiceTax = sumInvoiceTax(invoiceMap[c.id] || []);
    const cumSettleBeforeTax = invoiceTax.beforeTax;
    const cumInputTax = invoiceTax.inputTax;
    const cumInvoiceAmount = (invoiceMap[c.id] || []).reduce((s: number, i: any) => s + (num(i.amountWithTax) || 0), 0);
    const cumPaidAmount = (payMap[c.id] || []).reduce((s: number, p: any) => s + (num(p.amount) || 0), 0);

    // 每年结算金额 / 每年付款金额：月份归一 + 分组求和统一走 calc，年份键按时间升序
    const yearSettle = groupSumByYear(ledgerMap[c.id] || [], {
      monthOf: (l: any) => l.settleMonth,
      amountOf: (l: any) => l.monthSettleAmount,
    });
    const yearPaid = groupSumByYear(payMap[c.id] || [], {
      monthOf: (p: any) => p.payMonth,
      amountOf: (p: any) => p.amount,
    });

    /**
     * 合同当前金额（链口径）。补充协议行显示与其主合同**同一个数**——
     * 它描述的是"这条链现在值多少钱"，比例与欠款都按它算。
     */
    const chain = resolveChainAmounts(chainRows, c.id);
    const currentAmount = chain.currentAmount;

    const compliance = calcLedgerCompliance(c.typeCode, firstEntryDate, ext.bidStartDate, ext.bidWinDate, c.signDate);

    // 100% 欠款基数：总结算书结算额（无则退回开累结算额，见 deriveLedgerAmounts）
    const fsRows = finalSettleMap[c.id] || [];
    const finalSettleAmount =
      fsRows.length && isFilledNumber(fsRows[0].totalAmount) ? num(fsRows[0].totalAmount) : null;

    return {
      id: c.id,
      index: idx + 1,
      contractCode: c.code,
      // 归档为单向终态（业务 2026-10-18）：合并后的台账列表据此禁用「编辑 / 删除」
      archivedAt: c.archivedAt,
      financeCode: ext.financeCode,
      supplierName: sup.name,
      materialNames,
      procurementSource: procMap[ext.procurementSrc]?.name || ext.procurementSrc || '',
      isDirectPurchase: directMap[ext.isDirectPurchase]?.name || ext.isDirectPurchase || '',
      contractName: c.name,
      bidName: ext.bidName,
      execStatus: execMap[c.execStatus]?.name || c.execStatus || '',
      supplierCategory: supCatMap[ext.supplierCategory]?.name || ext.supplierCategory || '',
      // 供应商库实时关联
      legalPerson: sup.legalPerson,
      authPerson: sup.contractAuthPerson,
      contactName: sup.contactName,
      contactPhone: sup.contactPhone,
      amount, // 本行合同额；null = 未填（前端显示 '-'、导出留白）
      currentAmount, // 合同当前金额（链口径）：比例与欠款的分母
      taxRate, // 前端展示键（百分数口径）
      taxRatePct: taxRate, // 导出列键，与全站税率单轨字段名一致
      currentPayRatio: num(ext.currentPayRatio),
      paymentMethod: payMethodMap[c.paymentMethodCode]?.name || c.paymentMethodCode || '',
      isSupplement: yesNoMap[c.isSupplement]?.name || c.isSupplement || '',
      /** 链根 id：汇总「合同额」时按链去重（与 contract-chain 的链定义同源，不看 isSupplement 字典值） */
      chainRootId: chain.rootId,
      supplementType: supTypeMap[c.supplementTypeCode]?.name || c.supplementTypeCode || '',
      bidStartDate: fmtDate(ext.bidStartDate),
      bidWinDate: fmtDate(ext.bidWinDate),
      signDate: fmtDate(c.signDate),
      disclosureDate: fmtDate(ext.disclosureDate),
      firstEntryDate: fmtDate(firstEntryDate),
      compliance,
      complaint: ext.complaint,
      cumSettleAmount: round4(cumSettleAmount),
      auditedSettleAmount: round4(auditedSettleAmount),
      cumSettleBeforeTax,
      cumInputTax,
      cumInvoiceAmount: round4(cumInvoiceAmount),
      cumPaidAmount: round4(cumPaidAmount),
      // 派生金额列统一走单一实现（口径见 modules/ledger/ledger-derived.ts）：
      // 合同额未填 → 相关列留空，而不是算成 0 / 负数
      ...deriveLedgerAmounts({
        // ⚠️ 传的是**合同当前金额**（链口径）而不是本行合同额：
        // 业务口径「已结算金额占合同比例 = 已结算 ÷ 合同当前金额」（2026-10-15 澄清）
        amount: currentAmount,
        cumSettleAmount,
        cumPaidAmount,
        auditedSettleAmount,
        finalSettleAmount,
        payRatio: ext.currentPayRatio,
      }),
      // 审减额 = 送审 − 审定（同一口径、均排除草稿）；不能再拿「含草稿的开累结算」相减
      settleReduceAmount: round4(submittedSettleAmount - auditedSettleAmount),
      yearSettle,
      yearPaid,
    };
  }


  /**
   * 合规性筛选的命中合同 id（**窄投影 + 与展示同一份纯函数**）。
   *
   * 只取判定必需的字段：合同类型、签订日期、ext 的招标/定标日期，以及日报的**最早进场日期**
   * （SQL 侧 `groupBy + _min`，与展示侧 `Math.min(...entryDate)` 同口径）。
   * 排序与列表一致（createdAt desc, id desc），调用方据此切片后再回查完整行。
   */
  private async matchComplianceIds(where: any, compliance: string): Promise<string[]> {
    const { contracts, entryByContract } = await loadComplianceScan(this.prisma, where);
    if (!contracts.length) return [];

    return contracts
      .filter((c: any) => {
        const ext = c.ext || {};
        return (
          calcLedgerCompliance(c.typeCode ?? '', entryByContract.get(c.id) ?? null, ext.bidStartDate, ext.bidWinDate, c.signDate) ===
          compliance
        );
      })
      .map((c: any) => c.id);
  }

  /** 列配置（默认全部显示，hidden 列默认隐藏） */
  async columns() {
    let config: Record<string, boolean> = {};
    try {
      config = JSON.parse((await this.sysParam.get('ledger.columns.config', '{}')) || '{}');
    } catch {
      config = {};
    }
    return LEDGER_COLUMNS.map((c) => ({
      key: c.key,
      title: c.title,
      // 对外暴露的是**像素**宽（见 LEDGER_COLUMNS 注释）：由 Excel 字符宽统一换算，
      // 前端直接当 antd 列宽使用，勿再改回原始字符值
      width: ledgerColumnWidthPx(c.width),
      visible: config[c.key] !== undefined ? config[c.key] : !c.defaultHidden,
    }));
  }

  async saveColumns(config: Record<string, boolean>) {
    await this.sysParam.set('ledger.columns.config', JSON.stringify(config), '合同台账列显隐配置');
    return this.columns();
  }

  /**
   * 汇总与导出要的是**全量**台账行。不能 `findAll({ pageSize: 2000/5000 })` 一把梭：
   * `paginate` 会把 take 夹到单页上限（500），合同数超过上限时统计卡片与导出文件都静默少算/少行。
   * 这里按页拉到底（页数上限 1000 是保险丝，正常不会触到）。
   */
  private allRows(projectId: string): Promise<any[]> {
    return pagedAll((page, pageSize) => this.findAll({ page, pageSize }, projectId, pageSize));
  }

  async summary(projectId: string) {
    const list = await this.allRows(projectId);
    // 求和走 @cms/calc 的 sum（与 group-sum/aggregate 同一口径：空值忽略、不做额外舍入）
    const sumBy = (key: string) => sum(list, (r: any) => r[key]);
    /** 按链根去重后的金额表：同一链上的主合同/补充协议行只留一条 */
    const rootAmounts = chainRootAmounts(
      list.map((r) => ({ id: r.id, rootId: r.chainRootId ?? null, currentAmount: r.currentAmount ?? null })),
    );
    return {
      contractCount: list.length,
      /**
       * 未填合同额的**链**数：汇总卡片里的金额是"**已知部分的合计**"，
       * 未填金额的合同按 0 参与求和（合同额未知，无从计入）。
       * 不把这件事说出来的话，总额会看起来是完整的——前端据此显示"另有 N 份未填金额"。
       * 口径见 modules/ledger/ledger-derived.ts。
       */
      amountMissingCount: [...rootAmounts.values()].filter((v) => v === null).length,
      /**
       * 合同额合计：**每条合同链只计一次**（主合同行的 `currentAmount` = 主合同 + Σ changeAmount）。
       * 不能 `sumBy('amount')`——补充协议行的 amount 是自由值，逐行相加会重复计入。
       */
      contractAmount: chainContractTotal(
        list.map((r) => ({ id: r.id, rootId: r.chainRootId ?? null, currentAmount: r.currentAmount ?? null })),
      ),
      settleAmount: round4(sumBy('cumSettleAmount')),
      invoiceAmount: round4(sumBy('cumInvoiceAmount')),
      paidAmount: round4(sumBy('cumPaidAmount')),
      payableAmount: round4(sumBy('payableAmount')),
      debt100: round4(sumBy('debt100')),
      complianceIssues: list.filter((r) => r.compliance && r.compliance !== '无问题').length,
    };
  }

  /**
   * 导出用的年度列：近三年（保留原有默认视图）+ 行内实际出现过的结算/付款年份 + 合同签订/首次进场年。
   * 写死 ['2024','2025','2026'] 会让 2027 年及以后的结算/付款在导出里整列丢失，
   * 而页面列表用的是行内 yearSettle/yearPaid 实时算的，导出必须与页面同口径。
   */
  private exportYears(rows: any[]): string[] {
    const nowYear = new Date().getFullYear();
    const set = new Set<string>();
    for (let y = nowYear - 2; y <= nowYear; y += 1) set.add(String(y));
    const addYear = (v: any) => {
      if (!v) return;
      if (v instanceof Date) {
        if (!Number.isNaN(v.getTime())) set.add(String(v.getFullYear()));
        return;
      }
      const m = String(v).match(/^(\d{4})/);
      if (m) set.add(m[1]);
    };
    for (const r of rows) {
      for (const y of Object.keys(r.yearSettle || {})) if (/^\d{4}$/.test(y)) set.add(y);
      for (const y of Object.keys(r.yearPaid || {})) if (/^\d{4}$/.test(y)) set.add(y);
      addYear(r.signDate);
      addYear(r.firstEntryDate);
    }
    return [...set].sort();
  }

  async export(projectId: string) {
    const list = await this.allRows(projectId);
    const project = await loadProjectBrief(this.prisma, projectId);
    const years = this.exportYears(list);
    /** 合同额合计按链只计一次；逐行 SUBTOTAL 会把补充协议行（整链值）再加一遍 */
    const chainTotal = chainContractTotal(
      list.map((r) => ({ id: r.id, rootId: r.chainRootId ?? null, currentAmount: r.currentAmount ?? null })),
    );
    /** 有发票但金额不完整（缺税前且无税率可反推）的行：两列是 null（未知），合计只含已知部分 */
    const taxMissingCount = list.filter(
      (r) => Number(r.cumInvoiceAmount) > 0 && r.cumSettleBeforeTax === null,
    ).length;
    const rows = list.map((r) => ({
      ...r,
      settleRatioPct: r.settleRatio !== null && r.settleRatio !== undefined ? r.settleRatio / 100 : null,
      paidRatioPct: r.paidRatio !== null && r.paidRatio !== undefined ? r.paidRatio / 100 : null,
      ...Object.fromEntries(years.map((y) => [`yearSettle${y}`, (r.yearSettle || {})[y] ?? null])),
      ...Object.fromEntries(years.map((y) => [`yearPaid${y}`, (r.yearPaid || {})[y] ?? null])),
    }));
    const buffer = await this.styled.exportTable({
      sheetName: '合同台账',
      logoColumn: true,
      title: `合同台账（${project?.name || ''}）${
        taxMissingCount ? `（另有 ${taxMissingCount} 行有发票但金额不完整（缺税前/含税），税前/进项税合计不含）` : ''
      }`,
      columns: [
        { header: '序号', key: 'index', width: 60, type: 'int' },
        { header: '合同编号', key: 'contractCode', width: 260 },
        { header: '财务一体化合同编号', key: 'financeCode', width: 150 },
        { header: '供应单位', key: 'supplierName', width: 180 },
        { header: '供应材料', key: 'materialNames', width: 180 },
        { header: '采购来源', key: 'procurementSource', width: 140, type: 'center' },
        { header: '是否厂家直采', key: 'isDirectPurchase', width: 110, type: 'center' },
        { header: '合同名称', key: 'contractName', width: 240 },
        { header: '招标名称', key: 'bidName', width: 160 },
        { header: '合同执行情况', key: 'execStatus', width: 110, type: 'center' },
        { header: '分供方类别', key: 'supplierCategory', width: 100, type: 'center' },
        { header: '法人', key: 'legalPerson', width: 90, type: 'center' },
        { header: '授权人', key: 'authPerson', width: 90, type: 'center' },
        { header: '联系人', key: 'contactName', width: 90, type: 'center' },
        { header: '联系电话', key: 'contactPhone', width: 120, type: 'center' },
        { header: '合同额', key: 'amount', width: 130, type: 'money' },
        { header: '税率', key: 'taxRatePct', width: 70, type: 'pctVal' },
        { header: '当前合同付款比例', key: 'currentPayRatio', width: 140, type: 'pct' },
        { header: '合同约定付款方式', key: 'paymentMethod', width: 160, type: 'center' },
        { header: '是否补充协议', key: 'isSupplement', width: 110, type: 'center' },
        { header: '补充协议类型', key: 'supplementType', width: 120, type: 'center' },
        { header: '开始招标时间', key: 'bidStartDate', width: 110, type: 'center' },
        { header: '定标时间', key: 'bidWinDate', width: 110, type: 'center' },
        { header: '合同签订时间', key: 'signDate', width: 110, type: 'center' },
        { header: '合同交底时间', key: 'disclosureDate', width: 110, type: 'center' },
        { header: '首次进场时间', key: 'firstEntryDate', width: 110, type: 'center' },
        { header: '合规性问题', key: 'compliance', width: 140 },
        { header: '投诉情况', key: 'complaint', width: 120 },
        { header: '开累结算金额', key: 'cumSettleAmount', width: 140, type: 'money' },
        { header: '审定结算额', key: 'auditedSettleAmount', width: 140, type: 'money' },
        { header: '开累发票税前金额', key: 'cumSettleBeforeTax', width: 150, type: 'money' },
        { header: '开累发票进项税额', key: 'cumInputTax', width: 130, type: 'money' },
        { header: '开累发票金额', key: 'cumInvoiceAmount', width: 140, type: 'money' },
        { header: '开累付款金额', key: 'cumPaidAmount', width: 140, type: 'money' },
        { header: '应付款金额', key: 'payableAmount', width: 130, type: 'money' },
        { header: '应付未付金额', key: 'unpaidAmount', width: 130, type: 'money' },
        { header: '100%欠款', key: 'debt100', width: 130, type: 'money' },
        { header: '合同当前金额', key: 'currentAmount', width: 130, type: 'money' },
        { header: '已结算金额占合同比例', key: 'settleRatioPct', width: 150, type: 'pct' },
        { header: '已付款金额占结算比例', key: 'paidRatioPct', width: 150, type: 'pct' },
        { header: '总结算审减额', key: 'settleReduceAmount', width: 130, type: 'money' },
        ...years.map((y) => ({ header: `${y}年结算金额`, key: `yearSettle${y}`, width: 130, type: 'money' as const })),
        ...years.map((y) => ({ header: `${y}年付款金额`, key: `yearPaid${y}`, width: 130, type: 'money' as const })),
      ],
      rows,
      totalsKeys: [
        // 合同额**不做逐行合计**：补充协议行的 amount 是自由值，相加会重复计入；
        // 正确的项目合计由 totalsValues.amount 显式写入（每条链只计一次）
        'cumSettleAmount', 'auditedSettleAmount', 'cumSettleBeforeTax', 'cumInputTax',
        'cumInvoiceAmount', 'cumPaidAmount', 'payableAmount', 'unpaidAmount', 'debt100', 'settleReduceAmount',
        ...years.map((y) => `yearSettle${y}`), ...years.map((y) => `yearPaid${y}`),
      ],
      totalsValues: { amount: chainTotal },
      totalsLabel: '汇总',
    });
    return buffer;
  }
}
