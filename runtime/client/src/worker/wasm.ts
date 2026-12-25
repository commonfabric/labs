/** The browser-core ABI adapter used inside the dedicated worker. */

// The worker must install its message handler synchronously. The protocol
// barrel also initializes the asynchronous hash implementation.
import {
  type Bytes,
  FrameReader,
  FrameWriter,
  MAX_FRAME_BYTES,
} from "../protocol/binary.ts";
import type { CoreBridge, UnsubscribeTarget } from "./core-bridge.ts";

type Entry = (address: number, length: number) => bigint;

interface BrowserExports {
  readonly memory: WebAssembly.Memory;
  readonly alloc: (length: number) => number;
  readonly dealloc: (address: number, length: number) => void;
  readonly guest_can_write: Entry;
  readonly deliver: Entry;
  readonly submit: Entry;
  readonly tick: Entry;
  readonly unsubscribe: Entry;
}

function checkExports(
  exports: WebAssembly.Exports,
): asserts exports is WebAssembly.Exports & BrowserExports {
  const {
    memory,
    alloc,
    dealloc,
    deliver,
    submit,
    tick,
    unsubscribe,
    guest_can_write,
  } = exports;
  if (
    !(memory instanceof WebAssembly.Memory) || typeof alloc !== "function" ||
    typeof dealloc !== "function" || typeof deliver !== "function" ||
    typeof submit !== "function" || typeof tick !== "function" ||
    typeof unsubscribe !== "function" || typeof guest_can_write !== "function"
  ) {
    throw new TypeError("Missing browser core WASM exports");
  }
}

function timedFrame(nowMs: number, buffer?: Bytes, prepare = false): Bytes {
  if (!Number.isFinite(nowMs) || nowMs < 0) {
    throw new RangeError("Invalid host clock");
  }
  const writer = new FrameWriter();
  if (prepare) writer.u64(0xffff_ffff_ffff_fffen);
  writer.f64(nowMs);
  if (buffer !== undefined) writer.bytes(new FrameReader(buffer).rest());
  return writer.finish();
}

let trial: BroadcastChannel | undefined;

/** Adapts one WASM instance's linear-memory transport to the CoreBridge. */
export function bindWasmCore(exports: WebAssembly.Exports): CoreBridge & {
  guestCanWrite(request: Bytes): Bytes;
} {
  checkExports(exports);
  const wasm: BrowserExports = exports;

  function exchange(entry: Entry, request: Bytes): Bytes {
    new FrameReader(request);
    const length = request.length;
    const address = wasm.alloc(length) >>> 0;
    if (address === 0) throw new Error("Core ABI allocation failed");

    new Uint8Array(wasm.memory.buffer, address, length).set(request);
    // If this throws, the core has stopped. Another call into it would throw
    // too, and hide the first error.
    // deno-lint-ignore no-explicit-any
    const steps = () => Number((exports as any).trial_steps());
    const before = steps();
    const began = performance.now();
    const packed = entry(address, length);
    // An open channel would keep the Deno process that builds the shell alive.
    if (!("Deno" in globalThis)) trial ??= new BroadcastChannel("trial");
    trial?.postMessage({
      call: Object.keys(exports).find((name) => exports[name] === entry),
      ms: performance.now() - began,
      steps: steps() - before,
      sent: length,
    });
    if (packed === 0n) {
      wasm.dealloc(address, length);
      throw new Error("Core ABI exchange failed");
    }

    const replyAddress = Number(BigInt.asUintN(64, packed) >> 32n);
    const replyLength = Number(packed & 0xffff_ffffn);
    try {
      if (replyAddress === 0 || replyLength > MAX_FRAME_BYTES) {
        throw new RangeError("Invalid core ABI reply bounds");
      }
      // The entry may grow memory. Copy from the current buffer before release.
      return new Uint8Array(wasm.memory.buffer, replyAddress, replyLength)
        .slice();
    } finally {
      wasm.dealloc(replyAddress, replyLength);
    }
  }

  return {
    guestCanWrite: (request) => exchange(wasm.guest_can_write, request),
    deliver: (buffer) => exchange(wasm.deliver, buffer),
    submit: (buffer, nowMs, mode) =>
      exchange(
        wasm.submit,
        mode === "mapping"
          ? buffer
          : timedFrame(nowMs, buffer, mode === "prepare"),
      ),
    tick: (nowMs) => exchange(wasm.tick, timedFrame(nowMs)),
    unsubscribe(target: UnsubscribeTarget) {
      const writer = new FrameWriter();
      if (target.kind === "subscription") {
        writer.u8(0);
        writer.u32(target.subId);
      } else {
        writer.u8(1);
        writer.identifier(target.sessionId);
      }
      return exchange(wasm.unsubscribe, writer.finish());
    },
  };
}
