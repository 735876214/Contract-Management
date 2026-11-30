"use strict";
/**
 * Decimal / 表单字符串 → number 的统一入口（零依赖，前后端共用）。
 * Prisma Decimal 经 JSON 序列化后是字符串，前端函数签名即便写 number 也常收到字符串，
 * 因此禁止在各模块手写 Number() / parseFloat() / `|| 0` 混用。
 */
Object.defineProperty(exports, "__esModule", { value: true });
exports.numOrNull = void 0;
exports.num = num;
exports.finiteOr = finiteOr;
exports.sum = sum;
function num(v) {
    if (v === null || v === undefined || v === '')
        return null;
    const n = typeof v === 'number' ? v : Number(v);
    return Number.isFinite(n) ? n : null;
}
/** 语义别名：强调"取不到就是没有"，不是 0 */
exports.numOrNull = num;
/**
 * 数值归一：取得到有限数就用它，否则（`null`/`undefined`/空串/`NaN`/`±Infinity`/非数字串）用 `fallback`。
 *
 * 为什么单列（`num(v) ?? fallback` 的语义糖，但写成一个名字便于全仓统一与 lint 识别）：
 * `Number(x) || 0` **挡不住 `Infinity`**（`Infinity || 0 === Infinity`），而 `round2(Infinity)` /
 * `round2(NaN)` 又都返回 0——两者叠加会让脏数据在"阈值判定/派生金额"里静默变成错数或 NaN。
 * 凡"数值进入算式前先归一"的地方，统一走本函数，`fallback` 默认 0（= "没有这笔数"），
 * 需要"坏值应被过滤而非当 0"时传 `NaN` 作 fallback 再自判 `Number.isFinite`。
 *
 * 与 `num()` 的差别仅在返回类型：`num` 保留"没有 → null"三态，`finiteOr` 直接给可参与运算的数。
 */
function finiteOr(v, fallback = 0) {
    return num(v) ?? fallback;
}
/** 求和，忽略空值（保留 helpers.sum 的既有口径） */
function sum(list, pick) {
    return list.reduce((acc, item) => acc + (num(pick(item)) || 0), 0);
}
