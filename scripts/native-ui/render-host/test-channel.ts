/** A test page exchanges only serialized render packets with its driver. */
import type { Page } from "../../../runtime/client/integration/browser.ts";
type Handle = { send: (data: string) => void; next: () => Promise<string> };
declare global {
  interface Window {
    bridgeTest: Handle;
    fabricReceive?: (json: string) => void;
  }
}

export async function installChannel(page: Page) {
  await page.addInitScript(() => {
    if (self !== top) return;
    if (location.hash === "#port") {
      for (const key of ["fromHex", "fromBase64"]) {
        Reflect.deleteProperty(Uint8Array, key);
      }
      for (const key of ["toHex", "toBase64"]) {
        Reflect.deleteProperty(Uint8Array.prototype, key);
      }
    }
    const queue = new MessageChannel();
    const messages: string[] = [];
    const pending: ((text: string) => void)[] = [];
    queue.port1.onmessage = ({ data }) => {
      const waiter = pending.shift();
      if (waiter) waiter(data);
      else messages.push(data);
    };
    const host = document.defaultView!;
    host.bridgeTest = {
      send: (data) => host.fabricReceive!(data),
      next: () =>
        new Promise((accept) => {
          if (messages.length) accept(messages.shift()!);
          else pending.push(accept);
        }),
    };
    if (location.hash === "#port") {
      addEventListener("load", () => {
        const channel = new MessageChannel();
        channel.port1.onmessage = ({ data }) => queue.port2.postMessage(data);
        host.bridgeTest.send = (data) => channel.port1.postMessage(data);
        dispatchEvent(new MessageEvent("message", { ports: [channel.port2] }));
      });
    } else {
      Object.defineProperty(host, "webkit", {
        value: {
          messageHandlers: {
            fabric: {
              postMessage: (text: string) => queue.port2.postMessage(text),
            },
          },
        },
      });
    }
  });
}
