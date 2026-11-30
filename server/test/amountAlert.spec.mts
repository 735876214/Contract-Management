import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import {
  evaluateAmountAlert,
  evaluatePaymentRatioAlert,
  ALERT_THRESHOLDS,
} from '../src/modules/dashboard/amount-alert.ts';

/**
 * 合同金额红/黄预警的阈值锁（2026-10-15 业务给定）。
 *
 * | 级别 | 条件（**严格大于**） |
 * |---|---|
 * | 红 | 当前结算额 > 当前金额 × 110% 或 补充协议累计 > 主合同 × 130% |
 * | 黄 | 当前结算额 > 当前金额 × 80% 或 补充协议累计 > 主合同 × 110% |
 *
 * 边界是本文件的重点：**恰好等于阈值不预警**（"超过"不含等于）。
 */

/** 主合同 100 万、无补充协议 → 当前金额 = 100 万 */
const base = { mainAmount: 1_000_000, supplementTotal: 0, currentAmount: 1_000_000 };

describe('金额预警：结算额 / 合同当前金额', () => {
  it('未超 80% → 无预警', () => {
    const r = evaluateAmountAlert({ ...base, settledTotal: 700_000 });
    assert.equal(r.level, null);
    assert.equal(r.settledRatioPct, 70);
  });

  it('恰好 80% → **不**预警（严格大于）', () => {
    const r = evaluateAmountAlert({ ...base, settledTotal: 800_000 });
    assert.equal(r.level, null, '等于阈值不算"超过"');
    assert.equal(r.settledRatioPct, 80);
  });

  it('超过 80% → 黄', () => {
    const r = evaluateAmountAlert({ ...base, settledTotal: 800_010 });
    assert.equal(r.level, 'YELLOW');
    assert.match(r.reasons[0], /80%/);
  });

  it('恰好 110% → 黄（不是红）', () => {
    const r = evaluateAmountAlert({ ...base, settledTotal: 1_100_000 });
    assert.equal(r.level, 'YELLOW');
  });

  it('超过 110% → 红', () => {
    const r = evaluateAmountAlert({ ...base, settledTotal: 1_100_001 });
    assert.equal(r.level, 'RED');
    assert.match(r.reasons[0], /110%/);
  });
});

describe('金额预警：补充协议累计 / 主合同金额', () => {
  it('超过 110% → 黄', () => {
    const r = evaluateAmountAlert({
      mainAmount: 1_000_000,
      supplementTotal: 1_150_000,
      currentAmount: 2_150_000,
      settledTotal: 0,
    });
    assert.equal(r.level, 'YELLOW');
    assert.equal(r.supplementRatioPct, 115);
    assert.match(r.reasons[0], /补充协议/);
  });

  it('超过 130% → 红', () => {
    const r = evaluateAmountAlert({
      mainAmount: 1_000_000,
      supplementTotal: 1_310_000,
      currentAmount: 2_310_000,
      settledTotal: 0,
    });
    assert.equal(r.level, 'RED');
    assert.equal(r.supplementRatioPct, 131);
  });

  it('恰好 130% → 黄（不是红）', () => {
    const r = evaluateAmountAlert({
      mainAmount: 1_000_000,
      supplementTotal: 1_300_000,
      currentAmount: 2_300_000,
      settledTotal: 0,
    });
    assert.equal(r.level, 'YELLOW');
  });

  it('净减项（补充协议累计为负）不触发任何预警', () => {
    const r = evaluateAmountAlert({
      mainAmount: 1_000_000,
      supplementTotal: -200_000,
      currentAmount: 800_000,
      settledTotal: 0,
    });
    assert.equal(r.level, null);
    assert.equal(r.supplementRatioPct, -20);
  });
});

describe('金额预警：红黄优先级与"未知不当 0"', () => {
  it('两个条件都命中 → 红，且两条理由都在', () => {
    const r = evaluateAmountAlert({
      mainAmount: 1_000_000,
      supplementTotal: 1_500_000,
      currentAmount: 2_500_000,
      settledTotal: 3_000_000, // 120% of 250万
    });
    assert.equal(r.level, 'RED');
    assert.equal(r.reasons.length, 2);
  });

  it('合同当前金额未知（主合同未填）→ 除数为未知，不用结算额误报', () => {
    const r = evaluateAmountAlert({
      mainAmount: null,
      supplementTotal: 50_000,
      currentAmount: null,
      settledTotal: 999_999,
    });
    assert.equal(r.level, null, '分母未知时报"超 110%"就是编数字');
    assert.equal(r.settledRatioPct, null);
    assert.equal(r.supplementRatioPct, null);
  });

  it('主合同金额未知但结算额为 0 → 同样不预警', () => {
    const r = evaluateAmountAlert({ mainAmount: null, supplementTotal: 0, currentAmount: null, settledTotal: 0 });
    assert.equal(r.level, null);
  });

  it('金额为 0 的合同不因"除以 0"报红（分母为 0 直接跳过该条件）', () => {
    const r = evaluateAmountAlert({ mainAmount: 0, supplementTotal: 0, currentAmount: 0, settledTotal: 100 });
    assert.equal(r.level, null);
    assert.equal(r.settledRatioPct, null);
  });

  it('阈值常量与业务给定一致（改阈值必须改这里 + 通知业务）', () => {
    assert.deepEqual(ALERT_THRESHOLDS, {
      settled: { red: 1.1, yellow: 0.8 },
      supplement: { red: 1.3, yellow: 1.1 },
    });
  });

  it('比例按百分数两位小数返回（供工作台直接显示）', () => {
    const r = evaluateAmountAlert({ ...base, settledTotal: 833_333 });
    assert.equal(r.settledRatioPct, 83.33);
  });
});

/**
 * **P3-2 契约锁：分子侧"未填 / 非有限数不参与判定"**（2026-11-30 补）。
 *
 * 背景：审计见 `amount-alert.ts` 里 `Number(x) || 0`，疑"未填当 0 算比率/阈值会误报漏报"。
 * 回查调用方后确认：分母（`mainAmount`/`currentAmount`）走 `? :` 显式分流，未知直接返回 `null`；
 * 分子（`settledTotal`/`paidTotal`/`supplementTotal`）在业务侧是求和/累加结果，当 0 即事实。
 * 故 `|| 0` 不会把"未知"变 0 去触发预警。这里把该**不变量**写成测试，防将来调用方改成透传
 * `null`/`NaN` 时悄悄破坏（那才是真会误报/漏报的时刻）。
 *
 * 断言原则：**阈值判定必须安全**（未知 → 不预警，宁漏勿误）；
 * 展示比例（`settledRatioPct` 等）在分子非有限时按 0% 展示是可接受的实现细节，不当完美锁。
 */
describe('P3-2 契约锁：分子非有限数（null/NaN/undefined）不触发预警', () => {
  const safeMolecules = [null, undefined, Number.NaN] as const;

  it('金额预警：settledTotal 为 null/NaN/undefined → 不预警（分母有效也不编"超阈值"）', () => {
    for (const settledTotal of safeMolecules) {
      const r = evaluateAmountAlert({
        mainAmount: 1_000_000,
        supplementTotal: 0,
        currentAmount: 1_000_000,
        settledTotal: settledTotal as unknown as number,
      });
      assert.equal(r.level, null, `settledTotal=${String(settledTotal)} 不能误报`);
    }
  });

  it('金额预警：supplementTotal 为 null/NaN/undefined → 当"无补充增量"= 0，不误报', () => {
    for (const supplementTotal of safeMolecules) {
      const r = evaluateAmountAlert({
        mainAmount: 1_000_000,
        supplementTotal: supplementTotal as unknown as number,
        currentAmount: 1_000_000,
        settledTotal: 0,
      });
      assert.equal(r.level, null, `supplementTotal=${String(supplementTotal)} 不能误报`);
      assert.equal(r.supplementRatioPct, 0, '无补充协议 → 占比 0%（求和口径当 0 是事实）');
    }
  });

  it('付款预警：paidTotal 为 null/NaN/undefined → 当"没付款"= 0，不报超付', () => {
    for (const paidTotal of safeMolecules) {
      const r = evaluatePaymentRatioAlert({
        settledTotal: 100_000,
        paidTotal: paidTotal as unknown as number,
        payRatio: 0.65,
      });
      assert.equal(r.exceeded, false, `paidTotal=${String(paidTotal)} 不能误报超付`);
    }
  });

  it('付款预警：settledTotal(分母) 为 null/NaN/undefined → 基准未知，不报', () => {
    for (const settledTotal of safeMolecules) {
      const r = evaluatePaymentRatioAlert({
        settledTotal: settledTotal as unknown as number,
        paidTotal: 50_000,
        payRatio: 0.65,
      });
      assert.equal(r.exceeded, false, `settledTotal=${String(settledTotal)} 不能误报`);
      assert.equal(r.limit, null, '结算基准未知 → 上限推不出（不是 0）');
    }
  });

  it('反证：分子给正常有限数时判定照常生效（确保上面的"不报"不是因为判定失灵）', () => {
    const r = evaluateAmountAlert({
      mainAmount: 1_000_000,
      supplementTotal: 0,
      currentAmount: 1_000_000,
      settledTotal: 1_200_000, // 120% → 红
    });
    assert.equal(r.level, 'RED', '有限数分子必须能触发预警，否则上面用例形同虚设');
    const p = evaluatePaymentRatioAlert({ settledTotal: 100_000, paidTotal: 70_000, payRatio: 0.65 });
    assert.equal(p.exceeded, true, '有限数付款超比例必须能报');
  });
});

/**
 * **付款超比例预警**（业务口径 2026-10-16）：开累付款 > 开累结算 × 当前生效比例。
 * 与上面的金额预警是**两个信号**（一个问结算超没超合同，一个问钱是不是付多了）。
 */
describe('付款超比例预警：开累付款 / 开累结算', () => {
  const evalPay = evaluatePaymentRatioAlert;

  it('未超比例 → 不预警（但上限与占比照常返回，便于前端展示）', () => {
    const r = evalPay({ settledTotal: 100_000, paidTotal: 60_000, payRatio: 0.65 });
    assert.equal(r.exceeded, false);
    assert.equal(r.limit, 65_000);
    assert.equal(r.paidRatioPct, 60);
    assert.equal(r.reason, null);
  });

  it('超过比例 → 预警，且理由里带上关键数字（人能直接核）', () => {
    const r = evalPay({ settledTotal: 100_000, paidTotal: 65_000.01, payRatio: 0.65 });
    assert.equal(r.exceeded, true);
    assert.equal(r.limit, 65_000, '上限 = 开累结算 × 比例');
    assert.equal(r.paidRatioPct, 65);
    assert.match(r.reason!, /65000\.01/);
    assert.match(r.reason!, /65%/);
  });

  it('恰好等于上限 → **不算**超（"超过"是严格大于）', () => {
    const r = evalPay({ settledTotal: 100_000, paidTotal: 65_000, payRatio: 0.65 });
    assert.equal(r.exceeded, false);
    assert.equal(r.limit, 65_000);
  });

  it('比例未填 / 为 0 → 一律不报（未填 ≠ 0：拿 0 去比会让每笔付款都成预警）', () => {
    for (const payRatio of [null, undefined, 0, Number.NaN]) {
      const r = evalPay({ settledTotal: 100_000, paidTotal: 50_000, payRatio });
      assert.equal(r.exceeded, false, `比例 ${String(payRatio)} 不该报`);
      assert.equal(r.limit, null, '推不出上限时返回 null（不是 0）');
    }
  });

  it('开累结算为 0 → 不报（没有结算就没有"按比例应付"的基准）', () => {
    const r = evalPay({ settledTotal: 0, paidTotal: 10_000, payRatio: 0.65 });
    assert.equal(r.exceeded, false);
    assert.equal(r.limit, null);
    assert.equal(r.paidRatioPct, null, '分母为 0 → 占比不可计算');
  });

  it('100% 安排：付款超过开累结算才报（与防超付闸门同向，但这里是展示信号）', () => {
    assert.equal(evalPay({ settledTotal: 80_000, paidTotal: 80_000, payRatio: 1 }).exceeded, false);
    assert.equal(evalPay({ settledTotal: 80_000, paidTotal: 80_001, payRatio: 1 }).exceeded, true);
  });
});

/**
 * **舍入单一实现**（2026-11-24 整改）：金额走 `@cms/calc/money` 的 round4、百分数走 round2。
 *
 * 这条锁的意义：`Number(x.toFixed(2))` 在**半值**上是另一套舍入（1.005 → `1`、8.165 → `8.16`），
 * 与 `money.spec.ts` 声明的「半值远离零」（→ 1.01 / 8.17）相反。台账、看板、预警原先各有
 * 一处这么写，导致同一笔金额在三处能差 1 分；现已全部收敛到 calc 原语，此用例防回流。
 */
describe('舍入单一实现：金额 round4 / 百分数 round2', () => {
  it('付款上限保留 4 位（半值不再被 toFixed(2) 抹掉）', () => {
    // 10 × 0.10005 = 1.0005：旧写法 Number((10 * 0.10005).toFixed(2)) 给 1
    const r = evaluatePaymentRatioAlert({ settledTotal: 10, paidTotal: 2, payRatio: 0.10005 });
    assert.equal(r.limit, 1.0005, '上限按 round4 算，不给 1.00');
  });

  it('百分数仍是两位（round2），不引入 4 位噪声', () => {
    const tiny = evaluateAmountAlert({ ...base, settledTotal: 1 });
    assert.equal(tiny.settledRatioPct, 0);
    const third = evaluateAmountAlert({ mainAmount: 3, supplementTotal: 0, currentAmount: 3, settledTotal: 1 });
    assert.equal(third.settledRatioPct, 33.33, '1/3 → 33.33，不是 33.3333');
  });

  it('预警文案里的比例同样是两位（ratio × 100 走 round2）', () => {
    const r = evaluatePaymentRatioAlert({ settledTotal: 1000, paidTotal: 2000, payRatio: 0.333333 });
    assert.equal(r.exceeded, true);
    assert.match(r.reason!, /33\.33%/);
    assert.doesNotMatch(r.reason!, /33\.3333%/);
  });
});
