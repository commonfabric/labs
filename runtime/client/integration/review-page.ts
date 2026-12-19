/** Holds the signing key inside the shell and exposes only review operations. */

import { bindTextField } from "../src/bindings/mod.ts";
import { registerComponents } from "../src/boot/components.ts";
import type { CFIframe } from "../../ui/src/v2/components/cf-iframe/index.ts";
import { bindWasmCore } from "../src/worker/wasm.ts";
import { parseDid, SigningKey } from "../src/identity/mod.ts";
import {
  confirmAction,
  type GuestDestination,
  type GuestEvent,
  mountGuest,
  type Review,
} from "../src/trusted/mod.ts";

registerComponents();
const key = new SigningKey();
const edits: string[] = [];
const input = document.createElement("cf-input");
document.querySelector("main")!.append(input);
const field = bindTextField(
  input,
  {
    send: (value) => {
      edits.push(value);
    },
  },
  undefined,
  "cf-change",
);
field.write("");

async function openGuest(
  source: string,
  destinations: ReadonlyMap<string, GuestDestination>,
  refused: Parameters<typeof mountGuest>[5],
) {
  const host = document.createElement("cf-iframe") as CFIframe;
  document.querySelector("main")!.append(host);
  const { instance } = await WebAssembly.instantiateStreaming(
    fetch("/guest.wasm"),
  );
  const guest = mountGuest(
    bindWasmCore(instance.exports),
    host,
    source,
    destinations,
    4,
    refused,
  );
  await guest.ready;
  return guest;
}

const api = {
  openGuest,
  edits,
  reset: () => field.write(""),
  signingKey: Array.from(parseDid(key.did)!),
  confirm: (review: Review) => confirmAction(review, key),
  async guest(source: string) {
    const events: GuestEvent[] = [];
    const refusals: string[] = [];
    const done = Promise.withResolvers<void>();
    const check = () => {
      if (events.length + refusals.length === 12) done.resolve();
    };
    const handler = {
      send(event: GuestEvent) {
        events.push(event);
        check();
      },
    };
    const guest = await openGuest(
      source,
      new Map([
        ["public", { requires: [], event: handler }],
        ["private", { requires: ["alice"], event: handler }],
      ]),
      (reason) => {
        refusals.push(reason);
        check();
      },
    );
    guest.deliver("confidential", ["alice"]);
    guest.deliver("go", []);
    await done.promise;
    guest.dispose();
    return { events, refusals };
  },
};

declare global {
  interface Document {
    /** Controls available to the outer test driver. */
    reviewApi: typeof api;
  }
}
document.reviewApi = api;
document.body.dataset.ready = "true";
