/**
 * AI 预警 · 供应商与物料主数据异常（矩阵课题 1-9 供应商认证到期/状态异常 + 2-9 重复建档）—— **纯函数**。
 *
 * == 定位 ==
 * 阶段 1「横向铺开列 9 预警」：已有 3-9/5-9/6-9/4-9 的规则范式，
 * 这里把同一套「只算已发生事实、宁可漏报不许错报、确定性排序」的口径复制到**主数据域**：
 *   - **1-9 供应商异常**：停用供应商仍挂着未完成的合同/仍有付款、关键主数据缺失（银行账号/法人/联系方式）、
 *     名称疑似个体工商户但无证件等（这里只做能从现有字段判定的项）；
 *   - **2-9 重复建档**：供应商/物料按「规范化名称」或「信用代码/规格」判定疑似重复。
 *
 * 与 `rules-payment` 完全同构：不 import Prisma、不 import 模型、不做 IO，可被 `.mts` 裸跑。
 * 命中 `facts` 里全是已算好的字符串，模型只能引用、不能自算。
 *
 * **局限说明（必须写在文档里，避免承诺做不到的"资质到期"）**：
 * 当前 `Supplier` 表没有"资质有效期"字段，所以真正的"证书到期预警"需要先加资质子表（后续工单）。
 * 本模块只覆盖**现有字段能判定**的异常，不臆造"有效期"数据。
 */

export const SUPPLIER_ALERT_CODES = {
  /** 1-9-a 停用供应商仍有未完成合同 */
  DISABLED_WITH_LIVE_CONTRACT: 'SUP_DISABLED_WITH_LIVE_CONTRACT',
  /** 1-9-b 供应商关键主数据缺失（银行账号 / 法人 / 联系方式） */
  MISSING_KEY_FIELDS: 'SUP_MISSING_KEY_FIELDS',
  /** 2-9-a 疑似重复供应商（规范化名称相同） */
  DUPLICATE_SUPPLIER_NAME: 'SUP_DUPLICATE_SUPPLIER_NAME',
} as const;
export type SupplierAlertCode = (typeof SUPPLIER_ALERT_CODES)[keyof typeof SUPPLIER_ALERT_CODES];

export const SUPPLIER_ALERT_LABELS: Record<SupplierAlertCode, string> = {
  SUP_DISABLED_WITH_LIVE_CONTRACT: '停用供应商仍有未完成合同',
  SUP_MISSING_KEY_FIELDS: '供应商关键信息缺失',
  SUP_DUPLICATE_SUPPLIER_NAME: '疑似重复供应商',
};

/** 预警等级（与 anomaly 两级一致） */
export const SUPPLIER_ALERT_LEVEL = { HIGH: 'HIGH', MEDIUM: 'MEDIUM' } as const;
export type SupplierAlertLevel = (typeof SUPPLIER_ALERT_LEVEL)[keyof typeof SUPPLIER_ALERT_LEVEL];

/** 一条命中 */
export interface SupplierFinding {
  code: SupplierAlertCode;
  level: SupplierAlertLevel;
  entityId: string;
  title: string;
  facts: Record<string, string>;
}

/** 供应商行（结构化子集） */
export interface SupplierRow {
  id: string;
  name?: string | null;
  status?: number | null; // 1 启用 0 停用
  bankAccount?: string | null;
  legalPerson?: string | null;
  contactName?: string | null;
  contactPhone?: string | null;
  /** 该供应商在本项目内是否有未完成合同（由 service 取数后传入；不作为默认） */
  liveContractCount?: number | null;
}

/** 合同「未完成」口径：非「已完已结」都算未完成（由 service 按 status 预聚合后给 count，避免这里判状态机） */
export interface SupplierAlertInput {
  suppliers: SupplierRow[];
}

/**
 * 规范化名称：去首尾空白、去掉括号内容（"（甲分公司）"/"(甲)"）、去掉常见后缀
 * （有限公司/有限责任公司/公司/厂/店）、全角转半角、去掉空白与常见分隔符、统一大写。
 *
 * 目的：把「XX建筑有限公司」与「XX建筑」判为同名嫌疑；但不做模糊编辑距离（那会误报），
 * 只在**规范化后完全相等**时判重复——宁可漏报，避免把「甲一公司/甲二公司」这种正常分支误并。
 */
export function normalizeEntityName(raw: string | null | undefined): string {
  if (!raw) return '';
  const s = String(raw)
    .replace(/\u3000/g, ' ')
    // 全角括号转半角
    .replace(/（/g, '(')
    .replace(/）/g, ')')
    // 去掉括号及其内容
    .replace(/\([^)]*\)/g, '')
    // 去常见企业后缀（长的先替）
    .replace(/(有限责任公司|有限公司|股份有限公司|公司|分公司|厂|店)\s*$/g, '')
    // 去空白与常见分隔符
    .replace(/[\s·•\-—_·.]/g, '')
    .toUpperCase();
  return s.trim();
}

/** 供应商关键字段缺失判定：返回缺失列表（空 = 齐全） */
export function missingSupplierFields(row: SupplierRow): string[] {
  const missing: string[] = [];
  if (!row.bankAccount) missing.push('银行账号');
  if (!row.legalPerson) missing.push('法人');
  if (!row.contactName && !row.contactPhone) missing.push('联系方式');
  return missing;
}

/**
 * 评估供应商异常。纯函数、确定性输出。
 *
 * @param input 供应商行（`liveContractCount` 由 service 预聚合）
 */
export function evaluateSupplierAlerts(input: SupplierAlertInput): SupplierFinding[] {
  const findings: SupplierFinding[] = [];

  for (const sup of input.suppliers) {
    // 1-9-a 停用但仍有未完成合同
    if (sup.status === 0 && (sup.liveContractCount ?? 0) > 0) {
      findings.push({
        code: SUPPLIER_ALERT_CODES.DISABLED_WITH_LIVE_CONTRACT,
        level: SUPPLIER_ALERT_LEVEL.HIGH,
        entityId: sup.id,
        title: `供应商 ${sup.name || sup.id.slice(0, 8)} 已停用，但仍有 ${sup.liveContractCount} 份未完成合同`,
        facts: {
          供应商: sup.name || sup.id.slice(0, 8),
          状态: '已停用',
          未完成合同数: String(sup.liveContractCount),
        },
      });
    }
    // 1-9-b 关键主数据缺失（只对启用中的判：停用供应商缺字段不紧要）
    if (sup.status !== 0) {
      const missing = missingSupplierFields(sup);
      if (missing.length > 0) {
        findings.push({
          code: SUPPLIER_ALERT_CODES.MISSING_KEY_FIELDS,
          level: SUPPLIER_ALERT_LEVEL.MEDIUM,
          entityId: sup.id,
          title: `供应商 ${sup.name || sup.id.slice(0, 8)} 缺少关键信息：${missing.join('、')}`,
          facts: {
            供应商: sup.name || sup.id.slice(0, 8),
            缺失项: missing.join('、'),
            缺失数: String(missing.length),
          },
        });
      }
    }
  }

  // 2-9-a 疑似重复供应商（规范化名称分组，组内 >=2 即报）
  const groups = new Map<string, SupplierRow[]>();
  for (const sup of input.suppliers) {
    const key = normalizeEntityName(sup.name);
    if (!key) continue;
    const arr = groups.get(key);
    if (arr) arr.push(sup);
    else groups.set(key, [sup]);
  }
  for (const [key, list] of groups) {
    if (list.length < 2) continue;
    const names = list.map((s) => s.name || s.id.slice(0, 8));
    // 每个成员各报一条（实体级），facts 里列出组内全部名称便于人工判定
    for (const sup of list) {
      findings.push({
        code: SUPPLIER_ALERT_CODES.DUPLICATE_SUPPLIER_NAME,
        level: SUPPLIER_ALERT_LEVEL.MEDIUM,
        entityId: sup.id,
        title: `供应商 ${sup.name || sup.id.slice(0, 8)} 与其它 ${list.length - 1} 个档案名称高度相似（规范化后一致）`,
        facts: {
          供应商: sup.name || sup.id.slice(0, 8),
          规范化名称: key,
          同组档案: names.join(' / '),
          同组数量: String(list.length),
        },
      });
    }
  }

  return sortSupplierFindings(findings);
}

const LEVEL_ORDER: Record<SupplierAlertLevel, number> = { HIGH: 0, MEDIUM: 1 };
const CODE_ORDER: Record<string, number> = Object.fromEntries(
  Object.values(SUPPLIER_ALERT_CODES).map((c, i) => [c, i]),
);

/** 确定性排序：等级 → 规则码 → 实体 ID */
export function sortSupplierFindings(findings: SupplierFinding[]): SupplierFinding[] {
  return [...findings].sort((a, b) => {
    const byLevel = LEVEL_ORDER[a.level] - LEVEL_ORDER[b.level];
    if (byLevel !== 0) return byLevel;
    const byCode = (CODE_ORDER[a.code] ?? 99) - (CODE_ORDER[b.code] ?? 99);
    if (byCode !== 0) return byCode;
    return a.entityId < b.entityId ? -1 : a.entityId > b.entityId ? 1 : 0;
  });
}
