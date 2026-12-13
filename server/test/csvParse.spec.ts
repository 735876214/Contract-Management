import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { parseCsv } from '../src/common/utils/csv-parse.ts';
import { ExcelService } from '../src/common/services/excel.service.ts';
import { StyledExcelService } from '../src/common/services/styled-excel.service.ts';
import { snapshotRowValues } from '../src/common/services/import-runner.service.ts';

/**
 * CSV 导入解析（第 23 轮优化）。
 *
 * 背景：导出侧早有 CSV 出口，「导出 → 改 → 导回」是高频链路，但导入侧只认 xlsx。
 * 这里锁三件事：
 * 1. `parseCsv()` 正确处理 RFC4180 —— 引号内逗号/换行、`""` 转义、CRLF、BOM、空行；
 * 2. `ExcelService.parse()` 对 CSV 按扩展名/内容自动分派（喂 CSV 不再被 ExcelJS 当 zip 报错）；
 * 3. CSV 表头行探测与 xlsx 同口径（导出件 logo 头占 1~2 行时能找到第 3 行表头）。
 */

describe('parseCsv：RFC 4180 口径', () => {
  it('基本行列切分', () => {
    assert.deepEqual(parseCsv('a,b,c\r\n1,2,3'), [
      ['a', 'b', 'c'],
      ['1', '2', '3'],
    ]);
  });

  it('引号字段内的逗号不被当分隔符', () => {
    assert.deepEqual(parseCsv('名称,备注\r\n"甲,乙",正常'), [
      ['名称', '备注'],
      ['甲,乙', '正常'],
    ]);
  });

  it('引号字段内的换行不算行结束', () => {
    assert.deepEqual(parseCsv('a,b\r\n"第一行\n第二行",x'), [
      ['a', 'b'],
      ['第一行\n第二行', 'x'],
    ]);
  });

  it('"" 表示一个字面双引号（在合法引用字段内）', () => {
    assert.deepEqual(parseCsv('"他说""行"""'), [['他说"行"']]);
  });

  it('BOM 被剥掉：第一列表头不带不可见字符', () => {
    const rows = parseCsv('\uFEFF字典项编码,字典项名称\r\nA01,甲');
    assert.equal(rows[0][0], '字典项编码');
    assert.equal(rows[0][0].charCodeAt(0), 0x5b57); // 「字」，不是 BOM
  });

  it('兼容 \\n 与 \\r 两种换行', () => {
    assert.deepEqual(parseCsv('a\nb'), [['a'], ['b']]);
    assert.deepEqual(parseCsv('a\rb'), [['a'], ['b']]);
  });

  it('忽略末尾空行与纯空行', () => {
    assert.deepEqual(parseCsv('a,b\r\n\r\n1,2\r\n\r\n'), [
      ['a', 'b'],
      ['1', '2'],
    ]);
  });

  it('空字段保留（行内空列不丢位）', () => {
    assert.deepEqual(parseCsv('a,,c'), [['a', '', 'c']]);
  });
});

describe('ExcelService.parse：CSV 分派', () => {
  const service = new ExcelService(new StyledExcelService());

  it('按文件名 .csv 走 CSV 解析（不被 ExcelJS 当 zip 报错）', async () => {
    const buf = Buffer.from('字典项编码,字典项名称\r\nA01,甲\r\nA02,乙', 'utf8');
    const list = await service.parse(buf, [], 1, 'dict.csv');
    assert.deepEqual(list, [
      { 字典项编码: 'A01', 字典项名称: '甲' },
      { 字典项编码: 'A02', 字典项名称: '乙' },
    ]);
  });

  it('无文件名时按内容识别 CSV（纯文本非 PK 头）', async () => {
    const buf = Buffer.from('名称,数量\n甲,1', 'utf8');
    const list = await service.parse(buf);
    assert.deepEqual(list, [{ 名称: '甲', 数量: '1' }]);
  });

  it('CSV 必填列 * 前缀被去掉（与 xlsx 口径一致）', async () => {
    const buf = Buffer.from('*资产名称,*来源\n电脑,采购', 'utf8');
    const list = await service.parse(buf, [], 1, 'asset.csv');
    assert.deepEqual(list, [{ 资产名称: '电脑', 来源: '采购' }]);
  });

  it('CSV 表头不在第 1 行时自动探测（导出件 logo 头占 1~2 行）', async () => {
    const buf = Buffer.from('某公司物资台账,,\n2026-01-01,,\n物资名称,规格型号,数量\n甲,A,1', 'utf8');
    const list = await service.parse(buf, [], 1, 'x.csv');
    assert.deepEqual(list, [{ 物资名称: '甲', 规格型号: 'A', 数量: '1' }]);
  });

  it('CSV 的示例行（第 2 行）可被 skipRowNumbers 跳过', async () => {
    const buf = Buffer.from('名称,数量\n示例,0\n甲,1', 'utf8');
    const list = await service.parse(buf, [2], 1, 't.csv');
    assert.deepEqual(list, [{ 名称: '甲', 数量: '1' }]);
  });
});

describe('错误报告：原始行值快照（第 23 轮优化）', () => {
  it('非对象行返回 undefined', () => {
    assert.equal(snapshotRowValues(null), undefined);
    assert.equal(snapshotRowValues('x'), undefined);
  });

  it('换行制表符压成空格、超长截断到 200 字', () => {
    const snap = snapshotRowValues({ 备注: 'a\r\nb\tc', 长: 'x'.repeat(300) })!;
    assert.equal(snap['备注'], 'a b c');
    assert.equal((snap['长'] as string).length, 201); // 200 + 省略号
    assert.ok((snap['长'] as string).endsWith('…'));
  });

  it('对象值转 JSON 串、空值归一为空串', () => {
    const snap = snapshotRowValues({ 明细: { a: 1 }, 空: null })!;
    assert.equal(snap['明细'], '{"a":1}');
    assert.equal(snap['空'], '');
  });
});
