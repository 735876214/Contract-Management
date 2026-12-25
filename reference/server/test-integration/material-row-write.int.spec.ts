// @domains: contract
import { after, before, describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { bootIntApp, makeContract, makeProject, uniq, type IntContext } from './helpers';
import { MaterialService } from '../src/modules/material/material.service';

/**
 * 集成测试 · **合同物资清单行写路径的数值归一**（真库）。
 *
 * 回归 P3-14：`normalizeRow` 的 `sortOrder` 曾是 `Math.trunc(Number(x) || 0)`——
 * `Number('1e999') || 0 === Infinity`（`||` 挡不住 Infinity），`Math.trunc(Infinity) = Infinity`，
 * 写进 `sortOrder Int` 列 → Prisma 抛错变 500。同文件 `qty/priceBeforeTax` 已用 `num()` 归一。
 * 口径：脏串（溢出串/非数字串）不得让写路径 500；非法 sortOrder 归一为 0。
 */
describe('集成 · 合同物资清单行数值归一', () => {
  let ctx: IntContext;
  let material: MaterialService;

  before(async () => {
    ctx = await bootIntApp();
    material = ctx.get<MaterialService>(MaterialService);
  });
  after(async () => {
    await ctx.app.close();
  });

  const mkBase = () =>
    ctx.prisma.materialBase.create({ data: { name: uniq('MRW-MAT'), spec: 'S', unit: '件' } });

  it('sortOrder 脏串（1e999）归一为 0，不 500 也不臆造 Infinity', async () => {
    const project = await makeProject(ctx.prisma, 'MRW-SORT');
    const contract = await makeContract(ctx.prisma, { projectId: project.id, amount: 1000 });
    const base = await mkBase();

    const row: any = material.createRow(
      { contractId: contract.id, materialBaseId: base.id, unit: '件', qty: 1, sortOrder: '1e999' },
      project.id,
    );
    const created = await row;
    assert.equal(Number(created.sortOrder), 0, 'Infinity 排序号应归一为 0，而不是写入 Infinity 触发 500');
  });

  it('qty/priceBeforeTax 合法值原样落库（num 归一不误伤）；脏值归一为 null', async () => {
    const project = await makeProject(ctx.prisma, 'MRW-QTY');
    const contract = await makeContract(ctx.prisma, { projectId: project.id, amount: 1000 });

    // 合法值
    const base1 = await mkBase();
    const ok: any = await material.createRow(
      { contractId: contract.id, materialBaseId: base1.id, unit: '件', qty: '12.5', priceBeforeTax: '8.80', sortOrder: 3 },
      project.id,
    );
    assert.equal(Number(ok.qty), 12.5);
    assert.equal(Number(ok.priceBeforeTax), 8.8);
    assert.equal(Number(ok.sortOrder), 3);

    // 脏值 → null（num() 归一），不 500
    const base2 = await mkBase();
    const dirty: any = await material.createRow(
      { contractId: contract.id, materialBaseId: base2.id, unit: '件', qty: '1e999', priceBeforeTax: 'abc', sortOrder: 4 },
      project.id,
    );
    assert.equal(dirty.qty, null, 'qty 脏串应归一为 null');
    assert.equal(dirty.priceBeforeTax, null, 'priceBeforeTax 脏串应归一为 null');
  });
});

