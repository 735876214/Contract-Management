#!/usr/bin/env node
import assert from 'node:assert/strict';
import { createRequire } from 'node:module';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const require = createRequire(import.meta.url);
const HERE = path.dirname(fileURLToPath(import.meta.url));
const wasmCalc = require(path.join(HERE, '..', 'packages', 'calc', 'wasm', 'calc-node', 'cms_calc.js'));
const wasmOffline = require(path.join(HERE, '..', 'packages', 'calc', 'wasm', 'offline-node', 'cms_offline.js'));
const tsCalc = require(path.join(HERE, '..', 'packages', 'calc', 'index.js'));

const TZ = -480; // UTC+8 (minutes west of UTC)

// 1. numeric & money
for (const raw of ['', '  ', '0', '-0', '8.165', '1234.567', '-99.995', 'NaN', 'Infinity', 'abc']) {
  const n = tsCalc.num(raw);
  assert.equal(wasmCalc.calc_num(raw), n ?? undefined, `calc_num(${raw})`);
  assert.equal(wasmCalc.calc_round2(raw), tsCalc.round2(n), `calc_round2(${raw})`);
  assert.equal(wasmCalc.calc_round4(raw), tsCalc.round4(n), `calc_round4(${raw})`);
}
assert.equal(wasmCalc.calc_round('1.23456', 3), tsCalc.round(1.23456, 3));
assert.equal(wasmCalc.calc_finite_or('12.5', 0), tsCalc.finiteOr('12.5', 0));
assert.equal(wasmCalc.calc_finite_or('NaN', 99), tsCalc.finiteOr(NaN, 99));
assert.equal(wasmCalc.calc_amount_to_chinese_capital('1020.5'), tsCalc.amountToChineseCapital('1020.5'));
assert.equal(wasmCalc.calc_amount_to_chinese_capital('-0'), tsCalc.amountToChineseCapital(-0));

// 2. format
for (const raw of ['', '0', '-0', '-0.001', '8.165', '1234.5', '-987654.321', 'NaN']) {
  assert.equal(wasmCalc.calc_fmt_amount(raw), tsCalc.fmtAmount(raw), `fmtAmount(${raw})`);
  assert.equal(wasmCalc.calc_fmt_wan(raw), tsCalc.fmtWan(raw), `fmtWan(${raw})`);
  assert.equal(wasmCalc.calc_fmt_qty(raw), tsCalc.fmtQty(raw), `fmtQty(${raw})`);
}
assert.equal(wasmCalc.calc_fmt_rate('12.345', 2), tsCalc.fmtRate('12.345', 2));
assert.equal(wasmCalc.calc_fmt_rate('-0', 2), tsCalc.fmtRate(-0, 2));

// 3. amounts & rate
assert.equal(wasmCalc.calc_mul_decimal('0.1', '0.2', 4), tsCalc.mulDecimal(0.1, 0.2, 4));
assert.equal(wasmCalc.calc_calc_amount('10', '12.345', 2), tsCalc.calcAmount(10, 12.345, 2));
assert.equal(wasmCalc.calc_calc_price_with_tax('100', '13', 2), tsCalc.calcPriceWithTax(100, 13, 2));
assert.equal(wasmCalc.calc_calc_total_with_tax('113', '3', 2), tsCalc.calcTotalWithTax(113, 3, 2));
assert.equal(wasmCalc.calc_tax_amount_diff('100', '13', '113', 2), tsCalc.taxAmountDiff(100, 13, 113, 2));
assert.equal(wasmCalc.calc_sum_rounded(new Float64Array([10.125, 20.125]), 2), tsCalc.sumRounded([10.125, 20.125], 2));
assert.equal(wasmCalc.calc_ratio('25', '100'), tsCalc.ratio(25, 100));
assert.equal(wasmCalc.calc_calc_rate_nullable('100', '25'), tsCalc.calcRateNullable(100, 25));
assert.equal(wasmCalc.calc_calc_rate_nullable('0', '25'), tsCalc.calcRateNullable(0, 25) ?? undefined);

// 4. time
const sampleMs = Date.UTC(2026, 2, 15, 4, 30, 0); // 2026-03-15 12:30:00+08
assert.equal(wasmCalc.calc_format_day(undefined, sampleMs, TZ), tsCalc.formatDay(new Date(sampleMs)));
assert.equal(wasmCalc.calc_format_day(undefined, 9e15, TZ), undefined);
assert.equal(wasmCalc.calc_local_day_key(undefined, sampleMs, TZ), tsCalc.localDayKey(new Date(sampleMs)));
assert.equal(wasmCalc.calc_start_of_day_ms('2026-03-15', undefined, TZ), tsCalc.startOfDay(new Date('2026-03-15T12:00:00+08:00')).getTime());
assert.equal(wasmCalc.calc_end_of_day_ms('2026-03-15', undefined, TZ), tsCalc.endOfDay(new Date('2026-03-15T12:00:00+08:00')).getTime());
assert.equal(wasmCalc.calc_next_day_start_ms('2026-03-15', undefined, TZ), tsCalc.nextDayStart(new Date('2026-03-15T12:00:00+08:00')).getTime());
assert.equal(wasmCalc.calc_month_key(sampleMs, TZ), tsCalc.monthKey(new Date(sampleMs)));
assert.equal(wasmCalc.calc_period_month_key('2026年3月'), tsCalc.periodMonthKey('2026年3月'));
assert.equal(wasmCalc.calc_parse_month_key('2026-03'), '2026-03');
assert.equal(wasmCalc.calc_year_of(sampleMs, TZ), tsCalc.yearOf(new Date(sampleMs)));

// 5. aggregate
assert.equal(wasmCalc.calc_canonical_month_key('2026年9月', undefined, TZ), tsCalc.canonicalMonthKey('2026年9月'));
assert.equal(wasmCalc.calc_compare_month_key('2026-01', '2026-02'), tsCalc.compareMonthKey('2026-01', '2026-02'));
assert.deepEqual(
  JSON.parse(wasmCalc.calc_sort_month_keys_json(JSON.stringify(['2026-02', '未知', '2026-01']), false)),
  tsCalc.sortMonthKeys(['2026-02', '未知', '2026-01'], false),
);
const monthRows = [null, { monthStr: '2026-01', amount: 10.5 }, { monthStr: '2026-01', amount: '2.25' }];
assert.deepEqual(
  JSON.parse(wasmCalc.calc_group_sum_by_month_json(JSON.stringify(monthRows), false, false, 2, TZ)),
  tsCalc.groupSumByMonth(monthRows, { monthOf: (r) => r?.monthStr, amountOf: (r) => r?.amount }),
);
assert.deepEqual(
  JSON.parse(wasmCalc.calc_group_sum_by_year_json(JSON.stringify(monthRows), 2, TZ)),
  tsCalc.groupSumByYear(monthRows, { monthOf: (r) => r?.monthStr, amountOf: (r) => r?.amount }),
);
assert.deepEqual(
  JSON.parse(wasmCalc.calc_cumulative_sum_by_month_json(JSON.stringify({ '2026-01': 10, '2026-02': 5.5 }), false, 2)),
  tsCalc.cumulativeSumByMonth({ '2026-01': 10, '2026-02': 5.5 }),
);
assert.deepEqual(
  JSON.parse(wasmCalc.calc_month_sequence_json(sampleMs, TZ, 3)),
  tsCalc.monthSequence(new Date(sampleMs), 3),
);
assert.equal(
  wasmCalc.calc_sum_amounts_json(JSON.stringify(['10.125', 20.125, null]), 2),
  tsCalc.sumAmounts(['10.125', 20.125, null], (x) => x, 2),
);
assert.equal(wasmCalc.calc_settlement_amount_of('100', '120', 'actual'), tsCalc.settlementAmountOf({ actualAmount: 100, amount: 120 }, 'actual'));
assert.equal(wasmCalc.calc_audited_amount_of(undefined, '120'), tsCalc.auditedAmountOf({ amount: 120 }));
assert.equal(wasmCalc.calc_submitted_amount_of('100', '120'), tsCalc.submittedAmountOf({ actualAmount: 100, amount: 120 }));

// 6. procurement
assert.equal(wasmCalc.calc_default_final_price('1', '100', '120'), tsCalc.defaultFinalPrice({ passedFirst: true, firstPreTaxTotal: 100, secondPreTaxTotal: 120 }));
assert.equal(wasmCalc.calc_calc_income_wan('10', '10000'), tsCalc.calcIncomeWan(10, 10000));
assert.equal(wasmCalc.calc_calc_cost_wan('10', '8000'), tsCalc.calcCostWan(10, 8000));
assert.equal(wasmCalc.calc_calc_benefit_wan('10', '8'), tsCalc.calcBenefitWan(10, 8));
assert.equal(wasmCalc.calc_calc_benefit_rate('10', '2'), tsCalc.calcBenefitRate(10, 2));
assert.deepEqual(
  JSON.parse(wasmCalc.calc_derive_cost_row_json(JSON.stringify({ materialName: '钢材', qty: 2, incomePrice: 5000, planPrice: 4000 }))),
  tsCalc.deriveCostRow({ materialName: '钢材', qty: 2, incomePrice: 5000, planPrice: 4000 }),
);
assert.deepEqual(
  JSON.parse(wasmCalc.calc_lowest_price_suppliers_json(JSON.stringify([null, { unit: 'A', totalPrice: 50 }]))),
  tsCalc.lowestPriceSuppliers([null, { unit: 'A', totalPrice: 50 }]),
);
assert.deepEqual(
  JSON.parse(wasmCalc.calc_summarize_cost_json(JSON.stringify([null, { income: 100, cost: 80 }]))),
  tsCalc.summarizeCost([null, { income: 100, cost: 80 }]),
);
assert.deepEqual(
  JSON.parse(wasmCalc.calc_cost_rows_from_total_list_json(JSON.stringify([null, { materialName: '水泥', qty: 10, incomePrice: 1000, planPrice: 800 }]))),
  tsCalc.costRowsFromTotalList([null, { materialName: '水泥', qty: 10, incomePrice: 1000, planPrice: 800 }]),
);
assert.equal(wasmCalc.calc_is_yes_flag('Y'), tsCalc.isYesFlag('Y'));
assert.equal(wasmCalc.calc_is_procurement_task_type('PURCHASE'), tsCalc.isProcurementTaskType('PURCHASE'));

// 7. cms-offline full exports & boundary checks
assert.equal(wasmOffline.off_judge(1, 1, true), 0); // JUDGE_OK
assert.equal(wasmOffline.off_judge(1, 2, true), 1); // JUDGE_VERSION_CONFLICT
assert.equal(wasmOffline.off_judge(1, 1, false), 2); // JUDGE_NOT_FOUND
assert.equal(wasmOffline.off_judge(1, 1.5, true), 3); // JUDGE_INVALID
assert.equal(wasmOffline.off_judge_create(false), 0);
assert.equal(wasmOffline.off_judge_create(true), 1);
assert.equal(wasmOffline.off_pick_default(2000, 1000), 1); // PICK_MINE
assert.equal(wasmOffline.off_pick_default(1000, 1000), -1); // PICK_MANUAL
assert.equal(wasmOffline.off_clock_monotonic(100, 100), true);
assert.equal(wasmOffline.off_clock_monotonic(200, 100), false);
assert.equal(wasmOffline.off_clock_offset(1500, 1000), 500);
assert.equal(wasmOffline.off_clock_adjusted_now(1000, 500), 1500);
assert.equal(wasmOffline.off_clock_suspicious(1000, 0, 1000, 60000), false);
assert.equal(wasmOffline.off_offset_looks_suspicious(1, 0), true);
assert.equal(wasmOffline.off_offset_looks_suspicious(300000, undefined), false);
assert.equal(wasmOffline.off_next_round(2147483647), 2147483647);
assert.equal(wasmOffline.off_last_round_index(new Int32Array([1, 3, 2])), 1);
assert.equal(wasmOffline.off_is_idempotent_hit('APPLIED'), true);
assert.equal(wasmOffline.off_claim_state('u1', 2000, 1000, 'u1'), 1); // CLAIM_OWNED
assert.equal(wasmOffline.off_claim_state('u1', 2000, 1000, 'u2'), 2); // CLAIM_HELD
assert.equal(wasmOffline.off_claim_alive(2000, 1000), true);
assert.equal(wasmOffline.off_claim_renew_expires_at(1000, Infinity), 61000);
assert.equal(wasmOffline.off_normalize_op('create'), 'CREATE');
assert.equal(wasmOffline.off_make_idempotency_key('d', 'e', '1', 'n'), 'd:e:1:n');
assert.equal(wasmOffline.off_local_status_for('APPLIED'), 'SENT');
const enqueuedJson = wasmOffline.off_to_enqueue_intent_json(JSON.stringify({
  deviceId: 'd1', entityType: 'Contract', entityId: 'c1', op: 'CREATE', clientAt: 1000, nonce: 'n1',
}), undefined);
assert.ok(enqueuedJson);
const enqueued = JSON.parse(enqueuedJson);
assert.equal(enqueued.idempotencyKey, 'd1:Contract:c1:n1');
assert.equal(wasmOffline.off_to_enqueue_intent_json(JSON.stringify({
  deviceId: 'd1', entityType: 'Contract', entityId: 'c1', op: 'CREATE', clientAt: null,
}), undefined), undefined);
const wire = JSON.parse(wasmOffline.off_to_wire_intent_json(enqueuedJson));
assert.equal(wire.op, 'CREATE');
const minimalPending = [
  { id: '2', clientAt: 20, status: 'PENDING', extra: 'keep' },
  { id: '1', clientAt: 10, status: 'PENDING' },
  { id: '3', clientAt: 5, status: 'SENT' },
];
const orderedWasm = JSON.parse(wasmOffline.off_order_pending_json(JSON.stringify(minimalPending)));
assert.equal(orderedWasm.length, 2);
assert.equal(orderedWasm[0].id, '1');
assert.equal(orderedWasm[1].extra, 'keep');

console.log('[parity] all 49 cms-calc + 20 cms-offline WASM parity assertions passed');
