import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { dictResolver, dictCodeOf, strictRowParsers } from '../src/common/services/import-row-kit.ts';

/**
 * 共享导入工具 kit 的并发/生命周期锁（2026-12 审计）。
 *
 * 治两件事：
 * ① 缓存击穿——同一 typeCode 的并发 resolve 曾各自 fetchOptions 一次（导入 5000 行会放大成
 *    成百上千次冗余查询）。现缓存 Promise，命中同一 Promise，只请求一次。
 * ② 生命周期——可传 ttlMs；过期后重新拉取，避免单例长期持有返回陈旧字典；失败不永久缓存。
 */
describe('dictResolver 并发去重与 TTL', () => {
  it('并发解析同一字典只发起一次 fetch（缓存击穿已修）', async () => {
    let calls = 0;
    const r = dictResolver(async (t) => {
      calls++;
      await new Promise((res) => setTimeout(res, 5));
      return [{ itemName: t + '-名称', itemCode: t + '-码' }];
    });
    // 同 typeCode 并发 10 次
    const results = await Promise.all(
      Array.from({ length: 10 }, () => r.resolve('UNIT', 'UNIT-名称', '单位')),
    );
    assert.equal(calls, 1, `并发同类字典应只请求 1 次，实际 ${calls} 次`);
    assert.deepEqual(results, Array(10).fill('UNIT-名称'));
  });

  it('不同字典类型各自请求一次', async () => {
    let calls = 0;
    const r = dictResolver(async (t) => {
      calls++;
      return [{ itemName: t }];
    });
    await Promise.all([r.resolve('A', 'A', 'a'), r.resolve('B', 'B', 'b'), r.resolve('A', 'A', 'a')]);
    assert.equal(calls, 2, `两个不同类型应请求 2 次（A 去重），实际 ${calls}`);
  });

  it('失败不永久缓存：rejected 后再次调用会重试', async () => {
    let calls = 0;
    const r = dictResolver(async () => {
      calls++;
      if (calls === 1) throw new Error('boom');
      return [{ itemName: 'n', itemCode: 'c' }];
    });
    await assert.rejects(() => r.resolve('T', 'n', '名称'), /boom/);
    const v = await r.resolve('T', 'n', '名称'); // 应重试成功
    assert.equal(v, 'n');
    assert.equal(calls, 2);
  });

  it('ttlMs 过期后重新拉取', async () => {
    let calls = 0;
    const r = dictResolver(
      async () => {
        calls++;
        return [{ itemName: 'n' + calls, itemCode: 'c' }];
      },
      {},
      { ttlMs: 10 },
    );
    assert.equal(await r.resolve('T', 'n1', '名'), 'n1');
    await new Promise((res) => setTimeout(res, 20));
    // 过期后应重新 fetch（calls=2），命中新值 n2
    const list = await r.resolve('T', 'n2', '名');
    assert.equal(list, 'n2');
    assert.equal(calls, 2);
  });

  it('clear() 后重新拉取', async () => {
    let calls = 0;
    const r = dictResolver(async () => {
      calls++;
      return [{ itemName: 'n' }];
    });
    await r.resolve('T', 'n', '名');
    r.clear();
    await r.resolve('T', 'n', '名');
    assert.equal(calls, 2);
  });
});

/**
 * 字典编码助手收敛（源码减少臃肿 · db-dup）。
 *
 * 曾分散在 asset / payment / project 的宽松 codeOf 与 daily-report / invoice 的严格 codeOf：
 * 前者不 trim、不报错（命中 itemName 或 itemCode → itemCode，未命中 null），后者 trim 后严格
 * 匹配、非空未命中抛带列名的错。收敛后两套口径都要与原来逐字一致。
 */
describe('dictCodeOf 宽松版：不 trim、未命中返回 null', () => {
  const items = [
    { itemName: '银行转账', itemCode: 'BANK' },
    { itemName: '现金', itemCode: 'CASH' },
    { itemName: '空码', itemCode: '' },
  ];

  it('按 itemName / itemCode 命中返回 itemCode', () => {
    assert.equal(dictCodeOf(items, '银行转账'), 'BANK');
    assert.equal(dictCodeOf(items, 'BANK'), 'BANK');
  });

  it('未命中 / 空值返回 null（不抛错）', () => {
    assert.equal(dictCodeOf(items, '不存在'), null);
    assert.equal(dictCodeOf(items, ''), null);
    assert.equal(dictCodeOf(items, null), null);
    assert.equal(dictCodeOf(items, undefined), null);
  });

  it('不 trim：前后带空格的不会被当成命中', () => {
    assert.equal(dictCodeOf(items, ' 银行转账 '), null);
  });
});

describe('strictRowParsers 严格版：trim 后匹配，未命中抛错', () => {
  const items = [{ itemName: '增值税专用发票', itemCode: 'VAT_SPECIAL' }];
  const make = () => strictRowParsers((message, field) => Object.assign(new Error(message), { field }));

  it('命中返回 itemCode', () => {
    const { codeOf } = make();
    assert.equal(codeOf(items, '增值税专用发票', '发票类型'), 'VAT_SPECIAL');
    assert.equal(codeOf(items, ' VAT_SPECIAL ', '发票类型'), 'VAT_SPECIAL');
  });

  it('空值返回 null（不抛错）', () => {
    const { codeOf } = make();
    assert.equal(codeOf(items, '', '发票类型'), null);
    assert.equal(codeOf(items, null, '发票类型'), null);
  });

  it('非空但字典里查不到 → 抛带列名的错', () => {
    const { codeOf } = make();
    assert.throws(() => codeOf(items, '不存在的类型', '发票类型'), /「发票类型」/);
  });

  it('dateOf 合法返回 Date、非法抛错', () => {
    const { dateOf } = make();
    const d = dateOf('2026-09-01', '开票日期');
    assert.ok(d instanceof Date && d.getFullYear() === 2026);
    assert.throws(() => dateOf('2026-02-30', '开票日期'), /开票日期/);
  });
});
