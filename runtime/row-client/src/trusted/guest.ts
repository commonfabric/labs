/** A sandboxed guest can send only declared verbs through its frame channel. */

import type { EventHandle } from "@commonfabric/ui-handles";

/** Opaque confidentiality requirements assigned by the host. */
export type Requirements = readonly string[];

/** An event retains its guest provenance when forwarded to a verb. */
export interface GuestEvent {
  readonly integrity: "guest";
  readonly label: Requirements;
  readonly value: unknown;
}

/** A declared outbound channel and the requirements enforced at its sink. */
export interface GuestDestination {
  readonly requires: Requirements;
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
  const taint = new Set<string>();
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
    for (const atom of taint) {
      if (!target.requires.includes(atom)) return refused("label");
    }
    target.event.send({
      integrity: "guest",
      label: [...taint],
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
      for (const atom of label) taint.add(atom);
      frame.contentWindow?.postMessage(value, "*");
    },
    dispose() {
      globalThis.removeEventListener("message", receive);
      unmount();
    },
  };
}
