import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import {
  CONTRACT_CODE_DUPLICATE_MESSAGE,
  conflictTargetFields,
  isContractCodeConflict,
  contractCodeConflictMessage,
} from '../src/modules/contract/contract-code-unique.ts';

/**
 * 合同编号全系统唯一（2026-12-20）· 纯函数锁：
 * P2002 且 target 含 code → 可读 400 文案（预检与 P2002 兜底同一句）。
 */
describe('合同编号唯一：P2002 冲突识别', () => {
  it('target 为数组（Prisma 常见形态）→ 含 code 即合同编号冲突', () => {
    assert.equal(isContractCodeConflict({ code: 'P2002', meta: { target: ['code'] } }), true);
    assert.equal(contractCodeConflictMessage({ code: 'P2002', meta: { target: ['code'] } }), CONTRACT_CODE_DUPLICATE_MESSAGE);
  });
  it('target 为空格分隔字符串也能认（Prisma 个别驱动）', () => {
    assert.deepEqual(conflictTargetFields({ meta: { target: 'code' } }), ['code']);
    assert.equal(isContractCodeConflict({ code: 'P2002', meta: { target: 'code' } }), true);
  });
  it('其他唯一键（supplementSeq / 其它表）不算合同编号冲突', () => {
    assert.equal(isContractCodeConflict({ code: 'P2002', meta: { target: ['parentContractId', 'supplementSeq'] } }), false);
    assert.equal(contractCodeConflictMessage({ code: 'P2002', meta: { target: ['parentContractId', 'supplementSeq'] } }), null);
    assert.equal(isContractCodeConflict({ code: 'P2003' }), false);
    assert.equal(isContractCodeConflict({ code: 'P2002' }), true, '无 target 时 P2002 也按冲突兜底');
  });
  it('中文文案写明「全系统唯一」且与预检同句', () => {
    assert.ok(CONTRACT_CODE_DUPLICATE_MESSAGE.includes('合同编号已存在'));
    assert.ok(CONTRACT_CODE_DUPLICATE_MESSAGE.includes('全系统唯一'));
  });
});