// @domains: project supplier other-project template
import { after, before, describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { bootIntApp, makeProject, readWebTypeKeys, uniq, type IntContext } from './helpers';
import { ProjectService } from '../src/modules/project';
import { SupplierService } from '../src/modules/supplier';
import { OtherProjectService } from '../src/modules/other-project';
import { TemplateService } from '../src/modules/template';

/**
 * 集成测试 · **主数据 / 模板域接口契约**（响应行字段集）：
 * 锁住 `web/src/api/types/` 里 project / supplier / other-project / contract-template 的 `*_ROW_KEYS`。
 *
 * 这批域的 `web/src/api/business.ts` 原先一律 `http.get<any, any>`（71 处），
 * 2026-11 把它们逐端点类型化后，用本 spec 在后端真库上做「双向字段集」断言：
 * 后端多返 / 少返都会红——字段改名或漏映射会被立刻发现，而不是页面静默空白。
 */
describe('集成 · 主数据/模板域接口契约（响应行字段集）', () => {
  let ctx: IntContext;

  before(async () => {
    ctx = await bootIntApp();
  });
  after(async () => {
    await ctx.app.close();
  });

  function assertRowKeys(actualRow: Record<string, unknown>, declaredKeys: string[], label: string) {
    const actual = Object.keys(actualRow).sort();
    const undeclared = actual.filter((k) => !declaredKeys.includes(k));
    assert.deepEqual(undeclared, [], `${label}：后端多返回了未声明的字段（同步 web/src/api/types/）：\n  ${undeclared.join('\n  ')}`);
    const missing = declaredKeys.filter((k) => !actual.includes(k));
    assert.deepEqual(missing, [], `${label}：类型声明为必填但后端没返回：\n  ${missing.join('\n  ')}`);
  }

  it('前置：能从各类型文件抽出契约清单（防空转）', () => {
    assert.ok(readWebTypeKeys('web/src/api/types/project.ts', 'PROJECT_ROW_KEYS').length >= 20);
    assert.ok(readWebTypeKeys('web/src/api/types/supplier.ts', 'SUPPLIER_ROW_KEYS').length >= 20);
    assert.ok(readWebTypeKeys('web/src/api/types/other-project.ts', 'OTHER_PROJECT_ROW_KEYS').length >= 8);
    assert.ok(readWebTypeKeys('web/src/api/types/contract-template.ts', 'CONTRACT_TEMPLATE_ROW_KEYS').length >= 15);
    assert.ok(readWebTypeKeys('web/src/api/types/contract-template.ts', 'CLAUSE_ROW_KEYS').length >= 10);
  });

  it('项目行字段集与声明一致（列表含 members，金额是 Decimal string）', async () => {
    await makeProject(ctx.prisma, 'shape-project');
    const svc = ctx.get<ProjectService>(ProjectService);
    const res: any = await svc.findAll({ page: 1, pageSize: 10 }, { isSuperAdmin: true });
    assert.ok(res.list.length >= 1);
    const row = res.list.find((r: any) => r.code.startsWith('INT-SHAPE-PROJECT')) ?? res.list[0];
    const declared = readWebTypeKeys('web/src/api/types/project.ts', 'PROJECT_ROW_KEYS');
    assertRowKeys(row, declared, '项目行');
    if (row.selfContractAmount !== null) {
      const asJson = JSON.parse(JSON.stringify(row));
      assert.equal(typeof asJson.selfContractAmount, 'string', '项目自施合同额经 JSON 后应是 string（Prisma Decimal 原样）');
    }
  });

  it('供应商行字段集与声明一致（列表项含 contractCount）', async () => {
    const project = await makeProject(ctx.prisma, 'shape-supplier');
    await ctx.prisma.supplier.create({ data: { name: `集成测试供应商 ${uniq('shape-sup')}`, projectId: project.id } as any });
    const svc = ctx.get<SupplierService>(SupplierService);
    // 默认 supplier.share.scope=GLOBAL：列表不含项目过滤，行 projectId 为 null
    const res: any = await svc.findAll({ page: 1, pageSize: 50 }, project.id);
    assert.ok(res.list.length >= 1);
    const declared = readWebTypeKeys('web/src/api/types/supplier.ts', 'SUPPLIER_ROW_KEYS');
    assertRowKeys(res.list[0], declared, '供应商行');
  });

  it('其他项目行字段集与声明一致', async () => {
    const project = await makeProject(ctx.prisma, 'shape-other-project');
    await ctx.prisma.otherProject.create({ data: { name: `集成其他项目 ${uniq('shape-op')}` } as any });
    const svc = ctx.get<OtherProjectService>(OtherProjectService);
    const res: any = await svc.findAll({ page: 1, pageSize: 50 }, project.id);
    assert.ok(res.list.length >= 1);
    const declared = readWebTypeKeys('web/src/api/types/other-project.ts', 'OTHER_PROJECT_ROW_KEYS');
    assertRowKeys(res.list[0], declared, '其他项目行');
  });

  it('合同模板行字段集与声明一致（列表 include.variables）', async () => {
    await ctx.prisma.contractTemplate.create({
      data: { name: `集成模板 ${uniq('shape-tpl')}`, status: 1, version: 1 } as any,
    });
    const svc = ctx.get<TemplateService>(TemplateService);
    const res: any = await svc.findAll({ page: 1, pageSize: 50, includeHistory: 'true' });
    assert.ok(res.list.length >= 1);
    const declared = readWebTypeKeys('web/src/api/types/contract-template.ts', 'CONTRACT_TEMPLATE_ROW_KEYS');
    assertRowKeys(res.list[0], declared, '合同模板行');
  });

  it('合同条款行字段集与声明一致', async () => {
    await ctx.prisma.clause.create({
      data: { title: `集成条款 ${uniq('shape-clause')}`, content: '正文', sortOrder: 0, status: 1 } as any,
    });
    const svc = ctx.get<TemplateService>(TemplateService);
    const res: any = await svc.clauses({});
    assert.ok(res.length >= 1);
    const declared = readWebTypeKeys('web/src/api/types/contract-template.ts', 'CLAUSE_ROW_KEYS');
    assertRowKeys(res[0], declared, '条款行');
  });
});
