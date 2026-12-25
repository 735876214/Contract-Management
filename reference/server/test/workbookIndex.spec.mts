import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { WORKBOOK_INDEX_SHEET, buildWorkbookIndex } from '../src/common/utils/workbook-index.ts';

/**
 * 多 sheet 工作簿「目录 / 索引」页模型（第 23 轮优化，纯函数锁）。
 *
 * 背景：劳务三表、盈亏三表这类多 sheet 导出，用户打开只看到第一张表，难以知道「文件里有哪些表」。
 * 统一在开头放一张「目录」页。这里锁模型口径，真正的 xlsx 写出在 workbook-index-render。
 */
describe('工作簿目录页：模型口径', () => {
  it('目录页固定名 = 目录', () => {
    assert.equal(WORKBOOK_INDEX_SHEET, '目录');
  });

  it('meta 过滤空值（未填的期间不产生空行）、保留标签与值的顺序', () => {
    const m = buildWorkbookIndex({
      title: '某表目录',
      meta: [
        { label: '项目', value: '滨江项目' },
        { label: '期间', value: '' },
        { label: '备注', value: null },
        { label: '劳务队', value: '甲队' },
      ],
      entries: [],
    });
    assert.deepEqual(m.meta, [
      { label: '项目', value: '滨江项目' },
      { label: '劳务队', value: '甲队' },
    ]);
  });

  it('entries 过滤无 name 的项；rowCount 原样保留', () => {
    const m = buildWorkbookIndex({
      title: 'T',
      entries: [
        { name: '封面', desc: '单据封面' },
        { name: '', desc: '无效' },
        { name: '明细表', desc: '逐行明细', rowCount: 42 },
      ],
    });
    assert.equal(m.entries.length, 2);
    assert.equal(m.entries[0].name, '封面');
    assert.equal(m.entries[1].rowCount, 42);
  });

  it('title 为空回退「目录」；footer 为空串归一为 undefined', () => {
    const m = buildWorkbookIndex({ title: '  ', entries: [], footer: '   ' });
    assert.equal(m.title, '目录');
    assert.equal(m.footer, undefined);
  });

  it('meta/entries 缺省不报错（空数组）', () => {
    const m = buildWorkbookIndex({ title: 'T', entries: [] });
    assert.deepEqual(m.meta, []);
    assert.deepEqual(m.entries, []);
  });
});
