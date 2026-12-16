/** A two-tab fixture for painting transient edits across a socket. */

import { PresenceStore } from "../src/presence/mod.ts";
import { decodePresence, encodePresence } from "../src/protocol/presence.ts";

const room = {
  space: "01".repeat(32),
  owner: "02".repeat(32),
  ownerKind: "instance",
  field: 1,
  channel: "field",
} as const;
const socket = new WebSocket(location.origin.replace("http", "ws") + "/live");
socket.binaryType = "arraybuffer";
const store = new PresenceStore(location.hash.slice(1), {
  maxPresenceBytes: 8,
  maxPresenceRatePerSec: 30,
  maxRoomEntries: 4,
  maxPrincipalRoomEntries: 2,
  presenceFlushIntervalMs: 16,
}, (message) => socket.send(encodePresence(message)));
function paint() {
  const rows = store.entries(room);
  for (const own of [true, false]) {
    document.querySelector(own ? "#local" : "#remote")!.textContent =
      rows.find((e) => e.own === own)?.value[0]?.toString() ?? "empty";
  }
}
socket.onopen = () => {
  store.replaceSubscription(1, [room]);
  paint();
};
socket.onmessage = (event) => {
  const delta = decodePresence(new Uint8Array(event.data));
  if (delta.kind === "presence") store.receive(delta);
  paint();
};
const label = Uint8Array.of(0);
function button(name: string, run: () => void) {
  document.getElementById(name)!.onclick = () => {
    run();
    paint();
  };
}
button("drag", () => store.write(room, Uint8Array.of(42), label));
button("drop", () => store.write(room, undefined, label, "drop"));
button("commit", () => store.commit("drop"));
button("refuse", () => store.refuse("drop"));
