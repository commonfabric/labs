/** Holds the signing key inside the shell and exposes only review operations. */

import { bindTextField } from "../src/bindings/mod.ts";
import { registerRowComponents } from "../../ui/src/v2/row-components.ts";
import type { CFIframe } from "../../ui/src/v2/components/cf-iframe/index.ts";
import {
  confirmAction,
  type GuestEvent,
  mountGuest,
  type Review,
} from "../src/trusted/mod.ts";

registerRowComponents();
const pair = await crypto.subtle.generateKey("Ed25519", false, [
  "sign",
  "verify",
]) as CryptoKeyPair;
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
const api = {
  edits,
  reset: () => field.write(""),
  publicKey: Array.from(
    new Uint8Array(await crypto.subtle.exportKey("raw", pair.publicKey)),
  ),
  confirm: (review: Review) => confirmAction(review, pair.privateKey),
  async guest(source: string) {
    const host = document.createElement("cf-iframe") as CFIframe;
    document.querySelector("main")!.append(host);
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
    const guest = mountGuest(
      host,
      source,
      new Map([
        ["public", { requires: [], event: handler }],
        ["private", { requires: ["alice"], event: handler }],
      ]),
      4,
      (reason) => {
        refusals.push(reason);
        check();
      },
    );
    await guest.ready;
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
