// @domains: procurement, contract
import { after, before, describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { BadRequestException, NotFoundException } from '@nestjs/common';
import { bootIntApp, makeProject, uniq, type IntContext } from './helpers';
import { ProcurementTaskService } from '../src/modules/procurement/procurement-task.service';
import { requestContext } from '../src/common/services/request-context';

/**
 * 集成测试 · **采购工作流主链 + 项目隔离 fail-closed**（真库、真发布）。
 *
 * 为什么必须有这条： `procurement-task.service.ts` 是 2.4k 行的核心编排（`publish()` 一个方法
 * 就要推进阶段 / 回填发布时间 / 自动生成草稿合同），而它此前**没有任何端到端 DB 覆盖**——
 * 只有 `tender-bidders`（招标域结构化）与 `amount-guard`（金额闸门）各擦一个边。
 * 纯函数单测能证明 `procurementFlow.ts` 的阶段链算得对，证明不了"门禁真的接在 `publish()` 上"。
 *
 * 覆盖：
 * ① 紧急采购：总清单未编制 → `publish()` 必须被门禁拦住（400，不是静默成功）；
 * ② 编制总清单后发布 → 阶段推进 + 自动生成 1 份草稿合同（类型由采购类型派生）+ 清单带入合同起草；
 * ③ 项目隔离（2026-11-22 fail-closed）：用**别的项目**的上下文按 id 取任务 → 404；
 *    请求内**漏带项目头**（projectId 为空）→ 400，而不是把过滤放宽后"读到别人的任务"。
 */

describe('集成 · 采购工作流主链（紧急采购）+ 项目隔离', () => {
  let ctx: IntContext;
  let taskService: ProcurementTaskService;

  before(async () => {
    ctx = await bootIntApp();
    taskService = ctx.get<ProcurementTaskService>(ProcurementTaskService);
  });
  after(async () => {
    await ctx.app.close();
  });

  /** 建项目（合同编号要「项目字母简称」段，缺了 nextCode 会报错；该列唯一，故随机后缀） */
  async function projectWithAbbr(tag: string) {
    const project = await makeProject(ctx.prisma, tag);
    const codeAbbr = `AB${Math.random().toString(36).slice(2, 8)}`.toUpperCase().replace(/[^A-Z0-9]/g, '');
    await ctx.prisma.project.update({ where: { id: project.id }, data: { codeAbbr } });
    return project;
  }

  async function materialBase(tag: string) {
    return ctx.prisma.materialBase.create({
      // 计量单位必须命中字典 measurement_unit 的 **itemName**（saveTotalList 按 itemName 校验）
      data: { name: `集成测试物资 ${uniq(tag)}`, spec: 'DN50', unit: '件' },
    });
  }

  it('① 门禁：总清单未编制时 publish() 必须 400（不能静默推进阶段）', async () => {
    const project = await projectWithAbbr('PROC-GATE');
    const task: any = await taskService.create(
      { type: 'EMERGENCY', content: '集成测试-紧急采购（未编制清单）', procurementCategory: '物资' },
      project.id,
    );
    await assert.rejects(
      () => taskService.publish(task.id),
      (e: any) => e instanceof BadRequestException,
      '未编制总清单就发布必须被拦住',
    );
    // 失败后状态不能被"推进到下一步"（事务/顺序正确性的最小断言）
    const after: any = await ctx.prisma.procurementTask.findUnique({ where: { id: task.id } });
    assert.equal(after?.stage, 0, '发布失败后 stage 不应变化');
  });

  it('② 编制总清单 → 发布 → 阶段推进 + 自动生成 1 份草稿合同 + 清单带入起草', async () => {
    const project = await projectWithAbbr('PROC-OK');
    const mb = await materialBase('PROC-OK');
    const task: any = await taskService.create(
      { type: 'EMERGENCY', content: '集成测试-紧急采购（全流程）', procurementCategory: '物资' },
      project.id,
    );

    // 在请求上下文里跑，与线上路径一致（publish/saveTotalList 内部会读 requestContext 做归属校验）
    await requestContext.run({ projectId: project.id }, async () => {
      await taskService.saveTotalList(task.id, [
        { materialBaseId: mb.id, unit: '件', qty: 10, planPrice: 900, incomePrice: 1000 } as any,
      ]);
      await taskService.publish(task.id);
    });

    const detail: any = await requestContext.run({ projectId: project.id }, () => taskService.findOne(task.id));
    const stages = (detail.stages || []).map((s: any) => `${s.key}:${s.state}`).join(', ');
    assert.match(stages, /TOTAL_LIST:done/, `总清单应为已完成，实际 ${stages}`);
    assert.match(stages, /CONTRACT:editing/, `合同阶段应进入编辑中，实际 ${stages}`);

    // 自动生成的草稿合同：1 份、类型由采购类型派生（EMERGENCY）、taskId 关联
    const contracts = await ctx.prisma.contract.findMany({ where: { taskId: task.id, projectId: project.id } });
    assert.equal(contracts.length, 1, '紧急采购应自动生成且只生成 1 份合同');
    assert.equal((contracts[0] as any).typeCode, 'EMERGENCY');
    assert.equal(contracts[0].status, 'DRAFT');

    // 采购总清单的量价带入合同起草清单（不在合同里重录）
    const drafts = await ctx.prisma.contractDraftMaterial.findMany({ where: { contractId: contracts[0].id } });
    assert.equal(drafts.length, 1, '总清单 1 行应带入 1 行草稿清单');
    assert.equal(drafts[0].materialBaseId, mb.id);
    assert.equal(Number(drafts[0].qty), 10);
    assert.equal(Number(drafts[0].priceBeforeTax), 900, '控制价 planPrice 应作为税前单价带入');
  });

  it('③ 隔离 fail-closed：别项目上下文 → 404；请求内漏带项目头 → 400（不再"放宽过滤"）', async () => {
    const projectA = await projectWithAbbr('PROC-ISO-A');
    const projectB = await projectWithAbbr('PROC-ISO-B');
    const task: any = await taskService.create(
      { type: 'EMERGENCY', content: '集成测试-跨项目隔离', procurementCategory: '物资' },
      projectA.id,
    );

    // 本项目的上下文：正常读到
    const mine: any = await requestContext.run({ projectId: projectA.id }, () => taskService.findOne(task.id));
    assert.equal(mine.id, task.id);

    // 别的项目：按 id 直取 → 404（不暴露存在性）
    await assert.rejects(
      () => requestContext.run({ projectId: projectB.id }, () => taskService.findOne(task.id)),
      (e: any) => e instanceof NotFoundException,
      '跨项目按 id 读必须 404',
    );

    // 请求内但漏带 x-project-id：400（改造前是丢掉 projectId 过滤 = 读到别人的数据）
    await assert.rejects(
      () => requestContext.run({ projectId: undefined }, () => taskService.findOne(task.id)),
      (e: any) => e instanceof BadRequestException && /缺少项目上下文/.test(String(e.message)),
      '请求内缺项目上下文必须 400',
    );
  });
});
