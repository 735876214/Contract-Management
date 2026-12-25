import { buildResult, paginate } from '../utils/helpers';

/**
 * 列表查询的**统一骨架**（2026-12 共享层审计）——把「paginate → 并行 findMany+count → buildResult」
 * 这段在 20+ 个 service 里逐文件手抄的三步收敛成一个无状态函数。
 *
 * 为什么不抽 BaseCrudService 继承：各模块的 where / orderBy / include 差异大
 * （合规内存过滤、模板分类排除、项目成员权限、全局模板 projectId=null…），继承会强迫模板方法、
 * 扭曲业务口径。这里只收「取数骨架」，业务条件仍由调用方构建后传入——**组合优于继承**。
 *
 * 用法：
 *   const where = { projectId, ...自定义条件 };
 *   return listQuery(this.prisma.invoice, { where, orderBy: [{ createdAt: 'desc' }],
 *     include: { contract: { select: {...} } } }, query, maxPageSize);
 *
 * @param model      Prisma model delegate（如 `db.invoice`），须有 findMany 与 count
 * @param args.where  已构建好的 where（业务口径由调用方负责，本函数不改写）
 * @param query      原始 query（取 page/pageSize）；与 buildResult 同一分页口径
 * @param maxPageSize 单页上限，须与 buildResult 一致（默认 500）
 * @param transform  可选的「查库后、返回前」纯变换（如附带引用计数、小数归一）；
 *                   返回值替换 list 元素，不影响 total
 */
export interface ListQueryArgs {
  where: Record<string, any>;
  orderBy?: any;
  include?: any;
  select?: any;
  /** 查库后对 list 逐条变换（不改变 total） */
  transform?: (rows: any[]) => any[] | Promise<any[]>;
}

interface CountableModel {
  findMany: (args: any) => Promise<any[]>;
  count: (args: any) => Promise<number>;
}

export async function listQuery(
  model: CountableModel,
  args: ListQueryArgs,
  query: any = {},
  maxPageSize = 500,
): Promise<{ list: any[]; total: number; page: number; pageSize: number }> {
  const { skip, take } = paginate(query, maxPageSize);
  const { where, orderBy, include, select, transform } = args;

  const findArgs: any = { where, skip, take };
  if (orderBy) findArgs.orderBy = orderBy;
  if (include) findArgs.include = include;
  if (select) findArgs.select = select;

  // @no-limit: listQuery 是统一分页骨架，findArgs 顶层已含 take（由 paginate 夹到上限），检测器看不到变量内部故标记
  const [initial, total] = await Promise.all([model.findMany(findArgs), model.count({ where })]);
  const list = transform ? await transform(initial) : initial;
  // buildResult 内部会再按 query 算一次 page/pageSize —— 与 paginate 同口径（已由 helpers 保证）
  return buildResult(list, total, query, maxPageSize);
}

