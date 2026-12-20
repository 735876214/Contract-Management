import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { collectArchiveMonthlyGroups } from '../src/modules/archive/archive-monthly-groups.ts';

const opts = { folderName: (c: string | null, n: string | null, id: string) => `${c}-${n}` || id, unlinked: '未关联合同' };

describe('归档月度结算单 · 分组来源（结算单 ∪ 台账行）', () => {
  it('有台账行、无结算单的 (合同, 月) 也要出分组（之前整月丢包）', () => {
    const g = collectArchiveMonthlyGroups([], [{ settleMonth: '2026-03', contractId: 'c1', contractCode: 'HT-001', contractName: '钢筋' }], 1, opts);
    assert.deepEqual(g, [{ contractId: 'c1', cf: 'HT-001-钢筋', month: '2026-03' }]);
  });
  it('结算单与台账行同 (合同, 月) 去重，只剩一组', () => {
    const g = collectArchiveMonthlyGroups(
      [{ settleDate: new Date(2026, 0, 31), contractId: 'c1', contractCode: 'HT-001', contractName: '钢筋' }],
      [{ settleMonth: '2026-01', contractId: 'c1', contractCode: 'HT-001', contractName: '钢筋' }],
      1, opts,
    );
    assert.equal(g.length, 1);
    assert.equal(g[0].month, '2026-01');
  });
  it('contractId 为 null 的分组用 未关联合同 文件夹（调用方据 contractId===null 传 null 给 exportLedger）', () => {
    const g = collectArchiveMonthlyGroups([], [{ settleMonth: '2026-02', contractId: null, contractCode: null, contractName: null }], 1, opts);
    assert.equal(g.length, 1);
    assert.equal(g[0].contractId, null);
    assert.equal(g[0].cf, '未关联合同');
  });
  it('无 settleDate / 无 settleMonth 的行跳过', () => {
    const g = collectArchiveMonthlyGroups([{ settleDate: null, contractId: 'c1', contractCode: 'x', contractName: 'y' }], [{ settleMonth: null, contractId: 'c1', contractCode: 'x', contractName: 'y' }], 1, opts);
    assert.equal(g.length, 0);
  });
});