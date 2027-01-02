/** Main-thread connection to a dedicated browser-core worker. */

import { readCoreReply } from "../protocol/binary.ts";
import type { Bytes } from "../protocol/mod.ts";
import type { CoreBridge } from "./core-bridge.ts";
import type {
  WorkerCall,
  WorkerReply,
  WorkerRequest,
  WorkerResult,
} from "./messages.ts";

interface PendingCall {
  readonly resolve: (reply: WorkerResult) => void;
  readonly reject: (error: Error) => void;
}

/** A bridge and its worker's independently managed lifetime. */
export interface WorkerCore {
  /** The four browser core entry points. */
  readonly core: CoreBridge;

  /** Total bytes in transferred buffers in both directions. */
  readonly transferred: number;

  /** Whether the worker has failed or was closed, so that every call rejects. */
  readonly failed: boolean;

  /** Terminates the worker and rejects its outstanding calls. */
  close(): void;
}

/** Starts a dedicated worker and transfers ownership of the supplied WASM bytes. */
export function openWorkerCore(
  source: URL | WebAssembly.Module | Bytes,
  workerUrl?: URL,
  onReady?: () => void,
): WorkerCore {
  const worker = workerUrl
    ? new Worker(workerUrl, { type: "module" })
    : new Worker(new URL("./core-worker.ts", import.meta.url), {
      type: "module",
    });
  const calls = new Map<number, PendingCall>();
  // A worker that ignores an unfamiliar submit mode would commit a preview.
  let canPrepare = false;
  let nextId = 0;
  let transferred = 0;
  let failure: Error | undefined;

  function stop(error: Error): void {
    if (failure) return;
    failure = error;
    worker.onmessage = null;
    worker.onmessageerror = null;
    worker.onerror = null;
    for (const call of calls.values()) call.reject(error);
    calls.clear();
    worker.terminate();
  }

  worker.onmessage = ({ data }: MessageEvent<WorkerReply>) => {
    if ("failed" in data) {
      stop(new Error("Browser core worker failed", { cause: data.trap }));
      return;
    }
    if ("ready" in data) {
      canPrepare = data.canPrepare === true;
      onReady?.();
      return;
    }
    transferred += data.bytes.byteLength + (data.tick?.byteLength ?? 0);
    const call = calls.get(data.id);
    if (!call) {
      stop(new Error("Unexpected browser core reply"));
      return;
    }
    calls.delete(data.id);
    call.resolve(data);
  };
  worker.onmessageerror = () => stop(new Error("Invalid browser core reply"));
  worker.onerror = (error) => {
    error.preventDefault();
    stop(new Error("Browser core worker failed"));
  };

  function send(request: WorkerRequest, transfer: ArrayBuffer[] = []): void {
    for (const buffer of transfer) transferred += buffer.byteLength;
    worker.postMessage(request, transfer);
  }

  try {
    send(
      { source: source instanceof URL ? source.href : source },
      source instanceof Uint8Array ? [source.buffer] : [],
    );
  } catch (error) {
    const failure = new Error("Browser core worker initialization failed", {
      cause: error,
    });
    stop(failure);
    throw failure;
  }

  async function call(
    request: WorkerCall,
    dispatched?: () => void,
  ): Promise<Bytes> {
    return (await exchange(request, dispatched)).bytes;
  }

  function exchange(
    request: WorkerCall,
    dispatched?: () => void,
  ): Promise<WorkerResult> {
    if (failure) return Promise.reject(failure);
    return new Promise((resolve, reject) => {
      calls.set(request.id, { resolve, reject });
      try {
        const transfer = "bytes" in request ? [request.bytes.buffer] : [];
        send(request, transfer);
        dispatched?.();
      } catch (error) {
        stop(
          new Error("Browser core request could not be sent", { cause: error }),
        );
      }
    });
  }

  return {
    get transferred() {
      return transferred;
    },
    get failed() {
      return failure !== undefined;
    },
    core: {
      canPrepare() {
        return !failure && canPrepare;
      },
      deliver: (bytes) =>
        call({ id: ++nextId, entry: "deliver", bytes: bytes.slice() }),
      async deliverAndTick(bytes, nowMs, behind) {
        const result = await exchange({
          id: ++nextId,
          entry: "deliver",
          bytes: bytes.slice(),
          nowMs,
          behind,
        });
        if (!result.tick) {
          readCoreReply(result.bytes);
          throw new Error("Missing worker tick");
        }
        return [result.bytes, result.tick];
      },
      submit: (bytes, nowMs, mode, dispatched) =>
        call({
          id: ++nextId,
          entry: "submit",
          bytes: bytes.slice(),
          nowMs,
          ...(mode && { mode }),
        }, dispatched),
      tick: (nowMs, behind) =>
        call({ id: ++nextId, entry: "tick", nowMs, behind }),
      unsubscribe: (target) =>
        call({ id: ++nextId, entry: "unsubscribe", target }),
    },
    close: () => stop(new Error("Browser core worker shut down")),
  };
}
