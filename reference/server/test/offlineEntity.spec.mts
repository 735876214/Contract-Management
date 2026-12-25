import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { OFFLINE_ENTITIES, isOfflineEntity, delegateNameOf, contractIdOf } from '../src/modules/offline/offline-entity.ts';

/**
 * 离线同步「实体白名单 / delegate 名」纯函数锁。
 * - 白名单外（系统表/日志/只读）→ 不允许离线写（防写坏）。
 * - Prisma model 名 → camelCase delegate 名。
 */

describe('offline-entity：离线可写白名单', () => {
  it('白名单内的实体 → true', () => {
    assert.equal(isOfflineEntity('Contract'), true);
    assert.equal(isOfflineEntity('DailyReport'), true);
    assert.equal(isOfflineEntity('Settlement'), true);
  });
  it('白名单外 → false', () => {
    assert.equal(isOfflineEntity('OperationLog'), false);
    assert.equal(isOfflineEntity('SysParam'), false);
    assert.equal(isOfflineEntity(''), false);
  });
  it('白名单无重复', () => {
    assert.equal(new Set(OFFLINE_ENTITIES).size, OFFLINE_ENTITIES.length);
  });
});

describe('offline-entity：delegateNameOf', () => {
  it('Prisma model 名 → camelCase', () => {
    assert.equal(delegateNameOf('Contract'), 'contract');
    assert.equal(delegateNameOf('DailyReport'), 'dailyReport');
    assert.equal(delegateNameOf('LaborAuthLedger'), 'laborAuthLedger');
    assert.equal(delegateNameOf(''), '');
  });
});
describe('offline-entity：contractIdOf（归档锁关联）', () => {
  it('Contract → 自身 id', () => {
    assert.equal(contractIdOf('Contract', { id: 'c1' }), 'c1');
  });
  it('带 contractId 的实体 → contractId', () => {
    assert.equal(contractIdOf('Settlement', { id: 's1', contractId: 'c1' }), 'c1');
    assert.equal(contractIdOf('DailyReport', { id: 'd1', contractId: 'c1' }), 'c1');
  });
  it('ReceiptOrder → materialContractId（无则 subcontractId / supplySubcontractId）', () => {
    assert.equal(contractIdOf('ReceiptOrder', { id: 'r1', materialContractId: 'c1' }), 'c1');
    assert.equal(contractIdOf('ReceiptOrder', { id: 'r1', subcontractId: 'c2' }), 'c2');
    assert.equal(contractIdOf('ReceiptOrder', { id: 'r1' }), null);
  });
  it('不挂合同的实体 → null', () => {
    assert.equal(contractIdOf('Supplier', { id: 'x1' }), null);
    assert.equal(contractIdOf('MaterialBase', { id: 'm1' }), null);
  });
  it('空行 → null', () => {
    assert.equal(contractIdOf('Contract', null), null);
    assert.equal(contractIdOf('Settlement', {}), null);
  });
});

