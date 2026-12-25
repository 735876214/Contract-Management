/**
 * 阶段 0 · Agent 执行框架（矩阵列 11 底座，纯函数部分）—— **规划 → 工具白名单 → 两阶段确认**。
 *
 * == 为什么先做"框架"而不是直接"自主执行" ==
 * 列 11 最终要的是"供应链任务自主执行"（自动生成询价单/整理对账材料…）。
 * 但本项目最硬的红线是：**模型不许直接写库、任何写操作必须经人确认、全程留痕**。
 * 所以先把"框架"（这一步能做什么、参数是否合规、需要谁确认、确认前后的状态机）做成纯函数，
 * 再由 service 层接既有业务写入原语（走 owner 模块 index.ts），阶段 4 才往上长"执行"。
 *
 * == 三段式（与 register 的 parse/confirm 同口径）==
 *   ① plan：根据意图，模型只能输出"要调用哪个注册过的工具 + 参数"，**不能输出 SQL/任意代码**；
 *   ② validate：框架校验工具在白名单内、参数符合 schema、且该工具是否属"写工具"；
 *   ③ confirm：写工具必须带一次性确认令牌，令牌与"计划指纹"绑定，防"确认了 A 却执行了 B"。
 *
 * 本文件只做**规则与状态机**，不读 DB、不调模型、不执行业务写入——那些在 service/工具注册层。
 */

/** 工具风险等级：read=只读（可直接跑）；write=写库（必须人确认）；danger=高危（禁用于自动执行） */
export const AGENT_TOOL_RISK = { READ: 'READ', WRITE: 'WRITE', DANGER: 'DANGER' } as const;
export type AgentToolRisk = (typeof AGENT_TOOL_RISK)[keyof typeof AGENT_TOOL_RISK];

/** 一个注册工具的定义（白名单条目） */
export interface AgentToolDef {
  /** 工具码（唯一） */
  code: string;
  /** 中文名 */
  name: string;
  /** 风险等级 */
  risk: AgentToolRisk;
  /** 必填参数名集合（框架只做"有没有给"，值合法性由工具自己校验） */
  required?: string[];
}

/** 模型规划出的一步（要执行的工具 + 参数） */
export interface AgentStep {
  tool: string;
  args: Record<string, unknown>;
}

/** 校验结论 */
export interface StepCheck {
  ok: boolean;
  /** 命中的错误（ok=false 时非空） */
  errors: string[];
  /** 该步的风险等级（工具不在白名单时为 null） */
  risk: AgentToolRisk | null;
  /** 是否需要人确认（写工具需确认；只读不需要） */
  needsConfirm: boolean;
}

/**
 * 校验单步：工具必须在白名单、必填参数齐全。**DANGER 工具一律拒绝自动执行**（即便人确认也不放行
 * 编辑自动链路，必须走人工原生界面）——这是"执行框架"与"直接给模型一个能写库的手"的分界。
 */
export function checkStep(step: AgentStep, tools: AgentToolDef[]): StepCheck {
  const errors: string[] = [];
  const def = tools.find((t) => t.code === step.tool);
  if (!def) {
    return { ok: false, errors: [`未知工具 ${step.tool}（不在白名单内，拒绝执行）`], risk: null, needsConfirm: false };
  }
  if (def.risk === AGENT_TOOL_RISK.DANGER) {
    return { ok: false, errors: [`工具 ${def.name} 属高危操作，禁止在自动执行链路中调用，请到对应页面人工操作`], risk: def.risk, needsConfirm: false };
  }
  for (const key of def.required ?? []) {
    const v = step.args?.[key];
    if (v === undefined || v === null || v === '') errors.push(`工具 ${def.name} 缺少必填参数 ${key}`);
  }
  return {
    ok: errors.length === 0,
    errors,
    risk: def.risk,
    needsConfirm: def.risk === AGENT_TOOL_RISK.WRITE,
  };
}

/** 一次完整计划的校验结论 */
export interface PlanCheck {
  ok: boolean;
  errors: string[];
  steps: StepCheck[];
  /** 计划里是否含写工具（决定整体是否需要确认） */
  hasWrite: boolean;
  /** 整体是否需要人确认（含任一写工具即需要） */
  needsConfirm: boolean;
}

/** 校验整份计划（逐步校验 + 汇总） */
export function checkPlan(steps: AgentStep[], tools: AgentToolDef[]): PlanCheck {
  const checks = steps.map((s) => checkStep(s, tools));
  const errors: string[] = [];
  checks.forEach((c, i) => {
    for (const e of c.errors) errors.push(`第 ${i + 1} 步：${e}`);
  });
  const hasWrite = checks.some((c) => c.risk === AGENT_TOOL_RISK.WRITE);
  return {
    ok: errors.length === 0,
    errors,
    steps: checks,
    hasWrite,
    needsConfirm: hasWrite,
  };
}

/**
 * 计划指纹：把"工具序列 + 参数"稳定序列化成字符串再算一个简单哈希。
 *
 * 用途：确认令牌与指纹绑定，确认时重算指纹比对——防"用户确认的是 A 计划，实际执行被换成 B"。
 * - 参数按 key 排序，保证同义对象得到同指纹；
 * - 不追求密码学强度（不是防伪造，是防"前端/链路被篡改后悄悄换了步骤"）。
 */
export function planFingerprint(steps: AgentStep[]): string {
  const canonical = steps.map((s) => ({ tool: s.tool, args: sortObject(s.args) }));
  const json = JSON.stringify(canonical);
  return fnv1a(json);
}

function sortObject(v: unknown): unknown {
  if (Array.isArray(v)) return v.map(sortObject);
  if (v && typeof v === 'object') {
    const out: Record<string, unknown> = {};
    for (const k of Object.keys(v as Record<string, unknown>).sort()) out[k] = sortObject((v as any)[k]);
    return out;
  }
  return v;
}

/** FNV-1a 32 位哈希（十六进制 8 位）；纯、稳定、无依赖 */
function fnv1a(str: string): string {
  let h = 0x811c9dc5;
  for (let i = 0; i < str.length; i++) {
    h ^= str.charCodeAt(i);
    h = (h + ((h << 1) + (h << 4) + (h << 7) + (h << 8) + (h << 24))) >>> 0;
  }
  return h.toString(16).padStart(8, '0');
}

/** 确认令牌 = 计划指纹（一次性；service 层可再加过期/用户绑定） */
export function confirmTokenFor(steps: AgentStep[]): string {
  return planFingerprint(steps);
}

/**
 * 确认校验：确认令牌必须与当前计划指纹一致，否则拒绝执行（防"确认 A 执行 B"）。
 * 这正是两阶段落库的最关键一环。返回能否执行 + 原因。
 */
export function verifyConfirm(steps: AgentStep[], token: string): { ok: boolean; reason: string } {
  const expected = planFingerprint(steps);
  if (!token) return { ok: false, reason: '缺少确认令牌：写操作必须先经人确认' };
  if (token !== expected) {
    return { ok: false, reason: '确认令牌与当前计划不一致（计划在确认后被改动），已拒绝执行，请重新确认' };
  }
  return { ok: true, reason: '确认令牌匹配' };
}
