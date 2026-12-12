/**
 * 导入行解析的**通用工具集**（2026-12 共享层审计）。
 *
 * 背景：15 个模块的 `import*` plan 回调里逐行手写 `boolOf`（是/否/Y/N/1/0 归一）、
 * `String(x ?? '').trim() || null`、按字典名解析 code/name 的三段式。这些**无业务语义**的
 * 转换各写一遍，口径不一（"是/N/1" 有的认有的不认；字典未命中的报错文案各不相同）。
 *
 * 这里只收「取值 → 归一 → （失败则报错）」的通用壳；**具体的字典类型、字段名、错误落点
 * 仍由调用方传入**（业务口径不进工具层）。
 *
 * 错误抛出：默认抛 `BadRequestException`；导入场景需要 `RowError`（带列名、进错误报告）时，
 * 传 `error: (msg, label) => new RowError(msg, label)`。
 */
import { BadRequestException } from '@nestjs/common';

export interface RowKitError {
  /** 构造错误；label 为列名（导入报告用），缺省可不传 */
  error?: (message: string, label?: string) => Error;
}

function raise(kit: RowKitError, message: string, label?: string): never {
  throw (kit.error ? kit.error(message, label) : new BadRequestException(message));
}

/** 去空白；空串 → null（导入可选列的标准落库形态） */
export function trimOrNull(v: unknown): string | null {
  const s = String(v ?? '').trim();
  return s === '' ? null : s;
}

/** 去空白；空串 → ''（非空必填列用） */
export function trimText(v: unknown): string {
  return String(v ?? '').trim();
}

const TRUE_SET = ['是', 'Y', 'y', '1', 'true', 'TRUE', 'True'];
const FALSE_SET = ['否', 'N', 'n', '0', 'false', 'FALSE', 'False', ''];

/**
 * 布尔归一：是/Y/1/true → true；否/N/0/false/空 → false；其它 → 报错。
 * @param label 列名（错误提示用）
 */
export function parseBool(v: unknown, label: string, kit: RowKitError = {}): boolean {
  const s = String(v ?? '').trim();
  if (TRUE_SET.includes(s)) return true;
  if (FALSE_SET.includes(s)) return false;
  raise(kit, `${label}仅支持填写「是」或「否」`, label);
}

/** 状态位归一（0 停用 / 1 启用）：数字/是/否/Y/N 均可，非法报错 */
export function parseStatus01(v: unknown, label = '状态', kit: RowKitError = {}): 0 | 1 {
  if (v === undefined || v === null || v === '') return 0;
  const n = Number(v);
  if (n === 0 || n === 1) return n as 0 | 1;
  const s = String(v).trim().toUpperCase();
  if (s === 'Y' || s === 'TRUE' || s === '是') return 1;
  if (s === 'N' || s === 'FALSE' || s === '否') return 0;
  raise(kit, `${label}只能为 0（停用）或 1（启用）`, label);
}

/** 字典选项的最小形态（DictService.options 返回的子集） */
export interface DictLikeOption {
  itemCode?: string;
  itemName?: string;
  value?: string;
  label?: string;
}

/**
 * 字典解析器工厂：给一个 `options(typeCode)` 取数函数，返回「名称/code → 规范值」的解析器
 * （带模块内缓存，避免逐行重复查询同一字典）。
 *
 * @param fetchOptions `(typeCode) => Promise<option[]>`（一般传 `(t) => dictService.options(t)`）
 * @param kit          错误构造（导入场景传 RowError）
 * @returns resolve(typeCode, raw, label, mode) —— mode='name' 返回 itemName，'code' 返回 itemCode
 */
export function dictResolver(
  fetchOptions: (typeCode: string) => Promise<DictLikeOption[]>,
  kit: RowKitError = {},
) {
  const cache = new Map<string, DictLikeOption[]>();
  const load = async (typeCode: string): Promise<DictLikeOption[]> => {
    if (!cache.has(typeCode)) cache.set(typeCode, (await fetchOptions(typeCode)) || []);
    return cache.get(typeCode)!;
  };
  return {
    /** 清缓存（同一请求内字典可能被改动时用） */
    clear: () => cache.clear(),
    /**
     * @param mode 'name'（默认，返回 itemName）| 'code'（返回 itemCode）
     * @param required 空值时：true 报错；false 返回 null
     */
    async resolve(
      typeCode: string,
      raw: unknown,
      label: string,
      mode: 'name' | 'code' = 'name',
      required = false,
    ): Promise<string | null> {
      const text = String(raw ?? '').trim();
      if (!text) {
        if (required) raise(kit, `${label}不能为空`, label);
        return null;
      }
      const list = await load(typeCode);
      const hit = list.find(
        (i) => i.itemName === text || i.itemCode === text || i.value === text || i.label === text,
      );
      if (!hit) raise(kit, `${label}不在字典范围内，请先在字典管理中添加（当前值：「${text}」）`, label);
      const out = mode === 'code' ? hit.itemCode ?? hit.value : hit.itemName ?? hit.label;
      if (!out) raise(kit, `${label}在字典中缺少${mode === 'code' ? '编码' : '名称'}`, label);
      return out;
    },
  };
}
