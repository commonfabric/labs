/** Browser entry for a shell with an authenticated first frame. */

import { browserCoreCodec } from "../../../core/abi/browser-codec.ts";
import { registerRowComponents } from "../../../ui/src/v2/row-components.ts";
import { RowClientHost, type RowTransportListener } from "../host/mod.ts";
import { readCoreReply } from "../protocol/binary.ts";
import { bindWasmCore } from "../worker/mod.ts";
import { adoptFirst, firstTransport } from "./mod.ts";

const root = document.querySelector("main")!;
const config = JSON.parse(document.querySelector("#boot")!.textContent!);
const started = performance.now();
const module = WebAssembly.instantiateStreaming(
  config.wasm
    ? new Response(Uint8Array.fromBase64(config.wasm), {
      headers: { "content-type": "application/wasm" },
    })
    : fetch(config.url),
  {},
);
const first = await adoptFirst(root, config);
root.replaceChildren();
registerRowComponents();
const bridge = module.then(({ instance }) => bindWasmCore(instance.exports));
let listener: RowTransportListener;
let socket: WebSocket | undefined;
const queue: Uint8Array<ArrayBuffer>[] = [];
const host = new RowClientHost({
  root,
  document: first.document,
  sessionId: config.session,
  codec: browserCoreCodec,
  renderer: { components: first.components },
  entryCounter: { count() {} },
  core: {
    async deliver(bytes) {
      const core = await bridge;
      const reply = await core.deliver(bytes);
      performance.mark("row-deliver");
      return reply;
    },
    async tick(now) {
      const reply = await (await bridge).tick(now);
      if (!document.body.dataset.ready) {
        const batch = browserCoreCodec.decodeChanges(readCoreReply(reply));
        performance.mark("row-first-tick", { detail: batch.changes.length });
        performance.measure("row-start", {
          start: started,
          end: "row-deliver",
        });
        document.body.dataset.ready = "true";
        if (config.live) {
          const live = socket = new WebSocket(
            new URL(config.live, location.href),
          );
          live.binaryType = "arraybuffer";
          live.onopen = () => {
            for (const bytes of queue.splice(0)) live.send(bytes);
          };
          live.onmessage = (event) =>
            listener.receive(new Uint8Array(event.data));
          live.onclose = () => listener.connected(false);
        }
      }
      return reply;
    },
    async submit(bytes, now) {
      return (await bridge).submit(bytes, now);
    },
    async unsubscribe(target) {
      return (await bridge).unsubscribe(target);
    },
  },
  transport: firstTransport(first.request, first.first, {
    listen(target) {
      listener = target;
      return () => socket?.close();
    },
    send(bytes) {
      if (socket?.readyState === WebSocket.OPEN) socket.send(bytes);
      else if (queue.length < 256 && config.live) queue.push(bytes);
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
host.subscribe(first.sub);
document.dispatchEvent(new Event("row-mounted"));
