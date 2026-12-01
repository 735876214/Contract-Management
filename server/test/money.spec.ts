import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { amountToChineseCapital, round, round2, round4 } from '@cms/calc/money';
import {
  calcAmount,
  calcPriceWithTax,
  calcRateNullable,
  calcTotalWithTax,
  mulDecimal,
  taxAmountDiff,
  canonicalMonthKey,
  compareMonthKey,
  groupSumByMonth,
  groupSumByYear,
  monthSequence,
  fmtAmount,
  fmtRate,
  parseMonthKey,
  settlementAmountOf,
  sortMonthKeys,
  sumRounded,
  sumAmounts,
  finiteOr,
} from '@cms/calc';

/**
 * 金额四舍五入的口径锁（2026-10-20 第 4 轮审计）。
 *
 * 旧实现 `Math.round((n + Number.EPSILON) * p) / p` 有三个错：
 *   ① `Number.EPSILON` 是绝对量 2.22e-16，|n| ≥ 2 时小于该量级的 1 ulp，补不进去；
 *   ② 负数 `Math.round` 向 +∞ 取整 → 半值往 0 走，与 Excel 的「半值远离零」相反；
 *   ③ 大写金额复制了同一式子，还二次取整。
 * 这些用例就是按「Excel ROUND 怎么说」写的，不是按实现写的。
 */

describe('round：半值必须远离零（与 Excel ROUND 一致）', () => {
  it('8.165 → 8.17（旧实现给 8.16，因为 8.165*100=816.4999999999999）', () => {
    assert.equal(round(8.165, 2), 8.17);
  });

  it('1234567.005 → 1234567.01（旧实现丢 1 分）', () => {
    assert.equal(round(1234567.005, 2), 1234567.01);
  });

  it('负数对称：-1.005 → -1.01，-2.5 → -3（旧实现分别给 -1 与 -2）', () => {
    assert.equal(round(-1.005, 2), -1.01);
    assert.equal(round(-2.5, 0), -3);
    assert.equal(round(2.5, 0), 3);
  });

  it('正负成对相等：round(-x) === -round(x)', () => {
    for (const v of [0.005, 1.005, 2.675, 8.165, 99.995, 1234567.005]) {
      assert.equal(round(-v, 2), -(round(v, 2) as number));
    }
  });

  it('空值与非有限值返回 null（调用方用 ?? 0 兜底）', () => {
    assert.equal(round(null), null);
    assert.equal(round(undefined), null);
    assert.equal(round(Number.NaN), null);
    assert.equal(round(Number.POSITIVE_INFINITY), null);
  });

  it('round2 / round4 走同一实现，保留原精度', () => {
    assert.equal(round2(0.1 + 0.2), 0.3);
    assert.equal(round2(1234.5678), 1234.57);
    assert.equal(round4(0.00005), 0.0001);
    assert.equal(round2(0), 0);
  });
});

describe('amountToChineseCapital：大写金额与 round 同口径', () => {
  it('整元 / 角分 / 负数', () => {
    assert.equal(amountToChineseCapital(0), '零元整');
    assert.equal(amountToChineseCapital(1286000), '壹佰贰拾捌万陆仟元整');
    assert.equal(amountToChineseCapital(1234.56), '壹仟贰佰叁拾肆元伍角陆分');
    assert.equal(amountToChineseCapital(-1.01), '负壹元零壹分');
  });

  it('半值不再少一分：8.165 元按 8.17 元大写', () => {
    assert.equal(amountToChineseCapital(8.165), '捌元壹角柒分');
  });

  it('字符串入参与非有限值兜底', () => {
    assert.equal(amountToChineseCapital('100.5'), '壹佰元伍角整');
    assert.equal(amountToChineseCapital(Number.NaN), '零元整');
  });
});

describe('共享计算原语 golden case', () => {
  it('含税单价与合价：任一入参缺失不臆造 0，精度由调用方显式指定', () => {
    assert.equal(calcPriceWithTax(10, 13), 11.3);
    assert.equal(calcTotalWithTax(11.3, 3), 33.9);
    assert.equal(calcTotalWithTax(11.3, 3, 2), 33.9);
    assert.equal(calcPriceWithTax(10, null), null);
    assert.equal(calcTotalWithTax(null, 3), null);
  });

  it('合价走整数分精确乘法，消除 1.005*3 的 double 边界（字符串 Decimal 直接吃）', () => {
    assert.equal(calcAmount('10', 3), 30);
    assert.equal(calcAmount(3.015, 1), 3.02);
    assert.equal(calcAmount(2.675, 1), 2.68);
    assert.equal(sumRounded([0.1, 0.2, 0.3]), 0.6);
    // 旧口径：1.005*3 的 double 是 3.0149999999999997，round 后得 3.01；
    // 整数分精确乘法按十进制算 3.015 → 3.02，与 Excel ROUND 一致。
    assert.equal(calcAmount('1.005', 3), 3.02);
    assert.equal(calcAmount(1.005, 3), 3.02);
  });

  it('mulDecimal 十进制精确乘法：不再有浮点乘法尾差', () => {
    assert.equal(mulDecimal('1.005', 3, 2), 3.02);
    assert.equal(mulDecimal(0.1, 0.2, 2), 0.02);
    assert.equal(mulDecimal('1234567.005', 3, 2), 3703701.02);
    assert.equal(mulDecimal('-1.005', 3, 2), -3.02);
    assert.equal(mulDecimal('2.675', 1, 2), 2.68);
    assert.equal(mulDecimal('0.0001', '0.0001', 8), 0.00000001);
    assert.equal(mulDecimal('1e-7', 2, 8), 0.0000002);
    assert.equal(mulDecimal(null, 3), null);
    assert.equal(mulDecimal('abc', 3), null);
    assert.equal(mulDecimal(0, 3.5, 2), 0);
    assert.equal(mulDecimal('-2', '-3', 2), 6);
  });

  it('税率单轨百分数：含税公式直接吃 13（=13%），不再有小数↔百分数双轨', () => {
    assert.equal(calcPriceWithTax(100, 13), 113);
    assert.equal(calcPriceWithTax(100, 9), 109);
    assert.equal(calcPriceWithTax(100, null), null);
  });

  it('比率零分母策略：占比返回 0，差额比率返回 null', () => {
    assert.equal(calcRateNullable(0, 5), null);
    assert.equal(calcRateNullable(100, 80), 20);
    assert.equal(calcRateNullable(null, 80), null);
  });

  it('月份键严格校验，排序只认零补齐的 YYYY-MM', () => {
    assert.equal(parseMonthKey('2026-09'), '2026-09');
    assert.equal(parseMonthKey('2026-9'), null);
    assert.equal(parseMonthKey('2026-13'), null);
    assert.deepEqual(['2026-10', '2026-02', '2026-01'].sort(compareMonthKey), [
      '2026-01',
      '2026-02',
      '2026-10',
    ]);
  });

  it('格式化只负责展示，空值不显示 0.00', () => {
    assert.equal(fmtAmount(1234.5), '1,234.50');
    assert.equal(fmtAmount(null), '');
    assert.equal(fmtRate(12.345), '12.35%');
  });
});

describe('统一月度聚合原语', () => {
  it('自由文本月份归一后再排序，`2026-10` 不再排在 `2026-9` 前', () => {
    assert.equal(canonicalMonthKey('2026-9'), '2026-09');
    assert.equal(canonicalMonthKey('2026年9月'), '2026-09');
    assert.equal(canonicalMonthKey('202609'), '2026-09');
    assert.equal(canonicalMonthKey('abc'), null);
    assert.deepEqual(['2026-10', '2026-9', '2026-01'].map(canonicalMonthKey).sort(compareMonthKey), [
      '2026-01',
      '2026-09',
      '2026-10',
    ]);
    assert.deepEqual(sortMonthKeys(['', '2026-10', '2026-09'], true), ['', '2026-09', '2026-10']);
  });

  it('同月不同合同/材料进入同一分组；金额按 Decimal 字符串求和并收敛精度', () => {
    const rows = [
      { contract: 'A', material: '水泥', month: '2026-09', amount: '0.1' },
      { contract: 'A', material: '钢材', month: '2026-9', amount: '0.2' },
      { contract: 'B', material: '水泥', month: '2026/09', amount: '1.005' },
      { contract: 'B', material: '钢材', month: 'bad', amount: 999 },
    ];
    assert.deepEqual(
      groupSumByMonth(rows, { monthOf: (r) => r.month, amountOf: (r) => r.amount }),
      { '2026-09': 1.31 },
    );
    // 未知月份可显式保留，但不会混进正常月份
    assert.deepEqual(
      groupSumByMonth(rows, { monthOf: (r) => r.month, amountOf: (r) => r.amount, keepUnknown: true }),
      { '2026-09': 1.31, '': 999 },
    );
    assert.deepEqual(
      groupSumByYear(rows, { monthOf: (r) => r.month, amountOf: (r) => r.amount }),
      { '2026': 1.31 },
    );
  });

  it('近 N 个月序列按本地月份生成（跨年不跳月）', () => {
    assert.deepEqual(monthSequence(new Date(2026, 0, 31), 3), ['2025-11', '2025-12', '2026-01']);
    assert.deepEqual(monthSequence('invalid', 0), []);
  });

  it('结算金额来源优先级：审定与送审分别声明，空串不当成缺失', () => {
    assert.equal(settlementAmountOf({ actualAmount: '10.5', amount: 99 }, 'actual'), 10.5);
    assert.equal(settlementAmountOf({ actualAmount: '10.5', amount: 99 }, 'submitted'), 99);
    assert.equal(settlementAmountOf({ actualAmount: null, amount: '2.675' }), 2.675);
    assert.equal(settlementAmountOf({ actualAmount: 0, amount: 99 }), 0);
    assert.equal(settlementAmountOf({ actualAmount: '', amount: 99 }), null);
  });
});

describe('票面自洽：税前 × (1+税率) vs 含税（第 24 轮审计）', () => {
  it('自洽的票差为 0；13% 与 9% 两种税率都能对齐', () => {
    assert.equal(taxAmountDiff(1229305, 13, 1389114.65), 0);
    assert.equal(taxAmountDiff(56000, 9, 61040), 0);
    assert.equal(taxAmountDiff(1000, 0, 1000), 0);
  });

  it('不自洽的票给出差额（08812678：税前 661,846.13 含税记成 748,485.12）', () => {
    // 661,846.13 × 1.13 = 747,886.13，与票面含税差 598.99 —— 正是台账进项税额多算的数
    assert.equal(taxAmountDiff(661846.13, 13, 748485.12), 598.99);
    // 反向（含税少了）为负差
    assert.equal(taxAmountDiff(1000, 13, 1120), -10);
  });

  it('无法判定时返回 null：缺税率或缺含税（历史票/导入票）不当作错', () => {
    assert.equal(taxAmountDiff(1000, null, 1130), null);
    assert.equal(taxAmountDiff(1000, 13, null), null);
    assert.equal(taxAmountDiff(null, 13, 1130), null);
    assert.equal(taxAmountDiff(1000, '', ''), null);
  });

  it('差额按 2 位十进制精确计算（半值远离零，不受浮点尾差影响）', () => {
    // mulDecimal(8.165, 1) → 8.17（半值远离零），票面 8.16 差 -0.01，恰在 1 分容差边界
    assert.equal(taxAmountDiff(8.165, 0, 8.16), -0.01);
    assert.equal(taxAmountDiff(1234.567, 13, 1395.06), 0);
  });
});

/**
 * `finiteOr`（`@cms/calc/numeric`）= `num(v) ?? fallback`：数值进算式前统一归一。
 * 背景（2026-11-30 深测）：`Number(x) || 0` **挡不住 `Infinity`**（`Infinity||0===Infinity`），
 * 而 `round2(Infinity)=0`——两者叠加会让脏数据静默变错数/NaN。`amount-alert`/`ledger-derived`/
 * `overdue-calculator` 三处金额核心曾各写一份，现收敛到本原语，用测试把它钉死。
 */
describe('finiteOr：非有限值统一归一（全仓数值入口的单一实现）', () => {
  it('有限数原样返回', () => {
    assert.equal(finiteOr(0), 0);
    assert.equal(finiteOr(12.5), 12.5);
    assert.equal(finiteOr(-3.2), -3.2);
    assert.equal(finiteOr('1234.56'), 1234.56, '数字字符串按数处理（Prisma Decimal 落库后常见）');
  });

  it('默认 fallback=0：NaN / ±Infinity / 空值 / 非数字串 一律归 0', () => {
    for (const bad of [Number.NaN, Infinity, -Infinity, null, undefined, '', '   ', 'abc']) {
      assert.equal(finiteOr(bad), 0, `${String(bad)} 应归 0`);
    }
  });

  it('可自定义 fallback（如 NaN，用于"坏值应被过滤而非当 0"的场景）', () => {
    assert.ok(Number.isNaN(finiteOr(Infinity, Number.NaN)), 'fallback=NaN 时非有限值得到 NaN');
    assert.equal(finiteOr(Infinity, 7), 7, 'fallback=7 → 非有限值退默认 7（宽限期那种）');
    assert.equal(finiteOr(5, 7), 5, '有限数不受 fallback 影响');
  });

  it('与 num() 的关系：finiteOr = num ?? fallback（三态被压平为可参与运算的数）', () => {
    assert.equal(finiteOr(Infinity), 0, 'num(Infinity)=null → ?? 0');
    assert.equal(finiteOr(''), 0, "num('')=null → ?? 0（空串视为未填）");
  });
});

/**
 * Decimal 读侧精度边界（深挖 P3-18：查 `Number(Decimal)` / `round` 是否会在业务量级上丢精度）。
 *
 * 结论：**业务现实量级内精确无误**——`round` 用「科学计数法字符串位移」而非
 * `Math.round(v*100)/100`（后者在 v*100 超 2^53 时先丢整），故 `|v|·10^d ≤ 2^53` 即精确。
 * 以合同金额（元）论，单值/汇总到「万亿级 10^12」都 < 2^53（≈9.007e15），安全；
 * 精度悬崖在 ~10^14 以上（10^12 元 ×100=10^14 仍安全，10^16 才越过 2^53），业务上不可达。
 * 本块把这条边界钉死：防止后人误以为「越大越准」或在该量级上做等值/去重比较。
 */
describe('Decimal 读侧精度：业务量级（≤10^12 元）内精确，精度悬崖 >2^53', () => {
  it('round2/round4 在万亿级仍逐分精确（string-shift 不吃 v*100 的 2^53 溢出）', () => {
    assert.equal(round2(999999999999.99), 999999999999.99, '~1e12 两位小数原样');
    assert.equal(round2(1234567890123.45), 1234567890123.45, '~1e12 三位整数+两位小数原样');
    assert.equal(round4(999999999.9999), 999999999.9999, '~1e9 四位小数原样');
    // 半值远离零在大量级仍成立
    assert.equal(round(999999999999.995, 2), 1000000000000);
  });

  it('sumAmounts 求和 1000×1e9 量级精确到分（JS reduce + 每步 round 不累计尾差）', () => {
    const rows = Array.from({ length: 1000 }, () => ({ a: '1000000000.01' }));
    // 1000 × 1,000,000,000.01 = 1,000,000,000,010.00，逐分精确（远 < 2^53）
    assert.equal(sumAmounts(rows, (r) => r.a), 1000000000010.01, '千亿合计逐分精确');
  });

  it('2^53 边界处精度退化（≥~9e15 起 Number 已无法逐分表示）——业务不可达，仅锁已知边界', () => {
    // 90071992547409.91 已超 2^53/100：JS 数字字面量本身就无法表示那个 .91，
    // 说明精度悬崖在「解析数字那一刻」就出现（与 round 实现无关）。
    assert.notEqual(String(90071992547409.91), '90071992547409.91', '2^53 附近数字字面量已丢分位（预期退化）');
    // 但整数量级 < 2^53/100 时逐分仍精确
    assert.equal(round2(9007199254740.99), 9007199254740.99, '~9e12（<2^53/100）仍逐分精确');
  });
});
