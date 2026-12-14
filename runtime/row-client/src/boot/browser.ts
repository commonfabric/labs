/** Adopts a filled session before starting its live socket. */

import { browserCoreCodec } from "../../../core/abi/browser-codec.ts";
import { RowClientHost, type RowTransportListener } from "../host/mod.ts";
import { PendingEventsStore } from "../host/pending-events.ts";
import { decodeControl } from "../protocol/mod.ts";
import type { RenderEvent } from "../render/mod.ts";
import { openWorkerCore } from "../worker/mod.ts";
import { adoptFirst, firstTransport } from "./mod.ts";
import { registerComponents } from "./components.ts";
import { editorCodec } from "./editors.ts";
import { mountHistory } from "./history.ts";
import { reloadForUpdate } from "./reload.ts";
import { selectViewer } from "./viewer.ts";

const root = document.querySelector("main")!;
const config = JSON.parse(document.querySelector("#boot")!.textContent!);
const first = await adoptFirst(root, config);
root.replaceChildren();
registerComponents();
selectViewer(root, config.viewers, config.viewer);

// A history entry survives reload and isolates simultaneous tabs for one
// principal. Each adoption starts with fresh rows and subscription positions.
const tab = history.state?.cfTab ?? crypto.randomUUID();
history.replaceState({ ...history.state, cfTab: tab }, "");
const events = new PendingEventsStore(
  config.identity ?? location.origin,
  config.viewers[config.viewer],
  tab,
);
const codec = editorCodec(
  browserCoreCodec,
  first.sub.instance,
  config.localEditors,
);
let submission: PromiseWithResolvers<void> | undefined;
const actions: string[] = [];
let toolbar: ReturnType<typeof mountHistory> | undefined;
let subscription = first.sub.subId;
let branch: bigint | undefined;
let baseline: PromiseWithResolvers<void> | undefined;
let loaded = false;
let drained: PromiseWithResolvers<void> | undefined;

/** Waits for both worker computation and authoritative event receipts. */
async function settled() {
  if (submission) await submission.promise;
  if (events.actions.length) {
    drained = Promise.withResolvers<void>();
    await drained.promise;
  }
}

/** Each engine session starts at sequence one and owns a fresh view lifetime. */
function show(id?: bigint) {
  listener.connected(false);
  host.unmount(subscription);
  branch = id;
  baseline = Promise.withResolvers<void>();
  loaded = false;
  host.subscribe({
    ...first.sub,
    branch,
    subId: ++subscription,
    includeChanges: false,
  });
  listener.connected(true);
  return baseline.promise;
}

/** Captures labels before focus changes, including gestures queued behind a delivery. */
class BrowserHost extends RowClientHost {
  override submit(gesture: RenderEvent) {
    if (root.inert) return;
    const element = document.activeElement;
    actions.push(
      element?.getAttribute("aria-label")?.trim() ||
        element?.closest("button,cf-button")?.textContent?.trim() ||
        gesture.eventType + " " + gesture.bindingIndex,
    );
    submission ??= Promise.withResolvers<void>();
    super.submit(gesture);
  }
}

/** The host processes submissions in order, even across asynchronous worker calls. */
function finishGesture() {
  actions.shift();
  if (!actions.length) {
    submission?.resolve();
    submission = undefined;
  }
}

let retry: ReturnType<typeof setTimeout> | undefined;

/** Retries stored events only when their busy deadline permits it. */
function replay() {
  clearTimeout(retry);
  if (socket?.readyState !== WebSocket.OPEN) return;
  const deadline = events.replay((bytes) => {
    socket!.send(bytes);
    return true;
  });
  if (deadline !== undefined) {
    retry = setTimeout(replay, Math.max(0, deadline - Date.now()));
  }
}

const started = performance.now();
const workerUrl = config.workerUrl ?? URL.createObjectURL(
  new Blob([Uint8Array.fromBase64(config.worker)], {
    type: "text/javascript",
  }),
);
const worker = openWorkerCore(
  config.wasmUrl
    ? new URL(config.wasmUrl, location.href)
    : Uint8Array.fromBase64(config.wasm),
  new URL(workerUrl, location.href),
  () => {
    performance.measure("row-worker", { start: started });
  },
);
let listener: RowTransportListener;
let socket: WebSocket | undefined;
const queue: Uint8Array<ArrayBuffer>[] = [];
const counts = { deliver: 0, tick: 0, submit: 0, unsubscribe: 0 };
const mounted = new MutationObserver(() => {
  if (!root.isConnected) closeSession();
});
const textEvents = new Set<string>();

/** Keeps unconfirmed text invocations retryable across a tab reload. */
const closeSession = () => {
  if (textEvents.size) events.persist();
  return host.close();
};

/** The host that owns the adopted subscription and its live transport. */
export const host = new BrowserHost({
  root,
  document: first.document,
  sessionId: config.session,
  codec: {
    ...codec,
    encodeGesture(gesture) {
      try {
        return codec.encodeGesture(gesture);
      } catch (error) {
        finishGesture();
        throw error;
      }
    },
    decodeSubmit(bytes) {
      const decoded = codec.decodeSubmit(bytes);
      const result = decoded.event && branch !== undefined
        ? { ...decoded, event: { ...decoded.event, branch } }
        : decoded;
      if (result.event) {
        if (result.subId !== subscription) {
          throw new Error("Retired event binding");
        }
        events.track(result.event, actions[0]);
      }
      finishGesture();
      return result;
    },
  },
  onTextEdit(event) {
    textEvents.add(event.clientEventId);
    events.track(event, "Edit document");
  },
  onOutcome(outcome) {
    if (outcome.kind !== "busy") textEvents.delete(outcome.clientEventId);
    events.settle(outcome);
    if (outcome.kind === "busy") replay();
    if (drained && !events.actions.length) {
      drained.resolve();
      drained = undefined;
    }
  },
  renderer: { components: first.components },
  entryCounter: {
    count(entry) {
      counts[entry]++;
      performance.clearMarks("row-" + entry);
      performance.mark("row-" + entry, { detail: counts[entry] });
    },
  },
  core: {
    ...worker.core,
    async deliver(bytes) {
      const reply = await worker.core.deliver(bytes);
      if (counts.deliver === 1) {
        const [navigation] = performance.getEntriesByType(
          "navigation",
        ) as PerformanceNavigationTiming[];
        performance.measure("row-start", { start: navigation.responseStart });
      }
      return reply;
    },
  },
  onLoadingChange(id, loading) {
    if (id === subscription) loaded = !loading;
  },
  onSubscriptionRefused() {
    baseline?.reject(new Error("View unavailable at this position"));
  },
  onTick(changes) {
    if (counts.tick !== 1) {
      if (baseline && loaded) {
        baseline.resolve();
        baseline = undefined;
      } else if (!baseline) void toolbar?.refresh();
      return;
    }
    performance.mark("row-first-tick", { detail: changes });
    performance.mark("row-interactive", { detail: worker.transferred });
    document.body.dataset.ready = "true";
    const live = socket = new WebSocket(
      new URL(config.live, location.href),
      "cf-row-v1",
    );
    live.binaryType = "arraybuffer";
    live.onopen = () => {
      if (config.history) toolbar = mountHistory(root, live, settled, show);
      try {
        replay();
      } catch (error) {
        console.error("Cannot read unconfirmed actions", error);
        const warning = document.createElement("p");
        warning.setAttribute("role", "alert");
        warning.textContent =
          "Saved actions could not be checked. Storage is unavailable or damaged.";
        root.before(warning);
      }
      for (const bytes of queue.splice(0)) live.send(bytes);
    };
    live.onmessage = async (event) => {
      if (typeof event.data === "string") {
        if (JSON.parse(event.data).reset) {
          listener.connected(false);
          listener.connected(true);
        } else toolbar?.receive(event.data);
        return;
      }
      const bytes = new Uint8Array(event.data);
      if (bytes[5] !== 16 && bytes[5] !== 19) return listener.receive(bytes);
      const end = decodeControl(bytes);
      if (end.kind !== "closing" && end.kind !== "refused") return;
      if (
        end.reason !== "update-required" &&
        !(end.kind === "closing" && end.reason === "features")
      ) return;
      root.inert = true;
      clearTimeout(retry);
      // A submitted gesture may still be in the worker when closing arrives.
      if (submission) await submission.promise;
      const reload = () => {
        history.replaceState({ ...history.state, cfUpdate: true }, "");
        location.reload();
      };
      reloadForUpdate(end, events, reload, (actions, proceed) => {
        const notice = document.createElement("section");
        notice.setAttribute("role", "alert");
        notice.textContent =
          "The update is paused. These actions are unconfirmed and could not be saved.";
        const list = document.createElement("ol");
        for (const { label, clientEventId } of actions) {
          const item = document.createElement("li");
          item.textContent = label + " (" + clientEventId + ")";
          list.append(item);
        }
        const button = document.createElement("button");
        button.textContent = "Reload without saving";
        button.onclick = proceed;
        notice.append(list, button);
        root.before(notice);
      });
    };
    live.onclose = () => {
      listener.connected(false);
      drained?.reject(new Error("Session closed"));
      baseline?.reject(new Error("Session closed"));
    };
  },
  releaseCore() {
    clearTimeout(retry);
    mounted.disconnect();
    removeEventListener("pagehide", closeSession);
    worker.close();
    if (!config.workerUrl) URL.revokeObjectURL(workerUrl);
  },
  transport: firstTransport(first.request, first.first, {
    listen(target) {
      listener = target;
      return () => socket?.close();
    },
    send(bytes) {
      if (socket?.readyState === WebSocket.OPEN) socket.send(bytes);
      else if (queue.length < 256) queue.push(bytes);
      else return false;
      return true;
    },
    close() {
      socket?.close();
    },
  }),
  onError(error) {
    throw error;
  },
  onRenderIssues() {
    throw new Error("First-screen render failed");
  },
});
mounted.observe(root.parentNode!, { childList: true });
addEventListener("pagehide", closeSession, { once: true });
host.subscribe(first.sub);
document.dispatchEvent(new Event("row-mounted"));
