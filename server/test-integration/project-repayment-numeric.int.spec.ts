// @domains: project, repayment
import { after, before, describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { bootIntApp, makeContract, makeProject, uniq, type IntContext } from './helpers';
import { ProjectService } from '../src/modules/project';
import { RepaymentService } from '../src/modules/repayment/repayment.service';

/**
 * 集成测试 · **项目自施合同额 / 还款明细期数 的数值归一**（真库）。
 *
 * 回归 P3-16 / P3-17（"请求体脏值 → Prisma Decimal/Int 列"同型扫描）：
 * ① [P3-17] `project.create/update` 的 `selfContractAmount`（Decimal?）此前未归一——字符串脏值
 *    `"1e999"`/`"abc"` 交给 Prisma 直接抛 Unknown/Validation 错误变 **500**，数值 `Infinity` 静默存 null。
 * ② [P3-16] `repayment.normalizeDetail` 的 `period`（Int?）此前 `Number(x) \|\| i+1`——
 *    `Infinity \|\| i+1 === Infinity`（挡不住）→ Prisma Int 静默存 null，`1.5` 被静默截成 1。
 * 口径：脏值不得 500、不得静默变成另一个值；selfContractAmount 非法 → null（Decimal? 可空）；
 *      period 非法/非整 → 回落到顺序号 i+1（确定性排序，不臆造 Infinity、不静默截断）。
 */
describe('集成 · 项目/还款 数值归一', () => {
  let ctx: IntContext;
  let project: ProjectService;
  let repayment: RepaymentService;

  before(async () => {
    ctx = await bootIntApp();
    project = ctx.get<ProjectService>(ProjectService);
    repayment = ctx.get<RepaymentService>(RepaymentService);
  });
  after(async () => {
    await ctx.app.close();
  });

  it('① 项目自施合同额：脏串归一为 null（不 500），合法值原样落库', async () => {
    for (const bad of ['1e999', 'abc']) {
      const p: any = await project.create({ code: uniq('PRJ-NUM'), name: 'P', selfContractAmount: bad } as any);
      assert.equal(p.selfContractAmount, null, `selfContractAmount 脏串「${bad}」应归一为 null，不得 500`);
    }
    const ok: any = await project.create({ code: uniq('PRJ-NUM'), name: 'P', selfContractAmount: '35000' } as any);
    assert.equal(Number(ok.selfContractAmount), 35000, '合法自施合同额须原样落库');
  });

  it('② 还款明细期数：非整/溢出串回落顺序号（不静默 null/截断）', async () => {
    const proj = await makeProject(ctx.prisma, 'RP-NUM');
    const contract = await makeContract(ctx.prisma, { projectId: proj.id });

    const r1: any = await repayment.create(
      { code: uniq('RP-NUM'), contractId: contract.id, details: [{ period: '1e999', amount: 100 }] } as any,
      proj.id,
    );
    assert.equal(Number(r1.details[0].period), 1, 'period 溢出串应回落为顺序号 1（不得静默存 null）');

    const r2: any = await repayment.create(
      { code: uniq('RP-NUM'), contractId: contract.id, details: [{ period: '1.5', amount: 100 }] } as any,
      proj.id,
    );
    assert.equal(Number(r2.details[0].period), 1, 'period 小数应回落为顺序号（不得静默截断成 1 以外的值）');

    // 合法整数期数原样
    const r3: any = await repayment.create(
      { code: uniq('RP-NUM'), contractId: contract.id, details: [{ period: 3, amount: 100 }] } as any,
      proj.id,
    );
    assert.equal(Number(r3.details[0].period), 3, '合法期数原样落库');
  });
});
