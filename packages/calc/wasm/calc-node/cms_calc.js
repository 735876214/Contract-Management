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
