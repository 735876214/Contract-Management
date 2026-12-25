import { BadRequestException, Injectable, Logger, NotFoundException } from '@nestjs/common';
import { PrismaClient } from '@prisma/client';
import { num } from '../../common/calc/calc-engine.ts';
import { paginate, buildResult } from '../../common/utils/helpers';
import { ImportRunnerService } from '../../common/services/import-runner.service';
import { ImportTaskService } from '../../common/services/import-task.service';
import { ExcelService } from '../../common/services/excel.service';
import { SysParamService } from '../../common/services/sys-param.service';
import { pickFields } from '../../common/pick-fields';
import { keywordWhere } from '../../common/utils/list-where';

/**
 * 字典类型允许前端写回的字段。
 *
 * 背景（第 11/12 轮审计）：`createType(data)` / `updateType(id, data)` 原来把
 * `@Body() body: any` 原样交给 prisma，于是 POST 一个 `{ code, name, isSystem: true }`
 * （或 `{ id: '...' }`、`{ createdAt }`）就能把内置字典标成系统字典——系统字典在
 * 前端禁止删除/停用，等于把自己锁住；也能改写 id 破坏引用。这里按白名单取字段，
 * `isSystem` 只由 seed/迁移设置，永不走接口。
 */
const DICT_TYPE_FIELDS = ['code', 'name', 'remark', 'sort', 'status', 'scope'] as const;
const DICT_ITEM_FIELDS = [
  'typeCode',
  'itemCode',
  'itemName',
  'sortOrder',
  'status',
  'color',
  'remark',
  'extField1',
] as const;

/**
 * 字典服务：
 * - 全系统下拉/枚举唯一数据源
 * - 内存缓存，字典变更自动刷新
 * - 提供字典项引用校验（被业务数据引用不可删除）
 *
 * ⚠️ **项目隔离例外（有意为之，勿"顺手"补 `projectId` 过滤）**：
 * 字典是**全局**配置（`dict_type` / `dict_item` 无 `projectId` 字段），所有项目共用同一套
 * 下拉选项、标签与颜色；业务表存的是字典项**编码字符串**，不是项目内自增主键。
 * 若在此按项目过滤，会导致不同项目看到不同字典、历史数据编码无法解析。
 * 同一例外清单亦见 `docs/architecture.md` §5 与 `docs/03-API接口清单.md` §3。
 * 另两处同类例外：`finance`（按 `contractId` 归属）、`supplier`（受 `supplier.share.scope` 控制）。
 */
/** 导入时被识别为「停用」的状态文本（第 22 轮审计 P2-11） */
const DICT_DISABLED_WORDS = ['停用', '0', '禁用', '否', 'disabled'];

@Injectable()
export class DictService {
  private readonly logger = new Logger(DictService.name);
  private cache: Map<string, any[]> = new Map();
  /** 缓存写入时间戳（需求 2.10：24 小时 TTL） */
  private cacheAt: Map<string, number> = new Map();
  private static readonly CACHE_TTL = 24 * 60 * 60 * 1000;

  constructor(
    private prisma: PrismaClient,
    private excel: ExcelService,
    private sysParam: SysParamService,
    private runner: ImportRunnerService,
    private tasks: ImportTaskService,
  ) {}

  // ---------------- 缓存 ----------------
  async refreshCache(typeCode?: string) {
    if (typeCode) {
      this.cache.delete(typeCode);
      this.cacheAt.delete(typeCode);
    } else {
      this.cache.clear();
      this.cacheAt.clear();
    }
  }

  /** 获取启用中的字典项（带缓存） */
  async options(typeCode: string, extValue?: string) {
    // 需求 2.10：24 小时 TTL，过期自动重新加载
    const cachedAt = this.cacheAt.get(typeCode);
    const fresh = !!cachedAt && Date.now() - cachedAt < DictService.CACHE_TTL;
    let items = fresh ? this.cache.get(typeCode) : undefined;
    if (!items) {
      // @no-limit: 单个字典类型的启用项（<200），结果进 24h 缓存
      items = await this.prisma.dictItem.findMany({
        where: { typeCode, status: 1 },
        orderBy: [{ sortOrder: 'asc' }, { createdAt: 'asc' }],
      });
      this.cache.set(typeCode, items);
      this.cacheAt.set(typeCode, Date.now());
    }
    if (extValue) return items.filter((i: any) => !i.extField1 || i.extField1 === extValue);
    return items;
  }

  /** 获取字典项名称映射（用于列表展示翻译） */
  async nameMap(typeCode: string): Promise<Record<string, { name: string; color?: string }>> {
    const items = await this.options(typeCode);
    return items.reduce((acc: any, i: any) => {
      acc[i.itemCode] = { name: i.itemName, color: i.color };
      return acc;
    }, {});
  }

  /** 校验字典值合法性（后端枚举校验读字典，不硬编码） */
  async validate(typeCode: string, value: any, required = false): Promise<string | null> {
    if (value === undefined || value === null || value === '') {
      if (required) throw new BadRequestException(`字典[${typeCode}]取值不能为空`);
      return null;
    }
    const items = await this.options(typeCode);
    if (!items.some((i: any) => i.itemCode === value)) {
      throw new BadRequestException(`字典[${typeCode}]中不存在取值：${value}`);
    }
    return value;
  }

  /** 批量校验 */
  async validateMany(pairs: { typeCode: string; value: any; required?: boolean }[]) {
    for (const p of pairs) await this.validate(p.typeCode, p.value, p.required);
  }

  // ---------------- 字典类型 ----------------
  async findTypes(query: any = {}) {
    const { skip, take } = paginate(query);
    const where: any = {};
    const kw = keywordWhere(['code', 'name'], query.keyword);
    if (kw) where.OR = kw.OR;
    if (query.status !== undefined && query.status !== '') where.status = Number(query.status);
    const [list, total] = await Promise.all([
      this.prisma.dictType.findMany({ where, skip, take, orderBy: [{ sort: 'asc' }, { createdAt: 'asc' }] }),
      this.prisma.dictType.count({ where }),
    ]);
    // 附带字典项数量
    const counts = await this.prisma.dictItem.groupBy({ by: ['typeCode'], _count: { _all: true } });
    const countMap = counts.reduce((acc: any, c: any) => ({ ...acc, [c.typeCode]: c._count._all }), {});
    return buildResult(
      list.map((t: any) => ({ ...t, itemCount: countMap[t.code] || 0 })),
      total,
      query,
    );
  }

  async createType(data: any) {
    if (!data.code) throw new BadRequestException('字典类型编码不能为空');
    const exist = await this.prisma.dictType.findUnique({ where: { code: data.code } });
    if (exist) throw new BadRequestException('字典类型编码已存在');
    return this.prisma.dictType.create({ data: pickFields(data, DICT_TYPE_FIELDS, { label: '字典类型' }) });
  }

  async updateType(id: string, data: any) {
    const type = await this.prisma.dictType.findUnique({ where: { id } });
    if (!type) throw new NotFoundException('字典类型不存在');
    const patch = pickFields(data, DICT_TYPE_FIELDS, { label: '字典类型' });
    const renaming = !!patch.code && patch.code !== type.code;
    if (renaming) {
      const exist = await this.prisma.dictType.findUnique({ where: { code: patch.code } });
      if (exist) throw new BadRequestException('字典类型编码已存在');
    }
    // 改名要同时迁移字典项的 typeCode：两步分开提交时，若第二步失败会留下
    // 「类型还是旧编码、字典项已挂到新编码」的孤儿数据（前台所有下拉变空）。
    const updated = await this.prisma.$transaction(async (tx) => {
      if (renaming) {
        await tx.dictItem.updateMany({ where: { typeCode: type.code }, data: { typeCode: patch.code } });
      }
      return tx.dictType.update({ where: { id }, data: patch });
    });
    if (renaming) {
      // 新旧编码都要失效：`options()` 会把**空结果**也缓存 24h，
      // 只清旧编码时，若新编码此前被查过（缓存为空数组），改名后下拉会持续为空。
      await this.refreshCache(type.code);
      await this.refreshCache(patch.code);
    }
    return updated;
  }

  async removeType(id: string) {
    const type = await this.prisma.dictType.findUnique({ where: { id } });
    if (!type) throw new NotFoundException('字典类型不存在');
    const usage = await this.checkTypeUsage(type.code);
    if (usage.used) throw new BadRequestException(`该字典类型已被业务数据引用（${usage.count} 处），不可删除`);
    // 明细与类型同事务：只删成功一半会留下没有类型头的孤儿字典项
    await this.prisma.$transaction(async (tx) => {
      await tx.dictItem.deleteMany({ where: { typeCode: type.code } });
      await tx.dictType.delete({ where: { id } });
    });
    await this.refreshCache(type.code);
    return true;
  }

  // ---------------- 字典项 ----------------
  async findItems(query: any = {}) {
    const where: any = {};
    if (query.typeCode) where.typeCode = query.typeCode;
    const kw = keywordWhere(['itemName', 'itemCode'], query.keyword);
    if (kw) where.OR = kw.OR;
    if (query.status !== undefined && query.status !== '') where.status = Number(query.status);
    // @no-limit: 字典项管理列表按 typeCode 过滤，单类型项数很小
    const list = await this.prisma.dictItem.findMany({
      where,
      orderBy: [{ sortOrder: 'asc' }, { createdAt: 'asc' }],
    });
    return list;
  }

  async createItem(data: any) {
    if (!data.typeCode || !data.itemCode || !data.itemName) throw new BadRequestException('字典类型、编码与名称不能为空');
    const exist = await this.prisma.dictItem.findUnique({
      where: { typeCode_itemCode: { typeCode: data.typeCode, itemCode: data.itemCode } },
    });
    if (exist) throw new BadRequestException('同一字典类型下字典项编码已存在');
    // 白名单取字段：不然 create 时塞 id/createdAt/extField 之外的东西也能写库
    const item = await this.prisma.dictItem.create({
      data: pickFields(data, DICT_ITEM_FIELDS, { label: '字典项' }),
    });
    await this.refreshCache(data.typeCode);
    return item;
  }

  async updateItem(id: string, data: any) {
    const item = await this.prisma.dictItem.findUnique({ where: { id } });
    if (!item) throw new NotFoundException('字典项不存在');
    /**
     * ⚠️ 编辑接口同样可能把 status 从启用改成停用（前端编辑弹窗带状态下拉），
     * 若不复用 toggleItem 的引用检查，就能绕过「已被引用的选项不许停用」这条守卫：
     * 历史行标签变空、validate() 只认启用项，这些行之后保存会被 400 拒绝。
     */
    if (item.status === 1 && data?.status !== undefined && Number(data.status) === 0) {
      const usage = await this.checkItemUsage(item.typeCode, item.itemCode, item.itemName);
      if (usage.count > 0) {
        throw new BadRequestException(`该选项已被使用（${usage.count} 处，${usage.tables.join('、')}），停用后历史数据将无法编辑；请先确认或改用新选项后再停用`);
      }
    }
    /**
     * 编码/类型是引用锚点，不允许经编辑改（第 9 轮审计）：把 `itemCode` 从 A 改成 B，
     * 库里存量数据仍写着 A → 引用检查从此永远查不到、历史行标签变空。
     * 需要换编码请新建一项、把老项停用（有引用的老项本就删不掉）。
     */
    const { itemCode: _code, typeCode: _type, id: _id, ...rest } = data || {};
    // 白名单（与 createItem 同口径）：前端多带一个未识别字段不应变成 500
    const patch = pickFields(rest, DICT_ITEM_FIELDS, { label: '字典项' });
    const updated = await this.prisma.dictItem.update({ where: { id }, data: patch });
    await this.refreshCache(item.typeCode);
    return updated;
  }

  async toggleItem(id: string) {
    const item = await this.prisma.dictItem.findUnique({ where: { id } });
    if (!item) throw new NotFoundException('字典项不存在');
    // 停用（而非启用）时同样做引用检查：停用后 options()/nameMap 都不再返回该项，
    // 历史行的标签会变空白，且 validate() 只认启用项 → 携带该 code 的行后续保存会被 400 拒绝。
    // （删除已有同款守卫；停用是同一种破坏，只是可逆。）
    if (item.status === 1) {
      const usage = await this.checkItemUsage(item.typeCode, item.itemCode, item.itemName);
      if (usage.count > 0) {
        throw new BadRequestException(`该选项已被使用（${usage.count} 处，${usage.tables.join('、')}），停用后历史数据将无法编辑；请先确认或改用新选项后再停用`);
      }
    }
    const updated = await this.prisma.dictItem.update({ where: { id }, data: { status: item.status === 1 ? 0 : 1 } });
    await this.refreshCache(item.typeCode);
    return updated;
  }

  async removeItem(id: string) {
    const item = await this.prisma.dictItem.findUnique({ where: { id } });
    if (!item) throw new NotFoundException('字典项不存在');
    /**
     * 第 9 轮审计：这里原来只传 itemCode，而物资基础库的 categoryLevel1/2 存的是字典**名称**，
     * 名称口径的引用永远查不到 → 被引用的选项能被真删除。必须和 toggleItem/updateItem 一样传 itemName。
     */
    if (!this.usageMap[item.typeCode]) {
      throw new BadRequestException(
        `字典类型「${item.typeCode}」的引用检查尚未登记（见 dict.service.usageMap），为防止删掉历史数据正在用的选项，不允许删除；请改用「停用」`,
      );
    }
    const usage = await this.checkItemUsage(item.typeCode, item.itemCode, item.itemName);
    if (usage.count > 0) {
      throw new BadRequestException(`该选项已被使用（${usage.count} 处，${usage.tables.join('、')}），不可删除，仅可停用`);
    }
    await this.prisma.dictItem.delete({ where: { id } });
    await this.refreshCache(item.typeCode);
    return true;
  }

  async sortItems(payload: { typeCode: string; ids: string[] }) {
    /**
     * 归属校验（2026-12-16 登录/数据录入审计）：原来直接按 id 逐个 update，不检查它们是否属于
     * 传入的 typeCode → 有 dict:edit 的人可以改别的字典类型的 sortOrder。这里要求 ids 必须全是
     * 该 typeCode 的字典项（缺一个就整体 400，不做部分更新）。
     */
    const ids = Array.isArray(payload?.ids) ? payload.ids : [];
    if (!payload?.typeCode || !ids.length) throw new BadRequestException('缺少 typeCode 或 ids');
    const owned = await this.prisma.dictItem.count({ where: { id: { in: ids }, typeCode: payload.typeCode } });
    if (owned !== new Set(ids).size) throw new BadRequestException('ids 中有不属于该字典类型的项');
    await Promise.all(ids.map((id, index) => this.prisma.dictItem.update({ where: { id }, data: { sortOrder: index } })));
    await this.refreshCache(payload.typeCode);
    return true;
  }

  // ---------------- 引用检查 ----------------
  /** 字典类型 -> 业务表字段映射 */
  private usageMap: Record<string, { model: string; label: string; fields: string[] }[]> = {
    contract_type: [{ model: 'contract', label: '合同', fields: ['typeCode'] }],
    contract_execution_status: [{ model: 'contract', label: '合同', fields: ['execStatus'] }],
    supplement_agreement_type: [{ model: 'contract', label: '合同', fields: ['supplementTypeCode'] }],
    asset_status: [{ model: 'dailyReport', label: '日报', fields: ['assetStatus'] }],
    material_source: [{ model: 'dailyReport', label: '日报', fields: ['sourceCode'] }],
    material_category: [
      { model: 'dailyReport', label: '日报', fields: ['materialCategory'] },
      // 物资基础库的 categoryLevel1/2 存的是字典**名称**（与 dailyReport 的 code 口径不同），
      // checkItemUsage 会同时按 itemCode 与 itemName 匹配，故名称口径也能命中。
      { model: 'materialBase', label: '物资基础库', fields: ['categoryLevel1', 'categoryLevel2'] },
    ],
    material_type: [
      { model: 'dailyReport', label: '日报', fields: ['materialType'] },
      { model: 'materialBase', label: '物资基础库', fields: ['categoryLevel1', 'categoryLevel2'] },
    ],
    measurement_unit: [
      { model: 'dailyReport', label: '日报', fields: ['unit'] },
      { model: 'materialBase', label: '物资基础库', fields: ['unit'] },
      { model: 'contractMaterial', label: '合同清单', fields: ['unit'] },
      { model: 'receiptOrderDetail', label: '收领单', fields: ['unit'] },
      { model: 'assetLedger', label: '资产台账', fields: ['unit'] },
    ],
    settlement_type: [{ model: 'settlement', label: '结算单', fields: ['typeCode'] }],
    settlement_status: [{ model: 'settlement', label: '结算单', fields: ['statusCode'] }],
    payment_method: [{ model: 'contract', label: '合同', fields: ['paymentMethodCode'] }, { model: 'paymentRecord', label: '付款记录', fields: ['methodCode'] }],
    payment_status: [{ model: 'paymentRecord', label: '付款记录', fields: ['statusCode'] }],
    project_status: [{ model: 'project', label: '项目', fields: ['status'] }],
    invoice_type: [{ model: 'invoice', label: '发票', fields: ['typeCode'] }],
    invoice_status: [{ model: 'invoice', label: '发票', fields: ['statusCode'] }],
    invoice_review_status: [{ model: 'invoice', label: '发票', fields: ['reviewStatus'] }],
    finance_transfer_status: [{ model: 'invoice', label: '发票', fields: ['financeTransferStatus'] }],
    goods_category: [{ model: 'invoice', label: '发票', fields: ['goodsCategory'] }],
    procurement_source: [{ model: 'contractExt', label: '合同扩展', fields: ['procurementSrc'] }],
    supplier_category: [{ model: 'contractExt', label: '合同扩展', fields: ['supplierCategory'] }],
    is_direct_purchase: [{ model: 'contractExt', label: '合同扩展', fields: ['isDirectPurchase'] }],
    yes_no: [
      { model: 'contract', label: '合同', fields: ['isFramework', 'isSupplement'] },
      { model: 'dailyReport', label: '日报', fields: ['isAsset', 'isSafetyMaterial', 'isWeighed', 'isProxy'] },
      { model: 'settlementLedger', label: '结算台账', fields: ['isOnAccount'] },
    ],
    contract_template_category: [{ model: 'contractTemplate', label: '合同模板', fields: ['categoryCode'] }],
    // 第 9 轮审计补登记：这些类型在 schema 里都是字典驱动的列，原来漏登记 → 删除检查恒为 0
    contract_status: [{ model: 'contract', label: '合同', fields: ['status'] }],
    contract_sub_type: [{ model: 'contract', label: '合同', fields: ['subTypeCode'] }],
    final_settlement_status: [{ model: 'finalSettlement', label: '总结算单', fields: ['statusCode'] }],
    project_member_role: [{ model: 'projectMember', label: '项目成员', fields: ['roleCode'] }],
    bidder_status: [{ model: 'procurementBidder', label: '投标单位', fields: ['status'] }],
    doc_template_category: [{ model: 'contractTemplate', label: '单据模板', fields: ['categoryCode'] }],
  };

  /** 检查字典项是否被业务数据引用（同时按编码与名称匹配，兼容历史名称口径数据） */
  async checkItemUsage(typeCode: string, itemCode: string, itemName?: string) {
    const targets = this.usageMap[typeCode] || [];
    const values = Array.from(new Set([itemCode, itemName].filter(Boolean))) as string[];
    let count = 0;
    const tables: string[] = [];
    for (const t of targets) {
      const model = (this.prisma as any)[t.model];
      if (!model) continue;
      const c = await model.count({
        where: { OR: t.fields.flatMap((f) => values.map((v) => ({ [f]: v }))) },
      });
      if (c > 0) {
        count += c;
        tables.push(`${t.label}(${c})`);
      }
    }
    return { count, tables };
  }

  async checkTypeUsage(typeCode: string) {
    // @no-limit: 单字典类型的项（逐个查引用量），项数很小
    const items = await this.prisma.dictItem.findMany({ where: { typeCode } });
    let count = 0;
    for (const item of items) {
      const u = await this.checkItemUsage(typeCode, item.itemCode, item.itemName);
      count += u.count;
    }
    return { used: count > 0, count };
  }

  /** 按字典项ID查询引用情况 */
  async itemUsageById(id: string) {
    const item = await this.prisma.dictItem.findUnique({ where: { id } });
    if (!item) return { count: 0, tables: [] };
    return this.checkItemUsage(item.typeCode, item.itemCode, item.itemName);
  }

  // ---------------- 导入导出 ----------------
  async exportItems(typeCode: string) {
    const type = await this.prisma.dictType.findUnique({ where: { code: typeCode } });
    const items = await this.findItems({ typeCode });
    const columns = [
      { header: '字典项编码', key: 'itemCode', width: 20 },
      { header: '字典项名称', key: 'itemName', width: 24 },
      { header: '排序号', key: 'sortOrder', width: 10 },
      { header: '状态', key: 'status', width: 10 },
      { header: '颜色', key: 'color', width: 12 },
      { header: '扩展字段1', key: 'extField1', width: 18 },
      { header: '备注', key: 'remark', width: 30 },
    ];
    const rows = items.map((i: any) => ({
      itemCode: i.itemCode,
      itemName: i.itemName,
      sortOrder: i.sortOrder,
      status: i.status === 1 ? '启用' : '停用',
      color: i.color,
      extField1: i.extField1,
      remark: i.remark,
    }));
    return this.excel.export(columns, rows, type?.name || typeCode);
  }

  /** 字典项导入（需求 2.1）：两阶段校验 + 事务写入，全成功或全失败 */
  async importItems(typeCode: string, buffer: Buffer, meta?: { fileName?: string; user?: any; validateOnly?: boolean }) {
    // 表头行探测：导出文件（logo 表头）表头在第 3 行、数据从第 4 行起，填写模板在第 1 行。
    // 固定按第 1 行解析时，「导出 → 原样导回」会把 logo 行当表头，静默解析出 0 行且不报错。
    const headerRowNo = await this.excel.detectHeaderRow(buffer, ['字典项编码', '字典项名称']);
    const rows = await this.excel.parse(buffer, [], headerRowNo, meta?.fileName);
    const type = await this.prisma.dictType.findUnique({ where: { code: typeCode } });
    if (!type) throw new NotFoundException(`字典类型 ${typeCode} 不存在`);
    const notDup = this.runner.batchDup();
    const outcome = await this.tasks.submit<any>({ module: 'dict', moduleName: '数据字典', fileName: meta?.fileName, userId: meta?.user?.userId, username: meta?.user?.username }, rows, {
      startRowNo: headerRowNo + 1,
      plan: async (r) => {
        const itemCode = String(r['字典项编码'] ?? '').trim();
        const itemName = String(r['字典项名称'] ?? '').trim();
        if (!itemCode || !itemName) return null;
        notDup(itemCode, `字典项编码「${itemCode}」在本次导入中重复`, '字典项编码');
        return {
          itemCode,
          payload: {
            itemName,
            // Int 列：`Number(x) || 0` 挡不住 Infinity（`Infinity || 0 === Infinity`），脏串会让写入抛 500
            sortOrder: Math.trunc(num(r['排序号']) ?? 0),
            // 状态口径（第 22 轮审计 P2-11）：原来只认 '停用'，'停用 '（尾随空格）/『0』/『禁用』都被当成启用
            status: DICT_DISABLED_WORDS.includes(String(r['状态'] ?? '').trim()) ? 0 : 1,
            color: r['颜色'] || null,
            extField1: r['扩展字段1'] || null,
            remark: r['备注'] || null,
          },
        };
      },
      write: async (plans, tx) => {
        let created = 0;
        let updated = 0;
        for (const p of plans) {
          const exist = await tx.dictItem.findUnique({ where: { typeCode_itemCode: { typeCode, itemCode: p.itemCode } } });
          if (exist) {
            await tx.dictItem.update({ where: { id: exist.id }, data: p.payload });
            updated++;
          } else {
            await tx.dictItem.create({ data: { typeCode, itemCode: p.itemCode, ...p.payload } });
            created++;
          }
        }
        return { created, updated };
      },
      // 缓存必须在数据真正提交之后刷新：超过 1000 行走异步任务，
      // 刷新若跟在 submit() 后面同步执行，业务页面会读到导入前的旧数据并重新填满缓存（最长 24h 看不到新项）。
      afterCommit: async () => {
        await this.refreshCache(typeCode);
      },
    }, meta?.validateOnly ?? false);
    // 同步路径（含 0 写入、仅校验）在 run 内已提交或本就未写库，这里再刷一次保证口径一致；
    // 异步路径的 taskId 响应不代表写库完成，刷新交给上面的 afterCommit。
    if (!(outcome as any).async) await this.refreshCache(typeCode);
    return outcome;
  }
}
