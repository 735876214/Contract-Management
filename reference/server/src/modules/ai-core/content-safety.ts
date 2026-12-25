/**
 * 阶段 0 · 内容安全底座（矩阵列 3 内容安全 + 列 2 审核 + 列 4 流程预审共用）—— **纯函数**。
 *
 * == 为什么是纯函数 ==
 * 敏感信息识别（身份证 / 手机号 / 银行账号 / 统一社会信用代码 / 邮箱）是最容易被"顺手改坏"的一段：
 * 正则差一个字符就会把 18 位身份证漏掉、或把普通编号误判成证件号。所以它必须：
 * ① 能被 `server/test/*.spec.mts` 裸跑锁口径（无 DB、无装饰器）；
 * ② **只做识别 + 掩码**，不做任何模型调用——模型不参与"什么是敏感信息"的判定，
 *   避免"模型说没问题就没问题"的越权结论（与矩阵红线"模型只措辞、判定走规则"一致）；
 * ③ 脱敏（掩码）本身是确定性变换，可逐字符对账。
 *
 * 与导出链 `html-sanitize` 的关系：那边防的是 XSS/注入（输出到 HTML 时的转义），
 * 这边识别的是"正文里本来就有的隐私字段"，两者目标不同，但同属"内容安全"底座。
 *
 * 使用方：报告导出前扫描正文、登记/报价上传件的预审提示、以及列 3 的内容合规检查。
 */

/** 敏感信息类别（单一事实源；新增类别只改这里 + RULES + LABELS） */
export const SENSITIVE_KINDS = {
  ID_CARD: 'ID_CARD',
  PHONE: 'PHONE',
  BANK_ACCOUNT: 'BANK_ACCOUNT',
  USCC: 'USCC',
  EMAIL: 'EMAIL',
} as const;
export type SensitiveKind = (typeof SENSITIVE_KINDS)[keyof typeof SENSITIVE_KINDS];

export const SENSITIVE_KIND_LABELS: Record<SensitiveKind, string> = {
  ID_CARD: '身份证号',
  PHONE: '手机号',
  BANK_ACCOUNT: '银行账号',
  USCC: '统一社会信用代码',
  EMAIL: '邮箱',
};

/** 一处命中：类别 + 原文 + 起止下标（便于前端高亮或逐条计数） */
export interface SensitiveHit {
  kind: SensitiveKind;
  value: string;
  index: number;
  length: number;
}

/**
 * 各敏感类别的识别规则（顺序即优先级：越具体的越先匹配，避免被宽规则抢先）。
 *
 * 口径说明（每条都标了"为什么这样写"）：
 * - **身份证**：18 位（末位可为 X），前 17 位数字 + 校验位字符。不校验行政区/出生日期合法性，
 *   只要求形状合规——校验和会在真实脱敏流程里由人工复核，这里只做"有没有"的识别。
 * - **手机号**：中国大陆 11 位，1[3-9] 开头。故意不匹配任意 11 位数字，
 *   否则合同编号/流水号会被大量误报。
 * - **银行账号**：16~19 位纯数字（银联卡号长度区间）。这类最容易和长编号混淆，
 *   因此只在**明确前后不是数字**时匹配（用 \\b 边界由 RegExp 全局循环近似）。
 * - **统一社会信用代码**：18 位，数字 + 大写字母（不含 I/O/S/V/Z 之外的歧义位也照收，
 *   以"数字开头 + 17 位字母数字"形状识别）。
 * - **邮箱**：标准 local@domain.tld。
 *
 * 全部用**全局正则**（g 标志），逐条 exec 收集全部命中，不用 split（split 会丢下标）。
 */
const RULES: Array<{ kind: SensitiveKind; re: RegExp }> = [
  // 身份证：18 位，最后一位数字或 X/x
  { kind: SENSITIVE_KINDS.ID_CARD, re: /(?<![0-9A-Za-z])[1-9]\d{5}(?:19|20)\d{2}(?:0[1-9]|1[0-2])(?:0[1-9]|[12]\d|3[01])\d{3}[\dXx](?![0-9A-Za-z])/g },
  // 统一社会信用代码：18 位，数字开头 + 大写字母数字（排除易混的 I O S V Z 不作为开头也可，这里放宽为形状）
  { kind: SENSITIVE_KINDS.USCC, re: /(?<![0-9A-Za-z])[0-9A-HJ-NPQRTUWXY]{2}\d{6}[0-9A-HJ-NPQRTUWXY]{10}(?![0-9A-Za-z])/g },
  // 手机号：中国大陆 11 位
  { kind: SENSITIVE_KINDS.PHONE, re: /(?<!\d)1[3-9]\d{9}(?!\d)/g },
  // 邮箱
  { kind: SENSITIVE_KINDS.EMAIL, re: /[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}/g },
  // 银行账号：16~19 位连续数字，两侧非数字
  { kind: SENSITIVE_KINDS.BANK_ACCOUNT, re: /(?<!\d)\d{16,19}(?!\d)/g },
];

/**
 * 扫描一段文本，返回**全部**敏感信息命中（按出现位置排序、同位置按规则优先级）。
 *
 * 去重口径：同一 [index,length] 区间若已被更高优先级规则命中，则跳过较低优先级的
 * 重复命中（例如一张 18 位身份证不会被银行账号规则再报一次）。
 */
export function scanSensitive(text: string): SensitiveHit[] {
  if (!text) return [];
  const hits: SensitiveHit[] = [];
  const taken = new Array<boolean>(text.length).fill(false);
  for (const { kind, re } of RULES) {
    re.lastIndex = 0;
    let m: RegExpExecArray | null;
    while ((m = re.exec(text)) !== null) {
      const index = m.index;
      const value = m[0];
      const length = value.length;
      let overlap = false;
      for (let i = index; i < index + length; i++) if (taken[i]) { overlap = true; break; }
      if (overlap) continue;
      for (let i = index; i < index + length; i++) taken[i] = true;
      hits.push({ kind, value, index, length });
    }
  }
  return hits.sort((a, b) => a.index - b.index || a.length - b.length);
}

/**
 * 掩码：只保留首尾各若干位，中间替换为 `*`。
 *
 * - 默认保留首 3 尾 4（身份证/银行卡的通行脱敏）；
 * - 长度 ≤ head+tail 时**整体掩码**（否则短串会被"保留首尾"泄漏掉几乎全部内容）；
 * - 邮箱走特殊规则：只保留 @ 前的首字符与域名（`a***@example.com`）。
 *
 * 这是确定性函数：同样的输入永远得到同样的输出，便于对账与快照测试。
 */
export function maskValue(kind: SensitiveKind, value: string, opts: { head?: number; tail?: number } = {}): string {
  if (!value) return value;
  if (kind === SENSITIVE_KINDS.EMAIL) {
    const at = value.indexOf('@');
    if (at <= 0) return '*'.repeat(value.length);
    const local = value.slice(0, at);
    const domain = value.slice(at + 1);
    const keep = local.slice(0, 1);
    return `${keep}${'*'.repeat(Math.max(1, local.length - 1))}@${domain}`;
  }
  const head = opts.head ?? 3;
  const tail = opts.tail ?? 4;
  if (value.length <= head + tail) return '*'.repeat(value.length);
  return `${value.slice(0, head)}${'*'.repeat(value.length - head - tail)}${value.slice(value.length - tail)}`;
}

/** 命中分类汇总（面板"这段正文有几处身份证/几处手机号"用） */
export function summarizeSensitive(hits: SensitiveHit[]): Record<SensitiveKind, number> {
  const counts = {
    ID_CARD: 0,
    PHONE: 0,
    BANK_ACCOUNT: 0,
    USCC: 0,
    EMAIL: 0,
  } as Record<SensitiveKind, number>;
  for (const h of hits) counts[h.kind]++;
  return counts;
}

/**
 * 脱敏整段文本：把所有识别到的敏感字段按 `maskValue` 替换，未命中的部分原样保留。
 * 返回脱敏后的正文 + 命中清单（调用方据此提示"已脱敏 N 处"）。
 */
export function redactText(text: string): { text: string; hits: SensitiveHit[] } {
  const hits = scanSensitive(text);
  if (!hits.length) return { text, hits };
  let out = '';
  let cursor = 0;
  for (const h of hits) {
    out += text.slice(cursor, h.index);
    out += maskValue(h.kind, h.value);
    cursor = h.index + h.length;
  }
  out += text.slice(cursor);
  return { text: out, hits };
}
