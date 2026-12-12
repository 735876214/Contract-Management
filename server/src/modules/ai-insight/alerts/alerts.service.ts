import { Injectable } from "@nestjs/common";
import { PrismaClient } from "@prisma/client";
import { assertPermission } from "../../../common/utils/assert-permission.ts";
import { loadSupplierAlertRows } from "../../../query/index.ts";
import {
  evaluateSupplierAlerts,
  SUPPLIER_ALERT_LABELS,
  type SupplierFinding,
} from "./rules-supplier.ts";

export interface SupplierAlertResult {
  generatedAt: string;
  total: number;
  high: number;
  medium: number;
  findings: Array<SupplierFinding & { label: string }>;
  warnings: string[];
}

/**
 * 供应商主数据异常预警（阶段 1 · 课题 1-9/2-9）。
 *
 * 只读：取数走 query 层（loadSupplierAlertRows，显式 projectId），判定走纯函数 rules-supplier。
 * 与 anomaly.service 同口径：权限要 contract:view（命中里带供应商主数据），不写库、不发通知。
 */
@Injectable()
export class AlertsService {
  constructor(private prisma: PrismaClient) {}

  async supplierAlerts(projectId: string, user: any): Promise<SupplierAlertResult> {
    assertPermission(user, "contract:view", "供应商预警会暴露供应商主数据，需要「合同-查看」权限");
    const rows = await loadSupplierAlertRows(this.prisma, projectId);
    const findings = evaluateSupplierAlerts({ suppliers: rows as any });
    const withLabel = findings.map((f) => ({ ...f, label: SUPPLIER_ALERT_LABELS[f.code] }));
    const high = withLabel.filter((f) => f.level === "HIGH").length;
    const medium = withLabel.filter((f) => f.level === "MEDIUM").length;
    const warnings: string[] = [];
    if (!rows.length) warnings.push("本项目没有可见的供应商档案，未执行任何判定（不能视作「无异常」）");
    return {
      generatedAt: new Date().toISOString(),
      total: withLabel.length,
      high,
      medium,
      findings: withLabel,
      warnings,
    };
  }
}