import { BadRequestException, Injectable, NotFoundException , Logger } from '@nestjs/common';
import { PrismaClient } from '@prisma/client';
import { num } from '@cms/calc/numeric';
import { fmtDate } from '@cms/calc/time';
import { paginate, buildResult, assertVersion } from '../../common/utils/helpers';
import { amountToChineseCapital } from '@cms/calc/money';
import { pickFields } from '../../common/pick-fields';
import { StorageService } from '../../common/services/storage.service';
import { projectScopedSub } from '../../common/utils/storage-keys';
import { DictService } from '../dict';
import { requestContext } from '../../common/services/request-context';
import { SysParamService } from '../../common/services/sys-param.service';
import {
  mergeSupplierFields,
  parseSupplierSnapshot,
  pickSupplierSnapshot,
} from '../supplier';
import { renderTemplate, pendingPlaceholders } from './template-render';
import { escapeHtmlText, sanitizeRichHtml } from '../../common/utils/html-sanitize';
import { keywordWhere } from '../../common/utils/list-where';
import { sumAmounts } from '@cms/calc';

// version 只用于乐观锁校验（create/update 里都由服务端显式赋值，不会被请求体覆盖）
const TPL_FIELDS = ['name', 'categoryCode', 'tags', 'status', 'content', 'fileUrl', 'fileName', 'pageSetup', 'projectId', 'parentId', 'createdBy', 'version'];
const CLAUSE_FIELDS = ['title', 'content', 'categoryCode', 'type', 'sortOrder', 'status', 'createdBy'];

/**
 * 模板状态归一：数据库是 `Int`（1 启用 / 0 停用），而前端历史上用 `yes_no` 字典（Y/N）——
 * 直接写库会报「Invalid value for Int」，这里统一兼容 1/0、Y/N 与布尔值。
 */
function statusOf(v: unknown, fallback: number): number {
  if (v === undefined || v === null || v === '') return fallback;
  const n = Number(v);
  if (n === 0 || n === 1) return n;
  const s = String(v).trim().toUpperCase();
  if (s === 'Y' || s === 'TRUE') return 1;
  if (s === 'N' || s === 'FALSE') return 0;
  throw new BadRequestException('状态只能为 0（停用）或 1（启用）');
}

/** 需求 2.3：合同条款固定四种类型 */
export const CLAUSE_TYPES = [
  { value: 'technical', label: '技术条款' },
  { value: 'quality', label: '质量条款' },
  { value: 'payment', label: '付款条件' },
  { value: 'acceptance', label: '验收方式' },
];

@Injectable()
export class TemplateService {
  private readonly logger = new Logger(TemplateService.name);
  constructor(
    private prisma: PrismaClient,
    private dict: DictService,
    private sysParam: SysParamService,
    private storage: StorageService,
  ) {}

  async findAll(query: any = {}, projectId?: string) {
    const { skip, take } = paginate(query);
    const where: any = {};
    const and: any[] = [];
    /**
     * 单据模板与合同模板**共用 `ContractTemplate` 表**（分类走不同的字典）。
     * 这里必须排除单据分类，否则合同模板列表会冒出「付款单 / 结算单」等单据模板
     * （2026-10-18 真渲染验收时发现：测试用的 SETTLEMENT 行出现在合同模板列表里）。
     */
    const docCategories = (await this.dict.options('doc_template_category')).map((i: any) => i.itemCode);
    if (docCategories.length) {
      and.push({ OR: [{ categoryCode: null }, { categoryCode: { notIn: docCategories } }] });
    }
    const kw = keywordWhere(['name', 'tags'], query.keyword);
    if (kw) and.push(kw);
    if (query.categoryCode) and.push({ categoryCode: query.categoryCode });
    if (projectId) and.push({ OR: [{ projectId: null }, { projectId }] });
    const includeHistory = query.includeHistory === 'true' || query.includeHistory === true;
    if (!includeHistory) {
      and.push({ status: query.status !== undefined && query.status !== '' ? Number(query.status) : 1 });
    }
    if (and.length) where.AND = and;
    const [list, total] = await Promise.all([
      this.prisma.contractTemplate.findMany({ where, skip, take, orderBy: [{ version: 'desc' }, { createdAt: 'desc' }], include: { variables: true } }),
      this.prisma.contractTemplate.count({ where }),
    ]);
    return buildResult(list, total, query);
  }

  /**
   * 按 id 取模板 —— **带项目口径**（2026-10-20 第 3 轮审计）。
   *
   * 模板分两类：全局模板（`projectId = null`，所有项目可用）与项目私有模板。
   * 原来 `findUnique({ where: { id } })` 不限项目，换个 id 就能读/改/删/回滚别的项目的私有模板；
   * update/remove/toggle/versions/rollback 全部复用本方法，改这一处即可收口。
   */
  private templateWhere(id: string) {
    const projectId = requestContext.projectId;
    return projectId ? { id, OR: [{ projectId: null }, { projectId }] } : { id };
  }

  async findOne(id: string) {
    const t = await this.prisma.contractTemplate.findFirst({ where: this.templateWhere(id), include: { variables: true } });
    if (!t) throw new NotFoundException('模板不存在');
    return t;
  }

  /**
   * 解析模板**版本链里最新的启用版本**（合同持有的是初始模板 id；编辑/上传会生成新版本行）。
   * 用于 Word 导出：取最新版本的 `fileUrl`，否则合同指向的旧版本可能没有 .docx。
   */
  async findLatestVersion(id: string): Promise<any> {
    const t = await this.findOne(id);
    const rootId = t.parentId || t.id;
    const latest = await this.prisma.contractTemplate.findFirst({
      where: { OR: [{ id: rootId }, { parentId: rootId }] },
      orderBy: [{ version: 'desc' }, { createdAt: 'desc' }],
      include: { variables: true },
    });
    return latest || t;
  }

  async create(data: any, user: any) {
    await this.dict.validate('contract_template_category', data.categoryCode);
    const { variables, ...rest } = data;
    const payload = pickFields(rest, TPL_FIELDS, { label: '合同模板' });
    return this.prisma.contractTemplate.create({
      data: {
        ...payload,
        // 归属只认请求上下文：否则前端塞一个别人的 projectId 就能把模板投进别的项目
        projectId: requestContext.projectId ?? null,
        status: statusOf(payload.status, 1),
        version: 1,
        parentId: null,
        createdBy: user?.userId,
        variables: variables?.length ? { create: variables } : undefined,
      },
      include: { variables: true },
    });
  }

  /** 修改后生成新版本：旧版本停用，新版本沿用提交的状态（默认保持原状态） */
  async update(id: string, data: any, user: any) {
    const old = await this.findOne(id);
    assertVersion(old, data);
    await this.dict.validate('contract_template_category', data.categoryCode);
    const rootId = old.parentId || old.id;
    const max = await this.prisma.contractTemplate.aggregate({
      where: { OR: [{ id: rootId }, { parentId: rootId }] },
      _max: { version: true },
    });
    const { variables, ...rest } = data;
    const payload = pickFields(rest, TPL_FIELDS, { label: '合同模板' });
    /**
     * 新版本必须留在原归属上（第 9 轮审计）：TPL_FIELDS 含 projectId，
     * 原来直接展开 payload → 前端在改模板时塞 projectId: null 就能把**项目私有模板
     * 升成全局模板**（全公司可见），塞别人的 projectId 则把它搬进别的项目。
     */
    delete payload.projectId;
    const created = await this.prisma.contractTemplate.create({
      data: {
        ...payload,
        projectId: old.projectId ?? null,
        name: data.name || old.name,
        categoryCode: data.categoryCode || old.categoryCode,
        version: (max._max.version || 1) + 1,
        parentId: rootId,
        status: statusOf(data.status, old.status),
        createdBy: user?.userId,
        variables: variables?.length
          ? { create: variables.map((v: any) => ({ varKey: v.varKey, varLabel: v.varLabel, sourceType: v.sourceType, defaultValue: v.defaultValue })) }
          : undefined,
      },
      include: { variables: true },
    });
    await this.prisma.contractTemplate.update({ where: { id: old.id }, data: { status: 0 } });
    return created;
  }

  /**
   * 上传/替换合同模板的 Word(.docx) 模板文件（docxtemplater 迁移后合同导出依赖它）。
   * - 校验扩展名必须是 .docx（docxtemplater 只吃 docx）；
   * - 落盘走 StorageService（键带项目前缀 `p/<projectId>/templates/…`）；
   * - 走 `update()` 的版本链：生成一个新版本并带上 fileUrl/fileName（保留旧版本可回滚）。
   */
  async setWordTemplate(
    id: string,
    file: { originalname?: string; buffer: Buffer; size?: number },
    user: any,
  ): Promise<any> {
    const old = await this.findOne(id);
    if (!file || !file.buffer?.length) throw new BadRequestException('请上传 .docx 模板文件');
    const ext = (file.originalname || '').toLowerCase().endsWith('.docx') ? '.docx' : '';
    if (!ext) throw new BadRequestException('合同模板仅支持 .docx 格式（docxtemplater 不支持其他格式）');
    const owner = old.projectId || '';
    const stored = await this.storage.save(file.buffer, {
      sub: owner ? projectScopedSub(owner, 'templates') : 'templates',
      ext,
      name: `tpl-${id}-${Date.now()}.docx`,
    });
    // 走 update 版本链：带 fileUrl/fileName 生成新版本（version 必须回传原值以过乐观锁）
    return this.update(
      id,
      { fileUrl: stored.key, fileName: file.originalname || 'contract-template.docx', version: old.version },
      user,
    );
  }

  /** 删除整条版本链（与界面「删除后该模板所有版本将被移除」一致；合同引用为 SetNull，不会误删） */
  async remove(id: string) {
    const t = await this.findOne(id);
    const rootId = t.parentId || t.id;
    await this.prisma.contractTemplate.deleteMany({
      where: { OR: [{ id: rootId }, { parentId: rootId }] },
    });
    return true;
  }

  async toggle(id: string) {
    const t = await this.findOne(id);
    return this.prisma.contractTemplate.update({ where: { id }, data: { status: t.status === 1 ? 0 : 1 } });
  }

  async versions(id: string) {
    const t = await this.findOne(id);
    const rootId = t.parentId || t.id;
    // @no-limit: 某模板的版本族（根 + 全部子版本），量级=版本数
    return this.prisma.contractTemplate.findMany({
      where: { OR: [{ id: rootId }, { parentId: rootId }] },
      orderBy: { version: 'desc' },
    });
  }

  /** 回滚：以目标版本内容生成新版本 */
  async rollback(id: string, targetId: string, user: any) {
    const target = await this.findOne(targetId);
    // update() 走乐观锁：省略 version 会被 assertVersion 直接判 409，
    // 所以这里必须先读当前模板的版本号再带上（前端只发 targetId，拿不到这个值）。
    const current = await this.findOne(id);
    return this.update(id, {
      version: current.version,
      name: target.name,
      categoryCode: target.categoryCode,
      tags: target.tags,
      content: target.content,
      variables: target.variables?.map((v: any) => ({ varKey: v.varKey, varLabel: v.varLabel, sourceType: v.sourceType, defaultValue: v.defaultValue })),
    }, user);
  }

  /**
   * 生成合同向导 · 步骤三：根据前两步选择筛选可用模板分类
   * 是否框架协议=是 -> 仅框架协议
   * 是否补充协议=是 -> 各类补充协议
   * 否则 -> 根据合同类型映射
   */
  async guideCategories(params: { isFramework?: string; isSupplement?: string; contractType?: string }) {
    const all = await this.dict.options('contract_template_category');
    if (params.isFramework === 'Y') return all.filter((i: any) => i.itemCode === 'FRAMEWORK');
    if (params.isSupplement === 'Y') {
      return all.filter((i: any) => ['PRICE_UP', 'PRICE_DOWN', 'ITEM_ADD', 'QTY_ADD', 'OTHER_SUPP'].includes(i.itemCode));
    }
    const typeMap: Record<string, string[]> = {
      FRAMEWORK: ['FRAMEWORK'],
      PURCHASE: ['PURCHASE'],
      PURCHASE_EXEC: ['PURCHASE_EXEC'],
      LEASE: ['LEASE'],
      LEASE_EXEC: ['LEASE_EXEC'],
      EMERGENCY: ['EMERGENCY'],
    };
    const codes = typeMap[params.contractType ?? ''] || [];
    return all.filter((i: any) => codes.includes(i.itemCode));
  }

  /** 构建规范 HTML 表格（含表头），用于占位符表格替换 */
  /**
   * 按合同物资清单派生两张子表的**结构化数组**（供 docxtemplater 表格循环 `{#合同清单}…{/合同清单}` 用）。
   * 与 `buildMaterialTables` 的列/口径完全一致，只是产出对象数组而非 HTML：
   * - `物料编码清单`：序号、物资名称、规格型号、MDM编码、DSC编码
   * - `合同清单`：序号、物资名称、规格型号、计量单位、暂定数量、税前单价、增值税(%)、含税单价、暂定含税合价、备注
   */
  async buildMaterialTableData(contractId: string): Promise<{
    codeRows: Record<string, string>[];
    itemRows: Record<string, string>[];
    materialTotal: number;
  }> {
    const rows = await this.prisma.contractMaterial.findMany({
      where: { contractId },
      orderBy: [{ sortOrder: 'asc' }, { createdAt: 'asc' }],
      include: { materialBase: true },
    });
    const fmt = (v: any) => (v === null || v === undefined || v === '' ? '' : String(v));
    const fmtNum = (v: any) =>
      v === null || v === undefined ? '' : Number(v).toLocaleString('zh-CN', { maximumFractionDigits: 4 });

    const codeRows = rows.map((r: any, i: number) => ({
      序号: String(i + 1),
      物资名称: fmt(r.materialBase?.name),
      规格型号: fmt(r.materialBase?.spec),
      MDM编码: fmt(r.materialBase?.mdmCode),
      DSC编码: fmt(r.materialBase?.dscCode),
    }));
    const itemRows = rows.map((r: any, i: number) => ({
      序号: String(i + 1),
      物资名称: fmt(r.materialBase?.name),
      规格型号: fmt(r.materialBase?.spec),
      计量单位: fmt(r.unit),
      暂定数量: fmtNum(r.qty),
      税前单价: fmtNum(r.priceBeforeTax),
      '增值税(%)': fmtNum(r.taxRatePct),
      含税单价: fmtNum(r.priceWithTax),
      暂定含税合价: fmtNum(r.totalWithTax),
      备注: fmt(r.remark),
    }));
    const materialTotal = sumAmounts(rows, (r: any) => r.totalWithTax);
    return { codeRows, itemRows, materialTotal };
  }

  private buildTableHtml(headers: string[], rows: (string | number | null | undefined)[][]): string {
    const esc = (v: any) =>
      String(v ?? '').replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
    const thead = `<tr>${headers.map((h) => `<th style="border:1px solid #000;padding:4px 6px;background:#f2f2f2;">${esc(h)}</th>`).join('')}</tr>`;
    const tbody = rows.length
      ? rows
          .map(
            (r) =>
              `<tr>${r
                .map((c) => `<td style="border:1px solid #000;padding:4px 6px;text-align:center;">${esc(c)}</td>`)
                .join('')}</tr>`,
          )
          .join('')
      : `<tr><td style="border:1px solid #000;padding:4px 6px;text-align:center;" colspan="${headers.length}">暂无数据</td></tr>`;
    return `<table style="border-collapse:collapse;width:100%;">${thead}${tbody}</table>`;
  }

  /** 按合同物资清单派生两张子表 HTML（行号重新从 1 编号）；导出 Word 时兜底使用（需求 2.2） */
  async buildMaterialTables(contractId: string): Promise<{ codeTable: string; itemTable: string; materialTotal: number }> {
    const rows = await this.prisma.contractMaterial.findMany({
      where: { contractId },
      orderBy: [{ sortOrder: 'asc' }, { createdAt: 'asc' }],
      include: { materialBase: true },
    });
    const fmt = (v: any) => (v === null || v === undefined || v === '' ? '' : String(v));
    const fmtNum = (v: any) => (v === null || v === undefined ? '' : Number(v).toLocaleString('zh-CN', { maximumFractionDigits: 4 }));

    // 派生子表1：物料编码清单（来自物资基础库）
    const codeTable = this.buildTableHtml(
      ['序号', '物资名称', '规格型号', 'MDM编码', 'DSC编码'],
      rows.map((r: any, i: number) => [
        i + 1,
        r.materialBase?.name || '',
        r.materialBase?.spec || '',
        fmt(r.materialBase?.mdmCode),
        fmt(r.materialBase?.dscCode),
      ]),
    );

    // 派生子表2：合同清单（排除 MDM/DSC 编码与内部成本字段）
    const itemTable = this.buildTableHtml(
      ['序号', '物资名称', '规格型号', '计量单位', '暂定数量', '税前单价', '增值税(%)', '含税单价', '暂定含税合价', '备注'],
      rows.map((r: any, i: number) => [
        i + 1,
        r.materialBase?.name || '',
        r.materialBase?.spec || '',
        fmt(r.unit),
        fmtNum(r.qty),
        fmtNum(r.priceBeforeTax),
        fmtNum(r.taxRatePct),
        fmtNum(r.priceWithTax),
        fmtNum(r.totalWithTax),
        fmt(r.remark),
      ]),
    );

    // 暂定含税合价合计（用于「合同额大写」）
    const materialTotal = sumAmounts(rows, (r: any) => r.totalWithTax);

    return { codeTable, itemTable, materialTotal };
  }

  /**
   * 生成合同正文：变量替换。
   * 占位符语法**只支持双花括号** `{{变量名}}`（表格占位符 `{{物料编码清单}}` / `{{合同清单}}`）；
   * 单花括号与英文遗留 key 的支持已移除，见 `template-render.ts` 文件头。
   */
  async generate(params: { templateId: string; contractId: string; manual?: Record<string, any> }, projectId: string) {
    const template = await this.findLatestVersion(params.templateId);
    const contract = await this.prisma.contract.findUnique({
      where: { id: params.contractId },
      include: { supplier: true, project: true },
    });
    if (!contract) throw new NotFoundException('合同不存在');
    if (contract.projectId !== projectId) throw new BadRequestException('合同不属于当前项目');

    const typeMap = await this.dict.nameMap('contract_type');
    const payMap = await this.dict.nameMap('payment_method');
    /**
     * 供应商取值（业务口径 2026-10-15：合同正文导出取**签订时快照**）。
     * `supplier.name.sync.history`：`KEEP`（默认）= 快照优先、逐字段回退实时；
     * `SYNC` = 强制实时。参数此前只声明未实现（"产品在说谎"），这里补上。
     * 存量合同没有快照 → 全字段回退实时，行为与改造前一致。
     */
    const syncMode = await this.sysParam.get('supplier.name.sync.history', 'KEEP');
    const sup: any = mergeSupplierFields(
      syncMode,
      parseSupplierSnapshot((contract as any).supplierSnapshot),
      pickSupplierSnapshot((contract as any).supplier) as unknown as Record<string, string>,
    );
    const taxRatePct = num(contract.taxRatePct);

    // 模板变量中配置了默认值的，作为兜底值（系统值与手工填写值优先）
    const varDefaults: Record<string, any> = {};
    const declaredVarKeys = new Set<string>();
    (template.variables || []).forEach((v: any) => {
      if (v.varKey) declaredVarKeys.add(String(v.varKey));
      if (v.defaultValue !== null && v.defaultValue !== undefined && v.defaultValue !== '') {
        varDefaults[v.varKey] = v.defaultValue;
      }
    });

    /**
     * 手工填写值（`formData.manual`）只接受模板**已声明**的变量键（H1 审计）。
     * 此前 `...params.manual` 全量铺进 `values`：formData 里任何多余键（哪怕是攻击者自造的）
     * 都会成为可替换占位符的取值，且原样注入 HTML。现在未声明的键一律丢弃。
     */
    const manual = params.manual || {};
    const filteredManual: Record<string, any> = {};
    for (const [k, v] of Object.entries(manual)) {
      if (declaredVarKeys.has(k)) filteredManual[k] = v;
    }

    // 表格占位符先生成，并据合同清单「暂定含税合价」合计计算合同额大写
    const tables = await this.buildMaterialTables(params.contractId);
    const materialTotal = (tables as any).materialTotal || 0;
    const capitalBase = materialTotal > 0 ? materialTotal : num(contract.amount) ?? 0;

    const values: Record<string, any> = {
      ...varDefaults,
      合同编号: contract.code,
      合同名称: contract.name,
      合同类型: typeMap[contract.typeCode ?? '']?.name || contract.typeCode || '',
      合同子类型: (contract as any).subTypeCode || '',
      合同额: num(contract.amount) ?? 0,
      合同额大写: amountToChineseCapital(capitalBase),
      税率: taxRatePct !== null ? `${taxRatePct.toFixed(2)}%` : '',
      签订日期: fmtDate(contract.signDate) || '',
      合同约定付款方式: payMap[contract.paymentMethodCode ?? '']?.name || contract.paymentMethodCode || '',
      项目名称: (contract as any).project?.name || '',
      项目包保领导: (contract as any).project?.packageLeader || '',
      项目经理: (contract as any).project?.projectManager || '',
      物资产地: (contract as any).project?.materialOrigin || '',
      供应商名称: sup.name || '',
      公司地址: sup.address || '',
      银行名称: sup.bankName || '',
      银行账号: sup.bankAccount || '',
      法人姓名: sup.legalPerson || '',
      法人电话: sup.legalPhone || '',
      合同授权人姓名: sup.contractAuthPerson || '',
      合同授权人电话: sup.contractAuthPhone || '',
      合同授权人身份证号: sup.contractAuthIdNo || '',
      联系人姓名: sup.contactName || '',
      联系人电话: sup.contactPhone || '',
      联系人邮箱: sup.contactEmail || '',
      /**
       * 甲方名称 = **项目管理里的「承接单位」**（`Project.undertaker`，业务口径 2026-10-16）。
       *
       * 此前读的是 `(contract as any).partyAName || sup.partyAName`，而 `Contract` 与 `Supplier`
       * **都没有 `partyAName` 字段**（死引用），所以这个变量一直落到兜底常量。项目未填承接单位时
       * 仍回退兜底常量（历史合同里的默认甲方）。
       *
       * ⚠️ 承接单位是**项目主数据**，本变量因此随项目实时变化；与供应商字段不同，它**没有**签订时快照
       * （快照机制见 `modules/supplier/supplier-snapshot.ts`，对应"供应商改名/换银行不该改写历史合同"那条口径）。
       * 若业务也要求"甲方名称冻结在签订时"，需另立口径（改快照字段集或加列），不要顺手塞进 `supplierSnapshot`。
       */
      甲方名称: (contract as any).project?.undertaker || '中国建筑第八工程局有限公司',
      乙方名称: sup.name || '',
      当前日期: fmtDate(new Date()),
      ...filteredManual,
    };

    // 补充协议占位符：前端在 formData.supplement 中已解析好可直接注入的值（含表格 HTML 与各项汇总）
    const supp = this.parseSupplement(contract);

    // 占位符替换（纯函数，见 template-render.ts）：表格 → 变量 → 补充协议（同名键以先替换者为准）
    // H1/H2 审计：`renderTemplate` 本身按契约「原样插入不转义」，故**策略在此处施加**——
    //   · 变量值是纯文本 → 统一 HTML 转义（值里出现 <w:t>/<table> 也不会破坏文档结构）；
    //   · 表格 HTML 与补充协议表是富文本 → 走白名单净化（保留 table/tr/td 等排版，剥离脚本/事件/外联）。
    //   这样既堵住注入，又保住「模板变量可以是富文本/表格」的正常用法。
    const safeValues: Record<string, string> = {};
    for (const [k, v] of Object.entries(values)) safeValues[k] = escapeHtmlText(v);
    const safeSupplement: Record<string, string> = {};
    for (const [k, v] of Object.entries(supp)) safeSupplement[k] = sanitizeRichHtml(v);
    const html = renderTemplate({
      html: template.content || '',
      tables: {
        物料编码清单: sanitizeRichHtml(tables.codeTable),
        合同清单: sanitizeRichHtml(tables.itemTable),
      },
      values: safeValues,
      supplement: safeSupplement,
    });

    const pending = pendingPlaceholders(html);
    if (pending.length) {
      // 模板里存在取值表未覆盖的占位符：不阻断生成，但留下线索便于维护者补变量
      this.logger.warn(`[template] 模板「${template.name}」生成后仍有未替换占位符：${pending.join('、')}`);
    }
    Object.assign(values, supp);

    return { html, values, tables, templateName: template.name, variables: template.variables, pageSetup: (template as any).pageSetup || null, fileUrl: (template as any).fileUrl || null, fileName: (template as any).fileName || null };
  }

  /** 读取合同 formData.supplement 中由前端解析好的补充协议占位符值（已含表格 HTML 与各项汇总） */
  private parseSupplement(contract: any): Record<string, any> {
    try {
      const data = JSON.parse(contract?.formData || '{}');
      const sup = data?.supplement;
      if (!sup || typeof sup !== 'object') return {};
      // 仅注入已知补充协议占位符键，避免无关字段泄漏到正文
      const keys = [
        '补充协议编号', '补充协议类型', '原合同编号', '原合同名称', '补充协议表',
        '原合同金额总价大写', '新增合同金额总价大写', '数量汇总', '累计补充协议占比', '其他补充协议内容',
      ];
      const out: Record<string, any> = {};
      keys.forEach((k) => {
        if (sup[k] !== undefined) out[k] = sup[k];
      });
      return out;
    } catch {
      return {};
    }
  }

  // ---------------- 合同条款（需求 2.2/2.3：原条款库统一命名，固定四种类型） ----------------
  async clauses(query: any = {}) {
    const where: any = {};
    if (query.keyword) where.title = { contains: query.keyword };
    if (query.categoryCode) where.categoryCode = query.categoryCode;
    if (query.type) where.type = query.type;
    // @no-limit: 条款库总量级（百级），且需按排序整体返回
    return this.prisma.clause.findMany({
      where,
      orderBy: [{ sortOrder: 'asc' }, { createdAt: 'desc' }],
    });
  }

  /** 条款类型固定枚举（供前端下拉使用） */
  clauseTypes() {
    return CLAUSE_TYPES;
  }

  async createClause(data: any, user: any) {
    return this.prisma.clause.create({ data: { ...pickFields(data, CLAUSE_FIELDS, { label: '条款' }), createdBy: user?.userId } });
  }

  async updateClause(id: string, data: any) {
    return this.prisma.clause.update({ where: { id }, data: pickFields(data, CLAUSE_FIELDS, { label: '条款' }) });
  }

  async removeClause(id: string) {
    await this.prisma.clause.delete({ where: { id } });
    return true;
  }
}
