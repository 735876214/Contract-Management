import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import {
  checkStep,
  checkPlan,
  planFingerprint,
  verifyConfirm,
  confirmTokenFor,
  AGENT_TOOL_RISK,
  type AgentToolDef,
  type AgentStep,
} from '../src/modules/ai-core/agent/agent-framework.ts';

/**
 * 阶段 0 · Agent 执行框架：规划校验 + 两阶段确认的口径锁。
 * 锁住：白名单、必填参数、DANGER 拒绝、写工具需确认、指纹稳定、确认令牌防篡改。
 */

const TOOLS: AgentToolDef[] = [
  { code: 'search_supplier', name: '查供应商', risk: AGENT_TOOL_RISK.READ },
  { code: 'create_inquiry', name: '生成询价单', risk: AGENT_TOOL_RISK.WRITE, required: ['contractId'] },
  { code: 'delete_all', name: '清库', risk: AGENT_TOOL_RISK.DANGER },
];

describe('checkStep：单步校验', () => {
  it('只读工具：ok、不需确认', () => {
    const c = checkStep({ tool: 'search_supplier', args: {} }, TOOLS);
    assert.equal(c.ok, true);
    assert.equal(c.needsConfirm, false);
    assert.equal(c.risk, AGENT_TOOL_RISK.READ);
  });
  it('写工具：ok、需确认', () => {
    const c = checkStep({ tool: 'create_inquiry', args: { contractId: 'c1' } }, TOOLS);
    assert.equal(c.ok, true);
    assert.equal(c.needsConfirm, true);
  });
  it('写工具缺必填参数 → 失败', () => {
    const c = checkStep({ tool: 'create_inquiry', args: {} }, TOOLS);
    assert.equal(c.ok, false);
    assert.ok(c.errors.some((e) => e.includes('contractId')));
  });
  it('未知工具 → 失败', () => {
    const c = checkStep({ tool: 'nope', args: {} }, TOOLS);
    assert.equal(c.ok, false);
    assert.equal(c.risk, null);
  });
  it('DANGER 工具一律拒绝自动执行（即便参数齐全）', () => {
    const c = checkStep({ tool: 'delete_all', args: {} }, TOOLS);
    assert.equal(c.ok, false);
    assert.ok(c.errors.some((e) => e.includes('高危')));
  });
});

describe('checkPlan：整份计划', () => {
  it('全只读 → 不需确认', () => {
    const p = checkPlan([{ tool: 'search_supplier', args: {} }], TOOLS);
    assert.equal(p.ok, true);
    assert.equal(p.needsConfirm, false);
    assert.equal(p.hasWrite, false);
  });
  it('含写工具 → 需确认', () => {
    const p = checkPlan(
      [{ tool: 'search_supplier', args: {} }, { tool: 'create_inquiry', args: { contractId: 'c1' } }],
      TOOLS,
    );
    assert.equal(p.ok, true);
    assert.equal(p.hasWrite, true);
    assert.equal(p.needsConfirm, true);
  });
  it('任一步非法 → 整体失败，错误带步号', () => {
    const p = checkPlan([{ tool: 'search_supplier', args: {} }, { tool: 'create_inquiry', args: {} }], TOOLS);
    assert.equal(p.ok, false);
    assert.ok(p.errors.some((e) => e.startsWith('第 2 步')));
  });
});

describe('planFingerprint / verifyConfirm：确认令牌防篡改', () => {
  it('相同计划 → 相同指纹（参数键顺序无关）', () => {
    const a: AgentStep[] = [{ tool: 'create_inquiry', args: { contractId: 'c1', note: 'x' } }];
    const b: AgentStep[] = [{ tool: 'create_inquiry', args: { note: 'x', contractId: 'c1' } }];
    assert.equal(planFingerprint(a), planFingerprint(b));
  });
  it('参数变了 → 指纹变', () => {
    const a: AgentStep[] = [{ tool: 'create_inquiry', args: { contractId: 'c1' } }];
    const b: AgentStep[] = [{ tool: 'create_inquiry', args: { contractId: 'c2' } }];
    assert.notEqual(planFingerprint(a), planFingerprint(b));
  });
  it('令牌匹配 → 可执行', () => {
    const steps: AgentStep[] = [{ tool: 'create_inquiry', args: { contractId: 'c1' } }];
    const r = verifyConfirm(steps, confirmTokenFor(steps));
    assert.equal(r.ok, true);
  });
  it('确认后被篡改（令牌对不上）→ 拒绝执行', () => {
    const original: AgentStep[] = [{ tool: 'create_inquiry', args: { contractId: 'c1' } }];
    const token = confirmTokenFor(original);
    const tampered: AgentStep[] = [{ tool: 'create_inquiry', args: { contractId: 'c2' } }];
    const r = verifyConfirm(tampered, token);
    assert.equal(r.ok, false);
    assert.ok(r.reason.includes('不一致'));
  });
  it('空令牌 → 拒绝', () => {
    const r = verifyConfirm([{ tool: 'search_supplier', args: {} }], '');
    assert.equal(r.ok, false);
  });
});
