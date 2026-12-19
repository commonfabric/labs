/** Owns the lifetime, scheduling and message boundary of one guest frame. */

import { isPlainObject } from "@commonfabric/js-values/types";
import type {
  GuestBounds,
  GuestBridgeMessage,
  GuestBytes,
  GuestOutcome,
  GuestState,
  GuestTheme,
  GuestWindowRequest,
} from "@commonfabric/pattern-language/guest";

import {
  browserFrameScheduler,
  type Clock,
  type FrameScheduler,
} from "../host/scheduler.ts";
import type { BlobRef } from "../protocol/blob.ts";
import {
  diffGuest,
  type GuestBindings,
  type GuestSnapshot,
  type GuestWindows,
  type Labeled,
  projectGuest,
} from "./snapshot.ts";
import { createGuestHandles } from "./values.ts";

/** Visible result of a client event. A retry resumes the same event identity. */
export type GuestEventResult<L> =
  | { kind: "committed"; result?: Labeled<L>; rows?: Labeled<L, string>[] }
  | { kind: "refused"; class: string; reason: string; label?: L }
  | { kind: "fault" }
  | { kind: "busy"; retry: () => Promise<GuestEventResult<L>> };

/** Session services. The client owns prediction, authorization and retry timing. */
export interface GuestHost<L> {
  /** Bound plan node. */
  bindings: GuestBindings;

  /** Authenticated session principal. */
  viewer: string;

  /** Deployment limits for this frame. */
  bounds: GuestBounds;

  /** Empty kernel label for a new frame. */
  empty: L;

  /** Returns the immutable join of two kernel labels. */
  join(left: L, right: L): L;

  /** Reads all bindings at one position. Call refresh when more are ready. */
  read(windows: GuestWindows): GuestSnapshot<L> | undefined;

  /** Dispatches an untrusted event with the same label on every argument. */
  call?(name: string, args: unknown, label: L): Promise<GuestEventResult<L>>;

  /**
   * Applies a value or clear immediately. The shared session room publishes
   * the latest entry at the frame and rate limits of CLIENT-95.
   */
  present?(
    name: string,
    change: { value: unknown } | { clear: true },
    label: L,
  ): void;

  /** Measures a value using the deployment's presence codec. */
  presenceSize?(name: string, value: unknown): number;

  /** Verified assets indexed by relative path. */
  assets?: ReadonlyMap<string, GuestBytes>;

  /** Resolves a current authorized delivery for this file (EFFECT-59). */
  blob?(ref: BlobRef): Promise<Labeled<L, GuestBytes> | undefined>;

  /** Monotonic time for the frame's event budget. */
  clock?: Clock;

  /** Session scheduler for visible updates and paced events. */
  scheduler?: FrameScheduler;
}

/** Schedules at most one send per interval, with a bounded FIFO of waiting sends. */
function pace(
  rate: number,
  capacity: number,
  clock: Clock,
  scheduler: FrameScheduler,
) {
  const queue: (() => void)[] = [];
  let next = 0;
  let cancelDelay: (() => void) | undefined;

  function drain() {
    cancelDelay = undefined;
    if (!queue.length) return;
    const now = clock.now();
    if (now < next) {
      cancelDelay = scheduler.delay(drain, Math.ceil(next - now));
      return;
    }
    next = now + 1000 / rate;
    queue.shift()!();
    if (queue.length) drain();
  }

  return {
    enqueue(send: () => void) {
      if (
        queue.length >= capacity && (queue.length || clock.now() < next)
      ) return false;
      queue.push(send);
      if (!cancelDelay) drain();
      return true;
    },
    close() {
      cancelDelay?.();
      queue.length = 0;
    },
  };
}

function numbered(n: unknown): n is number {
  return typeof n === "number" && Number.isSafeInteger(n) && n >= 0;
}

/** Starts one private v1 channel. Attach it once the frame document loads. */
export function createGuestBridge<L>(
  host: GuestHost<L>,
  files = host.assets,
  readTheme?: () => GuestTheme | undefined,
) {
  const { bindings, bounds } = host;
  if (bindings.version !== 1) throw new Error("Unsupported guest version");
  if (
    !numbered(bounds.queuedEvents) || !numbered(bounds.window) ||
    !bounds.window ||
    !numbered(bounds.eventsPerSecond) || !bounds.eventsPerSecond ||
    !numbered(bounds.presencePerSecond) || !bounds.presencePerSecond ||
    !numbered(bounds.presenceBytes)
  ) throw new TypeError("Invalid guest bounds");

  if (host.present && !host.presenceSize) {
    throw new Error("Missing presence codec");
  }
  const { port1: port, port2 } = new MessageChannel();
  const handles = createGuestHandles();
  const scheduler = host.scheduler ?? browserFrameScheduler;
  const events = pace(
    bounds.eventsPerSecond,
    bounds.queuedEvents,
    host.clock ?? performance,
    scheduler,
  );
  const pending = new Set<number>();
  const assets = new Set<number>();
  const windows: Record<string, GuestWindowRequest> = Object.create(null);
  for (const [name, type] of Object.entries(bindings.inputs ?? {})) {
    if (typeof type === "object" && "collection" in type) {
      windows[name] = { cursor: 0, count: bounds.window };
    }
  }
  let label = host.empty;
  let attached = false;
  let closed = false;
  let hello = false;
  let hidden = false;
  let catchUp = false;
  let previous: GuestState | undefined;
  let cancel: (() => void) | undefined;

  function send(message: GuestBridgeMessage) {
    if (!closed) port.postMessage(message);
  }

  /** Commits the snapshot label only when the complete projection crosses. */
  function draw() {
    cancel = undefined;
    if (closed || hidden) return;
    const snapshot = host.read(windows);
    if (!snapshot) return;
    let joined = label;
    const state = projectGuest(
      bindings,
      snapshot,
      host.viewer,
      handles,
      windows,
      (observation) => {
        joined = host.join(joined, observation);
      },
    );
    if (!state) return;
    const theme = readTheme?.();
    if (theme) state.theme = { ...theme };
    if (!previous) {
      send({
        ...state,
        kind: "init",
        bounds,
        verbs: Object.keys(bindings.verbs ?? {}),
        assets: Array.from(
          files ?? [],
          ([path, file]) => ({
            path,
            type: file.type,
            size: file.bytes.byteLength,
          }),
        ),
      });
    } else {
      const change = catchUp ? state : diffGuest(previous, state);
      if (!Object.keys(change).length) return;
      send({ ...change, kind: "update" });
    }
    label = joined;
    previous = state;
    catchUp = false;
  }

  function refresh() {
    if (!hello || closed || hidden || cancel) return;
    if (!previous) draw();
    else cancel = scheduler.requestFrame(draw);
  }

  function request(name: string, page: unknown) {
    if (
      !Object.hasOwn(windows, name) || !isPlainObject(page) ||
      !numbered(page.cursor) || !numbered(page.count) || !page.count
    ) return;
    windows[name] = {
      cursor: page.cursor,
      count: Math.min(page.count, bounds.window),
    };
    refresh();
  }

  function finish(call: number, outcome: GuestOutcome) {
    if (pending.delete(call)) send({ kind: "outcome", call, outcome });
  }

  /** Keeps intermediate server backpressure inside the client. */
  async function dispatch(call: number, name: string, args: unknown) {
    try {
      let response = await host.call!(name, args, label);
      while (!closed && response.kind === "busy") {
        response = await response.retry();
      }
      if (closed) return;
      if (response.kind === "committed") {
        const result = bindings.verbs![name].result;
        const outcome: GuestOutcome = { kind: "committed" };
        if (response.result && result) {
          outcome.result = handles.project(result, response.result.value);
          label = host.join(label, response.result.label);
        }
        if (response.rows) {
          outcome.rows = response.rows.map((item) => {
            label = host.join(label, item.label);
            return handles.row(item.value);
          });
        }
        finish(call, outcome);
      } else if (response.kind === "refused") {
        if (response.label !== undefined) {
          label = host.join(label, response.label);
        }
        finish(call, {
          kind: "refused",
          class: response.class,
          reason: response.reason,
        });
      } else finish(call, { kind: "fault" });
    } catch {
      finish(call, { kind: "fault" });
    }
  }

  function call(id: number, name: unknown, value: unknown) {
    if (pending.has(id)) return;
    pending.add(id);
    try {
      if (
        !host.call || typeof name !== "string" || !bindings.verbs ||
        !Object.hasOwn(bindings.verbs, name)
      ) {
        throw new TypeError("Unknown guest verb");
      }
      const args = handles.argument(bindings.verbs[name].args, value);
      if (
        !events.enqueue(() => {
          void dispatch(id, name, args);
        })
      ) finish(id, { kind: "busy" });
    } catch {
      finish(id, {
        kind: "refused",
        class: "invalid",
        reason: "Invalid guest call",
      });
    }
  }

  /** Validates the publication before the session applies it locally. */
  function present(name: unknown, data: Readonly<Record<string, unknown>>) {
    if (
      !host.present || typeof name !== "string" || !bindings.presence ||
      !Object.hasOwn(bindings.presence, name)
    ) return;
    const set = Object.hasOwn(data, "value");
    let value: unknown;
    if (set) {
      try {
        value = handles.argument(bindings.presence[name], data.value);
        const size = host.presenceSize?.(name, value);
        if (!numbered(size) || size > bounds.presenceBytes) return;
      } catch {
        return;
      }
    }
    host.present(name, set ? { value } : { clear: true }, label);
  }

  async function asset(request: number, key: unknown) {
    if (assets.has(request)) return;
    assets.add(request);
    let file: GuestBytes | undefined;
    try {
      if (typeof key === "string") file = files?.get(key);
      else if (isPlainObject(key) && typeof key.blob === "string") {
        const ref = handles.argument("blob", key) as BlobRef;
        const result = await host.blob?.(ref);
        if (!closed && result) {
          label = host.join(label, result.label);
          file = result.value;
        }
      }
    } catch {
      // Missing, withheld and unknown files have the same reply.
    }
    if (assets.delete(request)) {
      send({
        kind: "asset",
        request,
        file: file && { type: file.type, bytes: file.bytes.slice() },
      });
    }
  }

  port.onmessage = ({ data }: MessageEvent<unknown>) => {
    if (closed || !isPlainObject(data)) return;
    if (!hello) {
      if (data.kind !== "hello" || data.version !== 1) return;
      if (isPlainObject(data.windows)) {
        for (const [name, page] of Object.entries(data.windows)) {
          request(name, page);
        }
      }
      hello = true;
      refresh();
      return;
    }
    if (!previous) return;
    switch (data.kind) {
      case "call":
        if (numbered(data.call)) call(data.call, data.name, data.args);
        break;
      case "window":
        if (typeof data.name === "string") request(data.name, data);
        break;
      case "present":
        present(data.name, data);
        break;
      case "asset":
        if (numbered(data.request)) void asset(data.request, data.asset);
    }
  };

  return {
    attach(
      target: {
        postMessage(data: unknown, origin: string, ports: MessagePort[]): void;
      },
    ) {
      if (closed || attached) throw new Error("Guest channel already used");
      target.postMessage({ kind: "guest-port" }, "*", [port2]);
      attached = true;
    },
    get label() {
      return label;
    },
    refresh,
    setHidden(value: boolean) {
      if (hidden === value || closed) return;
      hidden = value;
      if (hidden) {
        cancel?.();
        cancel = undefined;
        catchUp = true;
      } else refresh();
    },
    close() {
      if (closed) return;
      for (const id of pending) finish(id, { kind: "closed" });
      for (const request of assets) send({ kind: "asset", request });
      assets.clear();
      closed = true;
      cancel?.();
      events.close();
      handles.clear();
      label = host.empty;
      previous = undefined;
      port.close();
      if (!attached) port2.close();
    },
  };
}
