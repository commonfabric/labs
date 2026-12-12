/** Connects static survey fixtures served directly by the native server. */

import { browserCoreCodec } from "../../core/abi/browser-codec.ts";
import { registerRowComponents } from "../../ui/src/v2/row-components.ts";
import { editorCodec } from "../src/boot/editors.ts";
import { selectViewer } from "../src/boot/viewer.ts";
import {
  componentBindings,
  firstTransport,
  openWorkerCore,
  RowClientHost,
  WebSocketRowTransport,
} from "../src/mod.ts";
import { openSession } from "./session.ts";

const url = new URL(location.href);
const viewer = Number(url.searchParams.get("viewer"));
const { frame, planHash, sub, request, sessionId, socket, viewers } =
  await openSession(
    url.origin,
    viewer,
    { index: Number(url.searchParams.get("instance")) },
    (url) => new WebSocket(url, "cf-row-v1"),
  );
const editors = JSON.parse(
  document.getElementById("editors")?.textContent ?? "{}",
);
const root = document.getElementById("app")!;
registerRowComponents();
selectViewer(root, viewers, viewer);
const worker = openWorkerCore(
  new URL("/commonfabric_core_wasm.wasm", location.href),
  new URL("/main.js", location.href),
);
const host = new RowClientHost({
  document,
  root,
  sessionId,
  transport: firstTransport(request, frame, new WebSocketRowTransport(socket)),
  core: worker.core,
  releaseCore: worker.close,
  codec: editorCodec(
    browserCoreCodec,
    sub.instance,
    editors.hash === planHash ? editors.localEditors : undefined,
  ),
  entryCounter: {
    count(entry) {
      performance.mark("row-" + entry);
    },
  },
  onError: console.error,
  onRenderIssues: (issues) => console.error(JSON.stringify(issues)),
  onSubscriptionRefused: () => console.error("View refused"),
  renderer: {
    components: componentBindings,
    onRefused: () => console.warn("Action refused"),
  },
});
addEventListener("pagehide", () => host.close(), { once: true });
host.subscribe(sub);
