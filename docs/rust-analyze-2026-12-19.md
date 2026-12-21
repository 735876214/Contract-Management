# Rust migration plan: Contract-Management (TypeScript/JavaScript)

9 packages, 567 source files (92161 lines), 199 test files, 103 UI files, grouped into 117 units.

| Ready | Caution | Blocked | Keep in source language |
| ---: | ---: | ---: | ---: |
| 56 | 42 | 2 | 17 |

> 1 file had parse errors: units that hold one have partial results, and are marked caution unless they were already blocked or kept.

## Start here

Check runtime dependencies and side effects before porting. Priority combines readiness, loops, tests and size. Test counts show direct runtime imports.

| # | Unit | Status | Next step | Lines | Priority | Readiness | Tests | Bridge | Main risks |
| ---: | --- | --- | --- | ---: | ---: | ---: | ---: | --- | --- |
| 1 | `packages/calc/money.js` | ready | record | 96 | 65 | 83 | 0 | wasm-bindgen | String offsets and slicing (2); Reflection and prototypes (1); Number semantics (2) |
| 2 | `packages/calc/procurement-status.js` | ready | record | 32 | 61 | 100 | 0 | wasm-bindgen | Reflection and prototypes (1) |
| 3 | `packages/calc/numeric.js` | ready | record | 19 | 56 | 92 | 0 | wasm-bindgen | Reflection and prototypes (1) |
| 4 | `server/src/modules/ai-core/agent/` | ready | record | 93 | 79 | 91 | 1 | napi-rs | String offsets and slicing (2); Insertion-ordered maps and object keys (2); Dynamic typing (1) |
| 5 | `packages/calc/src/money.ts` | ready | record | 76 | 68 | 85 | 0 | wasm-bindgen | String offsets and slicing (2); Number semantics (2) |
| 6 | `server/src/modules/ai-core/dataset/` | ready | record | 518 | 66 | 82 | 3 | napi-rs | String offsets and slicing (1); Insertion-ordered maps and object keys (3); Callback-shaped APIs (1) |
| 7 | `mcp/src/resources.ts` | ready | record | 219 | 65 | 94 | 0 | napi-rs | Insertion-ordered maps and object keys (1); Exceptions (1) |
| 8 | `mcp/src/prompts.ts` | ready | record | 41 | 63 | 100 | 0 | napi-rs | Exceptions (1) |
| 9 | `mcp/src/context.ts` | ready | record | 39 | 62 | 100 | 0 | napi-rs | Exceptions (1) |
| 10 | `web/src/plugins/generated/` | ready | record | 81 | 60 | 94 | 0 | wasm-bindgen | Exceptions (1) |

### `packages/calc/money.js`

96 lines in 1 file, full import wave 0, priority 65, readiness 83, bridge **wasm-bindgen**.

- Leaf: imports no other unit.
- Portable code: wasm-bindgen keeps it running in browsers and Node. It needs the wasm32-unknown-unknown target and wasm-bindgen; `bridge --kind napi` runs with what Node already has.
- String offsets and slicing x2: `packages/calc/money.js:19`
- Reflection and prototypes x1: `packages/calc/money.js:10`
- Number semantics x2: `packages/calc/money.js:74`, `packages/calc/money.js:112`

### `packages/calc/procurement-status.js`

32 lines in 1 file, full import wave 0, priority 61, readiness 100, bridge **wasm-bindgen**.

- Leaf: imports no other unit.
- Portable code: wasm-bindgen keeps it running in browsers and Node. It needs the wasm32-unknown-unknown target and wasm-bindgen; `bridge --kind napi` runs with what Node already has.
- Reflection and prototypes x1: `packages/calc/procurement-status.js:12`

### `packages/calc/numeric.js`

19 lines in 1 file, full import wave 0, priority 56, readiness 92, bridge **wasm-bindgen**.

- Leaf: imports no other unit.
- Portable code: wasm-bindgen keeps it running in browsers and Node. It needs the wasm32-unknown-unknown target and wasm-bindgen; `bridge --kind napi` runs with what Node already has.
- Reflection and prototypes x1: `packages/calc/numeric.js:7`

### `server/src/modules/ai-core/agent/`

93 lines in 1 file, full import wave 0, priority 79, readiness 91, bridge **napi-rs**.

- Leaf: imports no other unit.
- 1 test file imports it directly.
- String offsets and slicing x2: `server/src/modules/ai-core/agent/agent-framework.ts:131`, `server/src/modules/ai-core/agent/agent-framework.ts:134`
- Insertion-ordered maps and object keys x2: `server/src/modules/ai-core/agent/agent-framework.ts:121`
- Dynamic typing x1: `server/src/modules/ai-core/agent/agent-framework.ts:121`
- Number semantics x8: `server/src/modules/ai-core/agent/agent-framework.ts:131`, `server/src/modules/ai-core/agent/agent-framework.ts:132`, `server/src/modules/ai-core/agent/agent-framework.ts:134`
- JSON round-trips x1: `server/src/modules/ai-core/agent/agent-framework.ts:113`

### `packages/calc/src/money.ts`

76 lines in 1 file, full import wave 0, priority 68, readiness 85, bridge **wasm-bindgen**.

- Leaf: imports no other unit.
- Portable code: wasm-bindgen keeps it running in browsers and Node. It needs the wasm32-unknown-unknown target and wasm-bindgen; `bridge --kind napi` runs with what Node already has.
- String offsets and slicing x2: `packages/calc/src/money.ts:16`
- Number semantics x2: `packages/calc/src/money.ts:69`, `packages/calc/src/money.ts:106`

## Public API

What each package exports from its entry files. Within comparable runtime stages, Start here favors units that expose a bridgeable public API.

- `@cms/calc`: 54 public exports; 41 can cross the bridge as declared: `amountToChineseCapital`, `auditedAmountOf`, `calcAmount`, `calcBenefitRate`, `calcBenefitWan`, `calcCostWan`, `calcIncomeWan`, `calcPriceWithTax` and 33 more; 13 cannot: `canonicalMonthKey` (checks `instanceof`: class identity does not survive the bridge), `costRowsFromTotalList` (uses `TotalListRowLike`, a type the bridge cannot see through: a class or library type crosses as a plain JSON object), `defaultFinalPrice` (uses `PriceSupplierLike`, a type the bridge cannot see through: a class or library type crosses as a plain JSON object) and 10 more.
- `cms-calc`: 21 public exports; 19 can cross the bridge as declared: `calc_amount_to_chinese_capital`, `calc_calc_amount`, `calc_calc_benefit_rate`, `calc_calc_benefit_wan`, `calc_calc_cost_wan`, `calc_calc_income_wan`, `calc_calc_price_with_tax`, `calc_calc_rate_nullable` and 11 more; 2 cannot: `default` (uses `InitInput`, a type the bridge cannot see through: a class or library type crosses as a plain JSON object), `initSync` (prints (`console.warn`): the recording only compares return values, not output).
- `cms-csv`: 3 public exports; 1 can cross the bridge as declared: `parse_csv`; 2 cannot: `default` (uses `InitInput`, a type the bridge cannot see through: a class or library type crosses as a plain JSON object), `initSync` (prints (`console.warn`): the recording only compares return values, not output).

## Why these picks, and what is left to decide

- `packages/calc/money.js`: Pick 1 of 10: priority 65, readiness 83, 96 lines, status ready. Runtime wave 0. Defines 4 public exports of `@cms/calc` that can cross the bridge. Trace a public call such as `amountToChineseCapital`. Record representative inputs and expected outputs before porting.
  - Look at `packages/calc/money.js:65`, `packages/calc/money.js:19`.
- `packages/calc/procurement-status.js`: Pick 2 of 10: priority 61, readiness 100, 32 lines, status ready. Runtime wave 0. Defines 1 public export of `@cms/calc` that can cross the bridge. Trace a public call such as `isProcurementTaskType`. Record representative inputs and expected outputs before porting.
  - Look at `packages/calc/procurement-status.js:16`.
- `packages/calc/numeric.js`: Pick 3 of 10: priority 56, readiness 92, 19 lines, status ready. Runtime wave 0. Defines 3 public exports of `@cms/calc` that can cross the bridge. Trace a public call such as `finiteOr`. Record representative inputs and expected outputs before porting.
  - 1 of 4 exports cannot cross the bridge as declared: `bridge` keeps it in the original and says why.
  - Look at `packages/calc/numeric.js:31`.
- `server/src/modules/ai-core/agent/`: Pick 4 of 10: priority 79, readiness 91, 93 lines, status ready. Runtime wave 0. Record representative inputs and expected outputs before porting.
  - 2 of 5 exports cannot cross the bridge as declared: `bridge` keeps them in the original and says why.
  - Look at `server/src/modules/ai-core/agent/agent-framework.ts:131`, `server/src/modules/ai-core/agent/agent-framework.ts:134`.
- `packages/calc/src/money.ts`: Pick 5 of 10: priority 68, readiness 85, 76 lines, status ready. Runtime wave 0. Record representative inputs and expected outputs before porting.
  - Within 2 priority points of `server/src/modules/ai-core/dataset/`: the scores do not tell them apart. Ask which the user needs first.
  - Look at `packages/calc/src/money.ts:16`.
- `server/src/modules/ai-core/dataset/`: Pick 6 of 10: priority 66, readiness 82, 518 lines, status ready. Runtime wave 0. Record representative inputs and expected outputs before porting.
  - Within 1 priority points of `mcp/src/resources.ts`: the scores do not tell them apart. Ask which the user needs first.
  - 1 of 4 exports cannot cross the bridge as declared: `bridge` keeps it in the original and says why.
  - Look at `server/src/modules/ai-core/dataset/dataset-registry.ts:329`.
- `mcp/src/resources.ts`: Pick 7 of 10: priority 65, readiness 94, 219 lines, status ready. Runtime wave 0. Record representative inputs and expected outputs before porting.
  - Within 2 priority points of `mcp/src/prompts.ts`: the scores do not tell them apart. Ask which the user needs first.
- `mcp/src/prompts.ts`: Pick 8 of 10: priority 63, readiness 100, 41 lines, status ready. Runtime wave 0. Record representative inputs and expected outputs before porting.
  - Within 1 priority points of `mcp/src/context.ts`: the scores do not tell them apart. Ask which the user needs first.
- `mcp/src/context.ts`: Pick 9 of 10: priority 62, readiness 100, 39 lines, status ready. Runtime wave 0. Record representative inputs and expected outputs before porting.
  - Within 2 priority points of `web/src/plugins/generated/`: the scores do not tell them apart. Ask which the user needs first.
- `web/src/plugins/generated/`: Pick 10 of 10: priority 60, readiness 94, 81 lines, status ready. Runtime wave 0. Record representative inputs and expected outputs before porting.
- `server/prisma/`: Defer this unit until the checks below are resolved. Runtime wave 3. Check `server/prisma/templates/`, `server/src/common/`, `server/src/constants/`, `server/src/seed-data.ts` first.
  - Runtime dependency `server/src/common/`. `parseCsv` is defined twice. Rename one export. If they are in separate files, you can bridge a file alone.
  - Runtime dependency `server/src/common/`. Resolve the blocker or isolate this dependency behind a data-only interface.
  - Runtime dependency `server/src/common/`. Locate the imported workspace entry point and verify its contract first.
  - Runtime dependency `server/src/common/`. Trace one entry through the cycle and test that boundary before splitting it.
  - Check for shared state on this path. Compare repeated calls and a fresh run.
  - Check for time or randomness on this path. Pin those inputs before recording.
  - No Rust crate is known for `@node-rs/bcrypt`: find one, or port it first.
  - Look at `server/src/common/calc/csv-engine.ts:45`, `server/src/common/utils/csv-parse.ts:27`, `server/prisma/seed.ts:122`, `server/prisma/word-template-helpers.ts:32`, `server/prisma/seed.ts:208`.
- `server/src/app.module.ts`: Defer this unit until the checks below are resolved. Runtime wave 13. Check `server/src/common/`, `server/src/common/redis/`, `server/src/constants/`, `server/src/modules/ai/` and 24 more first.
  - Runtime dependency `server/src/common/`. `parseCsv` is defined twice. Rename one export. If they are in separate files, you can bridge a file alone.
  - Runtime dependency `server/src/common/`. Resolve the blocker or isolate this dependency behind a data-only interface.
  - Runtime dependency `server/src/common/`. Locate the imported workspace entry point and verify its contract first.
  - Runtime dependency `server/src/common/`. Trace one entry through the cycle and test that boundary before splitting it.
  - Runtime dependency `server/src/common/`. Check for shared state on this path. Compare repeated calls and a fresh run.
  - Runtime dependency `server/src/common/`. Check for time or randomness on this path. Pin those inputs before recording.
  - Runtime dependency `server/src/modules/ai-insight/`. Compare arguments after each call as well as the return value.
  - No Rust crate is known for `@nestjs/common`, `@nestjs/config`: find one, or port them first.
  - Look at `server/src/common/calc/csv-engine.ts:45`, `server/src/common/utils/csv-parse.ts:27`, `server/src/common/calc/calc-engine.ts:19`, `server/src/common/health.controller.ts:20`, `server/src/modules/ai-insight/analytics/workbook-builder.ts:24`.
- `server/src/constants/`: Defer this unit until the checks below are resolved. Runtime wave 2. The import cycle includes `server/src/modules/auth/`, `server/src/modules/system/`, `server/src/plugins/`, `server/src/plugins/dev-example/` and 1 more. Check `server/src/common/`, `server/src/common/redis/` first.
  - Runtime dependency `server/src/common/`. `parseCsv` is defined twice. Rename one export. If they are in separate files, you can bridge a file alone.
  - Runtime dependency `server/src/common/`. Resolve the blocker or isolate this dependency behind a data-only interface.
  - Locate the imported workspace entry point and verify its contract first.
  - Trace one entry through the cycle and test that boundary before splitting it.
  - Check for shared state on this path. Compare repeated calls and a fresh run.
  - Check for time or randomness on this path. Pin those inputs before recording.
  - No Rust crate is known for `@nestjs/common`, `@nestjs/config`, `@nestjs/jwt`, `@nestjs/passport`, `@node-rs/bcrypt`, `class-validator`, `passport-jwt`: find one, or port them first.
  - 30 of 58 exports cannot cross the bridge as declared: `bridge` keeps them in the original and says why.
  - Look at `server/src/common/calc/csv-engine.ts:45`, `server/src/common/utils/csv-parse.ts:27`, `server/src/modules/auth/auth.controller.ts:97`, `server/src/modules/auth/login-throttle.ts:54`, `server/src/constants/mcpAudit.ts:52`.
- `server/src/domain/`: Defer this unit until the checks below are resolved. Runtime wave 3. Check `server/src/common/`, `server/src/constants/` first.
  - Runtime dependency `server/src/common/`. `parseCsv` is defined twice. Rename one export. If they are in separate files, you can bridge a file alone.
  - Runtime dependency `server/src/common/`. Resolve the blocker or isolate this dependency behind a data-only interface.
  - Locate the imported workspace entry point and verify its contract first.
  - Runtime dependency `server/src/common/`. Verify the external package boundary before choosing a Rust replacement.
  - Runtime dependency `server/src/common/`. Trace one entry through the cycle and test that boundary before splitting it.
  - Runtime dependency `server/src/common/`. Check for shared state on this path. Compare repeated calls and a fresh run.
  - Check for time or randomness on this path. Pin those inputs before recording.
  - 6 of 22 exports cannot cross the bridge as declared: `bridge` keeps them in the original and says why.
  - Look at `server/src/common/calc/csv-engine.ts:45`, `server/src/common/utils/csv-parse.ts:27`, `server/src/common/calc/calc-engine.ts:19`, `server/src/domain/milestone.ts:16`, `server/src/domain/milestone.ts:17`.
- `server/src/modules/ai-core/`: Defer this unit until the checks below are resolved. Runtime wave 5. The import cycle includes `server/src/modules/ai-core/search/`. Check `server/src/common/`, `server/src/common/crypto/`, `server/src/modules/ai-core/common/` first.
  - Runtime dependency `server/src/common/`. `parseCsv` is defined twice. Rename one export. If they are in separate files, you can bridge a file alone.
  - Runtime dependency `server/src/common/`. Resolve the blocker or isolate this dependency behind a data-only interface.
  - Runtime dependency `server/src/common/`. Locate the imported workspace entry point and verify its contract first.
  - Trace one entry through the cycle and test that boundary before splitting it.
  - Check for shared state on this path. Compare repeated calls and a fresh run.
  - Check for time or randomness on this path. Pin those inputs before recording.
  - No Rust crate is known for `@nestjs/common`, `exceljs`, `jszip`: find one, or port them first.
  - 21 of 67 exports cannot cross the bridge as declared: `bridge` keeps them in the original and says why.
  - Look at `server/src/common/calc/csv-engine.ts:45`, `server/src/common/utils/csv-parse.ts:27`, `server/src/modules/ai-core/ai-setting.service.ts:129`, `server/src/modules/ai-core/ai-quota.ts:36`, `server/src/modules/ai-core/ai-prompt.ts:63`.
- `deferred`: 33 more units deferred due to parse errors, export name collisions or dependencies marked keep or blocked.
- `seam`: `canonicalMonthKey` is public API of `@cms/calc` but cannot cross the bridge as declared: checks `instanceof`: class identity does not survive the bridge.
  - Which data-only function to bridge in its place: one that takes plain values (strings, numbers, plain objects) and calls it. Agree on its signature with the user.
  - Look at `packages/calc/aggregate.js:34`.
- `seam`: `costRowsFromTotalList` is public API of `@cms/calc` but cannot cross the bridge as declared: uses `TotalListRowLike`, a type the bridge cannot see through: a class or library type crosses as a plain JSON object.
  - Which data-only function to bridge in its place: one that takes plain values (strings, numbers, plain objects) and calls it. Agree on its signature with the user.
  - Look at `packages/calc/procurement.js:105`.
- `seam`: `defaultFinalPrice` is public API of `@cms/calc` but cannot cross the bridge as declared: uses `PriceSupplierLike`, a type the bridge cannot see through: a class or library type crosses as a plain JSON object.
  - Which data-only function to bridge in its place: one that takes plain values (strings, numbers, plain objects) and calls it. Agree on its signature with the user.
  - Look at `packages/calc/procurement.js:41`.
- `seam`: `deriveCostRow` is public API of `@cms/calc` but cannot cross the bridge as declared: uses `CostRowLike`, a type the bridge cannot see through: a class or library type crosses as a plain JSON object.
  - Which data-only function to bridge in its place: one that takes plain values (strings, numbers, plain objects) and calls it. Agree on its signature with the user.
  - Look at `packages/calc/procurement.js:87`.
- `seam`: `groupSumByMonth` is public API of `@cms/calc` but cannot cross the bridge as declared: uses `T`, a type the bridge cannot see through: a class or library type crosses as a plain JSON object.
  - Which data-only function to bridge in its place: one that takes plain values (strings, numbers, plain objects) and calls it. Agree on its signature with the user.
  - Look at `packages/calc/aggregate.js:54`.
- `seam`: 12 more public functions or classes need separate handling. See `seam` in `--json` for the reasons.

## Order by package

The full import wave includes type-only dependencies. Use the runtime plan under Start here for port order.

### 1. Contract-Management (`.`, node, 0 test files)

| Full import wave | Unit | Status | Lines | Readiness | Bridge | Main risks |
| ---: | --- | --- | ---: | ---: | --- | --- |
| 0 | `rust/` | ready | 34 | 95 | napi-rs | State outside the arguments (globals, environment) (3) |
| 0 | `scripts/` | caution | 2883 | 0 | napi-rs | String offsets and slicing (91); Regex features the `regex` crate lacks (46) |

### 2. cms-mcp-server (`mcp`, node, 4 test files)

| Full import wave | Unit | Status | Lines | Readiness | Bridge | Main risks |
| ---: | --- | --- | ---: | ---: | --- | --- |
| 0 | `mcp/src/context.ts` | ready | 39 | 100 | napi-rs | Exceptions (1) |
| 0 | `mcp/src/generated/` | ready | 35 | 100 | napi-rs | - |
| 0 | `mcp/src/prompts.ts` | ready | 41 | 100 | napi-rs | Exceptions (1) |
| 0 | `mcp/src/config.ts` | caution | 37 | 96 | napi-rs | State outside the arguments (globals, environment) (1) |
| 0 | `mcp/src/resources.ts` | ready | 219 | 94 | napi-rs | Insertion-ordered maps and object keys (1); Exceptions (1) |
| 1 | `mcp/src/cms-client.ts` | ready | 311 | 50 | napi-rs | String offsets and slicing (7); Async and promises (47) |
| 2 | `mcp/src/server.ts` | caution | 489 | 61 | napi-rs | Regex features the `regex` crate lacks (1); Async and promises (40) |
| 3 | `mcp/src/index.ts` | ready | 185 | 67 | napi-rs | String offsets and slicing (2); Async and promises (10) |

### 3. @cms/calc (`packages/calc`, portable, 7 test files)

| Full import wave | Unit | Status | Lines | Readiness | Bridge | Main risks |
| ---: | --- | --- | ---: | ---: | --- | --- |
| 0 | `packages/calc/procurement-status.js` | ready | 32 | 100 | wasm-bindgen | Reflection and prototypes (1) |
| 0 | `packages/calc/src/procurement-status.ts` | caution | 31 | 100 | wasm-bindgen | - |
| 0 | `packages/calc/build.mjs` | ready | 51 | 97 | napi-rs | State outside the arguments (globals, environment) (5); Exceptions (1) |
| 0 | `packages/calc/numeric.js` | ready | 19 | 92 | wasm-bindgen | Reflection and prototypes (1) |
| 0 | `packages/calc/src/numeric.ts` | ready | 12 | 88 | wasm-bindgen | Dynamic typing (3); Callback-shaped APIs (1) |
| 0 | `packages/calc/src/money.ts` | ready | 76 | 85 | wasm-bindgen | String offsets and slicing (2); Number semantics (2) |
| 0 | `packages/calc/money.js` | ready | 96 | 83 | wasm-bindgen | String offsets and slicing (2); Reflection and prototypes (1) |
| 0 | `packages/calc/src/time.ts` | ready | 88 | 61 | wasm-bindgen | Date parsing (16); Regex features the `regex` crate lacks (4) |
| 0 | `packages/calc/time.js` | ready | 121 | 60 | wasm-bindgen | Date parsing (16); Regex features the `regex` crate lacks (4) |
| 1 | `packages/calc/rate.js` | ready | 19 | 100 | wasm-bindgen | Reflection and prototypes (1) |
| 1 | `packages/calc/src/rate.ts` | ready | 13 | 100 | wasm-bindgen | - |
| 1 | `packages/calc/src/format.ts` | ready | 19 | 97 | wasm-bindgen | Intl and locale-aware strings (1); Number semantics (1) |
| 1 | `packages/calc/format.js` | ready | 28 | 95 | wasm-bindgen | Intl and locale-aware strings (1); Reflection and prototypes (1) |
| 1 | `packages/calc/aggregate.js` | ready | 93 | 79 | wasm-bindgen | Date parsing (3); String offsets and slicing (1) |
| 1 | `packages/calc/src/amounts.ts` | ready | 79 | 79 | wasm-bindgen | String offsets and slicing (9); Regex features the `regex` crate lacks (2) |
| 1 | `packages/calc/amounts.js` | ready | 104 | 76 | wasm-bindgen | String offsets and slicing (9); Regex features the `regex` crate lacks (2) |
| 1 | `packages/calc/src/aggregate.ts` | ready | 89 | 71 | wasm-bindgen | Date parsing (3); String offsets and slicing (1) |
| 2 | `packages/calc/src/procurement.ts` | ready | 84 | 100 | wasm-bindgen | - |
| 2 | `packages/calc/procurement.js` | ready | 75 | 99 | wasm-bindgen | Reflection and prototypes (1) |
| 3 | `packages/calc/src/index.ts` | ready | 9 | 100 | wasm-bindgen | - |
| 3 | `packages/calc/index.js` | ready | 25 | 96 | wasm-bindgen | Reflection and prototypes (2); Dynamic typing (1) |

### 4. cms-calc (`packages/calc/wasm/calc`, portable, 0 test files)

| Full import wave | Unit | Status | Lines | Readiness | Bridge | Main risks |
| ---: | --- | --- | ---: | ---: | --- | --- |
| 0 | `packages/calc/wasm/calc-node/cms_calc.js` | ready | 341 | 69 | napi-rs | String offsets and slicing (2); State outside the arguments (globals, environment) (5) |
| 0 | `packages/calc/wasm/calc/cms_calc.js` | ready | 410 | 52 | wasm-bindgen | String offsets and slicing (2); State outside the arguments (globals, environment) (15) |

### 5. cms-calc (`packages/calc/wasm/calc-node`, node, 0 test files)

| Full import wave | Unit | Status | Lines | Readiness | Bridge | Main risks |
| ---: | --- | --- | ---: | ---: | --- | --- |
| 0 | `packages/calc/wasm/calc-node/cms_calc.js` | ready | 341 | 69 | napi-rs | String offsets and slicing (2); State outside the arguments (globals, environment) (5) |
| 0 | `packages/calc/wasm/calc/cms_calc.js` | ready | 410 | 52 | wasm-bindgen | String offsets and slicing (2); State outside the arguments (globals, environment) (15) |

### 6. cms-csv (`packages/calc/wasm/csv`, portable, 0 test files)

| Full import wave | Unit | Status | Lines | Readiness | Bridge | Main risks |
| ---: | --- | --- | ---: | ---: | --- | --- |
| 0 | `packages/calc/wasm/csv-node/cms_csv.js` | ready | 96 | 79 | napi-rs | String offsets and slicing (2); State outside the arguments (globals, environment) (3) |
| 0 | `packages/calc/wasm/csv/cms_csv.js` | ready | 182 | 61 | wasm-bindgen | String offsets and slicing (2); State outside the arguments (globals, environment) (12) |

### 7. cms-csv (`packages/calc/wasm/csv-node`, node, 0 test files)

| Full import wave | Unit | Status | Lines | Readiness | Bridge | Main risks |
| ---: | --- | --- | ---: | ---: | --- | --- |
| 0 | `packages/calc/wasm/csv-node/cms_csv.js` | ready | 96 | 79 | napi-rs | String offsets and slicing (2); State outside the arguments (globals, environment) (3) |
| 0 | `packages/calc/wasm/csv/cms_csv.js` | ready | 182 | 61 | wasm-bindgen | String offsets and slicing (2); State outside the arguments (globals, environment) (12) |

### 8. cms-server (`server`, node, 195 test files, uses @cms/calc)

| Full import wave | Unit | Status | Lines | Readiness | Bridge | Main risks |
| ---: | --- | --- | ---: | ---: | --- | --- |
| 0 | `server/src/seed-data.ts` | ready | 274 | 94 | napi-rs | - |
| 0 | `server/prisma/templates/` | ready | 311 | 92 | napi-rs | Async and promises (9); Insertion-ordered maps and object keys (1) |
| 0 | `server/src/cluster.ts` | caution | 35 | 92 | napi-rs | State outside the arguments (globals, environment) (2); Callback-shaped APIs (1) |
| 0 | `server/src/common/crypto/` | ready | 93 | 92 | napi-rs | String offsets and slicing (1); State outside the arguments (globals, environment) (4) |
| 0 | `server/src/modules/ai-core/agent/` | ready | 93 | 91 | napi-rs | String offsets and slicing (2); Insertion-ordered maps and object keys (2) |
| 0 | `server/src/prisma/` | ready | 25 | 91 | napi-rs | Async and promises (4); Class inheritance (1) |
| 0 | `server/src/common/http/` | caution | 40 | 86 | napi-rs | Insertion-ordered maps and object keys (1) |
| 0 | `server/src/modules/ai-core/dataset/` | ready | 518 | 82 | napi-rs | String offsets and slicing (1); Insertion-ordered maps and object keys (3) |
| 0 | `server/src/assets/` | ready | 832 | 79 | napi-rs | - |
| 0 | `server/src/common/redis/` | ready | 247 | 62 | napi-rs | String offsets and slicing (2); Async and promises (40) |
| 1 | `server/src/common/` | blocked | 3352 | 0 | napi-rs | String offsets and slicing (66); Regex features the `regex` crate lacks (27) |
| 2 | `server/src/common/filters/` | caution | 48 | 93 | napi-rs | Dynamic typing (3) |
| 2 | `server/src/modules/file/` | ready | 246 | 70 | napi-rs | String offsets and slicing (1); Regex features the `regex` crate lacks (1) |
| 2 | `server/src/modules/subcontractor/` | ready | 345 | 61 | napi-rs | Async and promises (53); Dynamic typing (23) |
| 2 | `server/src/modules/other-project/` | ready | 288 | 59 | napi-rs | Regex features the `regex` crate lacks (1); Async and promises (41) |
| 2 | `server/src/modules/supplier/` | ready | 388 | 55 | napi-rs | Async and promises (41); Dynamic typing (23) |
| 2 | `server/src/modules/repayment/` | ready | 320 | 53 | napi-rs | String offsets and slicing (3); Date parsing (2) |
| 2 | `server/src/modules/dict/` | caution | 539 | 33 | napi-rs | Async and promises (91); Dynamic typing (36) |
| 2 | `server/src/constants/` | caution | 2203 | 0 | napi-rs | String offsets and slicing (8); Regex features the `regex` crate lacks (3) |
| 3 | `server/src/modules/ai-fill/agent/` | caution | 67 | 90 | napi-rs | Dynamic typing (2); Async and promises (2) |
| 3 | `server/src/seed.ts` | caution | 475 | 68 | napi-rs | Async and promises (68); Insertion-ordered maps and object keys (4) |
| 3 | `server/src/common/interceptors/` | caution | 198 | 66 | napi-rs | String offsets and slicing (3); Regex features the `regex` crate lacks (1) |
| 3 | `server/src/modules/project/` | ready | 443 | 52 | napi-rs | Date parsing (2); Async and promises (49) |
| 3 | `server/src/domain/` | caution | 414 | 43 | napi-rs | Date parsing (20); Regex features the `regex` crate lacks (1) |
| 3 | `server/src/modules/daily-report/` | caution | 731 | 35 | napi-rs | String offsets and slicing (2); Async and promises (74) |
| 3 | `server/prisma/` | caution | 533 | 34 | napi-rs | Date parsing (40); Async and promises (66) |
| 3 | `server/src/modules/labor/` | caution | 541 | 32 | napi-rs | Date parsing (3); String offsets and slicing (1) |
| 3 | `server/src/modules/template/` | caution | 612 | 24 | napi-rs | Intl and locale-aware strings (2); String offsets and slicing (1) |
| 4 | `server/src/modules/asset/` | caution | 488 | 47 | napi-rs | Date parsing (2); Async and promises (44) |
| 4 | `server/src/modules/ai-core/common/` | caution | 335 | 23 | napi-rs | Date parsing (37); String offsets and slicing (10) |
| 4 | `server/src/modules/doc-template/` | caution | 497 | 22 | napi-rs | String offsets and slicing (5); Regex features the `regex` crate lacks (5) |
| 4 | `server/src/modules/cost/` | caution | 1322 | 5 | napi-rs | String offsets and slicing (2); Regex features the `regex` crate lacks (2) |
| 5 | `server/src/modules/ai-insight/review/` | caution | 130 | 84 | napi-rs | Date parsing (4); Regex features the `regex` crate lacks (2) |
| 5 | `server/src/modules/ai-core/` | caution | 2090 | 0 | napi-rs | String offsets and slicing (39); Regex features the `regex` crate lacks (16) |
| 6 | `server/src/modules/ai-insight/intent/` | ready | 390 | 57 | napi-rs | String offsets and slicing (8); Regex features the `regex` crate lacks (3) |
| 6 | `server/src/modules/ai-fill/quote/` | caution | 1376 | 24 | napi-rs | String offsets and slicing (4); Intl and locale-aware strings (4) |
| 6 | `server/src/modules/ai-fill/fulfillment/` | caution | 1287 | 20 | napi-rs | String offsets and slicing (8); Date parsing (5) |
| 6 | `server/src/modules/ai-insight/anomaly/` | caution | 3841 | 0 | napi-rs | String offsets and slicing (51); Date parsing (16) |
| 7 | `server/src/modules/payment-procedure/` | ready | 227 | 71 | napi-rs | Async and promises (22); Dynamic typing (13) |
| 7 | `server/src/modules/ai-insight/alerts/` | ready | 347 | 61 | napi-rs | String offsets and slicing (9); Regex features the `regex` crate lacks (2) |
| 7 | `server/src/modules/ai-insight/base/` | caution | 116 | 59 | napi-rs | String offsets and slicing (3); Date parsing (3) |
| 7 | `server/src/modules/payment/` | caution | 398 | 41 | napi-rs | Date parsing (2); String offsets and slicing (1) |
| 7 | `server/src/modules/ledger/` | caution | 632 | 30 | napi-rs | Date parsing (5); Regex features the `regex` crate lacks (3) |
| 7 | `server/scripts/` | caution | 1024 | 0 | napi-rs | Date parsing (33); String offsets and slicing (22) |
| 8 | `server/src/modules/dashboard/` | caution | 513 | 41 | napi-rs | String offsets and slicing (3); Date parsing (3) |
| 8 | `server/src/modules/ai-insight/` | caution | 5846 | 0 | napi-rs | String offsets and slicing (52); Regex features the `regex` crate lacks (27) |
| 8 | `server/src/modules/invoice/` | caution | 4259 | 0 | napi-rs | Date parsing (18); String offsets and slicing (17) |
| 9 | `server/src/modules/material/` | caution | 946 | 29 | napi-rs | Async and promises (124); Dynamic typing (70) |
| 10 | `server/src/modules/contract/` | caution | 5254 | 0 | napi-rs | Date parsing (10); String offsets and slicing (7) |
| 11 | `server/src/modules/final-settlement/` | caution | 627 | 22 | napi-rs | Date parsing (5); String offsets and slicing (2) |
| 11 | `server/src/modules/ai-fill/` | caution | 873 | 16 | napi-rs | Regex features the `regex` crate lacks (15); String offsets and slicing (9) |
| 11 | `server/src/modules/finance/` | caution | 1396 | 0 | napi-rs | Date parsing (30); String offsets and slicing (3) |
| 12 | `server/src/modules/ai/` | ready | 419 | 65 | napi-rs | Dynamic typing (16); Async and promises (14) |
| 12 | `server/src/modules/archive/` | caution | 606 | 21 | napi-rs | String offsets and slicing (9); Regex features the `regex` crate lacks (3) |
| 13 | `server/src/app.module.ts` | ready | 76 | 91 | napi-rs | - |
| 14 | `server/src/main.ts` | ready | 58 | 73 | napi-rs | String offsets and slicing (1); Async and promises (4) |
| 14 | `server/test-integration/` | ready | 116 | 50 | napi-rs | String offsets and slicing (6); Regex features the `regex` crate lacks (2) |

### 9. cms-web (`web`, portable, 0 test files, uses @cms/calc)

| Full import wave | Unit | Status | Lines | Readiness | Bridge | Main risks |
| ---: | --- | --- | ---: | ---: | --- | --- |
| 0 | `web/vite-plugins/` | caution | 36 | 96 | napi-rs | State outside the arguments (globals, environment) (2) |
| 0 | `web/src/plugins/generated/` | ready | 81 | 94 | wasm-bindgen | Exceptions (1) |
| 0 | `web/src/theme.ts` | caution | 192 | 92 | wasm-bindgen | - |
| 0 | `web/src/components/Sider/types/` | ready | 65 | 88 | wasm-bindgen | Callback-shaped APIs (9) |
| 0 | `web/public/` | ready | 60 | 87 | wasm-bindgen | Regex features the `regex` crate lacks (1); Async and promises (4) |
| 0 | `web/src/components/controls/` | keep | 80 | 87 | keep | - |
| 0 | `web/src/api/types/` | caution | 2425 | 35 | wasm-bindgen | - |
| 1 | `web/src/components/Sider/utils/` | keep | 242 | 76 | keep | String offsets and slicing (1); Callback-shaped APIs (2) |
| 2 | `web/src/components/clause/` | keep | 80 | 81 | keep | Dynamic typing (3); Callback-shaped APIs (1) |
| 2 | `web/src/components/finance/` | keep | 162 | 77 | keep | Async and promises (3); Dynamic typing (2) |
| 2 | `web/src/components/templates/` | keep | 183 | 71 | keep | Async and promises (4); Callback-shaped APIs (3) |
| 2 | `web/src/constants/` | ready | 441 | 71 | wasm-bindgen | String offsets and slicing (1); Insertion-ordered maps and object keys (6) |
| 2 | `web/src/components/ai/analytics/` | keep | 742 | 66 | keep | Async and promises (19); Insertion-ordered maps and object keys (1) |
| 2 | `web/src/pages/receiptOrders/` | keep | 210 | 65 | keep | Dynamic typing (34); Callback-shaped APIs (6) |
| 2 | `web/src/components/ai/` | keep | 465 | 59 | keep | Regex features the `regex` crate lacks (1); Async and promises (6) |
| 2 | `web/src/components/ai/chat/` | keep | 416 | 43 | keep | String offsets and slicing (7); Dynamic typing (17) |
| 2 | `web/src/api/` | blocked | 4107 | 0 | wasm-bindgen | String offsets and slicing (16); Regex features the `regex` crate lacks (8) |
| 2 | `web/src/components/` | keep | 5193 | 0 | keep | String offsets and slicing (19); Regex features the `regex` crate lacks (3) |
| 2 | `web/src/components/contract/` | keep | 1731 | 0 | keep | String offsets and slicing (3); Async and promises (57) |
| 2 | `web/src/pages/` | keep | 14733 | 0 | keep | String offsets and slicing (23); Regex features the `regex` crate lacks (6) |
| 3 | `web/src/plugins/dev-example/` | keep | 76 | 86 | keep | Dynamic typing (7) |
| 3 | `web/src/pages/Procurement/` | keep | 4034 | 0 | keep | Dynamic typing (57); Async and promises (53) |
| 4 | `web/src/router.tsx` | keep | 188 | 86 | keep | - |
| 5 | `web/src/App.tsx` | keep | 29 | 90 | keep | - |
| 6 | `web/src/main.tsx` | keep | 25 | 86 | keep | Async and promises (2); Dynamic typing (1) |

## npm dependencies

| Package | Units | Rust | Fit | Note |
| --- | ---: | --- | --- | --- |
| `@nestjs/common` | 45 | ? | unknown |  |
| `class-validator` | 20 | ? | unknown |  |
| `@nestjs/platform-express` | 15 | ? | unknown |  |
| `exceljs` | 11 | ? | unknown |  |
| `@nestjs/core` | 3 | ? | unknown |  |
| `@node-rs/bcrypt` | 3 | ? | unknown |  |
| `@modelcontextprotocol/sdk` | 2 | ? | unknown |  |
| `@nestjs/config` | 2 | ? | unknown |  |
| `@nestjs/passport` | 2 | ? | unknown |  |
| `class-transformer` | 2 | ? | unknown |  |
| `jszip` | 2 | ? | unknown |  |
| `pdf-lib` | 2 | ? | unknown |  |
| `@nestjs/jwt` | 1 | ? | unknown |  |
| `@pdf-lib/fontkit` | 1 | ? | unknown |  |
| `archiver` | 1 | ? | unknown |  |
| `docx` | 1 | ? | unknown |  |
| `docxtemplater` | 1 | ? | unknown |  |
| `dompurify` | 1 | ? | unknown |  |
| `jpeg-js` | 1 | ? | unknown |  |
| `jsqr` | 1 | ? | unknown |  |
| `passport-jwt` | 1 | ? | unknown |  |
| `pizzip` | 1 | ? | unknown |  |
| `pngjs` | 1 | ? | unknown |  |
| `zustand` | 1 | ? | unknown |  |
| `@prisma/client` | 41 | sqlx, diesel, sea-orm | partial | an ORM's dynamic queries need redesign |
| `express` | 21 | axum | partial | Middleware ports by hand. |
| `multer` | 2 | multer | partial | parses multipart bodies (axum's Multipart wraps it); storing the files is up to the handler |
| `dayjs` | 1 | jiff | partial | Format tokens, lenient non-ISO parsing, locales and (moment, dayjs) mutability differ from jiff: port the calls you use and test them. |
| `rxjs` | 1 | futures, tokio-stream | partial | operators become stream combinators |
| `zod` | 1 | serde, garde | partial | Schemas become types plus validation; error messages will differ. |
| `axios` | 1 | reqwest | good |  |
| `ioredis` | 1 | redis | good |  |

## Blocked

- `server/src/common/`: Uses dynamic code (eval, code built at runtime or computed imports).
- `web/src/api/`: Uses dynamic code (eval, code built at runtime or computed imports).

## Risk guide

- **String offsets and slicing** (High): Rust slices strings at UTF-8 byte offsets that fall on character boundaries. Convert offsets from the source's indexing units as needed and test with non-ASCII text.
- **Regex features the `regex` crate lacks** (High): Lookaround, backreferences and the `y` flag are not in the `regex` crate. Use `fancy-regex` for those patterns, or rewrite them, and test them on non-ASCII text: `\w`, `\b` and case-insensitive matching differ between engines even where a pattern compiles. JS `/i` without `u` never matches a non-ASCII letter to an ASCII one, Rust `(?i)` does (`ſ` matches `s`, the Kelvin sign `K` matches `k`): write `(?i-u)` or compare with `eq_ignore_ascii_case`.
- **Regexes built at runtime** (High): Patterns come from data or config, in the original language's regex syntax. Rust regex syntax differs, so user-visible behavior can change. Pin it with tests on real patterns.
- **Dynamic code (eval, code built at runtime, computed import)** (High): eval, code built and run at runtime, and computed imports have no Rust equivalent. Keep this part in the original language or replace it with an explicit registry.
- **Dynamic typing** (Medium): Values whose shape is checked at runtime need an explicit Rust enum or `serde_json::Value`.
- **Insertion-ordered maps and object keys** (Medium): JS Map, Set and object keys keep insertion order. `HashMap` does not: use `indexmap` wherever order reaches output. With serde_json's `preserve_order`, `Map::remove` swaps the last key into the hole: use `shift_remove` for JS `delete`. Sort with `js::sort` when a comparator can return NaN: the order then depends on V8's algorithm.
- **Exceptions** (Low): Represent source exceptions with `Result`. Preserve the original exception type and message when errors cross the bridge.
- **Async and promises** (Medium): Promises become futures. Bridge with napi-rs `async fn` or `wasm-bindgen-futures`, or keep the async shell in JS and port the sync core.
- **Generators** (Medium): Lazy generators become iterators, or return a collected Vec across the bridge.
- **Class inheritance** (Medium): Class hierarchies become traits plus composition; `instanceof` checks become enums.
- **Reflection and prototypes** (Medium): Proxy, Reflect, Symbol and prototype tricks need a redesign, not a translation.
- **Callback-shaped APIs** (Medium): Function-typed parameters and methods cross the bridge on every call. Keep boundaries coarse: pass data in, get data out.
- **Number semantics** (Low): JS numbers are f64; bitwise ops truncate to i32; parseInt is lenient. Pick Rust integer types deliberately. Printing differs: `${n}` gives `1e+21`, `1e-7` and `0` for -0 where Rust's `{}` does not, so use `js::number_to_string`. `Math.round` rounds halves up (-2.5 gives -2), Rust's `round` away from zero: use `js::math_round`. `toFixed` rounds exact halves up ((2.5).toFixed(0) is "3"), Rust's `{:.0}` to even.
- **JSON round-trips** (Low): JSON.stringify key order and number formatting must match `serde_json` output if the result is user-visible.
- **Clock and random numbers** (Low): Results that depend on the time or on random numbers differ on every run, so a plain recording cannot pin them down. Record with `record --pin-clock` (TS/JS with the napi bridge, Python): `Date.now()`, `new Date()` and `Math.random` (`time.time`, `datetime.now` and `random`) then return fixed values during record, diff and gate, and the port reads the same ones from `src/port/pinned.rs` (`now_ms()`, `random()`, a documented mulberry32). Or pass the time and the seed in as parameters.
- **Intl and locale-aware strings** (High): `Intl.Segmenter`, `Intl.Collator`, `normalize` and the `toLocale*` methods run on the engine's ICU data. ICU4X (`icu_segmenter`, `icu_collator`, `icu_normalizer`) covers them, but engines still differ at the edges: V8 splits a katakana compound such as "ドラゴンクエスト" with its CJK dictionary where ICU4X keeps it whole. Record CJK, Thai and accented inputs, and list a difference you accept in `known-diffs.jsonl`.
- **Date parsing** (High): `Date.parse` and `new Date(string)` accept implementation-defined formats: V8 takes `Wed, 25 Nov 2026 10:00:00 GMT`, `May 1, 21` and `Wed Sep 1 2021 08:43:51 (Coordinated Universal Time)`, rolls `2026-02-30` over to 2 March, and reads a date-time without a zone in local time. No crate parses the same set. Port the formats the data really holds, and test them with a generator of date strings, not only the recorded cases: dates inside other encodings rarely come out of `record` or `fuzz`.
- **URL and encoding APIs** (Medium): `new URL` and `URLSearchParams` follow the WHATWG URL standard: the `url` crate does too (`host` with a default port dropped, IDNA to Punycode, `query_pairs` for `searchParams`). `atob` validates its input before decoding, `TextDecoder` replaces bad UTF-8 and drops a leading BOM, `btoa` takes Latin-1: port each exactly, and record malformed inputs.
- **State outside the arguments (globals, environment)** (Medium): A function that reads or changes a module, package or global variable, or reads the environment, does not depend on its arguments alone: a port owns a second copy of the variable (other code of the source module no longer sees its changes) and a recording holds this machine's value. `bridge` keeps such an export in the source language; port it together with the state, or pass the state in as a parameter.
