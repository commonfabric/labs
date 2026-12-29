/** Boots the registered components and the Wasm host against a development space. */

import "./components.ts";
import { browserFixture, connectDirectory } from "../demo/session.ts";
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
import { pageFeatures } from "../src/trusted/interaction.ts";

const viewer = Number(new URL(location.href).searchParams.get("viewer"));
const { origin, signers } = browserFixture(viewer);
const [{ metadata, socket }, wasm] = await Promise.all([
  connectDirectory(origin, viewer, signers, pageFeatures),
  WebAssembly.instantiateStreaming(fetch("/commonfabric_core_wasm.wasm"), {}),
]);
const [instance] = metadata.instances;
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
  // The transport below does not expose the welcome of its session.
  mountReuse: transport.welcome?.offers?.includes("mount-reuse"),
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
  release(refuse: boolean) {
    const event = held.shift();
    if (!event) throw new Error("Missing pending event");
    holding = held.length !== 0;
    // Keep the envelope valid so the server can settle the bad arguments
    // and refuse the dependent event on the same session.
    const message = refuse
      ? { ...event, arguments: Uint8Array.of(255) }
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
