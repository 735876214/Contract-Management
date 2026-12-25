/* @ts-self-types="./cms_calc.d.ts" */

/**
 * @param {string} input
 * @returns {string}
 */
function calc_amount_to_chinese_capital(input) {
    let deferred2_0;
    let deferred2_1;
    try {
        const ptr0 = passStringToWasm0(input, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.calc_amount_to_chinese_capital(ptr0, len0);
        deferred2_0 = ret[0];
        deferred2_1 = ret[1];
        return getStringFromWasm0(ret[0], ret[1]);
    } finally {
        wasm.__wbindgen_free(deferred2_0, deferred2_1, 1);
    }
}
exports.calc_amount_to_chinese_capital = calc_amount_to_chinese_capital;

/**
 * @param {string | null} [actual_amount]
 * @param {string | null} [amount]
 * @returns {number | undefined}
 */
function calc_audited_amount_of(actual_amount, amount) {
    let ptr0, len0, ptr1, len1;
    try {
        ptr0 = isLikeNone(actual_amount) ? 0 : passStringToWasm0(actual_amount, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        len0 = WASM_VECTOR_LEN;
        ptr1 = isLikeNone(amount) ? 0 : passStringToWasm0(amount, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        len1 = WASM_VECTOR_LEN;
    } catch (e) {
        if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
        if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
        throw e;
    }
    const ret = wasm.calc_audited_amount_of(ptr0, len0, ptr1, len1);
    return ret[0] === 0 ? undefined : ret[1];
}
exports.calc_audited_amount_of = calc_audited_amount_of;

/**
 * @param {string} price
 * @param {string} qty
 * @param {number} digits
 * @returns {number}
 */
function calc_calc_amount(price, qty, digits) {
    const val3 = +digits;
    let ptr0, len0, ptr1, len1;
    try {
        ptr0 = passStringToWasm0(price, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        len0 = WASM_VECTOR_LEN;
        ptr1 = passStringToWasm0(qty, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        len1 = WASM_VECTOR_LEN;
    } catch (e) {
        if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
        if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
        throw e;
    }
    const ret = wasm.calc_calc_amount(ptr0, len0, ptr1, len1, val3);
    return ret;
}
exports.calc_calc_amount = calc_calc_amount;

/**
 * @param {string} income
 * @param {string} benefit
 * @returns {number}
 */
function calc_calc_benefit_rate(income, benefit) {
    let ptr0, len0, ptr1, len1;
    try {
        ptr0 = passStringToWasm0(income, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        len0 = WASM_VECTOR_LEN;
        ptr1 = passStringToWasm0(benefit, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        len1 = WASM_VECTOR_LEN;
    } catch (e) {
        if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
        if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
        throw e;
    }
    const ret = wasm.calc_calc_benefit_rate(ptr0, len0, ptr1, len1);
    return ret;
}
exports.calc_calc_benefit_rate = calc_calc_benefit_rate;

/**
 * @param {string} income
 * @param {string} cost
 * @returns {number}
 */
function calc_calc_benefit_wan(income, cost) {
    let ptr0, len0, ptr1, len1;
    try {
        ptr0 = passStringToWasm0(income, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        len0 = WASM_VECTOR_LEN;
        ptr1 = passStringToWasm0(cost, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        len1 = WASM_VECTOR_LEN;
    } catch (e) {
        if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
        if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
        throw e;
    }
    const ret = wasm.calc_calc_benefit_wan(ptr0, len0, ptr1, len1);
    return ret;
}
exports.calc_calc_benefit_wan = calc_calc_benefit_wan;

/**
 * @param {string} plan_price
 * @param {string} qty
 * @returns {number}
 */
function calc_calc_cost_wan(plan_price, qty) {
    let ptr0, len0, ptr1, len1;
    try {
        ptr0 = passStringToWasm0(plan_price, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        len0 = WASM_VECTOR_LEN;
        ptr1 = passStringToWasm0(qty, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        len1 = WASM_VECTOR_LEN;
    } catch (e) {
        if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
        if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
        throw e;
    }
    const ret = wasm.calc_calc_cost_wan(ptr0, len0, ptr1, len1);
    return ret;
}
exports.calc_calc_cost_wan = calc_calc_cost_wan;

/**
 * @param {string} income_price
 * @param {string} qty
 * @returns {number}
 */
function calc_calc_income_wan(income_price, qty) {
    let ptr0, len0, ptr1, len1;
    try {
        ptr0 = passStringToWasm0(income_price, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        len0 = WASM_VECTOR_LEN;
        ptr1 = passStringToWasm0(qty, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        len1 = WASM_VECTOR_LEN;
    } catch (e) {
        if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
        if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
        throw e;
    }
    const ret = wasm.calc_calc_income_wan(ptr0, len0, ptr1, len1);
    return ret;
}
exports.calc_calc_income_wan = calc_calc_income_wan;

/**
 * @param {string} price_before_tax
 * @param {string} tax_pct
 * @param {number} digits
 * @returns {number | undefined}
 */
function calc_calc_price_with_tax(price_before_tax, tax_pct, digits) {
    const val3 = +digits;
    let ptr0, len0, ptr1, len1;
    try {
        ptr0 = passStringToWasm0(price_before_tax, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        len0 = WASM_VECTOR_LEN;
        ptr1 = passStringToWasm0(tax_pct, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        len1 = WASM_VECTOR_LEN;
    } catch (e) {
        if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
        if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
        throw e;
    }
    const ret = wasm.calc_calc_price_with_tax(ptr0, len0, ptr1, len1, val3);
    return ret[0] === 0 ? undefined : ret[1];
}
exports.calc_calc_price_with_tax = calc_calc_price_with_tax;

/**
 * @param {string} base
 * @param {string} deal
 * @returns {number | undefined}
 */
function calc_calc_rate_nullable(base, deal) {
    let ptr0, len0, ptr1, len1;
    try {
        ptr0 = passStringToWasm0(base, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        len0 = WASM_VECTOR_LEN;
        ptr1 = passStringToWasm0(deal, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        len1 = WASM_VECTOR_LEN;
    } catch (e) {
        if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
        if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
        throw e;
    }
    const ret = wasm.calc_calc_rate_nullable(ptr0, len0, ptr1, len1);
    return ret[0] === 0 ? undefined : ret[1];
}
exports.calc_calc_rate_nullable = calc_calc_rate_nullable;

/**
 * @param {string} price_with_tax
 * @param {string} qty
 * @param {number} digits
 * @returns {number | undefined}
 */
function calc_calc_total_with_tax(price_with_tax, qty, digits) {
    const val3 = +digits;
    let ptr0, len0, ptr1, len1;
    try {
        ptr0 = passStringToWasm0(price_with_tax, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        len0 = WASM_VECTOR_LEN;
        ptr1 = passStringToWasm0(qty, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        len1 = WASM_VECTOR_LEN;
    } catch (e) {
        if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
        if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
        throw e;
    }
    const ret = wasm.calc_calc_total_with_tax(ptr0, len0, ptr1, len1, val3);
    return ret[0] === 0 ? undefined : ret[1];
}
exports.calc_calc_total_with_tax = calc_calc_total_with_tax;

/**
 * @param {string | null | undefined} value
 * @param {number | null | undefined} epoch_ms
 * @param {number} tz_offset_min
 * @returns {string | undefined}
 */
function calc_canonical_month_key(value, epoch_ms, tz_offset_min) {
    const val2 = +(isLikeNone(epoch_ms) ? 0 : epoch_ms);
    const val3 = +tz_offset_min;
    var ptr0 = isLikeNone(value) ? 0 : passStringToWasm0(value, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
    var len0 = WASM_VECTOR_LEN;
    const ret = wasm.calc_canonical_month_key(ptr0, len0, !isLikeNone(epoch_ms), val2, val3);
    let v4;
    if (ret[0] !== 0) {
        v4 = getStringFromWasm0(ret[0], ret[1]);
        wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
    }
    return v4;
}
exports.calc_canonical_month_key = calc_canonical_month_key;

/**
 * @param {string | null} [a]
 * @param {string | null} [b]
 * @returns {number}
 */
function calc_compare_month_key(a, b) {
    let ptr0, len0, ptr1, len1;
    try {
        ptr0 = isLikeNone(a) ? 0 : passStringToWasm0(a, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        len0 = WASM_VECTOR_LEN;
        ptr1 = isLikeNone(b) ? 0 : passStringToWasm0(b, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        len1 = WASM_VECTOR_LEN;
    } catch (e) {
        if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
        if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
        throw e;
    }
    const ret = wasm.calc_compare_month_key(ptr0, len0, ptr1, len1);
    return ret;
}
exports.calc_compare_month_key = calc_compare_month_key;

/**
 * @param {string} items_json
 * @returns {string}
 */
function calc_cost_rows_from_total_list_json(items_json) {
    let deferred2_0;
    let deferred2_1;
    try {
        const ptr0 = passStringToWasm0(items_json, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.calc_cost_rows_from_total_list_json(ptr0, len0);
        deferred2_0 = ret[0];
        deferred2_1 = ret[1];
        return getStringFromWasm0(ret[0], ret[1]);
    } finally {
        wasm.__wbindgen_free(deferred2_0, deferred2_1, 1);
    }
}
exports.calc_cost_rows_from_total_list_json = calc_cost_rows_from_total_list_json;

/**
 * @param {string} monthly_json
 * @param {boolean} unknown_first
 * @param {number} digits
 * @returns {string}
 */
function calc_cumulative_sum_by_month_json(monthly_json, unknown_first, digits) {
    let deferred4_0;
    let deferred4_1;
    try {
        const val2 = +unknown_first;
        const val3 = +digits;
        const ptr0 = passStringToWasm0(monthly_json, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.calc_cumulative_sum_by_month_json(ptr0, len0, val2, val3);
        deferred4_0 = ret[0];
        deferred4_1 = ret[1];
        return getStringFromWasm0(ret[0], ret[1]);
    } finally {
        wasm.__wbindgen_free(deferred4_0, deferred4_1, 1);
    }
}
exports.calc_cumulative_sum_by_month_json = calc_cumulative_sum_by_month_json;

/**
 * @param {string} passed_first
 * @param {string} first_pre_tax_total
 * @param {string} second_pre_tax_total
 * @returns {number | undefined}
 */
function calc_default_final_price(passed_first, first_pre_tax_total, second_pre_tax_total) {
    let ptr0, len0, ptr1, len1, ptr2, len2;
    try {
        ptr0 = passStringToWasm0(passed_first, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        len0 = WASM_VECTOR_LEN;
        ptr1 = passStringToWasm0(first_pre_tax_total, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        len1 = WASM_VECTOR_LEN;
        ptr2 = passStringToWasm0(second_pre_tax_total, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        len2 = WASM_VECTOR_LEN;
    } catch (e) {
        if (ptr2) { wasm.__wbindgen_free(ptr2, len2 * 1, 1); }
        if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
        if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
        throw e;
    }
    const ret = wasm.calc_default_final_price(ptr0, len0, ptr1, len1, ptr2, len2);
    return ret[0] === 0 ? undefined : ret[1];
}
exports.calc_default_final_price = calc_default_final_price;

/**
 * @param {string} row_json
 * @returns {string}
 */
function calc_derive_cost_row_json(row_json) {
    let deferred2_0;
    let deferred2_1;
    try {
        const ptr0 = passStringToWasm0(row_json, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.calc_derive_cost_row_json(ptr0, len0);
        deferred2_0 = ret[0];
        deferred2_1 = ret[1];
        return getStringFromWasm0(ret[0], ret[1]);
    } finally {
        wasm.__wbindgen_free(deferred2_0, deferred2_1, 1);
    }
}
exports.calc_derive_cost_row_json = calc_derive_cost_row_json;

/**
 * @param {string | null | undefined} date_str
 * @param {number | null | undefined} epoch_ms
 * @param {number} tz_offset_min
 * @returns {number | undefined}
 */
function calc_end_of_day_ms(date_str, epoch_ms, tz_offset_min) {
    const val2 = +(isLikeNone(epoch_ms) ? 0 : epoch_ms);
    const val3 = +tz_offset_min;
    var ptr0 = isLikeNone(date_str) ? 0 : passStringToWasm0(date_str, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
    var len0 = WASM_VECTOR_LEN;
    const ret = wasm.calc_end_of_day_ms(ptr0, len0, !isLikeNone(epoch_ms), val2, val3);
    return ret[0] === 0 ? undefined : ret[1];
}
exports.calc_end_of_day_ms = calc_end_of_day_ms;

/**
 * @param {string} s
 * @param {number} fallback
 * @returns {number}
 */
function calc_finite_or(s, fallback) {
    const val2 = +fallback;
    const ptr0 = passStringToWasm0(s, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
    const len0 = WASM_VECTOR_LEN;
    const ret = wasm.calc_finite_or(ptr0, len0, val2);
    return ret;
}
exports.calc_finite_or = calc_finite_or;

/**
 * @param {string} v
 * @returns {string}
 */
function calc_fmt_amount(v) {
    let deferred2_0;
    let deferred2_1;
    try {
        const ptr0 = passStringToWasm0(v, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.calc_fmt_amount(ptr0, len0);
        deferred2_0 = ret[0];
        deferred2_1 = ret[1];
        return getStringFromWasm0(ret[0], ret[1]);
    } finally {
        wasm.__wbindgen_free(deferred2_0, deferred2_1, 1);
    }
}
exports.calc_fmt_amount = calc_fmt_amount;

/**
 * @param {string} v
 * @returns {string}
 */
function calc_fmt_qty(v) {
    let deferred2_0;
    let deferred2_1;
    try {
        const ptr0 = passStringToWasm0(v, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.calc_fmt_qty(ptr0, len0);
        deferred2_0 = ret[0];
        deferred2_1 = ret[1];
        return getStringFromWasm0(ret[0], ret[1]);
    } finally {
        wasm.__wbindgen_free(deferred2_0, deferred2_1, 1);
    }
}
exports.calc_fmt_qty = calc_fmt_qty;

/**
 * @param {string} v
 * @param {number} digits
 * @returns {string}
 */
function calc_fmt_rate(v, digits) {
    let deferred3_0;
    let deferred3_1;
    try {
        const val2 = +digits;
        const ptr0 = passStringToWasm0(v, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.calc_fmt_rate(ptr0, len0, val2);
        deferred3_0 = ret[0];
        deferred3_1 = ret[1];
        return getStringFromWasm0(ret[0], ret[1]);
    } finally {
        wasm.__wbindgen_free(deferred3_0, deferred3_1, 1);
    }
}
exports.calc_fmt_rate = calc_fmt_rate;

/**
 * @param {string} v
 * @returns {string}
 */
function calc_fmt_wan(v) {
    let deferred2_0;
    let deferred2_1;
    try {
        const ptr0 = passStringToWasm0(v, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.calc_fmt_wan(ptr0, len0);
        deferred2_0 = ret[0];
        deferred2_1 = ret[1];
        return getStringFromWasm0(ret[0], ret[1]);
    } finally {
        wasm.__wbindgen_free(deferred2_0, deferred2_1, 1);
    }
}
exports.calc_fmt_wan = calc_fmt_wan;

/**
 * @param {string | null | undefined} date_str
 * @param {number | null | undefined} epoch_ms
 * @param {number} tz_offset_min
 * @returns {string | undefined}
 */
function calc_format_day(date_str, epoch_ms, tz_offset_min) {
    const val2 = +(isLikeNone(epoch_ms) ? 0 : epoch_ms);
    const val3 = +tz_offset_min;
    var ptr0 = isLikeNone(date_str) ? 0 : passStringToWasm0(date_str, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
    var len0 = WASM_VECTOR_LEN;
    const ret = wasm.calc_format_day(ptr0, len0, !isLikeNone(epoch_ms), val2, val3);
    let v4;
    if (ret[0] !== 0) {
        v4 = getStringFromWasm0(ret[0], ret[1]);
        wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
    }
    return v4;
}
exports.calc_format_day = calc_format_day;

/**
 * @param {string} rows_json
 * @param {boolean} keep_unknown
 * @param {boolean} unknown_first
 * @param {number} digits
 * @param {number} tz_offset_min
 * @returns {string}
 */
function calc_group_sum_by_month_json(rows_json, keep_unknown, unknown_first, digits, tz_offset_min) {
    let deferred6_0;
    let deferred6_1;
    try {
        const val2 = +keep_unknown;
        const val3 = +unknown_first;
        const val4 = +digits;
        const val5 = +tz_offset_min;
        const ptr0 = passStringToWasm0(rows_json, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.calc_group_sum_by_month_json(ptr0, len0, val2, val3, val4, val5);
        deferred6_0 = ret[0];
        deferred6_1 = ret[1];
        return getStringFromWasm0(ret[0], ret[1]);
    } finally {
        wasm.__wbindgen_free(deferred6_0, deferred6_1, 1);
    }
}
exports.calc_group_sum_by_month_json = calc_group_sum_by_month_json;

/**
 * @param {string} rows_json
 * @param {number} digits
 * @param {number} tz_offset_min
 * @returns {string}
 */
function calc_group_sum_by_year_json(rows_json, digits, tz_offset_min) {
    let deferred4_0;
    let deferred4_1;
    try {
        const val2 = +digits;
        const val3 = +tz_offset_min;
        const ptr0 = passStringToWasm0(rows_json, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.calc_group_sum_by_year_json(ptr0, len0, val2, val3);
        deferred4_0 = ret[0];
        deferred4_1 = ret[1];
        return getStringFromWasm0(ret[0], ret[1]);
    } finally {
        wasm.__wbindgen_free(deferred4_0, deferred4_1, 1);
    }
}
exports.calc_group_sum_by_year_json = calc_group_sum_by_year_json;

/**
 * @param {string} v
 * @returns {boolean}
 */
function calc_is_procurement_task_type(v) {
    const ptr0 = passStringToWasm0(v, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
    const len0 = WASM_VECTOR_LEN;
    const ret = wasm.calc_is_procurement_task_type(ptr0, len0);
    return ret !== 0;
}
exports.calc_is_procurement_task_type = calc_is_procurement_task_type;

/**
 * @param {string} v
 * @returns {boolean}
 */
function calc_is_yes_flag(v) {
    const ptr0 = passStringToWasm0(v, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
    const len0 = WASM_VECTOR_LEN;
    const ret = wasm.calc_is_yes_flag(ptr0, len0);
    return ret !== 0;
}
exports.calc_is_yes_flag = calc_is_yes_flag;

/**
 * @param {string | null | undefined} date_str
 * @param {number | null | undefined} epoch_ms
 * @param {number} tz_offset_min
 * @returns {string}
 */
function calc_local_day_key(date_str, epoch_ms, tz_offset_min) {
    let deferred4_0;
    let deferred4_1;
    try {
        const val2 = +(isLikeNone(epoch_ms) ? 0 : epoch_ms);
        const val3 = +tz_offset_min;
        var ptr0 = isLikeNone(date_str) ? 0 : passStringToWasm0(date_str, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        var len0 = WASM_VECTOR_LEN;
        const ret = wasm.calc_local_day_key(ptr0, len0, !isLikeNone(epoch_ms), val2, val3);
        deferred4_0 = ret[0];
        deferred4_1 = ret[1];
        return getStringFromWasm0(ret[0], ret[1]);
    } finally {
        wasm.__wbindgen_free(deferred4_0, deferred4_1, 1);
    }
}
exports.calc_local_day_key = calc_local_day_key;

/**
 * @param {string} rows_json
 * @returns {string}
 */
function calc_lowest_price_suppliers_json(rows_json) {
    let deferred2_0;
    let deferred2_1;
    try {
        const ptr0 = passStringToWasm0(rows_json, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.calc_lowest_price_suppliers_json(ptr0, len0);
        deferred2_0 = ret[0];
        deferred2_1 = ret[1];
        return getStringFromWasm0(ret[0], ret[1]);
    } finally {
        wasm.__wbindgen_free(deferred2_0, deferred2_1, 1);
    }
}
exports.calc_lowest_price_suppliers_json = calc_lowest_price_suppliers_json;

/**
 * @param {number | null | undefined} epoch_ms
 * @param {number} tz_offset_min
 * @returns {string | undefined}
 */
function calc_month_key(epoch_ms, tz_offset_min) {
    const ret = wasm.calc_month_key(!isLikeNone(epoch_ms), isLikeNone(epoch_ms) ? 0 : epoch_ms, tz_offset_min);
    let v1;
    if (ret[0] !== 0) {
        v1 = getStringFromWasm0(ret[0], ret[1]);
        wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
    }
    return v1;
}
exports.calc_month_key = calc_month_key;

/**
 * @param {number} now_epoch_ms
 * @param {number} tz_offset_min
 * @param {number} count
 * @returns {string}
 */
function calc_month_sequence_json(now_epoch_ms, tz_offset_min, count) {
    let deferred1_0;
    let deferred1_1;
    try {
        const ret = wasm.calc_month_sequence_json(now_epoch_ms, tz_offset_min, count);
        deferred1_0 = ret[0];
        deferred1_1 = ret[1];
        return getStringFromWasm0(ret[0], ret[1]);
    } finally {
        wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
    }
}
exports.calc_month_sequence_json = calc_month_sequence_json;

/**
 * @param {string} a
 * @param {string} b
 * @param {number} digits
 * @returns {number | undefined}
 */
function calc_mul_decimal(a, b, digits) {
    const val3 = +digits;
    let ptr0, len0, ptr1, len1;
    try {
        ptr0 = passStringToWasm0(a, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        len0 = WASM_VECTOR_LEN;
        ptr1 = passStringToWasm0(b, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        len1 = WASM_VECTOR_LEN;
    } catch (e) {
        if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
        if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
        throw e;
    }
    const ret = wasm.calc_mul_decimal(ptr0, len0, ptr1, len1, val3);
    return ret[0] === 0 ? undefined : ret[1];
}
exports.calc_mul_decimal = calc_mul_decimal;

/**
 * @param {string | null | undefined} date_str
 * @param {number | null | undefined} epoch_ms
 * @param {number} tz_offset_min
 * @returns {number | undefined}
 */
function calc_next_day_start_ms(date_str, epoch_ms, tz_offset_min) {
    const val2 = +(isLikeNone(epoch_ms) ? 0 : epoch_ms);
    const val3 = +tz_offset_min;
    var ptr0 = isLikeNone(date_str) ? 0 : passStringToWasm0(date_str, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
    var len0 = WASM_VECTOR_LEN;
    const ret = wasm.calc_next_day_start_ms(ptr0, len0, !isLikeNone(epoch_ms), val2, val3);
    return ret[0] === 0 ? undefined : ret[1];
}
exports.calc_next_day_start_ms = calc_next_day_start_ms;

/**
 * @param {string} s
 * @returns {number | undefined}
 */
function calc_num(s) {
    const ptr0 = passStringToWasm0(s, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
    const len0 = WASM_VECTOR_LEN;
    const ret = wasm.calc_num(ptr0, len0);
    return ret[0] === 0 ? undefined : ret[1];
}
exports.calc_num = calc_num;

/**
 * @param {string} s
 * @returns {string | undefined}
 */
function calc_parse_month_key(s) {
    const ptr0 = passStringToWasm0(s, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
    const len0 = WASM_VECTOR_LEN;
    const ret = wasm.calc_parse_month_key(ptr0, len0);
    let v2;
    if (ret[0] !== 0) {
        v2 = getStringFromWasm0(ret[0], ret[1]);
        wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
    }
    return v2;
}
exports.calc_parse_month_key = calc_parse_month_key;

/**
 * @param {string} s
 * @returns {string | undefined}
 */
function calc_period_month_key(s) {
    const ptr0 = passStringToWasm0(s, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
    const len0 = WASM_VECTOR_LEN;
    const ret = wasm.calc_period_month_key(ptr0, len0);
    let v2;
    if (ret[0] !== 0) {
        v2 = getStringFromWasm0(ret[0], ret[1]);
        wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
    }
    return v2;
}
exports.calc_period_month_key = calc_period_month_key;

/**
 * @param {string} numerator
 * @param {string} denominator
 * @returns {number}
 */
function calc_ratio(numerator, denominator) {
    let ptr0, len0, ptr1, len1;
    try {
        ptr0 = passStringToWasm0(numerator, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        len0 = WASM_VECTOR_LEN;
        ptr1 = passStringToWasm0(denominator, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        len1 = WASM_VECTOR_LEN;
    } catch (e) {
        if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
        if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
        throw e;
    }
    const ret = wasm.calc_ratio(ptr0, len0, ptr1, len1);
    return ret;
}
exports.calc_ratio = calc_ratio;

/**
 * @param {number | null | undefined} n
 * @param {number} digits
 * @returns {number | undefined}
 */
function calc_round(n, digits) {
    const ret = wasm.calc_round(!isLikeNone(n), isLikeNone(n) ? 0 : n, digits);
    return ret[0] === 0 ? undefined : ret[1];
}
exports.calc_round = calc_round;

/**
 * @param {number | null} [n]
 * @returns {number}
 */
function calc_round2(n) {
    const ret = wasm.calc_round2(!isLikeNone(n), isLikeNone(n) ? 0 : n);
    return ret;
}
exports.calc_round2 = calc_round2;

/**
 * @param {number | null} [n]
 * @returns {number}
 */
function calc_round4(n) {
    const ret = wasm.calc_round4(!isLikeNone(n), isLikeNone(n) ? 0 : n);
    return ret;
}
exports.calc_round4 = calc_round4;

/**
 * @param {string | null | undefined} actual_amount
 * @param {string | null | undefined} amount
 * @param {string} priority
 * @returns {number | undefined}
 */
function calc_settlement_amount_of(actual_amount, amount, priority) {
    let ptr0, len0, ptr1, len1, ptr2, len2;
    try {
        ptr0 = isLikeNone(actual_amount) ? 0 : passStringToWasm0(actual_amount, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        len0 = WASM_VECTOR_LEN;
        ptr1 = isLikeNone(amount) ? 0 : passStringToWasm0(amount, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        len1 = WASM_VECTOR_LEN;
        ptr2 = passStringToWasm0(priority, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        len2 = WASM_VECTOR_LEN;
    } catch (e) {
        if (ptr2) { wasm.__wbindgen_free(ptr2, len2 * 1, 1); }
        if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
        if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
        throw e;
    }
    const ret = wasm.calc_settlement_amount_of(ptr0, len0, ptr1, len1, ptr2, len2);
    return ret[0] === 0 ? undefined : ret[1];
}
exports.calc_settlement_amount_of = calc_settlement_amount_of;

/**
 * @param {string} keys_json
 * @param {boolean} unknown_first
 * @returns {string}
 */
function calc_sort_month_keys_json(keys_json, unknown_first) {
    let deferred3_0;
    let deferred3_1;
    try {
        const val2 = +unknown_first;
        const ptr0 = passStringToWasm0(keys_json, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.calc_sort_month_keys_json(ptr0, len0, val2);
        deferred3_0 = ret[0];
        deferred3_1 = ret[1];
        return getStringFromWasm0(ret[0], ret[1]);
    } finally {
        wasm.__wbindgen_free(deferred3_0, deferred3_1, 1);
    }
}
exports.calc_sort_month_keys_json = calc_sort_month_keys_json;

/**
 * @param {string | null | undefined} date_str
 * @param {number | null | undefined} epoch_ms
 * @param {number} tz_offset_min
 * @returns {number | undefined}
 */
function calc_start_of_day_ms(date_str, epoch_ms, tz_offset_min) {
    const val2 = +(isLikeNone(epoch_ms) ? 0 : epoch_ms);
    const val3 = +tz_offset_min;
    var ptr0 = isLikeNone(date_str) ? 0 : passStringToWasm0(date_str, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
    var len0 = WASM_VECTOR_LEN;
    const ret = wasm.calc_start_of_day_ms(ptr0, len0, !isLikeNone(epoch_ms), val2, val3);
    return ret[0] === 0 ? undefined : ret[1];
}
exports.calc_start_of_day_ms = calc_start_of_day_ms;

/**
 * @param {string | null} [actual_amount]
 * @param {string | null} [amount]
 * @returns {number | undefined}
 */
function calc_submitted_amount_of(actual_amount, amount) {
    let ptr0, len0, ptr1, len1;
    try {
        ptr0 = isLikeNone(actual_amount) ? 0 : passStringToWasm0(actual_amount, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        len0 = WASM_VECTOR_LEN;
        ptr1 = isLikeNone(amount) ? 0 : passStringToWasm0(amount, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        len1 = WASM_VECTOR_LEN;
    } catch (e) {
        if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
        if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
        throw e;
    }
    const ret = wasm.calc_submitted_amount_of(ptr0, len0, ptr1, len1);
    return ret[0] === 0 ? undefined : ret[1];
}
exports.calc_submitted_amount_of = calc_submitted_amount_of;

/**
 * @param {string} amounts_json
 * @param {number} digits
 * @returns {number}
 */
function calc_sum_amounts_json(amounts_json, digits) {
    const val2 = +digits;
    const ptr0 = passStringToWasm0(amounts_json, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
    const len0 = WASM_VECTOR_LEN;
    const ret = wasm.calc_sum_amounts_json(ptr0, len0, val2);
    return ret;
}
exports.calc_sum_amounts_json = calc_sum_amounts_json;

/**
 * @param {Float64Array | number[]} values
 * @param {number} digits
 * @returns {number}
 */
function calc_sum_rounded(values, digits) {
    const val2 = +digits;
    const ptr0 = passArrayF64ToWasm0(values, wasm.__wbindgen_malloc);
    const len0 = WASM_VECTOR_LEN;
    const ret = wasm.calc_sum_rounded(ptr0, len0, val2);
    return ret;
}
exports.calc_sum_rounded = calc_sum_rounded;

/**
 * @param {string} rows_json
 * @returns {string}
 */
function calc_summarize_cost_json(rows_json) {
    let deferred2_0;
    let deferred2_1;
    try {
        const ptr0 = passStringToWasm0(rows_json, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.calc_summarize_cost_json(ptr0, len0);
        deferred2_0 = ret[0];
        deferred2_1 = ret[1];
        return getStringFromWasm0(ret[0], ret[1]);
    } finally {
        wasm.__wbindgen_free(deferred2_0, deferred2_1, 1);
    }
}
exports.calc_summarize_cost_json = calc_summarize_cost_json;

/**
 * @param {string} before_tax
 * @param {string} tax_pct
 * @param {string} with_tax
 * @param {number} digits
 * @returns {number | undefined}
 */
function calc_tax_amount_diff(before_tax, tax_pct, with_tax, digits) {
    const val4 = +digits;
    let ptr0, len0, ptr1, len1, ptr2, len2;
    try {
        ptr0 = passStringToWasm0(before_tax, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        len0 = WASM_VECTOR_LEN;
        ptr1 = passStringToWasm0(tax_pct, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        len1 = WASM_VECTOR_LEN;
        ptr2 = passStringToWasm0(with_tax, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        len2 = WASM_VECTOR_LEN;
    } catch (e) {
        if (ptr2) { wasm.__wbindgen_free(ptr2, len2 * 1, 1); }
        if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
        if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
        throw e;
    }
    const ret = wasm.calc_tax_amount_diff(ptr0, len0, ptr1, len1, ptr2, len2, val4);
    return ret[0] === 0 ? undefined : ret[1];
}
exports.calc_tax_amount_diff = calc_tax_amount_diff;

/**
 * @param {number | null | undefined} epoch_ms
 * @param {number} tz_offset_min
 * @returns {number | undefined}
 */
function calc_year_of(epoch_ms, tz_offset_min) {
    const ret = wasm.calc_year_of(!isLikeNone(epoch_ms), isLikeNone(epoch_ms) ? 0 : epoch_ms, tz_offset_min);
    return ret === Number.MAX_SAFE_INTEGER ? undefined : ret;
}
exports.calc_year_of = calc_year_of;
function __wbg_get_imports() {
    const import0 = {
        __proto__: null,
        __wbindgen_init_externref_table: function() {
            const table = wasm.__wbindgen_externrefs;
            table.set(0, undefined);
            table.set(1024, undefined);
            table.set(1025, null);
            table.set(1026, true);
            table.set(1027, false);
        },
    };
    return {
        __proto__: null,
        "./cms_calc_bg.js": import0,
    };
}

let cachedFloat64ArrayMemory0 = null;
function getFloat64ArrayMemory0() {
    if (cachedFloat64ArrayMemory0 === null || cachedFloat64ArrayMemory0.byteLength === 0) {
        cachedFloat64ArrayMemory0 = new Float64Array(wasm.memory.buffer);
    }
    return cachedFloat64ArrayMemory0;
}

function getStringFromWasm0(ptr, len) {
    ptr = ptr >>> 0;
    return decodeText(getUint8ArrayMemory0().subarray(ptr, ptr + len));
}

let cachedUint8ArrayMemory0 = null;
function getUint8ArrayMemory0() {
    if (cachedUint8ArrayMemory0 === null || cachedUint8ArrayMemory0.byteLength === 0) {
        cachedUint8ArrayMemory0 = new Uint8Array(wasm.memory.buffer);
    }
    return cachedUint8ArrayMemory0;
}

function isLikeNone(x) {
    return x === undefined || x === null;
}

function passArrayF64ToWasm0(arg, malloc) {
    const ptr = malloc(arg.length * 8, 8) >>> 0;
    getFloat64ArrayMemory0().set(arg, ptr / 8);
    WASM_VECTOR_LEN = arg.length;
    return ptr;
}

function passStringToWasm0(arg, malloc, realloc) {
    if (realloc === undefined) {
        const buf = cachedTextEncoder.encode(arg);
        const ptr = malloc(buf.length, 1) >>> 0;
        getUint8ArrayMemory0().subarray(ptr, ptr + buf.length).set(buf);
        WASM_VECTOR_LEN = buf.length;
        return ptr;
    }

    let len = arg.length;
    let ptr = malloc(len, 1) >>> 0;

    const mem = getUint8ArrayMemory0();

    let offset = 0;

    for (; offset < len; offset++) {
        const code = arg.charCodeAt(offset);
        if (code > 0x7F) break;
        mem[ptr + offset] = code;
    }
    if (offset !== len) {
        if (offset !== 0) {
            arg = arg.slice(offset);
        }
        ptr = realloc(ptr, len, len = offset + arg.length * 3, 1) >>> 0;
        const view = getUint8ArrayMemory0().subarray(ptr + offset, ptr + len);
        const ret = cachedTextEncoder.encodeInto(arg, view);

        offset += ret.written;
        ptr = realloc(ptr, len, offset, 1) >>> 0;
    }

    WASM_VECTOR_LEN = offset;
    return ptr;
}

let cachedTextDecoder = new TextDecoder('utf-8', { ignoreBOM: true });
cachedTextDecoder.decode();
function decodeText(bytes) {
    return cachedTextDecoder.decode(bytes);
}

const cachedTextEncoder = new TextEncoder();

if (!('encodeInto' in cachedTextEncoder)) {
    cachedTextEncoder.encodeInto = function (arg, view) {
        const buf = cachedTextEncoder.encode(arg);
        view.set(buf);
        return {
            read: arg.length,
            written: buf.length
        };
    };
}

let WASM_VECTOR_LEN = 0;

const wasmPath = `${__dirname}/cms_calc_bg.wasm`;
const wasmBytes = require('fs').readFileSync(wasmPath);
const wasmModule = new WebAssembly.Module(wasmBytes);
let wasmInstance = new WebAssembly.Instance(wasmModule, __wbg_get_imports());
let wasm = wasmInstance.exports;
wasm.__wbindgen_start();
