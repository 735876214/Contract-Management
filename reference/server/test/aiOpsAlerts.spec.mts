import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import {
  evaluateOpsAlerts,
  OPS_ALERT_CODES,
  OPS_ALERT_LEVEL,
  type ProjectOpsRow,
} from '../src/modules/ai-insight/alerts/rules-operations.ts';

/** 阶段 1 列 9 · 项目运营异常（7-9）口径锁。 */

const asOf = '2026-06-30';

describe('evaluateOpsAlerts：运营异常', () => {
  it('签约超 90 天仍无结算 → 命中 a', () => {
    const projects: ProjectOpsRow[] = [
      { projectId: 'p1', projectName: '甲项目', earliestSignDate: '2026-01-01', signedCents: 100000n, settledCents: 0n },
    ];
    const r = evaluateOpsAlerts({ projects, asOf });
    assert.ok(r.findings.some((f) => f.code === OPS_ALERT_CODES.CONTRACT_NO_SETTLEMENT));
  });
  it('签约未超阈值 → 不报 a', () => {
    const projects: ProjectOpsRow[] = [
      { projectId: 'p1', earliestSignDate: '2026-06-01', signedCents: 100000n, settledCents: 0n },
    ];
    const r = evaluateOpsAlerts({ projects, asOf });
    assert.equal(r.findings.filter((f) => f.code === OPS_ALERT_CODES.CONTRACT_NO_SETTLEMENT).length, 0);
  });
  it('有结算但 0 开票且超阈值 → 命中 b', () => {
    const projects: ProjectOpsRow[] = [
      { projectId: 'p1', earliestSignDate: '2026-01-01', signedCents: 100000n, settledCents: 50000n, invoicedCents: 0n },
    ];
    const r = evaluateOpsAlerts({ projects, asOf });
    assert.ok(r.findings.some((f) => f.code === OPS_ALERT_CODES.SETTLED_NO_INVOICE));
  });
  it('成本 > 结算 → 命中 c（HIGH）、倒挂金额正确', () => {
    const projects: ProjectOpsRow[] = [
      { projectId: 'p1', signedCents: 100000n, settledCents: 80000n, costCents: 100000n },
    ];
    const r = evaluateOpsAlerts({ projects, asOf });
    const c = r.findings.find((f) => f.code === OPS_ALERT_CODES.NEGATIVE_MARGIN)!;
    assert.ok(c);
    assert.equal(c.level, OPS_ALERT_LEVEL.HIGH);
    assert.equal(c.amountDiff, '200.00');
  });
  it('无成本数据 → 进 notEvaluated（不误判毛利率）', () => {
    const projects: ProjectOpsRow[] = [{ projectId: 'p1', settledCents: 80000n, costCents: null }];
    const r = evaluateOpsAlerts({ projects, asOf });
    assert.ok(r.notEvaluated.some((s) => s.includes('无成本数据')));
    assert.equal(r.findings.filter((f) => f.code === OPS_ALERT_CODES.NEGATIVE_MARGIN).length, 0);
  });
  it('单供应商占比 ≥ 60% → 命中 d', () => {
    const projects: ProjectOpsRow[] = [
      {
        projectId: 'p1',
        suppliers: [
          { supplierId: 's1', name: '大供应商', signedCents: 80000n },
          { supplierId: 's2', name: '小供应商', signedCents: 20000n },
        ],
      },
    ];
    const r = evaluateOpsAlerts({ projects, asOf });
    const d = r.findings.find((f) => f.code === OPS_ALERT_CODES.SUPPLIER_CONCENTRATION)!;
    assert.ok(d);
    assert.equal(d.facts.占比, '80.0%');
  });
  it('占比低于阈值 → 不报 d', () => {
    const projects: ProjectOpsRow[] = [
      {
        projectId: 'p1',
        suppliers: [
          { supplierId: 's1', signedCents: 50000n },
          { supplierId: 's2', signedCents: 50000n },
        ],
      },
    ];
    const r = evaluateOpsAlerts({ projects, asOf });
    assert.equal(r.findings.filter((f) => f.code === OPS_ALERT_CODES.SUPPLIER_CONCENTRATION).length, 0);
  });
  it('干净项目 → 0 命中', () => {
    const projects: ProjectOpsRow[] = [
      { projectId: 'p1', earliestSignDate: '2026-06-01', signedCents: 100000n, settledCents: 90000n, invoicedCents: 90000n, costCents: 50000n, suppliers: [{ supplierId: 's1', signedCents: 55000n }, { supplierId: 's2', signedCents: 45000n }] },
    ];
    const r = evaluateOpsAlerts({ projects, asOf });
    assert.deepEqual(r.findings, []);
  });
  it('HIGH 排在 MEDIUM 前（确定性排序）', () => {
    const projects: ProjectOpsRow[] = [
      { projectId: 'p1', earliestSignDate: '2026-01-01', signedCents: 100000n, settledCents: 80000n, costCents: 100000n },
    ];
    const r = evaluateOpsAlerts({ projects, asOf });
    assert.equal(r.findings[0].level, OPS_ALERT_LEVEL.HIGH);
  });
});
