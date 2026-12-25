import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { buildArchiveMap, extKeyOfName, ARCHIVE_MAP_PLACEHOLDER } from '../src/domain/archive-map.ts';

/**
 * 项目文件地图（导图）· 纯函数锁：zipPath 列表 → 树（项目根 → 分类 → 合同文件夹 → 子目录 → 文件），
 * 每个目录带 fileCount / extCounts 汇总；占位文件不进树。
 */
const ROOT = '城东污水处理厂项目';
const zip = (p: string) => ({ zipPath: `${ROOT}/${p}` });

describe('文件地图：buildArchiveMap', () => {
  it('空列表 → 只有 root（fileCount 0）', () => {
    const t = buildArchiveMap([], ROOT);
    assert.equal(t.kind, 'root');
    assert.equal(t.name, ROOT);
    assert.equal(t.fileCount, 0);
    assert.deepEqual(t.children, []);
  });

  it('按合同归档结构：5.物资结算 → <合同文件夹> → 收领单 / 月度结算单 / 总结算书 → 文件', () => {
    const t = buildArchiveMap(
      [
        zip('5.物资结算/HT-2026-005-水泥采购合同/收领单/宏远建材-水泥-P1-2026年1月-收领单.pdf'),
        zip('5.物资结算/HT-2026-005-水泥采购合同/月度结算单/2026年1月/结算单.xlsx'),
        zip('5.物资结算/HT-2026-005-水泥采购合同/总结算书/总结算书.xlsx'),
        zip('5.物资结算/HT-2026-005-水泥采购合同/未关联合同/收领单/x.pdf'),
      ],
      ROOT,
    );
    const settle = t.children!.find((c) => c.name === '5.物资结算')!;
    assert.ok(settle);
    const contracts = settle.children!.filter((c) => c.kind === 'dir').map((c) => c.name);
    assert.ok(contracts.includes('HT-2026-005-水泥采购合同'));
    const cf = settle.children!.find((c) => c.name === 'HT-2026-005-水泥采购合同')!;
    assert.equal(cf.fileCount, 4);
    assert.deepEqual(Object.keys(cf.extCounts!).sort(), ['pdf', 'xlsx']);
    const sub = cf.children!.map((c) => c.name);
    assert.ok(sub.includes('收领单') && sub.includes('月度结算单') && sub.includes('总结算书'));
  });

  it('同层：目录在前（按名，中文数字感知），文件在后（按名）', () => {
    const t = buildArchiveMap([zip('2.结算台账/结算台账.xlsx'), zip('2.结算台账/a/1.xlsx'), zip('2.结算台账/b.xlsx')], ROOT);
    const cat = t.children![0];
    const kinds = cat.children!.map((c) => c.kind);
    assert.equal(kinds[0], 'dir');
    assert.ok(kinds.indexOf('dir') < kinds.indexOf('file'));
    // 数字感知排序：1 < 2 < 10 不按字典序（目录在前、文件在后）
    const t2 = buildArchiveMap([zip('10.还款协议/还款协议.xlsx'), zip('2.结算台账/x.xlsx'), zip('1.合同台账及扫描件/合同台账.xlsx'), zip('z.xlsx')], ROOT);
    assert.deepEqual(t2.children!.map((c) => c.name), ['1.合同台账及扫描件', '2.结算台账', '10.还款协议', 'z.xlsx']);
  });

  it('占位 _说明.txt 不进树；fileCount 汇总子孙；extCounts 汇总', () => {
    const t = buildArchiveMap(
      [zip('1.合同台账及扫描件/HT-001-合同/签章合同.pdf'), zip('1.合同台账及扫描件/HT-001-合同/_说明.txt'), zip('1.合同台账及扫描件/合同台账.xlsx')],
      ROOT,
    );
    assert.equal(t.fileCount, 2);
    assert.deepEqual(t.extCounts, { pdf: 1, xlsx: 1 });
    const cat = t.children![0];
    assert.ok(!cat.children!.some((c) => c.name === ARCHIVE_MAP_PLACEHOLDER));
  });

  it('空合同文件夹：只有 _说明.txt 占位 → 目录出现、fileCount 0、不算文件', () => {
    const t = buildArchiveMap(
      [zip('1.合同台账及扫描件/合同台账.xlsx'), zip('1.合同台账及扫描件/HT-001-合同/_说明.txt')],
      ROOT,
    );
    const cat = t.children!.find((c) => c.name === '1.合同台账及扫描件')!;
    const cf = cat.children!.find((c) => c.name === 'HT-001-合同');
    assert.ok(cf, '空合同文件夹仍要出现（合同台账 ↔ 文件夹一一对应）');
    assert.equal(cf!.kind, 'dir');
    assert.equal(cf!.fileCount, 0);
    assert.equal(t.fileCount, 1);
  });

  it('extKeyOfName：小写、无扩展名归 other', () => {
    assert.equal(extKeyOfName('a.PDF'), 'pdf');
    assert.equal(extKeyOfName('noext'), 'other');
    assert.equal(extKeyOfName('a.'), 'other');
  });

  it('file 节点带 zipPath 与 ext；storageKey 有则带，否则 generated', () => {
    const t = buildArchiveMap([{ zipPath: `${ROOT}/2.结算台账/结算台账.xlsx` }], ROOT);
    const f = t.children![0].children![0];
    assert.equal(f.kind, 'file');
    assert.equal(f.zipPath, `${ROOT}/2.结算台账/结算台账.xlsx`);
    assert.equal(f.ext, 'xlsx');
    assert.equal(f.generated, true);
    const t2 = buildArchiveMap([{ zipPath: `${ROOT}/2.结算台账/scan.pdf`, storageKey: 'p/x/1.pdf' }], ROOT);
    assert.equal(t2.children![0].children![0].storageKey, 'p/x/1.pdf');
  });
});
