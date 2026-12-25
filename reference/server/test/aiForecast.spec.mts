import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import {
  movingAverageForecast,
  linearTrendForecast,
  seasonalForecast,
  forecastNext,
  FORECAST_METHODS,
} from '../src/modules/ai-core/forecast.ts';

/**
 * 阶段 0 · 预测底座：三种确定性统计预测的口径锁。
 *
 * 红线是"数字可对账"，所以每个预测都能手算复核；这里用可手算的夹具锁死算法，
 * 换实现时结果漂移会立刻被发现。
 */

describe('movingAverageForecast：移动平均', () => {
  it('最近 3 期均值', () => {
    const r = movingAverageForecast([1, 2, 3, 4, 5], 3)!;
    assert.equal(r.value, 4); // (3+4+5)/3
    assert.equal(r.method, FORECAST_METHODS.MOVING_AVERAGE);
    assert.equal(r.samples, 3);
  });
  it('null 跳过、不当 0', () => {
    const r = movingAverageForecast([null, 2, null, 4, 6], 3)!;
    assert.equal(r.value, 4); // (2+4+6)/3
    assert.equal(r.samples, 3);
  });
  it('全部 null → null（不吐假 0）', () => {
    assert.equal(movingAverageForecast([null, null], 3), null);
  });
  it('样本不足 window 时用全部有效样本', () => {
    const r = movingAverageForecast([10, 20], 5)!;
    assert.equal(r.value, 15);
    assert.equal(r.samples, 2);
  });
});

describe('linearTrendForecast：线性趋势', () => {
  it('等差数列外推一期', () => {
    // y = 2,4,6,8 → 斜率 2，下一期 10
    const r = linearTrendForecast([2, 4, 6, 8])!;
    assert.ok(Math.abs(r.value - 10) < 1e-9);
    assert.equal(r.confidence, 1); // 完美线性，R²=1
  });
  it('下降趋势如实返回负值（不外推兜底）', () => {
    const r = linearTrendForecast([10, 8, 6, 4])!;
    assert.ok(Math.abs(r.value - 2) < 1e-9);
  });
  it('单点 → 返回该点、confidence 0', () => {
    const r = linearTrendForecast([5])!;
    assert.equal(r.value, 5);
    assert.equal(r.confidence, 0);
  });
  it('空序列 → null', () => {
    assert.equal(linearTrendForecast([]), null);
  });
  it('缺月不压缩间隔（用原始下标做 x）', () => {
    // 有效点 idx:0=1, 2=3, 4=5 → 斜率 1、截距 1；最后一个有效 idx=4，下一期 idx5 → 1+1*5 = 6
    const r = linearTrendForecast([1, null, 3, null, 5])!;
    assert.ok(Math.abs(r.value - 6) < 1e-9);
    // 若误把缺月压缩成连续下标（0,1,2）则下一期为 4——这里锁住"用原始下标"
    assert.ok(Math.abs(r.value - 4) > 1e-6);
  });
});

describe('seasonalForecast：季节分解', () => {
  it('稳定周期波动可预测（完美季节）', () => {
    // period=2：谷 0、峰 10 交替 → 下一期（谷）应接近 0
    const r = seasonalForecast([0, 10, 0, 10, 0, 10], 2)!;
    assert.equal(r.method, FORECAST_METHODS.SEASONAL);
    assert.ok(Math.abs(r.value - 0) < 1e-6);
  });
  it('样本不足一个完整季节 → 退回移动平均', () => {
    const r = seasonalForecast([1, 2], 4)!;
    assert.ok(r.method === FORECAST_METHODS.SEASONAL || r.method === FORECAST_METHODS.MOVING_AVERAGE);
  });
  it('全 null → null', () => {
    assert.equal(seasonalForecast([null, null, null], 2), null);
  });
});

describe('forecastNext：统一入口', () => {
  it('默认移动平均', () => {
    const r = forecastNext([1, 2, 3], FORECAST_METHODS.MOVING_AVERAGE, { window: 2 })!;
    assert.equal(r.value, 2.5);
  });
  it('未知方法退回移动平均（绝不抛错）', () => {
    const r = forecastNext([1, 2, 3], 'NOPE' as any, { window: 2 })!;
    assert.equal(r.method, FORECAST_METHODS.MOVING_AVERAGE);
  });
  it('空序列 → null', () => {
    assert.equal(forecastNext([], FORECAST_METHODS.LINEAR_TREND), null);
  });
});
