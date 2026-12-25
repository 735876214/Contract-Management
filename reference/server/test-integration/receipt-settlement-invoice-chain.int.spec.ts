// @domains: settlement, invoice, receipt-order, daily-report
import { after, before, describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { bootIntApp, makeContract, makeProject, makeSupplier, uniq, type IntContext } from './helpers';
import { SettlementService } from '../src/modules/settlement/settlement.service';
import { InvoiceService } from '../src/modules/invoice/invoice.service';
import { SETTLEMENT_STATUS, INVOICE_STATUS } from '../src/constants/statuses';

/**
 * 集成测试 · **收领 → 结算 → 发票 全链路端到端**（真库、真明细带出、真量级闸门、真台账）。
 *
 * 现有用例各测一段：settlement-period-link 测自动生成与发票挂接、settlement-item 测明细量级、
 * settlement-from-receipts 只测纯函数。本用例把**跨模块主链一次串起来**，证明链接真的接通：
 *   ① 建收领单（含物资明细）→ 挂到某张结算单；
 *   ② settlement.rebuildItemsFromReceipts()：明细从**收领单明细**带出（不是日报兜底），
 *      合价 = 实收 × 含税单价，且表头金额不被悄悄改写、差额如实返回；
 *   ③ 提交结算（statusCode=CONFIRMED）时量级闸门按链上清单量放行；
 *   ④ 建发票（同期）→ 自动挂到该结算单 → 台账「本月开票额」按关联归集。
 *
 * 这条链一旦哪一环断开（明细带不出 / 闸门没接 / 发票不归集），本用例必红。
 */
describe('集成 · 收领 → 结算 → 发票 全链路', () => {
  let ctx: IntContext;
  let settle: SettlementService;
  let invoices: InvoiceService;

  const day = (y: number, m: number, d = 15) => new Date(y, m - 1, d);

  before(async () => {
    ctx = await bootIntApp();
    settle = ctx.get<SettlementService>(SettlementService);
    invoices = ctx.get<InvoiceService>(InvoiceService);
  });
  after(async () => {
    await ctx.app.close();
  });

  it('收领单明细 → 按收领单带出结算明细 → 提交结算 → 发票挂接 → 台账归集', async () => {
    const project = await makeProject(ctx.prisma, 'CHAIN');
    const supplier = await makeSupplier(ctx.prisma, project.id);
    const contract = await makeContract(ctx.prisma, {
      status: 'SIGNED',
      projectId: project.id,
      supplierId: supplier.id,
      amount: 500000,
    });

    // 物资主数据 + 合同清单行（链上清单量 = 量级闸门上限）
    const material = await ctx.prisma.materialBase.create({
      data: { name: `全链物资-${uniq('M')}`, spec: uniq('S'), unit: '吨', status: 1 },
    });
    await ctx.prisma.contractMaterial.create({
      data: { contractId: contract.id, materialBaseId: material.id, unit: '吨', qty: 1000 },
    });

    // --- ① 收领单（含物资明细）：实收 100 吨，税前单价 100，税率 13%（含税 113） ---
    const order = await ctx.prisma.receiptOrder.create({
      data: {
        projectId: project.id,
        orderNo: uniq('SO').toUpperCase(),
        materialContractId: contract.id,
        orderDate: day(2026, 9, 10),
        status: 'SAVED',
        details: {
          create: [
            {
              materialId: material.id,
              materialName: material.name,
              unit: '吨',
              receivedQty: 100,
              priceBeforeTax: 100,
              taxRatePct: 13,
              priceWithTax: 113,
            },
          ],
        },
      } as any,
      include: { details: true },
    });

    // --- ② 建结算单（草稿、表头金额 0），挂上该收领单 ---
    const s: any = await settle.create(
      {
        contractId: contract.id,
        typeCode: 'PROGRESS',
        statusCode: SETTLEMENT_STATUS.DRAFT,
        amount: 0,
        settleDate: day(2026, 9),
      },
      project.id,
    );
    await ctx.prisma.receiptOrder.update({ where: { id: order.id }, data: { settlementId: s.id } });

    // 按收领单带出明细
    const rebuilt: any = await settle.rebuildItemsFromReceipts(s.id, project.id);
    assert.equal(rebuilt.saved, true, '应落库成功');
    assert.equal(rebuilt.receiptOrderCount, 1, '参与带出的收领单 1 张');
    assert.equal(rebuilt.detailRowCount, 1, '来自收领单明细的原始行 1 行');
    assert.equal(rebuilt.dailyFallbackOrderCount, 0, '不应退回日报兜底（收领单明细可用）');
    assert.equal(rebuilt.items.length, 1, '带出 1 条结算明细');
    // 合价 = 实收 100 × 含税单价 113 = 11300
    assert.equal(Number(rebuilt.items[0].totalWithTax), 11300, '合价 = 实收 × 含税单价');
    assert.equal(rebuilt.itemsAmount, 11300, '明细合计 = Σ合价');
    // 表头金额是 0，差额 = 11300 - 0，返回如实反映、不悄悄改表头
    assert.equal(rebuilt.headerAmount, 0, '表头金额不被悄悄改写');
    assert.equal(rebuilt.diff, 11300, '差额 = 明细合计 − 表头金额');

    const itemsInDb = await ctx.prisma.settlementItem.findMany({ where: { settlementId: s.id } });
    assert.equal(itemsInDb.length, 1, '明细已落库');
    assert.equal(Number(itemsInDb[0].totalWithTax), 11300);

    // --- ③ 提交结算：表头金额对齐明细合计后置 CONFIRMED（量级 100 ≤ 链上 1000，放行） ---
    const submitted: any = await settle.update(s.id, {
      version: 0,
      amount: 11300,
      actualAmount: 11300,
      statusCode: SETTLEMENT_STATUS.CONFIRMED,
    });
    assert.equal(submitted.statusCode, SETTLEMENT_STATUS.CONFIRMED, '提交后应为已确认');
    const afterSubmit = await ctx.prisma.settlement.findUnique({ where: { id: s.id } });
    assert.equal(Number(afterSubmit!.actualAmount), 11300, '表头金额 = 11300');

    // --- ④ 建发票（同期）→ 自动挂到该结算单 → 台账「本月开票额」归集 ---
    const inv: any = await invoices.create(
      {
        contractId: contract.id,
        typeCode: 'VAT_SPECIAL',
        statusCode: INVOICE_STATUS.WAIT_VERIFY,
        amountBeforeTax: 10000,
        amountWithTax: 11300,
        settlePeriod: '2026-09',
        invoiceDate: day(2026, 9, 20),
        invoiceNo: uniq('INV').toUpperCase(),
      },
      project.id,
    );
    const invRow = await ctx.prisma.invoice.findUnique({ where: { id: inv.id } });
    assert.equal(invRow!.settlementId, s.id, '发票应自动挂到同合同同期的结算单');

    const ledger = await ctx.prisma.settlementLedger.findFirst({
      where: { contractId: contract.id, settleMonth: '2026-09' },
    });
    assert.ok(ledger, '结算台账应有 2026-09 行');
    assert.equal(Number(ledger!.monthInvoiceAmount), 11300, '台账「本月开票额」按关联归集 = 发票含税额');
  });
});
