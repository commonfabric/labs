/** Separate message ports for an embedding application and each guest page. */

import {
  type Deployment,
  type GuestBindings,
  guestChannel,
  type HostBindings,
  hostChannel,
  verifiedBuild,
} from "@commonfabric/lib-shell/row";

/** Publishes the verified files to an embedding application for independent hosting. */
export async function embeddingBuild(deployment: Deployment) {
  return (await verifiedBuild(deployment)).serve;
}

/** Transfers a host port to the configured cross-origin parent only. */
export function attachHost(origin: string, bindings: HostBindings) {
  if (globalThis.parent === globalThis.self || origin === location.origin) {
    throw new Error("Expected an isolated host");
  }
  const host = hostChannel(origin, bindings);
  const { port1, port2 } = new MessageChannel();
  port1.onmessage = async (event) =>
    port1.postMessage(await host.receive(event.data));
  globalThis.parent.postMessage(
    { kind: "shell", challenge: host.challenge },
    origin,
    [port2],
  );
  return () => port1.close();
}

/** Gives one opaque sandbox a rate-limited port and no ambient shell listener. */
export function mountRowGuest(
  container: HTMLElement,
  source: string,
  bindings: GuestBindings,
  cap: number,
) {
  if (container.closest("dialog") || !Number.isSafeInteger(cap) || cap < 1) {
    throw new Error("Invalid guest placement or rate");
  }
  const frame = document.createElement("iframe");
  frame.setAttribute("sandbox", "allow-scripts");
  frame.referrerPolicy = "no-referrer";
  frame.srcdoc = `<!doctype html><meta http-equiv="Content-Security-Policy"
    content="default-src 'none'; script-src 'unsafe-inline'; base-uri 'none'; form-action 'none'; connect-src 'none'">` +
    source;
  const { port1, port2 } = new MessageChannel();
  const receive = guestChannel(bindings);
  const times: number[] = [];
  port1.onmessage = (event) => {
    const now = performance.now();
    while (times.length && times[0] <= now - 1000) times.shift();
    if (times.length >= cap) return;
    times.push(now);
    port1.postMessage(receive(event.data));
  };
  frame.addEventListener("load", () => {
    frame.contentWindow?.postMessage({ kind: "guest" }, "*", [port2]);
  }, { once: true });
  container.append(frame);
  return () => {
    port1.close();
    frame.remove();
  };
}
