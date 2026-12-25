import { BadRequestException, ConflictException, NotFoundException } from '@nestjs/common';

/**
 * 分页参数处理。
 * maxPageSize 供导出等批量场景显式放宽单页上限（默认 500），
 * 避免 pageSize 被静默截断导致导出数据缺失。
 *
 * 深分页保护（2026-12-05 代码质量审查 P2）：`page` 无上限时，`skip=(page-1)*pageSize`
 * 可被构造得极大，PostgreSQL 仍需扫描丢弃前 N 行，可拖垮数据库。1e6 页 × 500/页 已达 5 亿行，
 * 远超本项目任何列表的真实量级；越界视为非法参数而非静默夹取（避免"看起来翻到了却重复/空"）。
 */
const MAX_PAGE = 1_000_000;

export function paginate(query: any = {}, maxPageSize = 500) {
  const rawPage = Math.max(1, Math.floor(Number(query.page)) || 1);
  if (rawPage > MAX_PAGE) {
    throw new BadRequestException('分页页码过大');
  }
  const page = rawPage;
  const pageSize = Math.min(maxPageSize, Math.max(1, Number(query.pageSize) || 20));
  return { page, pageSize, skip: (page - 1) * pageSize, take: pageSize };
}

/**
 * 列表响应体（与 `paginate()` **同一套**分页口径）。
 *
 * ⚠️ `maxPageSize` 必须与调用方传给 `paginate()` 的一致：此前这里恒把 `pageSize` 夹到 500，
 * 而导出/批量场景的 `paginate(query, 5000)` 真取到 5000 行 → 响应里却写 `pageSize: 500`，
 * 前端"每页 N 条"与真实切片不符（2026-11-22 审计）。
 */
export function buildResult(list: any[], total: number, query: any = {}, maxPageSize = 500) {
  const { page, pageSize } = paginate(query, maxPageSize);
  return { list, total, page, pageSize };
}

/**
 * **内存**分页切片（已一次性取回全量数组、按页切片；与 `paginate()` 同一"只认正整数"口径）。
 *
 * 为什么会有内存版而不走 `paginate()` 的 SQL `skip/take`：部分列表（保理费用 / 逾期利息）
 * 的**合计行**是"该合同一共多少"，必须基于全量行汇总；走 SQL 分页只剩当前页可汇总，口径会错。
 * 这些列表行数很小（一个合同几十到几百行），先全量取回再切片最稳。
 *
 * 契约（⚠️ 勿改）：
 * - `pageSize` 是正整数 → 返回该页切片；
 * - 未传 / 空 / 非正 / 非整数 / `Infinity` / `'1e999'` / 数组等怪值 → 返回**全量行**
 *   （导出路径 Excel 依赖"不传 pageSize 即全量"这一行为）。
 *   注意：这与 `paginate()` 的"缺省夹到 20"**不同**——此处缺省 = 全量，是有意的导出契约。
 * 2026-12-01 P3-20：抽为共用纯函数，供 finance 内存分页复用，消除各处手写 `Number(pageSize)` 的漂移。
 */
export function sliceByPage<T>(rows: T[], query: any = {}): T[] {
  const raw = query?.pageSize;
  const pageSize =
    typeof raw === 'number'
      ? raw
      : typeof raw === 'string' && /^\d+$/.test(raw.trim())
        ? Number(raw.trim())
        : NaN;
  if (!Number.isSafeInteger(pageSize) || pageSize <= 0) return rows;
  const pageRaw = Number(query?.page);
  const page = Number.isSafeInteger(pageRaw) && pageRaw > 0 ? pageRaw : 1;
  return rows.slice((page - 1) * pageSize, page * pageSize);
}

/** 单次导入最大行数（需求 3.4 性能要求） */
export const IMPORT_MAX_ROWS = 5000;

/**
 * 账期字段（付款月份 `payMonth` / 结算月份 `settleMonth`）格式校验：必须是 `YYYY-MM`。
 *
 * 为什么要拦：台账与看板对这些字段做**字符串精确匹配**
 * （`ledger.service.ts` 的 `payMonth = query.month`、`dashboard.service.ts` 的按月聚合），
 * 写成 `2026-9` / `2026/09` / `2026-9-1` 都能存进去，但那一行永远不会被任何月份的统计命中——
 * 界面上看到的是「保存成功」，账上的当月付款/结算额却静默少一块。
 */
export function assertYearMonth(value: any, label = '月份') {
  if (value === null || value === undefined || value === '') return;
  const s = String(value).trim();
  const m = /^(\d{4})-(\d{2})$/.exec(s);
  if (!m || Number(m[2]) < 1 || Number(m[2]) > 12) {
    throw new BadRequestException(`${label}须为 YYYY-MM 格式（如 2026-09），当前为「${s}」`);
  }
}

/** 导入行数上限校验，超出时抛错提示分批 */
export function assertImportRows(rows: any[], max = IMPORT_MAX_ROWS) {
  if (rows.length > max) {
    throw new BadRequestException(`单次导入最多 ${max} 行，当前 ${rows.length} 行，请分批导入（每批不超过 ${max} 行）`);
  }
}

/**
 * 乐观锁的**原子**写入（2026-11-23 第 24 轮审计）：
 * 更新条件里带上 `version`，同一条 SQL 里 `version + 1`。
 *
 * 背景：`assertVersion()` 是「读 → 比 → 按 id 无条件 update」，校验与写入之间没有互斥。
 * 另一个请求在这个窗口内提交后，本次写入依然会覆盖对方（lost update），
 * 并把 version 推到 +1 —— 系统认为一切正常，是最难排查的一类数据错误。
 *
 * 用法：先 `assertVersion(old, data)` 给出友好 409（可选，便于提前拦），再
 * `versionedUpdate(this.prisma.xxx, id, old.version, payload)`。
 * 命中不了行（P2025：版本不符 **或** 已被删除）统一转 409，让前端「刷新后重试」。
 * 注意：`where` 用的是 Prisma 5 的 extendedWhereUnique（唯一键 + 普通列同用），
 * 因此 `include` / 嵌套写（`details: { create }`）照常可用。
 */
export async function versionedUpdate<T = any>(
  delegate: { update: (args: any) => Promise<T> },
  id: string,
  version: unknown,
  data: Record<string, any>,
  opts: { conflictMessage?: string; include?: Record<string, any> } = {},
): Promise<T> {
  // 2026-12-01 P3-20：版本号只接受正整数；非整数（数组/十六进制/伪造 toString 等）
  // 若直接 `Number(version)` 会 `Number([3])===3` 骗过 WHERE 过滤 → 绕过并发锁。这里先严格解析。
  const ver = parseVersion(version);
  if (ver === null) {
    throw new ConflictException(opts.conflictMessage || '缺少或非法的 version 字段（乐观锁），请刷新后重试');
  }
  try {
    return await delegate.update({
      // version 在最后展开：调用方在 data 里塞的 version 一律被覆盖（否则锁又失效）
      where: { id, version: ver },
      data: { ...data, version: { increment: 1 } },
      ...(opts.include ? { include: opts.include } : {}),
    });
  } catch (e: any) {
    if (e?.code === 'P2025') {
      throw new ConflictException(opts.conflictMessage || '数据已被其他用户修改或已删除，请刷新后重试');
    }
    throw e;
  }
}

/**
 * 单条记录的**项目归属**校验（按 id 读写删的统一入口）。
 *
 * 背景：`JwtAuthGuard` 只校验「当前用户是不是请求头里那个项目的成员」，
 * 不校验「这条记录是不是那个项目的」；而权限码是全局 RBAC。少这一道，用户同时属于
 * A、B 两个项目时拿 B 的 id 配 A 的项目头就能跨项目读/改/删（2026-10 审计在
 * 收领单、发票、还款、付款、劳务、资金费用、结算、成本 **8 个模块**各发现一次）。
 *
 * 语义：
 * - `row` 为空 → 404（语义与「不属于本项目」一致，不暴露记录是否存在）；
 * - `projectId` 未传（内部调用/集成测试）→ 只校验存在；
 * - `projectId` 不匹配 → 404（同样不暴露存在性）。
 */
export function assertInProject<T extends { projectId?: string | null }>(
  row: T | null | undefined,
  projectId: string | undefined,
  message = '记录不存在',
): T {
  if (!row) throw new NotFoundException(message);
  if (projectId && row.projectId !== projectId) throw new NotFoundException(message);
  return row;
}

/**
 * 单条详情取数 + 归属校验（2026-12 共享层审计）：18 个 `findOne` 都手写
 * `findUnique → if(!x) throw NotFound → assertInProject` 三行。收敛为一个 fail-fast 取数：
 *
 *   const row = await findOrFail(this.prisma.invoice, { id, projectId, include: {...}, label: '发票' });
 *
 * - `id` 为空、查不到、或不属于当前项目 → 统一抛 NotFound（**不泄露对方是否存在**）；
 * - `projectId` 传 undefined 时跳过归属校验（如全局模板 scene）；
 * - `include/select` 透传给 findUnique。
 *
 * ⚠️ 仅用于「按主键查一条」。需要额外业务校验（如草稿态限制、附带子表四种条款）或 findFirst
 * 的场景，仍保留自写——本函数不该被塞进业务分支。
 */
export async function findOrFail(
  model: { findUnique: (args: any) => Promise<any> },
  opts: { id: string; projectId?: string; include?: any; select?: any; label?: string },
): Promise<any> {
  const { id, projectId, include, select, label = '记录' } = opts;
  if (!id) throw new NotFoundException(`${label}不存在`);
  const args: any = { where: { id } };
  if (include) args.include = include;
  if (select) args.select = select;
  const row = await model.findUnique(args);
  return assertInProject(row, projectId, `${label}不存在`);
}

/**
 * 乐观锁版本号解析：**只接受正整数**。
 *
 * 为什么必须收紧：历史上 `Number(clientVersion) !== Number(db.version)` 对入参过度宽容——
 * `Number([3]) === 3`、`Number('0x3') === 3`、`Number(' 3 ') === 3`、`Number({toString:()=>'3'}) === 3`，
 * 于是客户端提交 `version: [3]`（数组）、十六进制串、带空白的串、甚至伪造 `toString` 的对象，
 * 都能骗过「版本不一致」判定 → 绕过并发 409，造成**后写覆盖**（P3-20 深度渗透实测）。
 *
 * 返回值：
 * - 合法正整数 → 返回该整数（以**数值**参与比较，避免 `'3'` 与 `3` 的类型歧义）；
 * - 其它（含 undefined/null/''/NaN/非整数/负数/超过安全整数）→ 返回 `null`，由调用方按"非法"处理。
 */
export function parseVersion(v: unknown): number | null {
  // 先按整数接受：数字或纯整数字符串（容忍前后空白），其余一律不接受
  if (typeof v === 'number') {
    return Number.isSafeInteger(v) && v >= 0 ? v : null;
  }
  if (typeof v === 'string') {
    const trimmed = v.trim();
    if (!/^\d+$/.test(trimmed)) return null; // 只认十进制非负整数字面量，挡掉 '0x3'/'1e3'/'3.0'
    const n = Number(trimmed);
    return Number.isSafeInteger(n) ? n : null;
  }
  return null; // 数组 / 布尔 / 对象 / null / undefined 等一律非法
}

/** 乐观锁校验：客户端提交的版本号与库中不一致时拒绝更新（需求 2.2） */
export function assertVersion(oldRow: any, data: any) {
  if (!oldRow || oldRow.version === undefined || oldRow.version === null) return;
  const v = data?.version;
  // 2026-10-18 审计：省略 version = 无条件最后写入者胜，乐观锁形同虚设。
  // 所有前端写入路径都会回传 version（表单种子来自 GET），故此处改为强制要求；
  // 确有「不需要并发保护」的内部调用，应显式传 data.version = oldRow.version。
  if (v === undefined || v === null || v === '') {
    throw new ConflictException('缺少 version 字段（乐观锁），请刷新后重试');
  }
  // 2026-12-01 P3-20：非正整数版本号（数组/十六进制/伪造 toString 等）一律视为非法，
  // 不能靠 Number() 宽容转换骗过比较（会绕过并发锁造成后写覆盖）。
  const clientV = parseVersion(v);
  const dbV = parseVersion(oldRow.version);
  if (clientV === null || dbV === null || clientV !== dbV) {
    throw new ConflictException('数据已被其他用户修改，请刷新后重试');
  }
}
