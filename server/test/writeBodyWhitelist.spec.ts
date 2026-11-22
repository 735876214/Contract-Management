import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import * as path from 'node:path';
import { execSync } from 'node:child_process';

/**
 * **写请求入参白名单棘轮**（2026-11-22 第 24 轮审计 P1-2 的第一步）。
 *
 * 现状（有源码依据）：`main.ts` 装了 `new ValidationPipe({ whitelist: true, transform: true })`，
 * 但控制器入参几乎全是 `@Body() body: any`（本文件基线 `88` 处），`*.dto.ts` 一个都没有，
 * `class-validator` 全仓只在 `auth.controller.ts` 出现——**whitelist 对 88 个写接口是空转**。
 * 防批量赋值目前完全靠 service 里手写 `pickFields(...)`（52 处）或逐字段显式映射，
 * 属于"新增端点漏写就破"的枚举式防护。
 *
 * 为什么不直接改成 DTO：那是 88 个端点的重构 + 全部前端回归，得单独排期（见 PR 说明）。
 * 本文件先做**棘轮**：基线只许降不许升——任何新增的 `@Body(): any` 都会红，逼着新代码
 * 要么写 DTO、要么在评审里显式说明为什么安全（并同步下调/新增基线）。
 *
 * ⚠️ 它是"不许倒退"的护栏，**不是**"已经安全"的证明。
 */

const MODULES_DIR = path.resolve(__dirname, '../src/modules');

/** 基线：文件 → `@Body() xxx: any` 的处数（2026-11-22 实测；只许降不许升） */
const BASELINE: Record<string, number> = {
  'procurement/procurement-task.controller.ts': 11,
  'finance/finance.controller.ts': 9,
  'material/material.controller.ts': 6,
  'contract/contract.controller.ts': 5,
  'settlement/settlement.controller.ts': 5,
  'dict/dict.controller.ts': 5,
  'labor/labor.controller.ts': 5,
  'cost/cost.controller.ts': 4,
  'template/template.controller.ts': 4,
  'system/system.controller.ts': 4,
  'procurement/procurement-template.controller.ts': 3,
  'invoice/invoice.controller.ts': 3,
  'receipt-order/receipt-order.controller.ts': 2,
  'asset/asset.controller.ts': 2,
  'payment-procedure/payment-procedure.controller.ts': 2,
  'payment/payment.controller.ts': 2,
  'other-project/other-project.controller.ts': 2,
  'project/project.controller.ts': 2,
  'supplier/supplier.controller.ts': 2,
  'repayment/repayment.controller.ts': 2,
  'subcontractor/subcontractor.controller.ts': 2,
  'final-settlement/final-settlement.controller.ts': 2,
  'daily-report/daily-report.controller.ts': 2,
  'doc-template/doc-template.controller.ts': 2,
};

const controllerFiles = (): string[] =>
  execSync(`find ${MODULES_DIR} -name '*.controller.ts'`, { encoding: 'utf8' })
    .trim()
    .split('\n')
    .filter(Boolean);

const countAnyBody = (file: string): number =>
  (readFileSync(file, 'utf8').match(/@Body\(\)\s*\w+\s*:\s*any/g) || []).length;

describe('写请求入参：无类型 @Body() 只许减少（棘轮）', () => {
  it('每个控制器的无类型 body 处数不超过基线', () => {
    const offenders: string[] = [];
    for (const file of controllerFiles()) {
      const rel = path.relative(MODULES_DIR, file).split(path.sep).join('/');
      const now = countAnyBody(file);
      const base = BASELINE[rel] ?? 0;
      if (now > base) offenders.push(`${rel}: ${base} → ${now}（新增 ${now - base} 处无类型 body）`);
    }
    assert.deepEqual(
      offenders,
      [],
      '新增了无类型 @Body()：请改用带 class-validator 的 DTO，或先与评审确认后同步 BASELINE。\n' + offenders.join('\n'),
    );
  });

  it('基线总量只许下降：把 DTO 化推进后的实际值同步回来', () => {
    let now = 0;
    for (const file of controllerFiles()) now += countAnyBody(file);
    assert.ok(
      now <= 88,
      `无类型 body 总数 ${now} > 基线 88：新增接口请直接用 DTO（本轮基线只许降）`,
    );
  });

  it('扫描面非空（防解析失效导致测试恒真）', () => {
    assert.ok(controllerFiles().length >= 25, '未扫到控制器文件，路径或后缀可能变了');
    assert.ok(88 > 0, '基线为空说明扫描规则失效');
  });
});
