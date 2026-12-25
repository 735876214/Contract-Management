import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import {
  normalizeEntityName,
  missingSupplierFields,
  evaluateSupplierAlerts,
  SUPPLIER_ALERT_CODES,
  SUPPLIER_ALERT_LEVEL,
  type SupplierRow,
} from '../src/modules/ai-insight/alerts/rules-supplier.ts';

/**
 * 阶段 1 列 9 · 供应商主数据异常（1-9/2-9）口径锁。
 */

describe('normalizeEntityName：名称规范化', () => {
  it('去公司后缀 → 同名', () => {
    assert.equal(normalizeEntityName('XX建筑有限公司'), normalizeEntityName('XX建筑'));
    assert.equal(normalizeEntityName('XX建筑有限责任公司'), normalizeEntityName('XX建筑'));
  });
  it('去括号内容 → 同名', () => {
    assert.equal(normalizeEntityName('甲公司（华东）'), normalizeEntityName('甲公司'));
  });
  it('全角空格/分隔符归一', () => {
    assert.equal(normalizeEntityName('华　东 建·筑'), normalizeEntityName('华东建筑'));
  });
  it('空值 → 空串', () => {
    assert.equal(normalizeEntityName(null), '');
    assert.equal(normalizeEntityName('  '), '');
  });
  it('不同名不误判相等', () => {
    assert.notEqual(normalizeEntityName('甲一公司'), normalizeEntityName('甲二公司'));
  });
});

describe('missingSupplierFields：关键字段', () => {
  it('齐全 → 空', () => {
    assert.deepEqual(
      missingSupplierFields({ id: 's', bankAccount: '1', legalPerson: '张三', contactName: '李四' }),
      [],
    );
  });
  it('缺银行账号', () => {
    assert.deepEqual(missingSupplierFields({ id: 's', legalPerson: '张三', contactPhone: '1' }), ['银行账号']);
  });
  it('既无联系人又无电话 → 缺联系方式', () => {
    const m = missingSupplierFields({ id: 's', bankAccount: '1', legalPerson: '张三' });
    assert.ok(m.includes('联系方式'));
  });
});

describe('evaluateSupplierAlerts：供应商异常', () => {
  const sups: SupplierRow[] = [
    { id: 's1', name: '甲建筑有限公司', status: 0, liveContractCount: 2, bankAccount: '1', legalPerson: 'a', contactName: 'b' },
    { id: 's2', name: '乙公司', status: 1, bankAccount: '', legalPerson: '', contactName: '', contactPhone: '' },
    { id: 's3', name: '丙建筑', status: 1, bankAccount: '1', legalPerson: 'c', contactName: 'd' },
    { id: 's4', name: '丙建筑有限公司', status: 1, bankAccount: '2', legalPerson: 'e', contactName: 'f' },
  ];

  it('停用且有未完成合同 → HIGH', () => {
    const fs = evaluateSupplierAlerts({ suppliers: sups });
    const hit = fs.find((f) => f.code === SUPPLIER_ALERT_CODES.DISABLED_WITH_LIVE_CONTRACT && f.entityId === 's1');
    assert.ok(hit);
    assert.equal(hit!.level, SUPPLIER_ALERT_LEVEL.HIGH);
  });
  it('启用中缺字段 → MEDIUM', () => {
    const fs = evaluateSupplierAlerts({ suppliers: sups });
    assert.ok(fs.some((f) => f.code === SUPPLIER_ALERT_CODES.MISSING_KEY_FIELDS && f.entityId === 's2'));
  });
  it('s3 与 s4 名规范化一致 → 都报重复', () => {
    const fs = evaluateSupplierAlerts({ suppliers: sups });
    const dup = fs.filter((f) => f.code === SUPPLIER_ALERT_CODES.DUPLICATE_SUPPLIER_NAME);
    assert.ok(dup.some((f) => f.entityId === 's3'));
    assert.ok(dup.some((f) => f.entityId === 's4'));
  });
  it('干净数据（无重复/无缺失/无停用）→ 0 命中', () => {
    const clean: SupplierRow[] = [
      { id: 'x', name: '唯一甲', status: 1, bankAccount: '1', legalPerson: 'a', contactName: 'b' },
      { id: 'y', name: '唯一乙', status: 1, bankAccount: '2', legalPerson: 'c', contactName: 'd' },
    ];
    assert.deepEqual(evaluateSupplierAlerts({ suppliers: clean }), []);
  });
  it('确定性排序：HIGH 在 MEDIUM 之前', () => {
    const fs = evaluateSupplierAlerts({ suppliers: sups });
    const firstMedium = fs.findIndex((f) => f.level === SUPPLIER_ALERT_LEVEL.MEDIUM);
    const lastHigh = fs.map((f) => f.level).lastIndexOf(SUPPLIER_ALERT_LEVEL.HIGH);
    if (firstMedium >= 0 && lastHigh >= 0) assert.ok(lastHigh < firstMedium);
  });
  it('两次调用逐字相同（确定性）', () => {
    assert.deepEqual(evaluateSupplierAlerts({ suppliers: sups }), evaluateSupplierAlerts({ suppliers: sups }));
  });
});
