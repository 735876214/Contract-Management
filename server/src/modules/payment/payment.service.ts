import { BadRequestException, Injectable , Logger } from '@nestjs/common';
import { PrismaClient } from '@prisma/client';
import { num } from '../../common/calc/calc-engine.ts';
import { toDate, localDayKey } from '@cms/calc/time';
import { assertInProject, assertVersion, assertYearMonth, buildResult, paginate, versionedUpdate } from '../../common/utils/helpers';
import { trimOrNull } from '../../common/services/import-row-kit';
import { pagedAll } from '../../common/utils/paged';
import { ImportRunnerService, RowError, TxClient } from '../../common/services/import-runner.service';
import { ImportTaskService } from '../../common/services/import-task.service';
import { pickFields } from '../../common/pick-fields';
import { DICT_TYPES, PAYMENT_EXCLUDED_STATUSES } from '../../constants/statuses';
import { DictService } from '../dict';
import { ExcelService } from '../../common/services/excel.service';
import { ImportTemplateService, TemplateColumn } from '../../common/services/import-template.service';
import { StyledExcelService } from '../../common/services/styled-excel.service';
import { SysParamService } from '../../common/services/sys-param.service';
import { normalizePolicy, checkOverAmount } from '../../domain/amount-guard';
// 链口径统一在 contract-chain（见该文件头）
import { chainSettledTotal, chainPaidTotal } from '../../query';

const RECORD_FIELDS = [
  'projectId', 'contractId', 'payMonth', 'amount', 'methodCode', 'payDate',
  'receiptUrl', 'statusCode', 'remark',
];
/** update 白名单：不含 projectId —— 归属只能由 create 决定（前端会整包回传表单种子） */
const RECORD_UPDATE_FIELDS = RECORD_FIELDS.filter((f) => f !== 'projectId');

/**
 * 付款金额归一（结合金额三态口径：**未填 ≠ 0，也 ≠ 非法**）。
 *
 * `num()` 会把「空值」和「非法值（NaN / ±Infinity / 非数字串）」都压成 `null`
 * （`Number('1e999') === Infinity`、`Number('abc') === NaN`）。直接 `amount: num(data.amount)`
 * 会把一个「用户明明填了、只是溢出了/是脏串」的金额**静默存成 null**——该笔付款随后从所有
 * 月度付款合计（按 `payMonth` 求和、跳过 null）里消失，与「用户没填」无法区分。
 *
 * 本模块的 CSV 导入分支已经用 `if (amount === null) throw RowError('付款金额为必填数字')`
 * 挡住了这个值（`num`→null 即拒），因此同一个非法金额「导入拒、表单吞」前后矛盾。
 * 这里补齐交互式写入：空值仍允许为 null（付款行可以先不填金额），但**填了却不是有限数 → 400**。
 */
function finiteAmount(v: unknown, label = '付款金额'): number | null {
  if (v === null || v === undefined || v === '') return null;
  const n = typeof v === 'number' ? v : Number(v);
  if (!Number.isFinite(n)) throw new BadRequestException(`${label}必须是有效数字`);
  return n;
}

@Injectable()
export class PaymentService {
  private readonly logger = new Logger(PaymentService.name);
  constructor(
    private prisma: PrismaClient,
    private dict: DictService,
    private excel: ExcelService,
    private styled: StyledExcelService,
    private tpl: ImportTemplateService,
    private runner: ImportRunnerService,
    private tasks: ImportTaskService,
    private sysParam: SysParamService,
  ) {}

  /**
   * 不构成实际出资的付款状态：不计入「累计付款」，自身为该状态时也不做超付校验。
   * 取自 `constants/statuses.ts` 的单一事实源——合同台账用**同一份**，
   * 否则同一笔失败付款会在闸门里被排除、在台账里被算入，两处给出相反结论。
   */
  private static readonly NON_PAYING_STATUSES: string[] = [...PAYMENT_EXCLUDED_STATUSES];

  /**
   * 防超付校验（口径见 .claude/rules/backend-conventions.md「金额上限」）：累计付款（含补充协议链）+ 本次 ≤ 累计结算。
   * 策略取系统参数 `payment.over_amount_policy`（BLOCK 拦截 / WARN 仅提示 / OFF 不校验，默认 WARN）。
   *
   * ⚠️ 仅在交互式写入（无 tx）时执行：事务内不得调用 `sysParam`（事务外连接，可能挂起）。
   */
  private async checkOverPayment(
    contractId: string | null | undefined,
    currentAmount: number | null,
    statusCode: any,
    excludeId?: string,
  ): Promise<{ overAmountWarning?: string }> {
    if (!contractId) return {};
    // 本次发生额未填（`num()` 给 null）时没有可比对的对象：跳过而不是拿 0 去比，
    // 否则「未填金额」会被当成「0 元付款」，既不报超付、也会让 used 的语义失真
    if (currentAmount === null || currentAmount === undefined) return {};
    if (PaymentService.NON_PAYING_STATUSES.includes(String(statusCode ?? ''))) return {};
    const policy = normalizePolicy(await this.sysParam.get('payment.over_amount_policy', 'WARN'));
    if (policy === 'OFF') return {};
    const [limit, used] = await Promise.all([
      chainSettledTotal(this.prisma, contractId, undefined),
      chainPaidTotal(this.prisma, contractId, excludeId, PaymentService.NON_PAYING_STATUSES),
    ]);
    const res = checkOverAmount({ limit, used, current: currentAmount, label: '付款' });
    if (!res.exceeded) return {};
    if (policy === 'BLOCK') throw new BadRequestException(res.message);
    this.logger.warn('[付款/防超付]', res.message);
    return { overAmountWarning: res.message };
  }

  /**
   * 付款记录挂的合同必须属于当前项目。
   * 不校验时：本项目付款可挂到别项目合同上 → `findRecords` 的 `contractInclude` 会把
   * 对方供应商的开户行/账号返回给本项目用户，防超付闸门也按对方合同的累计数算错。
   */
  private async assertContractInProject(contractId: string | null | undefined, projectId: string) {
    if (!contractId) return;
    const c = await this.prisma.contract.findUnique({ where: { id: contractId }, select: { projectId: true } });
    if (!c || c.projectId !== projectId) throw new BadRequestException('关联合同不存在或不属于当前项目');
  }

  private contractInclude = {
    contract: { select: { id: true, code: true, name: true, supplier: { select: { id: true, name: true, bankName: true, bankAccount: true } } } },
  };

  // ---------------- 付款执行 / 付款台账 ----------------
  async findRecords(query: any = {}, projectId: string, maxPageSize = 500) {
    const { skip, take } = paginate(query, maxPageSize);
    const where: any = { projectId };
    if (query.contractId) where.contractId = query.contractId;
    if (query.payMonth) where.payMonth = query.payMonth;
    if (query.statusCode) where.statusCode = query.statusCode;
    const [list, total] = await Promise.all([
      this.prisma.paymentRecord.findMany({ where, skip, take, orderBy: [{ payMonth: 'desc' }, { createdAt: 'desc' }], include: this.contractInclude }),
      this.prisma.paymentRecord.count({ where }),
    ]);
    return buildResult(list, total, query, maxPageSize);
  }

  /**
   * 导出用全量付款记录：`findRecords({ pageSize: 2000 })` 会被单页上限（默认 500）截断，
   * 大于上限时导出文件**静默**少行、汇总行金额偏小。按页拉全量，与发票/台账导出同口径。
   */
  /**
   * 付款月份**必填**校验（2026-11-28）。
   *
   * 为什么不直接改共享的 `assertYearMonth`：它同时服务「结算月份可空」的调用方，
   * 在那里收紧会让「本月还没结算」的合法场景直接 400。付款记录不同——月份是它进台账/看板
   * 按月聚合的**唯一维度**，空串存进去等于「保存成功、账上少一块」（台账/看板对 payMonth 做字符串
   * 精确匹配，空串行永远不会被任何月份命中）。
   *
   * 存量脏数据不在本方法处理范围：历史行的月份是空还是有值，机器猜不出来，需业务确认后再补。
   */
  private resolvePayMonth(value: unknown, payDate: unknown): string {
    const s = String(value ?? '').trim();
    if (s) {
      assertYearMonth(s, '付款月份');
      return s;
    }
    /**
     * 没填月份：**从付款日期归档**。
     *
     * 为什么不直接拒：付款日期是这笔业务的既成事实，月份只是它的一个投影，让用户为了满足
     * 统计口径再填一遍纯属添堵；而「日期有、月份空」的行同样会被月度聚合漏掉。
     * 两样都没有才是真的信息缺失（不知道这笔钱算哪个月），那时必须拦。
     */
    const d = toDate(payDate);
    if (d) return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}`;
    throw new BadRequestException('付款月份为必填项（YYYY-MM，如 2026-09）；或不填月份、改填付款日期，由系统按日期归档');
  }

  private allRecords(projectId: string): Promise<any[]> {
    return pagedAll((page, pageSize) => this.findRecords({ page, pageSize }, projectId, pageSize));
  }

  async createRecord(data: any, projectId: string, tx?: TxClient) {
    const db: any = tx || this.prisma;
    await this.assertContractInProject(data.contractId, projectId);
    await this.dict.validate('payment_method', data.methodCode);
    await this.dict.validate(DICT_TYPES.PAYMENT_STATUS, data.statusCode);
    // 台账/看板按字符串精确匹配 payMonth，非 YYYY-MM 会让该笔付款在所有月度统计里消失
    const payMonth = this.resolvePayMonth(data.payMonth, data.payDate);
    // 填了却不是有限数（'1e999' / 'abc' 等）→ 400，避免被 num() 静默压成 null 存库后从合计里消失
    const amount = finiteAmount(data.amount);
    const warn = tx
      ? {}
      : await this.checkOverPayment(data.contractId, amount, data.statusCode);
    const created: any = await db.paymentRecord.create({
      // payMonth 放在展开之后：空月份按付款日期推出来的值要覆盖掉空串
      data: { ...pickFields(data, RECORD_FIELDS, { label: '付款记录' }), payMonth, projectId, amount, payDate: toDate(data.payDate) },
    });
    return { ...created, ...warn };
  }

  async updateRecord(id: string, data: any, projectId?: string) {
    const before = assertInProject(
      await this.prisma.paymentRecord.findUnique({ where: { id } }),
      projectId,
      '付款记录不存在',
    );
    assertVersion(before, data);
    await this.dict.validate('payment_method', data.methodCode);
    await this.dict.validate(DICT_TYPES.PAYMENT_STATUS, data.statusCode);
    // 不传 = 不改这一项（部分更新）；传了月份就校验，只传日期则按日期重算月份
    const nextPayMonth =
      data.payMonth !== undefined || data.payDate !== undefined
        ? this.resolvePayMonth(data.payMonth, data.payDate ?? before?.payDate)
        : undefined;
    const payload: any = pickFields(data, RECORD_UPDATE_FIELDS, { label: '付款记录' });
    if (nextPayMonth !== undefined) payload.payMonth = nextPayMonth;
    await this.assertContractInProject(payload.contractId, projectId ?? before.projectId);
    if (payload.amount !== undefined) payload.amount = finiteAmount(payload.amount);
    if (payload.payDate) payload.payDate = toDate(payload.payDate);
    delete payload.version;
    const warn = await this.checkOverPayment(
      payload.contractId ?? before?.contractId,
      payload.amount !== undefined ? payload.amount : num(before?.amount),
      payload.statusCode !== undefined ? payload.statusCode : before?.statusCode,
      id,
    );
    const updated: any = await versionedUpdate(this.prisma.paymentRecord, id, before.version, payload);
    return { ...updated, ...warn };
  }

  async removeRecord(id: string, projectId?: string) {
    assertInProject(
      await this.prisma.paymentRecord.findUnique({ where: { id } }),
      projectId,
      '付款记录不存在',
    );
    await this.prisma.paymentRecord.delete({ where: { id } });
    return true;
  }

  async exportRecords(projectId: string) {
    const all = await this.allRecords(projectId);
    const res: any = { list: all, total: all.length };
    const project = await this.prisma.project.findUnique({ where: { id: projectId }, select: { name: true } });
    const rows = (res.list as any[]).map((r) => ({
      projectName: project?.name || '',
      supplierName: r.contract?.supplier?.name, contractName: r.contract?.name,
      contractCode: r.contract?.code, payMonth: r.payMonth, amount: num(r.amount),
    }));
    return this.styled.exportTable({
      sheetName: '付款台账',
      logoColumn: true,
      title: `付款台账（${project?.name || ''}）`,
      columns: [
        { header: '项目', key: 'projectName', width: 140, type: 'center' },
        { header: '供应商名称', key: 'supplierName', width: 180 },
        { header: '合同名称', key: 'contractName', width: 200 },
        { header: '合同编号', key: 'contractCode', width: 180 },
        { header: '付款月份', key: 'payMonth', width: 100, type: 'center' },
        { header: '本月付款额', key: 'amount', width: 140, type: 'money' },
      ],
      rows,
      totalsKeys: ['amount'],
      totalsLabel: '汇总',
    });
  }

  // ---------------- 付款台账模板与导入 ----------------
  /** 付款台账填写模板（需求 3.3，实际字段口径） */
  async templateRecords(_projectId: string) {
    const [methods, status] = await Promise.all([
      this.dict.options('payment_method'), this.dict.options('payment_status'),
    ]);
    const columns: TemplateColumn[] = [
      { label: '合同编号', key: 'contractCode', required: true, width: 20, example: 'HT-2026-0001', desc: '须为合同台账中已存在的合同编号' },
      { label: '付款月份', key: 'payMonth', required: true, type: 'text', width: 14, example: '2026-09', desc: '格式 YYYY-MM' },
      { label: '付款金额', key: 'amount', required: true, type: 'money', width: 16, example: 1234567.89 },
      { label: '付款方式', key: 'methodCode', type: 'select', width: 14, example: '银行转账', options: methods.map((i: any) => i.itemName).filter(Boolean) },
      { label: '付款日期', key: 'payDate', type: 'date', width: 14, example: '2026-09-15' },
      { label: '状态', key: 'statusCode', type: 'select', width: 12, example: '已付款', options: status.map((i: any) => i.itemName).filter(Boolean) },
      { label: '备注', key: 'remark', type: 'text', width: 20, example: '示例行：导入时自动忽略' },
    ];
    return this.tpl.buildTemplate({ moduleName: '付款台账', sheetName: '数据', columns });
  }

  /** 付款台账导入（需求 2.1）：两阶段校验 + 事务写入，全成功或全失败 */
  async importRecords(buffer: Buffer, projectId: string, meta?: { fileName?: string; user?: any; validateOnly?: boolean }) {
    const rows = await this.excel.parse(buffer, [2], 1, meta?.fileName); // 第 2 行为填写模板示例行
    const methods = await this.dict.options('payment_method');
    const status = await this.dict.options('payment_status');
    const codeOf = (items: any[], val: any) =>
      val ? (items.find((i: any) => i.itemName === val || i.itemCode === val)?.itemCode ?? null) : null;
    // 行级幂等：付款记录没有业务唯一键，同一份表重复导入会让付款金额翻倍
    // （累计付款/台账/防超付闸门全跟着虚高）。批内与本库各查一次「合同+月份+金额+日期」。
    const seen = new Set<string>();
    /**
     * 防超付闸门（第 22 轮审计 P2-13）：导入的写库走事务，而**事务内不得读 sysParam/累计数**
     * （事务外连接，可能挂起），所以原来 write 分支干脆跳过了超付校验 —— 用导入就能绕开闸门。
     * 现在把闸门放到 plan 阶段（事务外）执行：策略 + 各合同累计结算/累计付款各查一次，
     * 并叠加**本批已累加**的金额，这样同一份文件里连开多张也不会漏判。
     */
    const overPolicy = normalizePolicy(await this.sysParam.get('payment.over_amount_policy', 'WARN'));
    const limitOf = new Map<string, number>();
    const paidOf = new Map<string, number>();
    const ensureChain = async (contractId: string) => {
      if (limitOf.has(contractId)) return;
      limitOf.set(contractId, await chainSettledTotal(this.prisma, contractId, undefined));
      paidOf.set(contractId, await chainPaidTotal(this.prisma, contractId, undefined, PaymentService.NON_PAYING_STATUSES));
    };
    const dupKey = (contractId: string, payMonth: string, amount: number, payDate: any) =>
      `${contractId}|${payMonth}|${amount.toFixed(2)}|${payDate ? localDayKey(payDate) : ''}`;
    return this.tasks.submit<any>({ module: 'payment', moduleName: '付款台账', projectId, fileName: meta?.fileName, userId: meta?.user?.userId, username: meta?.user?.username }, rows, {
      plan: async (r) => {
        const contractCode = String(r['合同编号'] ?? '').trim();
        if (!contractCode) throw new RowError('合同编号为必填项（关联校验）', '合同编号');
        const contract = await this.prisma.contract.findFirst({ where: { projectId, code: contractCode } });
        if (!contract) throw new RowError(`关联校验失败：合同台账中不存在合同编号「${contractCode}」`, '合同编号');
        const payMonth = String(r['付款月份'] ?? '').trim();
        if (!/^\d{4}-\d{2}$/.test(payMonth)) throw new RowError('付款月份为必填项，格式 YYYY-MM（如 2026-09）', '付款月份');
        const amount = num(r['付款金额']);
        if (amount === null) throw new RowError('付款金额为必填数字', '付款金额');
        const methodName = String(r['付款方式'] ?? '').trim();
        if (methodName && codeOf(methods, methodName) === null) {
          throw new RowError(`下拉校验失败：「${methodName}」不在付款方式选项范围内`, '付款方式');
        }
        const statusName = String(r['状态'] ?? '').trim();
        if (statusName && codeOf(status, statusName) === null) {
          throw new RowError(`下拉校验失败：「${statusName}」不在状态选项范围内`, '状态');
        }
        const payDate = r['付款日期'] || null;
        const statusCode = codeOf(status, statusName);
        if (overPolicy !== 'OFF' && !PaymentService.NON_PAYING_STATUSES.includes(String(statusCode ?? ''))) {
          await ensureChain(contract.id);
          const overRes = checkOverAmount({
            limit: limitOf.get(contract.id) ?? 0,
            used: paidOf.get(contract.id) ?? 0,
            current: amount,
            label: '付款',
          });
          if (overRes.exceeded) {
            if (overPolicy === 'BLOCK') throw new RowError(overRes.message, '付款金额');
            this.logger.warn('[付款/防超付/导入]', overRes.message);
          }
          paidOf.set(contract.id, (paidOf.get(contract.id) ?? 0) + amount);
        }
        const key = dupKey(contract.id, payMonth, amount, payDate);
        if (seen.has(key)) throw new RowError(`重复行：同一合同 ${payMonth} 已有同金额同日期的一行`, '付款金额');
        const dup = await this.prisma.paymentRecord.findFirst({
          where: {
            projectId,
            contractId: contract.id,
            payMonth,
            amount,
            payDate: payDate ? toDate(payDate) : null,
          },
          select: { id: true },
        });
        if (dup) throw new RowError(`重复导入：该合同 ${payMonth} 已存在同金额同日期的付款记录，请勿重复导入`, '付款金额');
        seen.add(key);
        return {
          data: {
            contractId: contract.id,
            payMonth,
            amount,
            methodCode: codeOf(methods, methodName),
            payDate,
            statusCode,
            remark: trimOrNull(r['备注']),
          },
        };
      },
      write: async (plans, tx) => {
        for (const p of plans) await this.createRecord(p.data, projectId, tx);
        return { created: plans.length };
      },
    }, meta?.validateOnly ?? false);
  }
}
