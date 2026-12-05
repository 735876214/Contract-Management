import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { buildProfile } from '../src/modules/ai-core/profile.ts';

/**
 * 阶段 0 · 画像底座：维度聚合的口径锁。
 * 锁住：金额合计、平均、占比、最近日期、null 不并入金额、排序、截断。
 */

describe('buildProfile：按维度聚合', () => {
  it('按 key 聚合笔数与金额', () => {
    const rows = [
      { key: 's1', label: '甲供应商', amount: '100.00', date: '2026-01-01' },
      { key: 's1', amount: '300.00', date: '2026-02-01' },
      { key: 's2', label: '乙供应商', amount: '600.00', date: '2026-03-01' },
    ];
    const p = buildProfile(rows);
    assert.equal(p.totalRows, 3);
    const s1 = p.entries.find((e) => e.key === 's1')!;
    assert.equal(s1.count, 2);
    assert.equal(s1.totalAmount, '400.00');
    assert.equal(s1.avgAmount, '200.00');
    assert.equal(s1.maxAmount, '300.00');
    assert.equal(s1.lastDate, '2026-02-01');
    assert.equal(s1.label, '甲供应商');
  });
  it('占比合计 = 1，单项金额占比正确', () => {
    const rows = [
      { key: 'a', amount: '250.00' },
      { key: 'b', amount: '750.00' },
    ];
    const p = buildProfile(rows);
    const a = p.entries.find((e) => e.key === 'a')!;
    assert.equal(a.amountShare, 0.25);
    assert.equal(p.grandTotal, '1000.00');
  });
  it('amount 为 null 的行计入笔数但不并入金额', () => {
    const rows = [
      { key: 'a', amount: null, date: '2026-01-01' },
      { key: 'a', amount: '50.00' },
    ];
    const p = buildProfile(rows);
    const a = p.entries[0];
    assert.equal(a.count, 2);
    assert.equal(a.totalAmount, '50.00');
  });
  it('全部无金额 → note 提示、grandTotal 0', () => {
    const p = buildProfile([{ key: 'a', amount: null }]);
    assert.equal(p.grandTotal, '0.00');
    assert.ok(p.note.length > 0);
    assert.equal(p.entries[0].totalAmount, null);
  });
  it('默认按金额降序；无金额条目排在后面', () => {
    const rows = [
      { key: 'small', amount: '10.00' },
      { key: 'big', amount: '900.00' },
      { key: 'noamt', amount: null },
    ];
    const p = buildProfile(rows);
    assert.deepEqual(p.entries.map((e) => e.key), ['big', 'small', 'noamt']);
  });
  it('limit 截断', () => {
    const rows = [{ key: 'a', amount: '1.00' }, { key: 'b', amount: '2.00' }, { key: 'c', amount: '3.00' }];
    const p = buildProfile(rows, { limit: 2 });
    assert.equal(p.entries.length, 2);
    assert.equal(p.totalRows, 3);
  });
  it('空 key 跳过', () => {
    const p = buildProfile([{ key: '', amount: '1.00' }]);
    assert.equal(p.entries.length, 0);
  });
  it('同 key 不同 label：先到有 label 的生效', () => {
    const rows = [
      { key: 'k', label: null, amount: '1.00' },
      { key: 'k', label: '正式名', amount: '2.00' },
    ];
    const p = buildProfile(rows);
    assert.equal(p.entries[0].label, '正式名');
  });
});
