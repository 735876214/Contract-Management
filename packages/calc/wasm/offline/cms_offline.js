/* @ts-self-types="./cms_offline.d.ts" */

/**
 * 租约是否有效（未过期）。
 * @param {number} expires_at_ms
 * @param {number} now_ms
 * @returns {boolean}
 */
export function off_claim_alive(expires_at_ms, now_ms) {
    const ret = wasm.off_claim_alive(expires_at_ms, now_ms);
    return ret !== 0;
}

/**
 * 心跳续期：新的到期时刻 = now + ttl（ttl 至少 1 分钟，防 0/负）。
 * @param {number} now_ms
 * @param {number} ttl_ms
 * @returns {number}
 */
export function off_claim_renew_expires_at(now_ms, ttl_ms) {
    const ret = wasm.off_claim_renew_expires_at(now_ms, ttl_ms);
    return ret;
}

/**
 * 占位锁判定：同一 (entityType, entityId) 只能有一个人持有。
 *
 * - `holder_user_id`: 当前锁的持有者（空 → 视为无锁）
 * - `expires_at_ms`: 锁到期时刻（<=0 → 视为已过期）
 * - `now_ms`: 现在
 * - `user_id`: 请求者
 *
 * 规则：无锁 / 过期 → CLAIM_FREE；自己持有 → CLAIM_OWNED；他人持有且未过期 → CLAIM_HELD。
 * @param {string} holder_user_id
 * @param {number} expires_at_ms
 * @param {number} now_ms
 * @param {string} user_id
 * @returns {number}
 */
export function off_claim_state(holder_user_id, expires_at_ms, now_ms, user_id) {
    const val3 = +expires_at_ms;
    const val4 = +now_ms;
    let ptr0, len0, ptr1, len1;
    try {
        ptr0 = passStringToWasm0(holder_user_id, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        len0 = WASM_VECTOR_LEN;
        ptr1 = passStringToWasm0(user_id, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        len1 = WASM_VECTOR_LEN;
    } catch (e) {
        if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
        if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
        throw e;
    }
    const ret = wasm.off_claim_state(ptr0, len0, val3, val4, ptr1, len1);
    return ret;
}

/**
 * 客户端校准后的「服务器时间」≈ 本地时刻 + offset。
 * @param {number} local_now_ms
 * @param {number} offset_ms
 * @returns {number}
 */
export function off_clock_adjusted_now(local_now_ms, offset_ms) {
    const ret = wasm.off_clock_adjusted_now(local_now_ms, offset_ms);
    return ret;
}

/**
 * 同设备 `clientAt` 单调性：新提交不得早于该设备已见的最大 `clientAt`。
 * 回退 → false（可疑，记 flag）。
 * @param {number} last_ms
 * @param {number} now_ms
 * @returns {boolean}
 */
export function off_clock_monotonic(last_ms, now_ms) {
    const ret = wasm.off_clock_monotonic(last_ms, now_ms);
    return ret !== 0;
}

/**
 * 计算校准偏移：serverNow − localNow。
 * @param {number} server_now_ms
 * @param {number} local_now_ms
 * @returns {number}
 */
export function off_clock_offset(server_now_ms, local_now_ms) {
    const ret = wasm.off_clock_offset(server_now_ms, local_now_ms);
    return ret;
}

/**
 * 时钟偏差是否「可疑」：`|(client_at − offset) − received_at| > tolerance`。
 *
 * - `client_at_ms`: 客户端提交时记的本地时钟
 * - `offset_ms`: 客户端校准偏移（serverNow − localNow）
 * - `received_at_ms`: 服务器收到该 intent 的时刻
 * - `tolerance_ms`: 容忍值（<=0 用默认 CLOCK_TOLERANCE_MS）
 *
 * 可疑 → 冲突**强制人工**（不自动裁决），但**不拒收**（拒了用户会卡死）。
 * @param {number} client_at_ms
 * @param {number} offset_ms
 * @param {number} received_at_ms
 * @param {number} tolerance_ms
 * @returns {boolean}
 */
export function off_clock_suspicious(client_at_ms, offset_ms, received_at_ms, tolerance_ms) {
    const ret = wasm.off_clock_suspicious(client_at_ms, offset_ms, received_at_ms, tolerance_ms);
    return ret !== 0;
}

/**
 * 幂等键是否已 APPLIED → 重复提交直接返回原结果（不重复写）。
 * @param {string} existing_status
 * @returns {boolean}
 */
export function off_is_idempotent_hit(existing_status) {
    const ptr0 = passStringToWasm0(existing_status, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
    const len0 = WASM_VECTOR_LEN;
    const ret = wasm.off_is_idempotent_hit(ptr0, len0);
    return ret !== 0;
}

/**
 * 判定一条 UPDATE/DELETE 的 `baseVersion` 是否仍与服务器一致。
 *
 * - `server_version`: 服务器当前行 version；`None` = 该行不存在（或 version 字段缺失）
 * - `base_version`: 客户端离线时读到的 version；`None` = 没带（无效）
 * - `exists`: 该行是否还在（false → 已被删 → NOT_FOUND）
 *
 * 规则（整行冲突）：`server_version == base_version` → OK；否则 VERSION_CONFLICT。
 * @param {number | null | undefined} server_version
 * @param {number | null | undefined} base_version
 * @param {boolean} exists
 * @returns {number}
 */
export function off_judge(server_version, base_version, exists) {
    const ret = wasm.off_judge(!isLikeNone(server_version), isLikeNone(server_version) ? 0 : server_version, !isLikeNone(base_version), isLikeNone(base_version) ? 0 : base_version, exists);
    return ret;
}

/**
 * 同上，但用于 CREATE：只要「没有同 id 的行」就算 OK（不走 version）。
 * @param {boolean} exists
 * @returns {number}
 */
export function off_judge_create(exists) {
    const ret = wasm.off_judge_create(exists);
    return ret;
}

/**
 * 解决冲突时「以最后一次为准」→ 取链上最大 round 的那一条。
 * 返回 index（入参序列里的下标）；空 → -1。
 * @param {Int32Array | number[]} rounds
 * @returns {number}
 */
export function off_last_round_index(rounds) {
    const ptr0 = passArray32ToWasm0(rounds, wasm.__wbindgen_malloc);
    const len0 = WASM_VECTOR_LEN;
    const ret = wasm.off_last_round_index(ptr0, len0);
    return ret;
}

/**
 * 服务端回执状态 → 本地 outbox 状态：`APPLIED` / `CONFLICT` → `SENT`，其余 → `FAILED`。
 * @param {string} server_status
 * @returns {string}
 */
export function off_local_status_for(server_status) {
    let deferred2_0;
    let deferred2_1;
    try {
        const ptr0 = passStringToWasm0(server_status, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.off_local_status_for(ptr0, len0);
        deferred2_0 = ret[0];
        deferred2_1 = ret[1];
        return getStringFromWasm0(ret[0], ret[1]);
    } finally {
        wasm.__wbindgen_free(deferred2_0, deferred2_1, 1);
    }
}

/**
 * 幂等键：`deviceId:entityType:entityId:nonce`。
 * @param {string} device_id
 * @param {string} entity_type
 * @param {string} entity_id
 * @param {string} nonce
 * @returns {string}
 */
export function off_make_idempotency_key(device_id, entity_type, entity_id, nonce) {
    let deferred5_0;
    let deferred5_1;
    try {
        let ptr0, len0, ptr1, len1, ptr2, len2, ptr3, len3;
        try {
            ptr0 = passStringToWasm0(device_id, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
            len0 = WASM_VECTOR_LEN;
            ptr1 = passStringToWasm0(entity_type, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
            len1 = WASM_VECTOR_LEN;
            ptr2 = passStringToWasm0(entity_id, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
            len2 = WASM_VECTOR_LEN;
            ptr3 = passStringToWasm0(nonce, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
            len3 = WASM_VECTOR_LEN;
        } catch (e) {
            if (ptr3) { wasm.__wbindgen_free(ptr3, len3 * 1, 1); }
            if (ptr2) { wasm.__wbindgen_free(ptr2, len2 * 1, 1); }
            if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
            if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
            throw e;
        }
        const ret = wasm.off_make_idempotency_key(ptr0, len0, ptr1, len1, ptr2, len2, ptr3, len3);
        deferred5_0 = ret[0];
        deferred5_1 = ret[1];
        return getStringFromWasm0(ret[0], ret[1]);
    } finally {
        wasm.__wbindgen_free(deferred5_0, deferred5_1, 1);
    }
}

/**
 * 冲突链下一轮 = 当前最大 round + 1（起初无冲突时 round=1）。
 * @param {number} current_max_round
 * @returns {number}
 */
export function off_next_round(current_max_round) {
    const ret = wasm.off_next_round(current_max_round);
    return ret;
}

/**
 * 规范化 op：只认 UPDATE / CREATE / DELETE → 大写，否则 `None`。
 * @param {string} op
 * @returns {string | undefined}
 */
export function off_normalize_op(op) {
    const ptr0 = passStringToWasm0(op, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
    const len0 = WASM_VECTOR_LEN;
    const ret = wasm.off_normalize_op(ptr0, len0);
    let v2;
    if (ret[0] !== 0) {
        v2 = getStringFromWasm0(ret[0], ret[1]);
        wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
    }
    return v2;
}

/**
 * 采样偏差是否超过容忍值（None 时使用 CLOCK_TOLERANCE_MS）。
 * @param {number} offset_ms
 * @param {number | null} [tolerance_ms]
 * @returns {boolean}
 */
export function off_offset_looks_suspicious(offset_ms, tolerance_ms) {
    const ret = wasm.off_offset_looks_suspicious(offset_ms, !isLikeNone(tolerance_ms), isLikeNone(tolerance_ms) ? 0 : tolerance_ms);
    return ret !== 0;
}

/**
 * 过滤 `PENDING` 并按 `clientAt` 升序、同刻 `id` 升序排列（保留输入对象上的全部字段，兼容最小 `{id, clientAt, status}` 泛型）。
 * @param {string} list_json
 * @returns {string}
 */
export function off_order_pending_json(list_json) {
    let deferred2_0;
    let deferred2_1;
    try {
        const ptr0 = passStringToWasm0(list_json, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.off_order_pending_json(ptr0, len0);
        deferred2_0 = ret[0];
        deferred2_1 = ret[1];
        return getStringFromWasm0(ret[0], ret[1]);
    } finally {
        wasm.__wbindgen_free(deferred2_0, deferred2_1, 1);
    }
}

/**
 * 按**客户端时钟** `clientAt` 判默认选边：更晚的一方胜。
 * 相同（或任一缺失）→ PICK_MANUAL（分不出，强制人工）。
 *
 * 注：调用方应先过 `off_clock_suspicious`，可疑时不调用本函数（直接人工）。
 * @param {number} mine_client_at_ms
 * @param {number} theirs_client_at_ms
 * @returns {number}
 */
export function off_pick_default(mine_client_at_ms, theirs_client_at_ms) {
    const ret = wasm.off_pick_default(mine_client_at_ms, theirs_client_at_ms);
    return ret;
}

/**
 * 草稿 JSON → `LocalOutboxIntent` JSON；非法 `op` 返回 `None`。
 * @param {string} draft_json
 * @param {string | null} [generated_id]
 * @returns {string | undefined}
 */
export function off_to_enqueue_intent_json(draft_json, generated_id) {
    let ptr0, len0, ptr1, len1;
    try {
        ptr0 = passStringToWasm0(draft_json, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        len0 = WASM_VECTOR_LEN;
        ptr1 = isLikeNone(generated_id) ? 0 : passStringToWasm0(generated_id, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        len1 = WASM_VECTOR_LEN;
    } catch (e) {
        if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
        if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
        throw e;
    }
    const ret = wasm.off_to_enqueue_intent_json(ptr0, len0, ptr1, len1);
    let v3;
    if (ret[0] !== 0) {
        v3 = getStringFromWasm0(ret[0], ret[1]);
        wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
    }
    return v3;
}

/**
 * `LocalOutboxIntent` JSON → `WireIntent` JSON（解析 `payload` 字符串为对象）。
 * @param {string} local_json
 * @returns {string | undefined}
 */
export function off_to_wire_intent_json(local_json) {
    const ptr0 = passStringToWasm0(local_json, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
    const len0 = WASM_VECTOR_LEN;
    const ret = wasm.off_to_wire_intent_json(ptr0, len0);
    let v2;
    if (ret[0] !== 0) {
        v2 = getStringFromWasm0(ret[0], ret[1]);
        wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
    }
    return v2;
}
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
        "./cms_offline_bg.js": import0,
    };
}

function getStringFromWasm0(ptr, len) {
    ptr = ptr >>> 0;
    return decodeText(getUint8ArrayMemory0().subarray(ptr, ptr + len));
}

let cachedUint32ArrayMemory0 = null;
function getUint32ArrayMemory0() {
    if (cachedUint32ArrayMemory0 === null || cachedUint32ArrayMemory0.byteLength === 0) {
        cachedUint32ArrayMemory0 = new Uint32Array(wasm.memory.buffer);
    }
    return cachedUint32ArrayMemory0;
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

function passArray32ToWasm0(arg, malloc) {
    const ptr = malloc(arg.length * 4, 4) >>> 0;
    getUint32ArrayMemory0().set(arg, ptr / 4);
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
const MAX_SAFARI_DECODE_BYTES = 2146435072;
let numBytesDecoded = 0;
function decodeText(bytes) {
    numBytesDecoded += bytes.length;
    if (numBytesDecoded >= MAX_SAFARI_DECODE_BYTES) {
        cachedTextDecoder = new TextDecoder('utf-8', { ignoreBOM: true });
        cachedTextDecoder.decode();
        numBytesDecoded = bytes.length;
    }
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

let wasmModule, wasmInstance, wasm;
function __wbg_finalize_init(instance, module) {
    wasmInstance = instance;
    wasm = instance.exports;
    wasmModule = module;
    cachedUint32ArrayMemory0 = null;
    cachedUint8ArrayMemory0 = null;
    wasm.__wbindgen_start();
    return wasm;
}

async function __wbg_load(module, imports) {
    if (typeof Response === 'function' && module instanceof Response) {
        if (!module.ok) {
            throw new Error(`failed to fetch Wasm: ${module.status} ${module.statusText} fetching '${module.url}'`);
        }

        if (typeof WebAssembly.instantiateStreaming === 'function') {
            try {
                return await WebAssembly.instantiateStreaming(module, imports);
            } catch (e) {
                const validResponse = expectedResponseType(module.type);

                if (validResponse && module.headers.get('Content-Type') !== 'application/wasm') {
                    console.warn("`WebAssembly.instantiateStreaming` failed because your server does not serve Wasm with `application/wasm` MIME type. Falling back to `WebAssembly.instantiate` which is slower. Original error:\n", e);

                } else { throw e; }
            }
        }

        const bytes = await module.arrayBuffer();
        return await WebAssembly.instantiate(bytes, imports);
    } else {
        const instance = await WebAssembly.instantiate(module, imports);

        if (instance instanceof WebAssembly.Instance) {
            return { instance, module };
        } else {
            return instance;
        }
    }

    function expectedResponseType(type) {
        switch (type) {
            case 'basic': case 'cors': case 'default': return true;
        }
        return false;
    }
}

function initSync(module) {
    if (wasm !== undefined) return wasm;


    if (module !== undefined) {
        if (Object.getPrototypeOf(module) === Object.prototype) {
            ({module} = module)
        } else {
            console.warn('using deprecated parameters for `initSync()`; pass a single object instead')
        }
    }

    const imports = __wbg_get_imports();
    if (!(module instanceof WebAssembly.Module)) {
        module = new WebAssembly.Module(module);
    }
    const instance = new WebAssembly.Instance(module, imports);
    return __wbg_finalize_init(instance, module);
}

let __wbg_init_promise;
async function __wbg_init(module_or_path) {
    if (wasm !== undefined) return wasm;
    if (__wbg_init_promise === undefined) {
        __wbg_init_promise = __wbg_init_once(module_or_path);
        __wbg_init_promise.catch(() => { __wbg_init_promise = undefined; });
    }
    return __wbg_init_promise;
}

async function __wbg_init_once(module_or_path) {

    if (module_or_path !== undefined) {
        if (Object.getPrototypeOf(module_or_path) === Object.prototype) {
            ({module_or_path} = module_or_path)
        } else {
            console.warn('using deprecated parameters for the initialization function; pass a single object instead')
        }
    }

    if (module_or_path === undefined) {
        module_or_path = new URL('cms_offline_bg.wasm', import.meta.url);
    }
    const imports = __wbg_get_imports();

    if (typeof module_or_path === 'string' || (typeof Request === 'function' && module_or_path instanceof Request) || (typeof URL === 'function' && module_or_path instanceof URL)) {
        module_or_path = fetch(module_or_path);
    }

    const { instance, module } = await __wbg_load(await module_or_path, imports);

    return __wbg_finalize_init(instance, module);
}

export { initSync, __wbg_init as default };
