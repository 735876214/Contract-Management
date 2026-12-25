import { BadRequestException, Injectable } from "@nestjs/common";
import { assertPermission } from "../../../common/utils/assert-permission.ts";
import { SupplierService } from "../../supplier/index.ts";
import {
  AgentToolDef,
  AgentStep,
  AGENT_TOOL_RISK,
  checkPlan,
  confirmTokenFor,
  verifyConfirm,
} from "../../ai-core/agent/agent-framework.ts";

/**
 * Agent 自主执行（阶段 4 / 矩阵列 11 深化）—— **两阶段 + 人确认 + 走业务写入原语**。
 *
 * 铁律（本文件就是这几条铁律的落地）：
 * ① 模型/调用方只能"提议步骤"，结构由 `agent-framework` 的纯函数校验（工具白名单 + 必填参数）；
 * ② **写工具必须经人确认**：先 plan 拿到 confirmToken（= 计划指纹），确认后 execute 校验令牌与当前计划一致，
 *    防"确认 A 执行 B"；
 * ③ 执行**只走 owner 模块的写入原语**（这里 = SupplierService.create），不直接写表、不绕过业务校验；
 * ④ 全程留痕：调用走 HTTP 控制器，由 operation-log 拦截器记录（不在此处手写日志）。
 *
 * 当前注册工具（最小可用集，后续按业务扩）：
 *   - supplier.list（只读）、supplier.create（写，需确认）。
 */

/** 注册工具白名单（单一事实源） */
export const AGENT_TOOLS: AgentToolDef[] = [
  { code: "supplier.list", name: "查询供应商", risk: AGENT_TOOL_RISK.READ },
  { code: "supplier.create", name: "新建供应商", risk: AGENT_TOOL_RISK.WRITE, required: ["name"] },
];

export interface AgentPlanResult {
  steps: AgentStep[];
  ok: boolean;
  errors: string[];
  needsConfirm: boolean;
  /** 需要确认时返回的令牌（写操作确认必须原样带回 execute） */
  confirmToken: string | null;
}

export interface AgentExecuteResult {
  executed: boolean;
  reason: string;
  results: Array<{ tool: string; ok: boolean; detail?: unknown }>;
}

@Injectable()
export class AgentService {
  constructor(private supplier: SupplierService) {}

  /** 校验并"固化"一份计划：跑 checkPlan，若含写工具则发确认令牌 */
  plan(steps: AgentStep[]): AgentPlanResult {
    const check = checkPlan(steps, AGENT_TOOLS);
    return {
      steps,
      ok: check.ok,
      errors: check.errors,
      needsConfirm: check.needsConfirm,
      confirmToken: check.ok && check.needsConfirm ? confirmTokenFor(steps) : null,
    };
  }

  /**
   * 执行一份已确认的计划。
   * - 有写工具：必须带与计划指纹一致的 confirmToken，否则 400（不执行任何步骤）；
   * - 只有只读工具：可直接执行；
   * - 任一步校验失败 → 整体拒绝（不执行半套）。
   */
  async execute(steps: AgentStep[], confirmToken: string, projectId: string, user: any): Promise<AgentExecuteResult> {
    assertPermission(user, "supplier:create", "新建供应商需要「供应商-新增」权限");
    const check = checkPlan(steps, AGENT_TOOLS);
    if (!check.ok) {
      return { executed: false, reason: "计划校验未通过：" + check.errors.join("；"), results: [] };
    }
    if (check.needsConfirm) {
      const verify = verifyConfirm(steps, confirmToken);
      if (!verify.ok) throw new BadRequestException(verify.reason);
    }
    const results: AgentExecuteResult["results"] = [];
    for (const step of steps) {
      if (step.tool === "supplier.create") {
        const created = await this.supplier.create({
          name: step.args.name,
          legalPerson: step.args.legalPerson ?? undefined,
          contactName: step.args.contactName ?? undefined,
          contactPhone: step.args.contactPhone ?? undefined,
        }, projectId);
        results.push({ tool: step.tool, ok: true, detail: { id: (created as any)?.id } });
      } else if (step.tool === "supplier.list") {
        // 只读工具在 execute 阶段不重复取数（真正查询走 ai-insight 的接口）；这里记为已接受
        results.push({ tool: step.tool, ok: true, detail: "只读，不在此执行" });
      }
    }
    return { executed: true, reason: "执行完成", results };
  }
}