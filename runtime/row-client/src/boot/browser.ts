/** Adopts a filled session before starting its live socket. */

import { browserCoreCodec } from "../../../core/abi/browser-codec.ts";
import { registerRowComponents } from "../../../ui/src/v2/row-components.ts";
import { RowClientHost, type RowTransportListener } from "../host/mod.ts";
import { openWorkerCore } from "../worker/mod.ts";
import { adoptFirst, firstTransport } from "./mod.ts";
import { editorCodec } from "./editors.ts";
import { selectViewer } from "./viewer.ts";

const root = document.querySelector("main")!;
const config = JSON.parse(document.querySelector("#boot")!.textContent!);
const first = await adoptFirst(root, config);
root.replaceChildren();
registerRowComponents();
selectViewer(root, config.viewers, config.viewer);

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
const closeSession = () => host.close();

/** The host that owns the adopted subscription and its live transport. */
export const host = new RowClientHost({
  root,
  document: first.document,
  sessionId: config.session,
  codec: editorCodec(browserCoreCodec, first.sub.instance, config.localEditors),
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
  onTick(changes) {
    if (counts.tick !== 1) return;
    performance.mark("row-first-tick", { detail: changes });
    performance.mark("row-interactive", { detail: worker.transferred });
    document.body.dataset.ready = "true";
    const live = socket = new WebSocket(
      new URL(config.live, location.href),
      "cf-row-v1",
    );
    live.binaryType = "arraybuffer";
    live.onopen = () => {
      for (const bytes of queue.splice(0)) live.send(bytes);
    };
    live.onmessage = (event) => listener.receive(new Uint8Array(event.data));
    live.onclose = () => listener.connected(false);
  },
  releaseCore() {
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
