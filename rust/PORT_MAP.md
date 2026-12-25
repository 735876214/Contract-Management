# Port map: rust_module_audit

1 of 121 units have a Rust port; no original changed since it was recorded.

| Stage | Done | Progress |
| --- | ---: | --- |
| Ported | 1 of 121 units | `█░░░░░░░░░░░░░░░░░░░` 1% |
| Recorded | 1 of 1 port | `████████████████████` 100% |
| Matching the original | 0 of 1 port | `░░░░░░░░░░░░░░░░░░░░` 0% |
| Gate passed | 0 of 1 port | `░░░░░░░░░░░░░░░░░░░░` 0% |
| Switched on | 0 of 1 port | `░░░░░░░░░░░░░░░░░░░░` 0% |

**Next:** `reference/server/src/common/utils/storage-url.ts` (recorded): diff it with `rust-anything diff rust/storage-key-rs`.

## Ports

| Unit | Crate | Status | Cases | Last diff | Last gate | Next step |
| --- | --- | --- | ---: | ---: | --- | --- |
| [`reference/server/src/common/utils/storage-url.ts`](../reference/server/src/common/utils/storage-url.ts) | [`rust/storage-key-rs`](../rust/storage-key-rs) | recorded | 16 | not run | not run | diff it with `rust-anything diff rust/storage-key-rs` |

## Not ported yet

In the order `analyze` suggests.

| Unit | Status | Lines | Exports | Readiness |
| --- | --- | ---: | ---: | ---: |
| [`reference/server/src/modules/ai-core/agent/`](../reference/server/src/modules/ai-core/agent/) | ready | 93 | 5 | 91 |
| [`packages/calc/src/money.ts`](../packages/calc/src/money.ts) | ready | 76 | 4 | 85 |
| [`reference/server/src/modules/ai-core/dataset/`](../reference/server/src/modules/ai-core/dataset/) | ready | 518 | 4 | 82 |
| [`reference/mcp-ts/src/resources.ts`](../reference/mcp-ts/src/resources.ts) | ready | 219 | 3 | 94 |
| [`packages/calc/money.js`](../packages/calc/money.js) | ready | 96 | 4 | 83 |
| [`reference/mcp-ts/src/prompts.ts`](../reference/mcp-ts/src/prompts.ts) | ready | 41 | 1 | 100 |
| [`reference/mcp-ts/src/context.ts`](../reference/mcp-ts/src/context.ts) | ready | 39 | 1 | 100 |
| [`packages/calc/procurement-status.js`](../packages/calc/procurement-status.js) | ready | 32 | 1 | 100 |
| [`web/src/plugins/generated/`](../web/src/plugins/generated/) | ready | 81 | 1 | 94 |
| [`packages/calc/numeric.js`](../packages/calc/numeric.js) | ready | 19 | 4 | 92 |
| [`reference/server/src/common/offline/`](../reference/server/src/common/offline/) | ready | 119 | 14 | 91 |
| [`reference/server/prisma/templates/`](../reference/server/prisma/templates/) | ready | 311 | 0 | 92 |
| [`reference/server/src/common/crypto/`](../reference/server/src/common/crypto/) | ready | 93 | 6 | 92 |
| [`reference/server/src/modules/ai-insight/review/`](../reference/server/src/modules/ai-insight/review/) | caution | 130 | 4 | 84 |
| [`packages/calc/src/procurement.ts`](../packages/calc/src/procurement.ts) | ready | 84 | 10 | 100 |
| [`packages/calc/index.js`](../packages/calc/index.js) | ready | 25 | 0 | 96 |
| [`packages/calc/build.mjs`](../packages/calc/build.mjs) | ready | 51 | 0 | 97 |
| [`packages/calc/procurement.js`](../packages/calc/procurement.js) | ready | 75 | 10 | 99 |
| [`packages/calc/aggregate.js`](../packages/calc/aggregate.js) | ready | 93 | 11 | 79 |
| [`reference/server/src/seed-data.ts`](../reference/server/src/seed-data.ts) | ready | 274 | 0 | 94 |
| [`reference/server/src/seed.ts`](../reference/server/src/seed.ts) | caution | 475 | 5 | 68 |
| [`reference/server/src/cluster.ts`](../reference/server/src/cluster.ts) | caution | 35 | 1 | 92 |
| [`reference/server/src/modules/ai-fill/agent/`](../reference/server/src/modules/ai-fill/agent/) | caution | 67 | 1 | 90 |
| [`reference/server/src/app.module.ts`](../reference/server/src/app.module.ts) | ready | 78 | 1 | 91 |
| [`reference/server/src/modules/payment-procedure/`](../reference/server/src/modules/payment-procedure/) | ready | 227 | 7 | 71 |
| [`packages/calc/src/aggregate.ts`](../packages/calc/src/aggregate.ts) | ready | 89 | 10 | 71 |
| [`reference/mcp-ts/src/generated/`](../reference/mcp-ts/src/generated/) | ready | 35 | 0 | 100 |
| [`packages/calc/src/procurement-status.ts`](../packages/calc/src/procurement-status.ts) | caution | 31 | 1 | 100 |
| [`reference/server/src/modules/file/`](../reference/server/src/modules/file/) | ready | 253 | 5 | 70 |
| [`web/vite-plugins/`](../web/vite-plugins/) | caution | 48 | 1 | 94 |
| [`packages/calc/rate.js`](../packages/calc/rate.js) | ready | 19 | 2 | 100 |
| [`reference/mcp-ts/src/config.ts`](../reference/mcp-ts/src/config.ts) | caution | 37 | 1 | 96 |
| [`reference/server/src/common/filters/`](../reference/server/src/common/filters/) | caution | 48 | 1 | 93 |
| [`reference/server/src/common/http/`](../reference/server/src/common/http/) | caution | 40 | 2 | 86 |
| [`packages/calc/src/index.ts`](../packages/calc/src/index.ts) | ready | 9 | 0 | 100 |
| [`packages/calc/src/rate.ts`](../packages/calc/src/rate.ts) | ready | 13 | 2 | 100 |
| [`packages/calc/format.js`](../packages/calc/format.js) | ready | 28 | 4 | 95 |
| [`packages/calc/src/format.ts`](../packages/calc/src/format.ts) | ready | 19 | 3 | 97 |
| [`reference/server/src/modules/ai-insight/alerts/`](../reference/server/src/modules/ai-insight/alerts/) | ready | 347 | 7 | 61 |
| [`packages/calc/src/amounts.ts`](../packages/calc/src/amounts.ts) | ready | 79 | 6 | 79 |
| [`reference/server/src/common/redis/`](../reference/server/src/common/redis/) | ready | 247 | 2 | 62 |
| [`reference/server/src/modules/ai-insight/intent/`](../reference/server/src/modules/ai-insight/intent/) | ready | 390 | 4 | 57 |
| [`reference/server/src/modules/subcontractor/`](../reference/server/src/modules/subcontractor/) | ready | 345 | 6 | 61 |
| [`reference/server/src/prisma/`](../reference/server/src/prisma/) | ready | 25 | 2 | 91 |
| [`web/src/theme.ts`](../web/src/theme.ts) | caution | 192 | 3 | 92 |
| [`packages/calc/amounts.js`](../packages/calc/amounts.js) | ready | 104 | 6 | 76 |
| [`reference/server/src/modules/other-project/`](../reference/server/src/modules/other-project/) | ready | 288 | 6 | 59 |
| [`reference/server/src/modules/supplier/`](../reference/server/src/modules/supplier/) | ready | 388 | 8 | 55 |
| [`packages/calc/src/numeric.ts`](../packages/calc/src/numeric.ts) | ready | 12 | 3 | 88 |
| [`reference/mcp-ts/src/index.ts`](../reference/mcp-ts/src/index.ts) | ready | 185 | 0 | 67 |
| [`reference/server/src/modules/repayment/`](../reference/server/src/modules/repayment/) | ready | 320 | 5 | 53 |
| [`web/src/components/controls/`](../web/src/components/controls/) | keep | 80 | 7 | 87 |
| [`web/src/plugins/dev-example/`](../web/src/plugins/dev-example/) | keep | 76 | 1 | 86 |
| [`web/src/router.tsx`](../web/src/router.tsx) | keep | 194 | 0 | 86 |
| [`reference/server/src/assets/`](../reference/server/src/assets/) | ready | 832 | 0 | 79 |
| [`reference/server/src/modules/project/`](../reference/server/src/modules/project/) | ready | 443 | 5 | 52 |
| [`web/src/components/Sider/types/`](../web/src/components/Sider/types/) | ready | 65 | 0 | 88 |
| [`packages/calc/wasm/csv-node/cms_csv.js`](../packages/calc/wasm/csv-node/cms_csv.js) | ready | 96 | 1 | 79 |
| [`reference/mcp-ts/src/server.ts`](../reference/mcp-ts/src/server.ts) | caution | 489 | 1 | 61 |
| [`reference/server/src/common/interceptors/`](../reference/server/src/common/interceptors/) | caution | 198 | 2 | 66 |
| [`reference/server/src/main.ts`](../reference/server/src/main.ts) | ready | 66 | 0 | 70 |
| [`web/public/`](../web/public/) | ready | 60 | 0 | 87 |
| [`web/src/components/Sider/utils/`](../web/src/components/Sider/utils/) | keep | 246 | 15 | 76 |
| [`reference/server/src/modules/ai-insight/base/`](../reference/server/src/modules/ai-insight/base/) | caution | 116 | 1 | 59 |
| [`reference/server/src/modules/ai/`](../reference/server/src/modules/ai/) | ready | 419 | 2 | 65 |
| [`reference/server/src/modules/asset/`](../reference/server/src/modules/asset/) | caution | 488 | 8 | 47 |
| [`reference/server/test-integration/`](../reference/server/test-integration/) | ready | 116 | 8 | 50 |
| [`web/src/components/clause/`](../web/src/components/clause/) | keep | 80 | 1 | 81 |
| [`web/src/App.tsx`](../web/src/App.tsx) | keep | 29 | 1 | 90 |
| [`web/src/components/finance/`](../web/src/components/finance/) | keep | 162 | 1 | 77 |
| [`packages/calc/src/time.ts`](../packages/calc/src/time.ts) | ready | 88 | 11 | 61 |
| [`packages/calc/time.js`](../packages/calc/time.js) | ready | 121 | 12 | 60 |
| [`reference/server/src/modules/dashboard/`](../reference/server/src/modules/dashboard/) | caution | 513 | 5 | 41 |
| [`packages/calc/wasm/offline-node/cms_offline.js`](../packages/calc/wasm/offline-node/cms_offline.js) | ready | 289 | 20 | 71 |
| [`reference/server/src/modules/payment/`](../reference/server/src/modules/payment/) | caution | 398 | 5 | 41 |
| [`web/src/main.tsx`](../web/src/main.tsx) | keep | 25 | 0 | 86 |
| [`reference/server/src/modules/ai-core/common/`](../reference/server/src/modules/ai-core/common/) | caution | 335 | 35 | 23 |
| [`web/src/components/templates/`](../web/src/components/templates/) | keep | 183 | 3 | 71 |
| [`reference/mcp-ts/src/cms-client.ts`](../reference/mcp-ts/src/cms-client.ts) | ready | 311 | 7 | 50 |
| [`reference/server/src/domain/`](../reference/server/src/domain/) | caution | 527 | 24 | 25 |
| [`reference/server/src/modules/dict/`](../reference/server/src/modules/dict/) | caution | 539 | 8 | 33 |
| [`web/src/pages/receiptOrders/`](../web/src/pages/receiptOrders/) | keep | 210 | 3 | 65 |
| [`web/src/constants/`](../web/src/constants/) | ready | 444 | 12 | 61 |
| [`packages/calc/wasm/csv/cms_csv.js`](../packages/calc/wasm/csv/cms_csv.js) | ready | 182 | 3 | 61 |
| [`reference/server/prisma/`](../reference/server/prisma/) | caution | 533 | 1 | 34 |
| [`reference/server/src/modules/doc-template/`](../reference/server/src/modules/doc-template/) | caution | 497 | 10 | 22 |
| [`web/src/components/ai/`](../web/src/components/ai/) | keep | 465 | 1 | 59 |
| [`packages/calc/wasm/offline/cms_offline.js`](../packages/calc/wasm/offline/cms_offline.js) | ready | 357 | 22 | 55 |
| [`reference/server/src/modules/daily-report/`](../reference/server/src/modules/daily-report/) | caution | 731 | 7 | 35 |
| [`reference/server/src/modules/ledger/`](../reference/server/src/modules/ledger/) | caution | 632 | 12 | 30 |
| [`reference/server/src/modules/offline/`](../reference/server/src/modules/offline/) | caution | 699 | 11 | 31 |
| [`reference/server/src/modules/material/`](../reference/server/src/modules/material/) | caution | 946 | 11 | 29 |
| [`reference/server/src/modules/labor/`](../reference/server/src/modules/labor/) | caution | 541 | 12 | 32 |
| [`packages/calc/wasm/calc-node/cms_calc.js`](../packages/calc/wasm/calc-node/cms_calc.js) | ready | 756 | 49 | 58 |
| [`reference/server/src/modules/ai-fill/fulfillment/`](../reference/server/src/modules/ai-fill/fulfillment/) | caution | 1287 | 21 | 20 |
| [`reference/server/src/modules/ai-fill/quote/`](../reference/server/src/modules/ai-fill/quote/) | caution | 1376 | 28 | 24 |
| [`reference/server/src/modules/template/`](../reference/server/src/modules/template/) | caution | 612 | 13 | 24 |
| [`web/src/components/ai/chat/`](../web/src/components/ai/chat/) | keep | 416 | 1 | 43 |
| [`web/src/components/ai/analytics/`](../web/src/components/ai/analytics/) | keep | 742 | 2 | 56 |
| [`reference/server/src/modules/final-settlement/`](../reference/server/src/modules/final-settlement/) | caution | 627 | 9 | 22 |
| [`scripts/rust-record/`](../scripts/rust-record/) | blocked | 402 | 0 | 41 |
| [`reference/server/src/modules/ai-fill/`](../reference/server/src/modules/ai-fill/) | caution | 873 | 21 | 16 |
| [`reference/server/src/modules/archive/`](../reference/server/src/modules/archive/) | caution | 814 | 19 | 5 |
| [`packages/calc/wasm/calc/cms_calc.js`](../packages/calc/wasm/calc/cms_calc.js) | caution | 795 | 51 | 42 |
| [`reference/server/src/modules/cost/`](../reference/server/src/modules/cost/) | caution | 1322 | 16 | 5 |
| [`reference/server/src/modules/ai-core/`](../reference/server/src/modules/ai-core/) | caution | 2090 | 67 | 0 |
| [`reference/server/src/modules/ai-insight/`](../reference/server/src/modules/ai-insight/) | caution | 5846 | 57 | 0 |
| [`reference/server/src/modules/ai-insight/anomaly/`](../reference/server/src/modules/ai-insight/anomaly/) | caution | 3877 | 111 | 0 |
| [`reference/server/src/modules/finance/`](../reference/server/src/modules/finance/) | caution | 1396 | 22 | 0 |
| [`reference/server/src/modules/invoice/`](../reference/server/src/modules/invoice/) | caution | 4271 | 33 | 0 |
| [`reference/server/src/constants/`](../reference/server/src/constants/) | caution | 2214 | 58 | 0 |
| [`reference/server/src/modules/contract/`](../reference/server/src/modules/contract/) | caution | 5280 | 65 | 0 |
| [`web/src/api/types/`](../web/src/api/types/) | caution | 2540 | 1 | 32 |
| [`reference/server/scripts/`](../reference/server/scripts/) | caution | 1084 | 0 | 0 |
| [`scripts/`](../scripts/) | caution | 2884 | 0 | 0 |
| [`web/src/api/`](../web/src/api/) | blocked | 4742 | 198 | 0 |
| [`web/src/components/`](../web/src/components/) | keep | 5247 | 49 | 0 |
| [`web/src/components/contract/`](../web/src/components/contract/) | keep | 1743 | 6 | 0 |
| [`web/src/pages/`](../web/src/pages/) | keep | 15880 | 55 | 0 |
| [`web/src/pages/Procurement/`](../web/src/pages/Procurement/) | keep | 4034 | 8 | 0 |

19 of these units have no port on purpose (2 blocked, 17 kept in the original), so 101 units are left to port:

- `web/src/components/controls/`: keep, UI code: keep in the original language
- `web/src/plugins/dev-example/`: keep, UI code: keep in the original language
- `web/src/router.tsx`: keep, UI code: keep in the original language
- `web/src/components/Sider/utils/`: keep, UI code: keep in the original language
- `web/src/components/clause/`: keep, UI code: keep in the original language
- `web/src/App.tsx`: keep, UI code: keep in the original language
- `web/src/components/finance/`: keep, UI code: keep in the original language
- `web/src/main.tsx`: keep, UI code: keep in the original language
- `web/src/components/templates/`: keep, UI code: keep in the original language
- `web/src/pages/receiptOrders/`: keep, UI code: keep in the original language
- `web/src/components/ai/`: keep, UI code: keep in the original language
- `web/src/components/ai/chat/`: keep, UI code: keep in the original language
- `web/src/components/ai/analytics/`: keep, UI code: keep in the original language
- `scripts/rust-record/`: blocked, Uses dynamic code (eval, code built at runtime or computed imports)
- `web/src/api/`: blocked, Uses dynamic code (eval, code built at runtime or computed imports)
- `web/src/components/`: keep, UI code: keep in the original language
- `web/src/components/contract/`: keep, UI code: keep in the original language
- `web/src/pages/`: keep, UI code: keep in the original language
- `web/src/pages/Procurement/`: keep, UI code: keep in the original language

## Port details

### `reference/server/src/common/utils/storage-url.ts` in `rust/storage-key-rs`

- **Status:** recorded
- **Next step:** diff it with `rust-anything diff rust/storage-key-rs`
- **Source:** [`reference/server/src/common/utils/storage-url.ts`](../reference/server/src/common/utils/storage-url.ts)
- **Crate:** [`rust/storage-key-rs`](../rust/storage-key-rs), TypeScript/JavaScript (`wasm`): [`src/port.rs`](../rust/storage-key-rs/src/port.rs), [`cases.jsonl`](../rust/storage-key-rs/cases.jsonl), [`rust-anything.json`](../rust/storage-key-rs/rust-anything.json)
- **Recording:** 16 cases, 1.3 KB
- **Original:** unchanged
- **Last diff:** not run
- **Last gate:** not run
- **Speed:** not measured (`rust-anything report` measures it)
- **In Rust:** `storageKeyFromUrl`
- **Kept in the original:** -
- **Switched on:** no
- **Last change:** none

Regenerate with `rust-anything map --write`. Commit this file: when the original changes upstream, the next map marks every port whose recording it outdated.
