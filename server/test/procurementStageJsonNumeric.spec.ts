import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import {
  numOf,
  intOf,
  parseJsonArray,
} from '../src/modules/procurement/procurement-task-shared';

/**
 * 采购阶段表单「半结构化 JSON 列」（priceCompareRows / costRows / inquiryRows /
 * purchaseItems 等）数值通路确认单测（P3-19，确认性测试，不改业务代码）。
 *
 * 背景：这些列是 jsonb，写入口全部经 numOf/intOf 归一；读出口只经 parseJsonArray
 * 反序列化供页面展示/参考，不喂台账/利润。本 spec 锁住这条链的两个边界，防止有人把
 * 「Number(x) || 0」这类不挡 Infinity 的写法塞回来，或误以为 dirty 值能绕过写侧校验。
 *
 * 关键事实（root defect class）：Number('1e999') = Infinity、Number('abc') = NaN，
 * 而 `Infinity || 0 === Infinity`（|| 不挡 Infinity），所以「Number(x)‖0」绝不用于这里。
 *
 * 注意：`server/tsconfig.json` 的 include 只有 `src/**` 与 `prisma/**`，`test/` **不在**
 * `tsc --noEmit` 门禁内；本 spec 的严格类型校验由 ts-node 运行时逐文件承担，不随 build。
 */
describe('采购阶段表单 JSON 列数值通路（写归一 + 读反序列化）', () => {
  const price = numOf('表格中的价格/占比', { min: 0 });
  const qty = intOf('表格中的数量/金额', { min: 0 });

  describe('numOf：价格/占比写入口，非法值一律 400，绝不落 Infinity/NaN 进 jsonb', () => {
    it('空值归一为 null（未填 ≠ 0）', () => {
      assert.equal(price(''), null);
      assert.equal(price(null), null);
      assert.equal(price(undefined), null);
    });

    it('合法数字原样保留', () => {
      assert.equal(price('1234.5'), 1234.5);
      assert.equal(price(0), 0);
      assert.equal(price(88.8), 88.8);
    });

    it('Infinity / -Infinity / 1e999 溢出 → 抛 400（不被 ||0 吞成 Infinity）', () => {
      assert.throws(() => price(Infinity), /必须为数字/);
      assert.throws(() => price(-Infinity), /必须为数字/);
      assert.throws(() => price('1e999'), /必须为数字/); // Number('1e999') === Infinity
      assert.throws(() => price('Infinity'), /必须为数字/);
    });

    it('NaN / 非数字串 → 抛 400', () => {
      assert.throws(() => price(Number.NaN), /必须为数字/);
      assert.throws(() => price('abc'), /必须为数字/);
    });

    it('负数 → 抛 400（min:0）', () => {
      assert.throws(() => price(-1), /不能为负数/);
    });
  });

  describe('intOf：数量/整数写入口，非整数或非法值 → 400，避免静默截断', () => {
    it('空值归一为 null', () => {
      assert.equal(qty(''), null);
      assert.equal(qty(null), null);
    });

    it('整数原样保留', () => {
      assert.equal(qty('12'), 12);
      assert.equal(qty(0), 0);
    });

    it('小数 / Infinity / NaN / 非数字串 → 抛 400（不静默 Math.trunc）', () => {
      assert.throws(() => qty(1.5), /必须为整数/);
      assert.throws(() => qty(Infinity), /必须为整数/);
      assert.throws(() => qty(Number.NaN), /必须为整数/);
      assert.throws(() => qty('abc'), /必须为整数/);
    });
  });

  describe('parseJsonArray：读出口反序列化，dirty/畸形存量为只读展示，不抛错、不返半截', () => {
    it('null/undefined → 空数组', () => {
      assert.deepEqual(parseJsonArray(null), []);
      assert.deepEqual(parseJsonArray(undefined), []);
    });

    it('已是数组（jsonb 正常返回）原样返回', () => {
      const rows = [{ amount: 1, note: 'x' }];
      assert.deepEqual(parseJsonArray(rows), rows);
    });

    it('非字符串/非数组入参 → 空数组（防御历史脏写或误传数字）', () => {
      assert.deepEqual(parseJsonArray(5), []);
      assert.deepEqual(parseJsonArray(true), []);
      assert.deepEqual(parseJsonArray({ a: 1 }), []);
    });

    it('JSON 字符串（历史存法）正确解析', () => {
      assert.deepEqual(parseJsonArray('[{"amount":2}]'), [{ amount: 2 }]);
    });

    it('空串 / 纯空白串 → 空数组（JSON.parse 抛错被 catch 兜成空表）', () => {
      assert.deepEqual(parseJsonArray(''), []);
      assert.deepEqual(parseJsonArray('   '), []);
    });

    it('JSON 数组内是「基本类型」时原样返回该元素（只认"是不是数组"，不强制对象数组）', () => {
      // 锁住语义边界：parseJsonArray 只判断顶层是否为数组，不对元素类型做约束。
      // 这点易被误读成"非对象数组一律清空"，故显式断言。
      assert.deepEqual(parseJsonArray('[1,2]'), [1, 2]);
      assert.deepEqual(parseJsonArray('["a"]'), ['a']);
      assert.deepEqual(parseJsonArray('[[1]]'), [[1]]);
    });

    it('畸形 JSON 串 / 非数组 JSON（对象/裸值）→ 空数组（不抛，页面拿到空表而非 500）', () => {
      assert.deepEqual(parseJsonArray('{bad json'), []);
      assert.deepEqual(parseJsonArray('{"a":1}'), []); // 对象不是数组
      assert.deepEqual(parseJsonArray('null'), []); // JSON null → 非数组
      assert.deepEqual(parseJsonArray('not json'), []);
    });

    it('JSON 内的 NaN/Infinity 只是显示层脏值，parse 不为其复算（原样呈现，不进台账）', () => {
      const parsed = parseJsonArray<any>('[{"execPrice":"Infinity"},{"execPrice":"abc"}]');
      assert.equal(parsed.length, 2);
      // 原样字符串，未做任何 Number() 复算；下游仅渲染
      assert.equal(parsed[0].execPrice, 'Infinity');
      assert.equal(parsed[1].execPrice, 'abc');
    });
  });
});
