// @domains: procurement, contract
import { after, before, describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { BadRequestException } from '@nestjs/common';
import { bootIntApp, makeProject, uniq, type IntContext } from './helpers';
import { ProcurementTaskService } from '../src/modules/procurement/procurement-task.service';
import { requestContext } from '../src/common/services/request-context';
import { STAGE_KEYS } from '../src/constants/procurementFlow';

/**
 * 集成测试 · **单项采购全链路端到端**（真库、真 publish、真门禁、真采前会阈值）。
 *
 * 场景：SINGLE + 物资，预计采购金额 ≥ 100 万（触发采前会）。
 * 从「未发起」一路 publish 到「合同阶段」，每一步都先验证「缺内容发布会 400」再补齐发布，
 * 并断言阶段链推进与最终自动生成草稿合同：
 *   总清单 → 采前会 → 公告 → 文件 → 成交报告 → 价格对比表 → 生成合同
 *
 * 为什么需要：现有 procurement-publish 只跑 EMERGENCY 全链；SINGLE 全链（含采前会条件阶段、
 * 阶段下标同源校验、成交报告投标人快照补齐、多中标 → 多合同）没有一条端到端串起来的用例，
 * 阶段下标一旦错位（历史踩过「框架链事前说明被标成已发布」）这类回归就挡不住。
 */

describe('集成 · 单项采购全链路（触发采前会 → 生成合同）', () => {
  let ctx: IntContext;
  let svc: ProcurementTaskService;

  before(async () => {
    ctx = await bootIntApp();
    svc = ctx.get<ProcurementTaskService>(ProcurementTaskService);
  });
  after(async () => {
    await ctx.app.close();
  });

  async function projectWithAbbr(tag: string) {
    const project = await makeProject(ctx.prisma, tag);
    const codeAbbr = `AB${Math.random().toString(36).slice(2, 8)}`.toUpperCase().replace(/[^A-Z0-9]/g, '');
    await ctx.prisma.project.update({ where: { id: project.id }, data: { codeAbbr } });
    return project;
  }

  const materialBase = (tag: string) =>
    ctx.prisma.materialBase.create({
      data: { name: `全链物资 ${uniq(tag)}`, spec: 'DN100', unit: '件' },
    });

  it('SINGLE 全链路：逐阶段门禁 → 采前会自动生成 → 发布到底 → 2 中标生成 2 份草稿合同', async () => {
    const project = await projectWithAbbr('FULL-SINGLE');
    const mb = await materialBase('FULL');
    // 预估价 120 万（100 * 12000）> 阈值 100 万 → 触发采前会
    const task: any = await svc.create(
      { type: 'SINGLE', content: '全链路单项采购', procurementCategory: '物资' },
      project.id,
    );

    await requestContext.run({ projectId: project.id }, async () => {
      // --- 阶段 0：总清单 ---
      // 门禁：未编制就发布 → 400
      await assert.rejects(
        () => svc.publish(task.id),
        (e) => e instanceof BadRequestException && /总采购清单/.test((e as any).message),
        '未编制总清单发布会 400',
      );
      const saved = await svc.saveTotalList(task.id, [
        { materialBaseId: mb.id, unit: '件', qty: 100, planPrice: 12000, incomePrice: 13000 } as any,
      ]);
      assert.equal(saved.preMeetingRequired, true, '120 万应触发采前会要求');
      // 保存总清单后 stage 仍为 0：当前编辑阶段是总清单，采前会已作为下一阶段排入链中（locked 前置）
      let detail: any = await svc.findOne(task.id);
      const chainView = (detail.stages || []).map((s: any) => `${s.key}:${s.state}`).join(',');
      assert.match(chainView, /TOTAL_LIST:editing/, '总清单应为当前可编辑阶段');
      assert.match(chainView, /PRE_MEETING:locked/, '采前会已排入链（前置未发布故锁定）');

      // 发布总清单 → 进入采前会
      await svc.publish(task.id);

      // --- 阶段 1：采前会 ---
      await assert.rejects(
        () => svc.publish(task.id),
        (e) => e instanceof BadRequestException && /采前会/.test((e as any).message),
        '采前会未保存内容就发布会 400',
      );
      await svc.savePreMeetingMinutes(task.id, { meetingTime: '2026-12-01', content: '会议纪要正文', host: '甲' });
      await svc.publish(task.id);

      // --- 阶段 2：公告 ---
      await assert.rejects(
        () => svc.publish(task.id),
        (e) => e instanceof BadRequestException && /采购公告/.test((e as any).message),
      );
      await svc.saveNotice(task.id, {
        procurementNo: 'GG-FULL-001',
        procurementTime: '2026-12-02',
        content: '公告正文',
        contacts: ['张三'],
      });
      await svc.publish(task.id);

      // --- 阶段 3：采购文件 ---
      await assert.rejects(
        () => svc.publish(task.id),
        (e) => e instanceof BadRequestException && /采购文件/.test((e as any).message),
      );
      await svc.saveDocument(task.id, { procurementTime: '2026-12-03', responseDeposit: 5000 });
      await svc.publish(task.id);

      // --- 阶段 4：成交报告 ---
      await assert.rejects(
        () => svc.publish(task.id),
        (e) => e instanceof BadRequestException && /成交报告/.test((e as any).message),
      );
      // 先存基本内容（openTime）再导入响应单位（否则 suppliers=0 也会被拦）
      await svc.saveResultReport(task.id, { openTime: '2026-12-04', unitCount: 2 });
      // 用 saveResultReport 直接把两家单位设为中标（走结构化行）
      const a = `中标甲-${uniq('a')}`;
      const b = `中标乙-${uniq('b')}`;
      await svc.saveResultReport(task.id, {
        openTime: '2026-12-04',
        suppliers: [
          { name: a, seq: 1, passedFirst: '是', firstPreTaxTotal: 1200000, secondPreTaxTotal: 1150000 },
          { name: b, seq: 2, passedFirst: '是', firstPreTaxTotal: 1250000, secondPreTaxTotal: 1180000 },
        ],
        candidates: [
          { supplierIndex: 0, name: a, finalPreTaxPrice: 1140000 },
          { supplierIndex: 1, name: b, finalPreTaxPrice: 1170000 },
        ],
      });
      await svc.publish(task.id);

      // --- 阶段 5：价格对比表 ---
      await assert.rejects(
        () => svc.publish(task.id),
        (e) => e instanceof BadRequestException && /价格对比表/.test((e as any).message),
      );
      await svc.savePriceCompare(task.id, {
        pricingMethod: 'FIXED',
        benefitAnalysis: '<p>效益分析</p>',
      });

      // 发布最后阶段 → 触发合同生成
      await svc.publish(task.id);

      detail = await svc.findOne(task.id);
    });

    // 阶段链全部 done + 合同阶段 editing
    const stages = (await requestContext.run({ projectId: project.id }, () => svc.findOne(task.id))).stages as any[];
    const stateOf = (k: string) => stages.find((s) => s.key === k)?.state;
    for (const k of [STAGE_KEYS.TOTAL_LIST, STAGE_KEYS.PRE_MEETING, STAGE_KEYS.NOTICE, STAGE_KEYS.DOCUMENT, STAGE_KEYS.RESULT_REPORT, STAGE_KEYS.PRICE_COMPARE]) {
      assert.equal(stateOf(k), 'done', `阶段 ${k} 应已完成`);
    }
    assert.equal(stateOf(STAGE_KEYS.CONTRACT), 'editing', '合同阶段应进入编辑中');

    // 两个中标单位 → 两份草稿合同，金额取自结构化行最终确认价
    const contracts = await ctx.prisma.contract.findMany({ where: { taskId: task.id } });
    assert.equal(contracts.length, 2, '两个中标单位应生成两份合同');
    const amounts = contracts.map((c) => Number(c.amount)).sort((x, y) => x - y);
    assert.deepEqual(amounts, [1140000, 1170000], '合同金额应取最终确认价');
    assert.ok(contracts.every((c) => c.status === 'DRAFT' && c.taskId === task.id), '均为草稿且关联本任务');
  });
});
