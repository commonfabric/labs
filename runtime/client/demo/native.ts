/** Connects static survey fixtures served directly by the native server. */

import { browserCoreCodec } from "../../core/abi/browser-codec.ts";
import { registerComponents } from "../src/boot/components.ts";
import { editorCodec } from "../src/boot/editors.ts";
import { selectViewer } from "../src/boot/viewer.ts";
import {
  componentBindings,
  confirmAction,
  fileSession,
  firstTransport,
  openWorkerCore,
  RowClientHost,
  WebSocketRowTransport,
} from "../src/mod.ts";
import { pageFeatures } from "../src/trusted/interaction.ts";
import { browserFixture, openSession } from "./session.ts";

const url = new URL(location.href);
const viewer = Number(url.searchParams.get("viewer"));
const { origin, signers } = browserFixture(viewer);
const editors = JSON.parse(
  document.getElementById("editors")?.textContent ?? "{}",
);
// The drawing can open visible parts while the worker loads the core.
const worker = openWorkerCore(
  new URL("/commonfabric_core_wasm.wasm", location.href),
  new URL("/main.js", location.href),
);
const {
  frame,
  planHash,
  sub,
  request,
  sessionId,
  socket,
  viewers,
  token,
  offers,
} = await openSession(
  origin,
  viewer,
  { root: editors, index: Number(url.searchParams.get("instance")) },
  signers,
  [...pageFeatures, "first-drawing"],
).catch((error) => {
  worker.close();
  throw error;
});
const takesNames = () => offers?.includes("computed-files") === true;
const root = document.getElementById("app")!;
registerComponents();
selectViewer(root, viewers, viewer, sub);
const host = new RowClientHost({
  document,
  root,
  confirmReview: (review) => confirmAction(review, signers.keys[viewer]),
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
  files: (sub) =>
    sub.instance && sub.branch === undefined
      ? fileSession(
        new URL(origin),
        () => token,
        sub.space,
        sub.instance,
        takesNames,
      )
      : undefined,
  renderer: {
    components: componentBindings,
    onRefused: () => console.warn("Action refused"),
  },
});
addEventListener("pagehide", () => host.close(), { once: true });
host.subscribe(sub);
