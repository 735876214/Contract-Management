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

// 1. fmtAmount rounding parity (8.165 -> 8.17)
assert.equal(wasmCalc.calc_fmt_amount('8.165'), tsCalc.fmtAmount(8.165));
assert.equal(wasmCalc.calc_fmt_amount('1234.5'), tsCalc.fmtAmount(1234.5));

// 2. procurement JSON with null array elements
const lowestWasm = JSON.parse(wasmCalc.calc_lowest_price_suppliers_json(JSON.stringify([null, { unit: 'A', totalPrice: 50 }])));
const lowestTs = tsCalc.lowestPriceSuppliers([null, { unit: 'A', totalPrice: 50 }]);
assert.deepEqual(lowestWasm, lowestTs);

const sumCostWasm = JSON.parse(wasmCalc.calc_summarize_cost_json(JSON.stringify([null, { income: 100, cost: 80 }])));
const sumCostTs = tsCalc.summarizeCost([null, { income: 100, cost: 80 }]);
assert.deepEqual(sumCostWasm, sumCostTs);

const totalRowsWasm = JSON.parse(wasmCalc.calc_cost_rows_from_total_list_json(JSON.stringify([null, { materialName: '水泥', qty: 10, incomePrice: 1000, planPrice: 800 }])));
const totalRowsTs = tsCalc.costRowsFromTotalList([null, { materialName: '水泥', qty: 10, incomePrice: 1000, planPrice: 800 }]);
assert.deepEqual(totalRowsWasm, totalRowsTs);

// 3. finiteOr
assert.equal(wasmCalc.calc_finite_or('12.5', 0), tsCalc.finiteOr('12.5', 0));
assert.equal(wasmCalc.calc_finite_or('NaN', 99), tsCalc.finiteOr(NaN, 99));

// 4. off_order_pending_json minimal generic + extra fields
const minimalPending = [
  { id: '2', clientAt: 20, status: 'PENDING', extra: 'keep' },
  { id: '1', clientAt: 10, status: 'PENDING' },
  { id: '3', clientAt: 5, status: 'SENT' },
];
const orderedWasm = JSON.parse(wasmOffline.off_order_pending_json(JSON.stringify(minimalPending)));
assert.equal(orderedWasm.length, 2);
assert.equal(orderedWasm[0].id, '1');
assert.equal(orderedWasm[1].id, '2');
assert.equal(orderedWasm[1].extra, 'keep');

// 5. off_offset_looks_suspicious with explicit 0 tolerance vs default
assert.equal(wasmOffline.off_offset_looks_suspicious(1, 0), true);
assert.equal(wasmOffline.off_offset_looks_suspicious(0, 0), false);
assert.equal(wasmOffline.off_offset_looks_suspicious(300000, undefined), false);
assert.equal(wasmOffline.off_offset_looks_suspicious(300001, undefined), true);

console.log('[parity] all WASM-vs-TS parity assertions passed');
