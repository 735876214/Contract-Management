// @domains: contract
import { after, before, describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { BadRequestException } from '@nestjs/common';
import { PrismaClientKnownRequestError } from '@prisma/client/runtime/library';
import { bootIntApp, makeContract, makeProject, uniq, type IntContext } from './helpers';
import { ContractService } from '../src/modules/contract/contract.service';
import { CONTRACT_CODE_DUPLICATE_MESSAGE } from '../src/modules/contract/contract-code-unique';

/**
 * 集成测试 · 合同编号全系统唯一（2026-12-20）。
 * ① 同号第二次 create → 400「合同编号已存在（合同编号全系统唯一）」；
 * ② 跨项目同号也被拦（旧 @@unique([projectId, code]) 是允许的）；
 * ③ DB 唯一索引真的存在：绕过 service 直接 prisma.contract.create 同号 → P2002。
 */
describe('集成 · 合同编号全系统唯一', () => {
  let ctx: IntContext;
  let contract: ContractService;

  before(async () => {
    ctx = await bootIntApp();
    contract = ctx.get<ContractService>(ContractService);
  });
  after(async () => {
    await ctx.app.close();
  });

  it('同项目同号重复新建 → 400，不产生第二条合同', async () => {
    const project = await makeProject(ctx.prisma, 'CU-SAME');
    const code = uniq('CU-SAME').toUpperCase();
    const first = await contract.create({ code, name: '合同唯一性-第一条', amount: 100 }, project.id, { userId: 'int-test' });
    await assert.rejects(
      () => contract.create({ code, name: '合同唯一性-重复', amount: 100 }, project.id, { userId: 'int-test' }),
      (e: any) => e instanceof BadRequestException && e.message.includes('合同编号已存在'),
      '同项目同号应被 400 拦住',
    );
    const n = await ctx.prisma.contract.count({ where: { code } });
    assert.equal(n, 1, '库里只应有一条该编号的合同');
    assert.equal(first.code, code);
  });

  it('跨项目同号也被拦（全系统唯一，不只是项目内）', async () => {
    const p1 = await makeProject(ctx.prisma, 'CU-X1');
    const p2 = await makeProject(ctx.prisma, 'CU-X2');
    const code = uniq('CU-CROSS').toUpperCase();
    await contract.create({ code, name: '跨项目唯一-1', amount: 100 }, p1.id, { userId: 'int-test' });
    await assert.rejects(
      () => contract.create({ code, name: '跨项目唯一-2', amount: 100 }, p2.id, { userId: 'int-test' }),
      (e: any) => e instanceof BadRequestException && e.message.includes('全系统唯一'),
      '跨项目同号应被拦（编号全系统唯一）',
    );
  });

  it('DB 唯一索引兜底：绕过 service 的 insert 同号 → P2002（Contract_code_key）', async () => {
    const project = await makeProject(ctx.prisma, 'CU-DB');
    const code = uniq('CU-DB').toUpperCase();
    await makeContract(ctx.prisma, { projectId: project.id, code });
    await assert.rejects(
      () => ctx.prisma.contract.create({ data: { projectId: project.id, code, name: 'DB 约束兜底' } }),
      (e: any) => e?.code === 'P2002',
      'DB 层应抛 P2002',
    );
  });
});