/** A sandboxed guest can send only declared verbs through its frame channel. */

import type { EventHandle } from "@commonfabric/ui-handles";

import { FrameWriter, readCoreReply } from "../protocol/binary.ts";
import type { bindWasmCore } from "../worker/wasm.ts";

/** Each clause is a singleton, a set of alternative readers, or a deadline. */
type Clause = string | readonly string[] | { readonly expires: number };
export type Requirements = readonly Clause[];

function valid(clause: Clause): boolean {
  if (typeof clause === "string") return clause.length > 0;
  if ("expires" in clause) {
    return Number.isSafeInteger(clause.expires) && clause.expires >= 0;
  }
  return Array.isArray(clause) && clause.length > 0 &&
    clause.every((a) => typeof a === "string" && a.length > 0);
}

type GuestCore = Pick<ReturnType<typeof bindWasmCore>, "guestCanWrite">;

/** Encodes the user and expiry subset of CRAB kernel evidence. */
function label(requirements: Requirements) {
  const writer = new FrameWriter("payload");
  writer.list(requirements, (clause) => {
    if (typeof clause !== "string" && "expires" in clause) {
      writer.u32(1);
      writer.u8(3);
      writer.u64(BigInt(clause.expires));
    } else {
      writer.list(typeof clause === "string" ? [clause] : clause, (user) => {
        writer.u8(0);
        writer.text(user);
      });
    }
  });
  writer.u32(0); // No integrity witnesses.
  return writer.finish();
}

/** The host binds a local Wasm instance before receiving synchronous events. */
export function guestCanWrite(
  core: GuestCore,
  observed: Requirements,
  target: Pick<GuestDestination, "requires" | "requiresIntegrity">,
): boolean {
  if (!observed.every(valid) || !target.requires.every(valid)) return false;
  const writer = new FrameWriter();
  writer.blob(label(observed));
  writer.blob(label(target.requires));
  writer.bool((target.requiresIntegrity?.length ?? 0) > 0);
  const reply = readCoreReply(core.guestCanWrite(writer.finish()));
  return reply.length === 1 && reply[0] === 1;
}

/** An event retains its guest provenance when forwarded to a verb. */
export interface GuestEvent {
  readonly integrity: "guest";
  readonly label: Requirements;
  readonly value: unknown;
}

/** A declared outbound channel and the requirements enforced at its sink. */
export interface GuestDestination {
  readonly requires: Requirements;
  readonly requiresIntegrity?: readonly string[];
  readonly event: EventHandle<GuestEvent>;
}

/** The registered component owns placement of the sandbox. */
interface GuestHost extends HTMLElement {
  mountGuest(frame: HTMLIFrameElement): () => void;
}

/**
 * Keeps taint on the host even if the guest navigates or discards its state.
 * The cap applies to the entire frame over a sliding second, including refusals.
 */
export function mountGuest(
  core: GuestCore,
  host: GuestHost,
  source: string,
  destinations: ReadonlyMap<string, GuestDestination>,
  cap: number,
  refused: (reason: "label" | "rate" | "channel") => void,
) {
  if (
    host.localName !== "cf-iframe" || host.closest("dialog") ||
    !Number.isSafeInteger(cap) || cap <= 0
  ) {
    throw new Error("Invalid guest host or event limit");
  }
  const frame = document.createElement("iframe");
  frame.setAttribute("sandbox", "allow-scripts");
  frame.referrerPolicy = "no-referrer";
  const policy =
    "default-src 'none'; script-src 'unsafe-inline'; base-uri 'none'; form-action 'none'; connect-src 'none'";
  frame.srcdoc =
    '<!doctype html><meta http-equiv="Content-Security-Policy" content="' +
    policy + '">' + source;
  const taint: Clause[] = [];
  const times: number[] = [];
  const receive = (event: MessageEvent) => {
    if (
      !event.isTrusted || !frame.contentWindow ||
      event.source !== frame.contentWindow || event.origin !== "null"
    ) return;
    const now = performance.now();
    while (times.length && times[0] <= now - 1000) times.shift();
    if (times.length >= cap) return refused("rate");
    times.push(now);
    const target = destinations.get(event.data?.verb);
    if (!target) return refused("channel");
    if (!guestCanWrite(core, taint, target)) return refused("label");
    target.event.send({
      integrity: "guest",
      label: structuredClone(taint),
      value: event.data.value,
    });
  };
  const ready = Promise.withResolvers<void>();
  frame.addEventListener("load", () => ready.resolve(), { once: true });
  const unmount = host.mountGuest(frame);
  globalThis.addEventListener("message", receive);
  return {
    ready: ready.promise,
    deliver(value: unknown, label: Requirements) {
      if (!label.every(valid)) throw new Error("Invalid guest label");
      for (const clause of label) {
        if (!guestCanWrite(core, [clause], { requires: taint })) {
          taint.push(structuredClone(clause));
        }
      }
      frame.contentWindow?.postMessage(value, "*");
    },
    dispose() {
      globalThis.removeEventListener("message", receive);
      unmount();
    },
  };
}
