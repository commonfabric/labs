/** Adopts a filled session before starting its live socket. */

import { browserCoreCodec } from "../../../core/abi/browser-codec.ts";
import { RowClientHost, type RowTransportListener } from "../host/mod.ts";
import { querySocketOutcome } from "../host/transport.ts";
import { PendingEventsStore } from "../host/pending-events.ts";
import { decodeControl, viewRefusalMessage } from "../protocol/mod.ts";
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
// A history entry survives reload and isolates simultaneous tabs for one
// principal. Each adoption starts with fresh rows and subscription positions.
const tab = history.state?.cfTab ?? crypto.randomUUID();
history.replaceState({ ...history.state, cfTab: tab }, "");
const events = new PendingEventsStore(
  config.identity ?? location.origin,
  config.viewers[config.viewer],
  tab,
);
const pending = events.load().then(() => true, (error) => {
  console.error("Cannot read unconfirmed actions", error);
  return false;
});
const first = await adoptFirst(root, config);
// Start the core after validating the screen. IndexedDB and component
// setup can finish while the worker compiles the module.
const started = performance.now();
const workerUrl = config.workerUrl ?? URL.createObjectURL(
  new Blob([document.getElementById("worker")!.textContent!], {
    type: "text/javascript",
  }),
);
const worker = openWorkerCore(
  config.wasmUrl
    ? new URL(config.wasmUrl, location.href)
    : Uint8Array.fromBase64(document.getElementById("core")!.textContent!),
  new URL(workerUrl, location.href),
  () => {
    performance.measure("row-worker", { start: started });
  },
);
const readable = await pending;
function closeWorker() {
  worker.close();
  for (const url of [workerUrl, config.wasmUrl]) {
    if (url?.startsWith("blob:")) URL.revokeObjectURL(url);
  }
}

/** Until the host owns the worker, a setup failure must release it here. */
function startWithWorker<T>(setup: () => T): T {
  try {
    return setup();
  } catch (error) {
    closeWorker();
    throw error;
  }
}

const codec = startWithWorker(() => {
  root.replaceChildren();
  registerComponents();
  selectViewer(root, config.viewers, config.viewer);
  return editorCodec(browserCoreCodec, first.sub.instance, config.localEditors);
});
let submission: PromiseWithResolvers<void> | undefined;
const actions: string[] = [];
let toolbar: ReturnType<typeof mountHistory> | undefined;
let subscription = first.sub.subId;
const unsaved = new Map<HTMLElement, HTMLElement>();
let closed = false;

let branch: bigint | undefined;
let baseline: PromiseWithResolvers<void> | undefined;
let loaded = false;
let drained: PromiseWithResolvers<void> | undefined;

function checkDrained() {
  if (drained && !events.actions.length) {
    drained.resolve();
    drained = undefined;
  }
}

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
  for (const title of unsaved.values()) title.hidden = false;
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
  override submit(
    gesture: RenderEvent,
    evidence?: Uint8Array<ArrayBuffer>,
    current?: () => boolean,
  ) {
    if (root.inert) return;
    const element = document.activeElement;
    actions.push(
      element?.getAttribute("aria-label")?.trim() ||
        element?.closest("button,cf-button")?.textContent?.trim() ||
        gesture.eventType + " " + gesture.bindingIndex,
    );
    submission ??= Promise.withResolvers<void>();
    super.submit(
      gesture,
      evidence,
      current && (() => {
        const shown = current();
        // The host drops this gesture, so the worker gives no answer to it.
        if (!shown) finishGesture();
        return shown;
      }),
    );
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
  if (!readable || socket?.readyState !== WebSocket.OPEN) return;
  const deadline = events.replay((bytes) => {
    socket!.send(bytes);
    return true;
  });
  if (deadline !== undefined) {
    retry = setTimeout(replay, Math.max(0, deadline - Date.now()));
  }
}

let listener: RowTransportListener;
let socket: WebSocket | undefined;
let ready = false;
let mountReuse = config.mountReuse === true;
const queue: Uint8Array<ArrayBuffer>[] = [];
const counts = { deliver: 0, tick: 0, submit: 0, unsubscribe: 0 };
const mounted = new MutationObserver(() => {
  if (!root.isConnected) closeSession();
});
let saving: Promise<void> | undefined;

/** Messages that wait until the events among and before them are stored. */
let held: Uint8Array<ArrayBuffer>[] = [];

/**
 * Stores the events that have no answer, then sends the messages that wait for
 * this. A failure is reported, and the messages are sent without a stored copy.
 * While the store does not answer, the messages wait until the page closes.
 */
function save() {
  const current: Promise<void> = events.persist().then((result) => {
    if (!result.saved) {
      console.error("Could not save unconfirmed actions", result.error);
    }
    // A later event is not stored yet. The messages before it wait with it.
    if (saving !== current) return;
    saving = undefined;
    release();
  });
  saving = current;
}

/** Sends the messages that wait, in their order. */
function release() {
  const messages = held;
  held = [];
  for (const bytes of messages) transmit(bytes);
}

/** Sends a message now, or keeps it until the socket can take it. */
function transmit(bytes: Uint8Array<ArrayBuffer>) {
  if (ready && socket?.readyState === WebSocket.OPEN) socket.send(bytes);
  else if (queue.length < 256) queue.push(bytes);
  else return false;
  return true;
}

/** Keeps unconfirmed events retryable across a tab reload. */
const closeSession = async () => {
  // The page can end before the store answers. The server then has the events.
  const stored = saving;
  saving = undefined;
  release();
  await Promise.all([host.close(), stored]);
};

function createHost(options: ConstructorParameters<typeof BrowserHost>[0]) {
  return startWithWorker(() => new BrowserHost(options));
}

/** The host that owns the adopted subscription and its live transport. */
export const host = createHost({
  root,
  document: first.document,
  sessionId: config.session,
  get mountReuse() {
    return mountReuse;
  },
  // A relay reset replaces the signing session while the browser socket stays open.
  recoverSaves: () => socket?.readyState === WebSocket.OPEN,
  codec: {
    ...codec,
    encodeGesture(gesture, behind) {
      try {
        return codec.encodeGesture(gesture, behind);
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
        events.track(
          result.event,
          actions[0],
          undefined,
          result.independentOf,
        );
      }
      finishGesture();
      return result;
    },
  },
  onTextEdit(event) {
    events.track(event, "Edit document");
  },
  onOutcome(outcome) {
    events.settle(outcome).catch((error) =>
      console.error("Cannot update saved actions", error)
    );
    if (outcome.kind === "busy") replay();
    checkDrained();
  },
  onUnsavedText(notice, subId) {
    if (closed) return;
    const alert = document.createElement("section");
    alert.setAttribute("role", "alert");
    const dismiss = document.createElement("button");
    dismiss.textContent = "Dismiss";
    dismiss.onclick = () => {
      unsaved.delete(alert);
      alert.remove();
    };
    const title = document.createElement("strong");
    title.textContent = "Unsaved text from a previous view";
    title.hidden = subId === subscription;
    alert.append(title, notice, dismiss);
    unsaved.set(alert, title);
    root.before(alert);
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
  onSubscriptionRefused(_, _request, bound, code) {
    baseline?.reject(new Error(viewRefusalMessage(bound, code)));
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
    live.onopen = async () => {
      if (config.history) toolbar = mountHistory(root, live, settled, show);
      function warn(error: unknown) {
        const warning = document.createElement("p");
        warning.setAttribute("role", "alert");
        warning.textContent = String(error);
        root.before(warning);
      }
      try {
        if (readable) {
          await events.resume(
            (event) => querySocketOutcome(live, event),
            (outcome, problem) => {
              if (problem) {
                warn(problem + " for event " + outcome.clientEventId);
              }
              checkDrained();
            },
            replay,
            warn,
          );
        } else {
          warn(
            "Saved actions could not be checked. Storage is unavailable or damaged.",
          );
        }
      } catch (error) {
        warn(error);
      } finally {
        if (live.readyState === WebSocket.OPEN) {
          for (const bytes of queue.splice(0)) live.send(bytes);
          ready = true;
        }
      }
    };
    live.onmessage = async (event) => {
      if (typeof event.data === "string") {
        const control = JSON.parse(event.data);
        // Both a reset and a history switch can replace the signed session.
        if (typeof control.mountReuse === "boolean") {
          mountReuse = control.mountReuse;
        }
        if (control.reset) {
          // The host sends the events of the ended session again.
          held = [];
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
      await reloadForUpdate(end, events, reload, (actions, proceed) => {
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
      events.stopRecovery();
      listener.connected(false);
      drained?.reject(new Error("Session closed"));
      baseline?.reject(new Error("Session closed"));
    };
  },
  releaseCore() {
    closed = true;
    for (const notice of unsaved.keys()) notice.remove();
    unsaved.clear();
    events.stopRecovery();
    clearTimeout(retry);
    mounted.disconnect();
    removeEventListener("pagehide", closeSession);
    closeWorker();
  },
  transport: firstTransport(first.request, first.first, {
    listen(target) {
      listener = target;
      return () => socket?.close();
    },
    send(bytes) {
      // A pagehide callback may never get another IndexedDB task, so an event
      // is stored before it is sent.
      if (bytes[5] === 3) save();
      if (!saving) return transmit(bytes);
      if (held.length + queue.length >= 256) return false;
      held.push(bytes);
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
