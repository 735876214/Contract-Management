import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import {
  checkRequired,
  checkFormats,
  reviewSettlement,
  reviewReceipt,
  REVIEW_SEVERITY,
} from '../src/modules/ai-insight/review/review-service.ts';

/** 阶段 1 · 单据预审（1-2/2-2/5-2/6-2）口径锁。 */

describe('checkRequired：必填', () => {
  it('缺必填 → ERROR', () => {
    const issues = checkRequired({ a: '' }, [{ key: 'a', label: '甲', required: true }]);
    assert.equal(issues.length, 1);
    assert.equal(issues[0].severity, REVIEW_SEVERITY.ERROR);
  });
  it('非必填缺 → 不报', () => {
    assert.deepEqual(checkRequired({}, [{ key: 'a', label: '甲' }]), []);
  });
});

describe('checkFormats：格式', () => {
  it('合法 USCC/手机/邮箱通过', () => {
    const issues = checkFormats(
      { u: '91350211M000100Y43', p: '13812345678', e: 'a@b.com' },
      [
        { key: 'u', label: '信用代码', kind: 'USCC' },
        { key: 'p', label: '电话', kind: 'PHONE' },
        { key: 'e', label: '邮箱', kind: 'EMAIL' },
      ],
    );
    assert.deepEqual(issues, []);
  });
  it('非法手机/邮箱 → ERROR，空值跳过', () => {
    const issues = checkFormats({ p: '12345', e: 'bad' }, [
      { key: 'p', label: '电话', kind: 'PHONE' },
      { key: 'e', label: '邮箱', kind: 'EMAIL' },
      { key: 'x', label: '信用代码', kind: 'USCC' },
    ]);
    assert.equal(issues.length, 2);
  });
});

describe('reviewSettlement：结算单据预审', () => {
  it('表头 = 明细合计 → 通过', () => {
    const r = reviewSettlement({
      headerAmount: '300.00',
      items: [
        { name: 'A', qty: 1, price: 100, total: '100.00' },
        { name: 'B', qty: 1, price: 200, total: '200.00' },
      ],
    });
    assert.equal(r.ok, true);
  });
  it('表头与合计差超容差 → ERROR', () => {
    const r = reviewSettlement({
      headerAmount: '500.00',
      items: [{ name: 'A', qty: 1, price: 100, total: '100.00' }],
    });
    assert.equal(r.ok, false);
    assert.ok(r.issues.some((i) => i.field === 'headerAmount' && i.severity === REVIEW_SEVERITY.ERROR));
  });
  it('空明细 → ERROR', () => {
    const r = reviewSettlement({ headerAmount: '0', items: [] });
    assert.equal(r.ok, false);
  });
  it('明细缺数量 → ERROR', () => {
    const r = reviewSettlement({ headerAmount: '100.00', items: [{ name: 'A', qty: '', price: 1, total: '100.00' }] });
    assert.ok(r.issues.some((i) => i.field.includes('qty')));
  });
  it('表头为空 → ERROR（未填≠0）', () => {
    const r = reviewSettlement({ headerAmount: '', items: [{ name: 'A', qty: 1, total: '1.00' }] });
    assert.ok(r.issues.some((i) => i.field === 'headerAmount'));
  });
});

describe('reviewReceipt：验收单据预审', () => {
  it('正常单据通过', () => {
    const r = reviewReceipt({
      rows: [{ materialName: 'A', orderedQty: 10, receivedQty: 8 }],
      orderDate: '2026-01-01',
      receiveDate: '2026-01-05',
    });
    assert.equal(r.ok, true);
  });
  it('实收超应收 → WARN（不阻断）', () => {
    const r = reviewReceipt({ rows: [{ materialName: 'A', orderedQty: 10, receivedQty: 12 }] });
    assert.equal(r.ok, true);
    assert.ok(r.issues.some((i) => i.severity === REVIEW_SEVERITY.WARN));
  });
  it('收货日期早于下单日期 → ERROR', () => {
    const r = reviewReceipt({
      rows: [{ materialName: 'A', orderedQty: 1, receivedQty: 1 }],
      orderDate: '2026-02-01',
      receiveDate: '2026-01-01',
    });
    assert.equal(r.ok, false);
  });
  it('缺实收数量 → ERROR', () => {
    const r = reviewReceipt({ rows: [{ materialName: 'A', orderedQty: 1, receivedQty: '' }] });
    assert.equal(r.ok, false);
  });
});