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
import { parseImportDate } from '../utils/import-parse.ts';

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

/**
 * 字典选项 → 字典编码（**宽松**版，不抛错）：命中 itemName 或 itemCode 就返回该选项的
 * itemCode，未命中（或空值）返回 null，由调用方自行决定是否报错。
 *
 * 口径与 `import-parse.pickDictCode` 的差别：这里**不 trim**、不做 `|| null` 的
 * 空码归一（原各模块 import 里的 `codeOf` 就是这个口径，收敛时保持行为一致）。
 */
export function dictCodeOf(items: any[], val: unknown): string | null {
  return val ? (items.find((i: any) => i.itemName === val || i.itemCode === val)?.itemCode ?? null) : null;
}

/**
 * **严格**导入行解析器的工厂：`codeOf(items, value, field)` 与 `dateOf(value, field)`。
 *
 * daily-report / invoice 的 `import*` 里各写了一份**逐字相同**的闭包（第 9 轮审计补的严格
 * 解析）：字典名查不到或日期非法时抛带列名的 `RowError`，不再静默写 NULL / 1970。
 * 这里合一份，`makeError` 由调用方给（导入场景传 `(m, f) => new RowError(m, f)`，
 * 避免 common 层反向依赖 import-runner 的 RowError 类）。
 *
 * 与 `dictCodeOf` 的差别：这个版**会 trim** 再匹配（旧 `pickDictCode` 的口径），并把
 * 「非空但查不到」报错；`dictCodeOf` 是不 trim、不报错的宽松版，给逐项手写 `if (!code) throw`
 * 的模块用（asset / payment / project）。
 */
export function strictRowParsers(makeError: (message: string, field: string) => Error) {
  const codeOf = (items: any[], value: unknown, field: string): string | null => {
    const text = String(value ?? '').trim();
    if (!text) return null;
    const hit = (items || []).find((i: any) => i.itemName === text || i.itemCode === text);
    const code = hit?.itemCode || null;
    if (code === null) {
      throw makeError(
        `「${field}」填的「${text}」在字典里找不到（可能写错或已停用），请从下拉选项里选`,
        field,
      );
    }
    return code;
  };
  const dateOf = (value: unknown, field: string): Date | null => {
    const parsed = parseImportDate(value, field);
    if (parsed.error) throw makeError(parsed.error, field);
    return parsed.date;
  };
  return { codeOf, dateOf };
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
 * 并发安全（2026-12 审计 P2）：缓存里存的是 `Promise` 而非解析后的数组。同一 `typeCode`
 * 的多个并发 `resolve` 命中同一 Promise，只发起一次 `fetchOptions`，杜绝「check-then-await」
 * 造成的缓存击穿（导入 5000 行时曾会放大成成百上千次冗余字典查询）。失败时移除该 Promise，
 * 让下次重试而非永久缓存一个 rejected 结果。
 *
 * 生命周期（2026-12 审计 P2）：可选 `ttlMs`。传入后每次取用前检查入缓存时间，过期则重新拉取；
 * **强烈建议在模块级/服务单例上复用 resolver 时传入 ttlMs**（否则字典改动后该实例会一直返回旧映射）。
 * 按「每次导入运行」创建（默认 `ttlMs` 不设）时天然跟随运行生命周期，无需 TTL。
 *
 * @param fetchOptions `(typeCode) => Promise<option[]>`（一般传 `(t) => dictService.options(t)`）
 * @param kit          错误构造（导入场景传 RowError）
 * @param opts.ttlMs   可选缓存有效期（毫秒）；不传则永久缓存直到 `clear()`
 * @returns resolve(typeCode, raw, label, mode) —— mode='name' 返回 itemName，'code' 返回 itemCode
 */
export function dictResolver(
  fetchOptions: (typeCode: string) => Promise<DictLikeOption[]>,
  kit: RowKitError = {},
  opts: { ttlMs?: number } = {},
) {
  const ttl = typeof opts.ttlMs === 'number' && opts.ttlMs > 0 ? opts.ttlMs : 0;
  // 缓存 Promise（去重并发）；同时记录入缓存时间用于 TTL 判定
  const cache = new Map<string, { at: number; p: Promise<DictLikeOption[]> }>();
  const load = (typeCode: string): Promise<DictLikeOption[]> => {
    const hit = cache.get(typeCode);
    if (hit && (!ttl || Date.now() - hit.at < ttl)) return hit.p;
    const p = Promise.resolve()
      .then(() => fetchOptions(typeCode))
      .then((list) => list || []);
    // 失败不缓存 rejected Promise：移除后下次重试
    p.catch(() => {
      if (cache.get(typeCode)?.p === p) cache.delete(typeCode);
    });
    cache.set(typeCode, { at: Date.now(), p });
    return p;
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
