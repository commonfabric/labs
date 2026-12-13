/** Display-only response buffers for mounted text holes (EFFECT-34 through EFFECT-36). */

import type { Change, HoleId, InstanceRef } from "../render/mod.ts";

/** A decoded text destination verified by the core for this subscription. */
export interface StreamTarget {
  /** Session-local subscription number. */
  readonly subscription: number;

  /** Explicit mount or active region within it. */
  readonly instance: InstanceRef;

  /** Number of the template's text hole. */
  readonly hole: HoleId;
}

/** Identity of one binding. Keep the object returned by `open` for its lifetime. */
export interface StreamHandle {
  /** Destination of this generation's text. */
  readonly target: StreamTarget;
}

/** Timings relative to the request start on the controller's clock. */
export interface StreamMetrics {
  /** Number of nonempty parts delivered to this binding. */
  readonly chunkCount: number;

  /** Elapsed time at the first part's arrival. */
  readonly firstChunkMs?: number;

  /** Elapsed time when the renderer applied the first live text. */
  readonly firstRenderMs?: number;
}

/** A renderer command restricted to text content. */
type TextChange = Extract<Change, { kind: "SetHole" }> & { value: string };

/** Pending and displayed values for one generation. */
interface Live {
  /** Identity used to discard late parts and settlements. */
  readonly handle: StreamHandle;

  /** Origin for both latency measurements. */
  readonly started: number;

  /** Accumulated text including parts awaiting the next frame. */
  text: string;

  /** Last value applied to the hole, if any. */
  displayed?: string;

  /** Measurements for the current generation. */
  metrics: StreamMetrics;
}

/** Helper for matching independently decoded region paths by value. */
function key({ subscription, instance, hole }: StreamTarget): string {
  let path = `${subscription}/${hole}`;
  while (typeof instance !== "number") {
    path += `/${instance.region}`;
    instance = instance.instance;
  }
  return `${path}/${instance}`;
}

/** Helper for producing a single renderer write to the existing mount. */
function change({ instance, hole }: StreamTarget, value: string): TextChange {
  return { kind: "SetHole", instance, hole, value };
}

/** Helper for batching deliveries in browsers and hosts without a paint loop. */
function schedule(flush: () => void): void {
  if (typeof requestAnimationFrame === "function") requestAnimationFrame(flush);
  else queueMicrotask(flush);
}

/**
 * Batches authorized text updates for a renderer. The host passes only
 * mounted text holes and releases a binding on unmount or revocation.
 */
export class StreamController {
  readonly #active = new Map<string, Live>();
  readonly #pending = new Set<Live>();
  readonly #apply: (changes: readonly TextChange[]) => void;
  readonly #schedule: (flush: () => void) => void;
  readonly #now: () => number;
  #scheduled = false;

  /** Constructs an instance with a renderer, frame scheduler and monotonic clock. */
  constructor(
    apply: (changes: readonly TextChange[]) => void,
    scheduleFrame = schedule,
    now = () => performance.now(),
  ) {
    this.#apply = apply;
    this.#schedule = scheduleFrame;
    this.#now = now;
  }

  /** Number of mounted bindings still awaiting a committed row. */
  get size(): number {
    return this.#active.size;
  }

  /** Starts a fresh generation and clears any superseded live text. */
  open(target: StreamTarget, started = this.#now()): StreamHandle {
    const id = key(target);
    const previous = this.#active.get(id);
    if (previous) this.cancel(previous.handle);
    const handle = { target };
    this.#active.set(id, {
      handle,
      started,
      text: "",
      metrics: { chunkCount: 0 },
    });
    return handle;
  }

  /** Appends an incremental part in delivery order. */
  chunk(handle: StreamHandle, part: string): void {
    const live = this.#lookup(handle);
    if (live && part) this.#queue(live, live.text + part);
  }

  /** Applies a complete kind-7 prefix or reconnect replay. Empty text resets the hole. */
  replace(handle: StreamHandle, text: string): void {
    const live = this.#lookup(handle);
    if (!live) return;
    if (!text) this.cancel(handle);
    else if (live.text !== text) this.#queue(live, text);
  }

  /** Returns the current measurements while this binding is active. */
  metrics(handle: StreamHandle): StreamMetrics | undefined {
    return this.#lookup(handle)?.metrics;
  }

  /** Hands the hole directly to the confirmed row, discarding queued parts. */
  commit(handle: StreamHandle, value: string): StreamMetrics | undefined {
    const live = this.#lookup(handle);
    if (!live) return;
    this.#active.delete(key(handle.target));
    this.#pending.delete(live);
    if (live.displayed !== value) this.#apply([change(handle.target, value)]);
    return live.metrics;
  }

  /** Drops a canceled or failed generation and clears its live display. */
  cancel(handle: StreamHandle): void {
    const live = this.#lookup(handle);
    if (!live) return;
    this.#active.delete(key(handle.target));
    this.#pending.delete(live);
    if (live.displayed !== undefined) this.#apply([change(handle.target, "")]);
  }

  /** Clears a subscription's buffers before its mounts are removed. */
  close(subscription: number): void {
    for (const { handle } of this.#active.values()) {
      if (handle.target.subscription === subscription) this.cancel(handle);
    }
  }

  /** Helper for ignoring deliveries from an earlier binding of the same hole. */
  #lookup(handle: StreamHandle): Live | undefined {
    const live = this.#active.get(key(handle.target));
    return live?.handle === handle ? live : undefined;
  }

  /** Helper for recording arrival separately from the first rendered frame. */
  #queue(live: Live, text: string): void {
    live.text = text;
    live.metrics = {
      ...live.metrics,
      chunkCount: live.metrics.chunkCount + 1,
      firstChunkMs: live.metrics.firstChunkMs ?? this.#now() - live.started,
    };
    this.#pending.add(live);
    if (this.#scheduled) return;
    this.#scheduled = true;
    this.#schedule(() => this.#flush());
  }

  /** Helper for applying at most one change per dirty hole in a frame. */
  #flush(): void {
    this.#scheduled = false;
    if (!this.#pending.size) return;
    const batch = [...this.#pending];
    this.#pending.clear();
    this.#apply(batch.map((live) => change(live.handle.target, live.text)));
    for (const live of batch) {
      live.displayed = live.text;
      if (live.metrics.firstRenderMs === undefined) {
        live.metrics = {
          ...live.metrics,
          firstRenderMs: this.#now() - live.started,
        };
      }
    }
  }
}
