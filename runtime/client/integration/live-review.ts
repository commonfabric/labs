/** Mounts a compiled room against the loopback directory in review.rs. */
import { browserCoreCodec } from "../../core/abi/browser-codec.ts";
import { registerComponents } from "../src/boot/components.ts";
import { browserSupport } from "../src/boot/manifest.ts";
import { authenticateSocket, sessionSocket } from "../src/host/transport.ts";
import { SigningKey } from "../src/identity/mod.ts";
import {
  bindWasmCore,
  changedReview,
  componentBindings,
  confirmAction,
  decodeClientMessage,
  decodeSpaceMessage,
  FrameReader,
  RowClientHost,
  WebSocketRowTransport,
} from "../src/mod.ts";
import { pageFeatures } from "../src/trusted/interaction.ts";

registerComponents();
const { identity, room, cards, supplier } = await (await fetch("/room.json"))
  .json();
const key = new SigningKey(new Uint8Array(32).fill(1));
const socket = await sessionSocket(location.origin, identity);
const session = {
  identity,
  key,
  core: browserSupport,
  understands: pageFeatures,
};
await authenticateSocket(socket, session);
const wasm = await WebAssembly.instantiateStreaming(fetch("/review.wasm"), {});
const transport = new WebSocketRowTransport(socket);
const core = bindWasmCore(wasm.instance.exports);
const root = document.querySelector("main")!;
// Hold the worker's session reset reply before the host resubscribes.
root.addEventListener("reconnect", async () => {
  const next = await sessionSocket(location.origin, identity);
  await authenticateSocket(next, session);
  const deliver = core.deliver;
  core.deliver = async (bytes) => {
    core.deliver = deliver;
    const reply = deliver(bytes);
    root.dataset.reset = "pending";
    await new Promise<void>((resolve) => {
      root.addEventListener("release-reset", () => resolve(), { once: true });
    });
    delete root.dataset.reset;
    return reply;
  };
  transport.connect(next);
});

let events = 0;
let refusals = 0;
const host = new RowClientHost({
  document,
  root,
  sessionId: "",
  core,
  codec: browserCoreCodec,
  transport: {
    get welcome() {
      return transport.welcome;
    },
    deliverySequence: (seq) => transport.deliverySequence(seq),
    listen: (listener) => transport.listen(listener),
    close: () => transport.close(),
    send(bytes) {
      const message = decodeClientMessage(bytes);
      if (
        message.kind === "unknown" &&
        decodeSpaceMessage(bytes).kind === "review"
      ) root.dataset.request = "review";
      if (message.kind === "event") {
        delete root.dataset.outcome;
        root.dataset.events = String(++events);
        // The transport signs the evidence with the actual control statement.
        // Substitute one coordinate before signing to test the server's check.
        if (message.evidence && root.dataset.mismatch) {
          const r = new FrameReader(message.evidence, "payload");
          r.u8();
          r.u64();
          r.u8();
          r.bytes(32);
          r.u32();
          const path = r.blob();
          const instance = r.blob();
          switch (root.dataset.mismatch) {
            case "subscription":
              new DataView(path.buffer, path.byteOffset).setUint32(0, 1, true);
              break;
            case "row":
              path.set(Uint8Array.fromHex(root.dataset.otherRow!), 16);
              break;
            case "instance":
              instance.set(Uint8Array.fromHex(room.instance));
              break;
          }
          delete root.dataset.mismatch;
        }
      }
      return transport.send(bytes);
    },
  },
  renderer: {
    components: componentBindings,
    onRefused: (m) => {
      if (m.reason === changedReview) {
        root.dataset.refusals = String(++refusals);
      } else console.error("Refusal", JSON.stringify(m));
    },
  },
  confirmReview: (review) => confirmAction(review, key),
  entryCounter: { count() {} },
  onError: console.error,
  onOutcome: (outcome) => {
    delete root.dataset.reason;
    root.dataset.outcome = outcome.kind;
    if (outcome.kind === "rejected") root.dataset.reason = outcome.reason.class;
  },
  onSubscriptionRefused: () => console.error("Subscription refused"),
  onRenderIssues: (issues) => console.error(JSON.stringify(issues)),
});
host.subscribe({
  subId: 1,
  ...room,
  parameters: new Uint8Array(),
  window: { cursor: new Uint8Array(), count: 64 },
  includeChanges: false,
});
root.addEventListener("cards", () =>
  host.subscribe({
    subId: 2,
    ...cards,
    parameters: new Uint8Array(),
    window: { cursor: new Uint8Array(), count: 64 },
    includeChanges: false,
  }), { once: true });

root.addEventListener("supplier", () =>
  host.subscribe({
    subId: 3,
    ...supplier,
    parameters: new Uint8Array(),
    window: { cursor: new Uint8Array(), count: 64 },
    includeChanges: false,
  }), { once: true });
