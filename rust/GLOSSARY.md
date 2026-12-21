# GLOSSARY — Contract-Management whole-app Rust port

> 每个领域词：原词 · 含义 · Rust 里的名字（type / module / function）。随着单元迁移不断补齐。

| 原词 | 含义 | Rust 名 |
|---|---|---|
| 项目 (project) | 合同全生命周期的顶层维度；所有查询按 projectId 隔离 | `ProjectId` / `project` |
| 供应商 (supplier) | 外部供方，合同只存 supplierId | `SupplierId` |
| 采购工作流 (procurement flow) | 采购→招标→合同的状态机 | `ProcurementFlow` |
| 合同 (contract) | 全生命周期的主实体 | `Contract` |
| 结算 (settlement) | 结算期、结算单、台账 | `Settlement` |
| 台账 (ledger) | 收领单/发票/付款的汇总账 | `Ledger` |
| 收领单 (receipt order) | 收货/领料单据 | `ReceiptOrder` |
| 日报 (daily report) | 按日填报 | `DailyReport` |
| 还款协议 (repayment) | 逾期款项的还款安排 | `RepaymentAgreement` |
| 逾期应付款 (overdue payable) | 应付未付的款项，按逾期利息计算 | `OverduePayable` |
| 最终结算 (final settlement) | 结算的终态 | `FinalSettlement` |
| 付款程序 (payment procedure) | 付款审批流程 | `PaymentProcedure` |
| 发票 (invoice) | 结算链路中的发票 | `Invoice` |
| 合同链 (contract chain) | contract-chain.ts 的算式原语 | `contract::chain` |
| 结算期 (settlement period) | settlement-period.ts | `settlement::period` |

## 关键模块与原目录对照

- `server/src/domain/*` → 纯函数原语（零 DB）
- `server/src/query/*` → 跨域只读查询层（read model）
- `server/src/constants/*` → 单一事实源（permissions、statuses、metrics）
