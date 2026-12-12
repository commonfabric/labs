/** Boots the registered components and the Wasm host against a development space. */

import "./components.ts";
import { browserCoreCodec } from "../../core/abi/browser-codec.ts";
import {
  bindWasmCore,
  browserFrameScheduler,
  componentBindings,
  decodeClientMessage,
  decodeServerMessage,
  encodeMessage,
  type EventMessage,
  FrameReader,
  RowClientHost,
  WebSocketRowTransport,
} from "../src/mod.ts";

const viewer = Number(new URL(location.href).searchParams.get("viewer"));
const [metadata, wasm] = await Promise.all([
  fetch("/api/bootstrap").then((r) => r.json()),
  WebAssembly.instantiateStreaming(fetch("/commonfabric_core_wasm.wasm"), {}),
]);
const [instance] = metadata.instances;
const socket = new WebSocket("ws://" + location.host + "/ws", "cf-row-v1");
const challenge = await new Promise<string>((resolve, reject) => {
  socket.addEventListener("message", (e) => resolve(e.data), { once: true });
  socket.addEventListener("error", reject, { once: true });
});
const auth = await fetch("/auth/dev/" + viewer, {
  method: "POST",
  headers: { "Content-Type": "application/json" },
  body: challenge,
});
if (!auth.ok) throw new Error("Authentication failed");
socket.send((await auth.json()).proof);
const transport = new WebSocketRowTransport(socket);
const root = document.querySelector("main")!;
const held: EventMessage[] = [];
const settled = new Set<string>();
let holding = false;
let submissions = 0;
let sessionId = "";
const painted = new EventTarget();
socket.addEventListener("message", (event) => {
  const message = decodeServerMessage(new Uint8Array(event.data));
  if (message.kind === "first") {
    const meta = new FrameReader(message.identifiers, "payload");
    sessionId = meta.identifier();
    if (meta.text() !== metadata.viewers[viewer]) {
      throw new Error("Wrong viewer");
    }
  }
  if (message.kind === "frame") {
    for (const outcome of message.outcomes) settled.add(outcome.clientEventId);
  }
});
const host = new RowClientHost({
  document,
  root,
  get sessionId() {
    return sessionId;
  },
  core: bindWasmCore(wasm.instance.exports),
  codec: browserCoreCodec,
  transport: {
    listen: (listener) => transport.listen(listener),
    close: () => transport.close(),
    send(bytes) {
      const message = decodeClientMessage(bytes);
      if (holding && message.kind === "event") {
        held.push(message);
        return true;
      }
      return transport.send(bytes);
    },
  },
  scheduler: {
    ...browserFrameScheduler,
    requestFrame(callback) {
      return browserFrameScheduler.requestFrame(() => {
        callback();
        painted.dispatchEvent(new Event("paint"));
      });
    },
  },
  entryCounter: {
    count(entry) {
      if (entry === "submit") submissions++;
    },
  },
  renderer: { components: componentBindings },
  onError: console.error,
  onRenderIssues: (issues) => console.error(JSON.stringify(issues)),
  onSubscriptionRefused: () => console.error("Subscription refused"),
});
host.subscribe({
  subId: 1,
  space: metadata.spaceId,
  instance: instance.instanceId,
  view: instance.rootViewId,
  parameters: new Uint8Array(),
  window: { cursor: new Uint8Array(), count: 65536 },
  includeChanges: false,
});

/** Holds outgoing events so the test can observe each prediction and reply. */
const probe = {
  get submissions() {
    return submissions;
  },
  get viewer() {
    return metadata.viewers[viewer];
  },
  hold() {
    holding = true;
  },
  pending() {
    return held.map(({ clientEventId, dependencies }) => ({
      clientEventId,
      dependencies,
    }));
  },
  release(withEvidence: boolean) {
    const event = held.shift();
    if (!event) throw new Error("Missing pending event");
    holding = held.length !== 0;
    const message = withEvidence
      ? { ...event, evidence: new TextEncoder().encode("page-script") }
      : event;
    const states: string[] = [];
    const counter = document.querySelector("strong")!;
    const observe = () => states.push(counter.textContent ?? "");
    const changes = new MutationObserver(observe);
    changes.observe(counter, {
      childList: true,
      characterData: true,
      subtree: true,
    });
    return new Promise<string[]>((resolve) => {
      const done = () => {
        if (!settled.has(event.clientEventId)) return;
        painted.removeEventListener("paint", done);
        observe();
        changes.disconnect();
        resolve(states);
      };
      painted.addEventListener("paint", done);
      if (!transport.send(encodeMessage(message))) {
        throw new Error("Disconnected");
      }
    });
  },
};

/** Browser controls available to Playwright through the test document. */
export type RowProbe = typeof probe;

Object.assign(document, { rowProbe: probe });
