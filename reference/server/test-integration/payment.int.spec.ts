// @domains: payment, contract
import { after, before, describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { BadRequestException, ConflictException } from '@nestjs/common';
import { bootIntApp, makeContract, makeProject, uniq, type IntContext } from './helpers';
import { PaymentService } from '../src/modules/payment';

/**
 * 集成测试 · **付款登记写路径**（此前零集成覆盖）。
 *
 * 付款是资金链上唯一"由人手工录入金额"的入口，口径错会直接体现在
 * 台账「累计付款」、看板与防超付闸门三处。这里锁四条真库契约：
 *
 * ① 防超付闸门：默认策略 `WARN` —— 超过「累计结算」只**提示**不拦（返回 `overAmountWarning`），
 *    而不是静默通过（该提示会被前端展示）；
 * ② 非出资状态（`FAILED`/`REFUNDED`）既不计入累计付款，也不参与超付判定；
 * ③ `payMonth` 必须是 `YYYY-MM`（口径：台账/看板按字符串精确匹配月份，
 *    非规范值会让该笔付款在所有月度统计里**消失**）；
 * ④ 项目隔离 + 乐观锁：别项目合同 400；`updateRecord` 缺 version → 409；
 * ⑥ 付款金额「填了却非有限数」→ 400，不静默存 null（空值仍允许 null）——回归 P3-12。
 */
describe('集成 · 付款登记写路径', () => {
  let ctx: IntContext;
  let svc: PaymentService;

  before(async () => {
    ctx = await bootIntApp();
    svc = ctx.get<PaymentService>(PaymentService);
  });
  after(async () => {
    await ctx.app.close();
  });

  const base = (contractId: string, extra: Record<string, any> = {}) => ({
    contractId,
    payMonth: '2026-09',
    amount: 100,
    methodCode: 'TRANSFER',
    statusCode: 'PAID',
    payDate: '2026-09-15',
    ...extra,
  });

  it('① 超付只提示不拦（默认 WARN）：返回 overAmountWarning', async () => {
    const project = await makeProject(ctx.prisma, 'PAY-OVER');
    // 该合同没有任何结算单 → 累计结算 = 0，付任何金额都"超付"
    const contract = await makeContract(ctx.prisma, { projectId: project.id, amount: 1000 });

    const rec: any = await svc.createRecord(base(contract.id), project.id);
    assert.equal(Number(rec.amount), 100);
    assert.ok(rec.overAmountWarning, '默认 WARN 策略下必须回提示（不能静默通过）');
    assert.match(String(rec.overAmountWarning), /付款/);
  });

  it('② 非出资状态（FAILED）不参与超付判定', async () => {
    const project = await makeProject(ctx.prisma, 'PAY-FAIL');
    const contract = await makeContract(ctx.prisma, { projectId: project.id, amount: 1000 });

    const rec: any = await svc.createRecord(base(contract.id, { statusCode: 'FAILED' }), project.id);
    assert.equal(rec.overAmountWarning, undefined, '失败付款不构成实际出资，不该报超付');
  });

  it('③ 付款月份：非法格式必须 400；空月份按付款日期归档；两样都没有才拦', async () => {
    const project = await makeProject(ctx.prisma, 'PAY-MONTH');
    const contract = await makeContract(ctx.prisma, { projectId: project.id, amount: 1000 });

    for (const bad of ['2026-9', '2026/09', '202609', '2026-13']) {
      await assert.rejects(
        () => svc.createRecord(base(contract.id, { payMonth: bad }), project.id),
        (e: any) => e instanceof BadRequestException,
        `非法付款月份「${bad}」必须 400`,
      );
    }

    /**
     * 空月份档位（2026-11-28）：共享助手 `assertYearMonth` 对空值一律放行（它同时服务「结算月份可空」），
     * 对付款记录必须收紧——台账/看板对 payMonth 做**字符串精确匹配**，空串行永远不会被任何月份命中，
     * 用户看到的是「保存成功」，账上的当月付款却静默少一块。
     * 口径：月份空但**有付款日期** → 按日期归档（不拿统计口径去为难用户）；两样都没有 → 400。
     */
    for (const empty of ['', '   ', null, undefined]) {
      const rec: any = await svc.createRecord(base(contract.id, { payMonth: empty }), project.id);
      assert.equal(rec.payMonth, '2026-09', `空月份「${String(empty)}」应按付款日期 2026-09-15 归档`);
    }

    for (const empty of ['', '   ', null, undefined]) {
      await assert.rejects(
        () => svc.createRecord(base(contract.id, { payMonth: empty, payDate: null }), project.id),
        (e: any) => e instanceof BadRequestException && /付款月份为必填/.test(e.message),
        `没有月份也没有付款日期（「${String(empty)}」）必须 400`,
      );
    }

    // 部分更新：不传月份/日期 = 不动这一项；只改日期 = 月份跟着日期走
    const rec: any = await svc.createRecord(base(contract.id), project.id);
    const kept: any = await svc.updateRecord(
      rec.id,
      { amount: 300, version: rec.version, methodCode: 'TRANSFER', statusCode: 'PAID' },
      project.id,
    );
    assert.equal(kept.payMonth, '2026-09', '不传月份的部分更新不该把月份清掉');
    const moved: any = await svc.updateRecord(
      kept.id,
      { payDate: '2026-10-03', version: kept.version },
      project.id,
    );
    assert.equal(moved.payMonth, '2026-10', '只改付款日期时，月份应跟着日期重算（否则这行从 10 月的统计里消失）');
  });
  it('④ 项目隔离：别项目合同 400（防把供应商开户行/账号跨项目带出）', async () => {
    const mine = await makeProject(ctx.prisma, 'PAY-P1');
    const other = await makeProject(ctx.prisma, 'PAY-P2');
    const otherContract = await makeContract(ctx.prisma, { projectId: other.id, amount: 1000 });

    await assert.rejects(
      () => svc.createRecord(base(otherContract.id), mine.id),
      (e: any) => e instanceof BadRequestException && /不属于当前项目/.test(e.message),
      '跨项目挂合同的付款必须被拦',
    );
  });

  it('⑤ 乐观锁：updateRecord 缺 version → 409；正常改逐字段生效', async () => {
    const project = await makeProject(ctx.prisma, 'PAY-LOCK');
    const contract = await makeContract(ctx.prisma, { projectId: project.id, amount: 1000 });
    const rec: any = await svc.createRecord(base(contract.id), project.id);

    await assert.rejects(
      () => svc.updateRecord(rec.id, { amount: 200 }, project.id),
      (e: any) => e instanceof ConflictException,
      '省略 version 必须拒绝',
    );

    const updated: any = await svc.updateRecord(rec.id, { amount: 200, version: rec.version, methodCode: 'TRANSFER', statusCode: 'PAID', payMonth: '2026-09' }, project.id);
    assert.equal(Number(updated.amount), 200);
    assert.ok(updated.version > rec.version, 'version 必须自增');
  });

  /**
   * ⑥ 付款金额「填了但不是有限数」必须 400，不能静默存成 null。
   *
   * 回归 P3-12：`amount` 是 `Decimal?`（可空），此前 create/update 直接用 `num(data.amount)`
   * 落库。`num('1e999')` 与 `num('abc')` 都返回 `null` —— 与「用户没填」无法区分，该笔付款
   * 会静默存成 null 金额，从所有月度付款合计（按 payMonth 求和、跳过 null）里消失，
   * 而 CSV 导入分支对同一脏值早就 `throw RowError('付款金额为必填数字')`（导入拒、表单吞，前后矛盾）。
   * 口径：空值仍可 null（付款行允许先不填金额），填了却非有限数 → 400。
   */
  it('⑥ 付款金额填了却不是有限数 → 400（空值仍允许 null）', async () => {
    const project = await makeProject(ctx.prisma, 'PAY-AMT');
    const contract = await makeContract(ctx.prisma, { projectId: project.id, amount: 1000 });

    // 脏金额：溢出串 / 非数字串 —— 均不可静默落成 null
    for (const bad of ['1e999', 'abc', 'Infinity']) {
      await assert.rejects(
        () => svc.createRecord(base(contract.id, { amount: bad }), project.id),
        (e: any) => e instanceof BadRequestException && /付款金额必须是有效数字/.test(e.message),
        `非法付款金额「${bad}」必须 400，不能静默存 null`,
      );
    }

    // 空金额仍允许为 null（三态：未填 ≠ 0 ≠ 非法）
    for (const blank of ['', null, undefined]) {
      const rec: any = await svc.createRecord(base(contract.id, { amount: blank }), project.id);
      assert.equal(rec.amount, null, `空金额「${String(blank)}」应允许存 null`);
    }

    // update 同样收紧
    const ok: any = await svc.createRecord(base(contract.id, { amount: 100 }), project.id);
    await assert.rejects(
      () => svc.updateRecord(ok.id, { amount: '1e999', version: ok.version, methodCode: 'TRANSFER', statusCode: 'PAID', payMonth: '2026-09' }, project.id),
      (e: any) => e instanceof BadRequestException && /付款金额必须是有效数字/.test(e.message),
      'update 也须拦非法付款金额',
    );
  });
});
