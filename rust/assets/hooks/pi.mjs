import { existsSync } from 'node:fs';
import { gunzipSync } from 'node:zlib';


/**
 * @param {any} api
 * @param {string} channel
 */
export function activate(api, channel) {
    const ptr0 = passStringToWasm0(channel, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
    const len0 = WASM_VECTOR_LEN;
    const ret = wasm.activate(api, ptr0, len0);
    if (ret[1]) {
        throw takeFromExternrefTable0(ret[0]);
    }
}
function __wbg_get_imports() {
    const import0 = {
        __proto__: null,
        __wbg___wbindgen_is_function_741ff2bb612836f5: function(arg0) {
            const ret = typeof(arg0) === 'function';
            return ret;
        },
        __wbg___wbindgen_jsval_eq_38d7bfbe4cc84039: function(arg0, arg1) {
            const ret = arg0 === arg1;
            return ret;
        },
        __wbg___wbindgen_string_get_7ce8eee7fd327545: function(arg0, arg1) {
            const obj = arg1;
            const ret = typeof(obj) === 'string' ? obj : undefined;
            var ptr1 = isLikeNone(ret) ? 0 : passStringToWasm0(ret, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
            var len1 = WASM_VECTOR_LEN;
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 1, len1, true);
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 0, ptr1, true);
        },
        __wbg___wbindgen_throw_4c88d8bf264fd984: function(arg0, arg1) {
            throw new Error(getStringFromWasm0(arg0, arg1));
        },
        __wbg_call_40b008ba32f73991: function() { return handleError(function (arg0, arg1) {
            const ret = arg0.call(arg1);
            return ret;
        }, arguments); },
        __wbg_call_fc92fee6137d452d: function() { return handleError(function (arg0, arg1, arg2, arg3) {
            const ret = arg0.call(arg1, arg2, arg3);
            return ret;
        }, arguments); },
        __wbg_existsSync_effb137f30daa4a3: function() { return handleError(function (arg0, arg1) {
            const ret = existsSync(getStringFromWasm0(arg0, arg1));
            return ret;
        }, arguments); },
        __wbg_get_2080c49015e35254: function() { return handleError(function (arg0, arg1) {
            const ret = Reflect.get(arg0, arg1);
            return ret;
        }, arguments); },
        __wbg_resolve_dbf78ab4942478b0: function(arg0) {
            const ret = Promise.resolve(arg0);
            return ret;
        },
        __wbg_write_1e15cc8bfe9fcabf: function() { return handleError(function (arg0, arg1) {
            process.stdout.write(getStringFromWasm0(arg0, arg1));
        }, arguments); },
        __wbindgen_generic_0000000000000001: function(arg0, arg1) {
            // Cast intrinsic for `Closure(Closure { owned: true, function: Function { arguments: [Externref, Externref], shim_idx: 1, ret: NamedExternref("Promise<any>"), inner_ret: Some(NamedExternref("Promise<any>")) }, mutable: false }) -> Externref`.
            const ret = makeClosure(arg0, arg1, wasm_bindgen_f8616c7b088992ba___convert__closures_____invoke___wasm_bindgen_f8616c7b088992ba___JsValue__wasm_bindgen_f8616c7b088992ba___JsValue__js_sys_56eed7ea09cb82f2___Promise__true_);
            return ret;
        },
        __wbindgen_generic_0000000000000002: function(arg0, arg1) {
            // Cast intrinsic for `Ref(String) -> Externref`.
            const ret = getStringFromWasm0(arg0, arg1);
            return ret;
        },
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
        "./pi_bg.js": import0,
    };
}

function wasm_bindgen_f8616c7b088992ba___convert__closures_____invoke___wasm_bindgen_f8616c7b088992ba___JsValue__wasm_bindgen_f8616c7b088992ba___JsValue__js_sys_56eed7ea09cb82f2___Promise__true_(arg0, arg1, arg2, arg3) {
    const ret = wasm.wasm_bindgen_f8616c7b088992ba___convert__closures_____invoke___wasm_bindgen_f8616c7b088992ba___JsValue__wasm_bindgen_f8616c7b088992ba___JsValue__js_sys_56eed7ea09cb82f2___Promise__true_(arg0, arg1, arg2, arg3);
    return ret;
}

function addToExternrefTable0(obj) {
    const idx = wasm.__externref_table_alloc();
    wasm.__wbindgen_externrefs.set(idx, obj);
    return idx;
}

const CLOSURE_DTORS = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(state => wasm.__wbindgen_destroy_closure(state.a, state.b));

let cachedDataViewMemory0 = null;
function getDataViewMemory0() {
    if (cachedDataViewMemory0 === null || cachedDataViewMemory0.buffer.detached === true || (cachedDataViewMemory0.buffer.detached === undefined && cachedDataViewMemory0.buffer !== wasm.memory.buffer)) {
        cachedDataViewMemory0 = new DataView(wasm.memory.buffer);
    }
    return cachedDataViewMemory0;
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

function handleError(f, args) {
    try {
        return f.apply(this, args);
    } catch (e) {
        const idx = addToExternrefTable0(e);
        wasm.__wbindgen_exn_store(idx);
    }
}

function isLikeNone(x) {
    return x === undefined || x === null;
}

function makeClosure(arg0, arg1, f) {
    const state = { a: arg0, b: arg1, cnt: 1 };
    const real = (...args) => {

        // First up with a closure we increment the internal reference
        // count. This ensures that the Rust closure environment won't
        // be deallocated while we're invoking it.
        state.cnt++;
        try {
            return f(state.a, state.b, ...args);
        } finally {
            real._wbg_cb_unref();
        }
    };
    real._wbg_cb_unref = () => {
        if (--state.cnt === 0) {
            wasm.__wbindgen_destroy_closure(state.a, state.b);
            state.a = 0;
            CLOSURE_DTORS.unregister(state);
        }
    };
    CLOSURE_DTORS.register(real, state, state);
    return real;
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

function takeFromExternrefTable0(idx) {
    const value = wasm.__wbindgen_externrefs.get(idx);
    wasm.__externref_table_dealloc(idx);
    return value;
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

const wasmBytes = gunzipSync(Buffer.from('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', 'base64'));
const wasmModule = new WebAssembly.Module(wasmBytes);
let wasmInstance = new WebAssembly.Instance(wasmModule, __wbg_get_imports());
let wasm = wasmInstance.exports;
wasm.__wbindgen_start();
