import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { checkContractAmount, CONTRACT_AMOUNT_MAX } from '../src/domain/contract-amount.ts';

/**
 * 合同金额上限判定（2026-12-02 渗透加固）。
 *
 * 背景：`assertAmountAndRate` 原来只校验「非负 + 有效数字」，无上限：
 * - 9e15（9 千万亿）能落库，冲击台账/报表派生；
 * - 1e308 超 `numeric(18,2)` 精度，写库抛错被兜成 **500**（应是 400）。
 * 本文件锁住纯判定口径：未填合法 · 非有限/负数/超上限 → 非法。
 */

describe('合同金额上限判定', () => {
  it('未填（undefined / null / 空串）视为合法（与「未填≠0」口径一致）', () => {
    for (const v of [undefined, null, '']) {
      const r = checkContractAmount(v);
      assert.equal(r.ok, true, `未填应合法：${String(v)}`);
      assert.equal(r.error, null);
    }
  });

  it('0 合法（0 是「已填」）', () => {
    assert.equal(checkContractAmount(0).ok, true);
    assert.equal(checkContractAmount('0').ok, true);
  });

  it('正常金额合法（含字符串数字、小数）', () => {
    for (const v of [100000, '100000', 12345.67, 1, 999999999999]) {
      assert.equal(checkContractAmount(v).ok, true, `应合法：${String(v)}`);
    }
  });

  it('负数非法（理由含「不能为负数」）', () => {
    const r = checkContractAmount(-1);
    assert.equal(r.ok, false);
    assert.match(String(r.error), /不能为负数/);
  });

  it('非有限数字非法（NaN / Infinity / 1e999 / abc）', () => {
    for (const v of ['abc', 'Infinity', 'NaN', Infinity, -Infinity]) {
      const r = checkContractAmount(v);
      assert.equal(r.ok, false, `应非法：${String(v)}`);
      assert.match(String(r.error), /不是有效数字/);
    }
    // '1e999' 经 Number() = Infinity，也非法
    assert.equal(checkContractAmount('1e999').ok, false);
  });

  it('恰好等于上限合法，超过上限非法（边界）', () => {
    assert.equal(checkContractAmount(CONTRACT_AMOUNT_MAX).ok, true, '== 上限应合法');
    const over = checkContractAmount(CONTRACT_AMOUNT_MAX * 2);
    assert.equal(over.ok, false, '> 上限应非法');
    assert.match(String(over.error), /超过上限/);
  });

  it('9e15 与 1e308 这类攻击值被挡（渗透用例回归）', () => {
    // 9e15 < 1e15? 否，9e15 = 9,000,000,000,000,000 > 1e15 → 应非法
    assert.equal(checkContractAmount(9e15).ok, false, '9e15 应被上限挡');
    assert.equal(checkContractAmount(1e308).ok, false, '1e308 应被挡（且不炸数据库）');
  });
});
