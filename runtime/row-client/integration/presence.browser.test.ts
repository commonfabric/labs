/** T-CLIENT-28 exercises the room store in Chrome with a loopback relay. */

import { describe, it } from "@commonfabric/test-support/test";
import { expect } from "@std/expect";
import {
  decodePresence,
  encodePresence,
  type PresenceEntry,
  type PresenceRoom,
} from "../src/protocol/presence.ts";
import { fromFileUrl } from "@std/path";
import { commitGesture } from "../scripts/browser-transfers.ts";
import { build } from "../scripts/build-browser.ts";
import { chrome, run, serve, unitOnly, withShell } from "./browser.ts";

// The dual-compiler builder needs an explicit native selection. The
// native-only builder accepts the same fixture arguments and ignores it.
const buildNative: (
  entry: string,
  directory: string,
  listen: string,
  seed: undefined,
  cacheAssets: boolean,
  pattern: undefined,
  compiler: "rust",
) => ReturnType<typeof build> = build;

describe("T-CLIENT-28", { ignore: unitOnly }, () => {
  it("renders a compiled presence list and sends only the stored drop", async () => {
    const dir = await Deno.makeTempDir();
    try {
      const args = await buildNative(
        fromFileUrl(new URL("./presence/main.tsx", import.meta.url)),
        dir,
        "127.0.0.1:0",
        undefined,
        false,
        undefined,
        "rust",
      );
      await withShell(args, (host) =>
        chrome(async (page) => {
          const opened = page.waitForEvent("websocket");
          await page.goto("http://" + host + "/?viewer=0");
          const socket = await opened;
          let events = 0;
          socket.on("framesent", ({ payload }) => {
            if (typeof payload !== "string" && payload[5] === 3) events++;
          });
          const pointer = page.locator("main span:text-is('42')");
          await page.getByRole("button", { name: "Drag", exact: true }).click();
          await pointer.waitFor();
          expect(events).toBe(0);
          await commitGesture(socket, () =>
            page.getByRole("button", { name: "Drop", exact: true }).click());
          await pointer.waitFor({ state: "detached" });
          await page.locator("main strong:text-is('42')").waitFor();
          expect(events).toBe(1);
        }));
    } finally {
      await Deno.remove(dir, { recursive: true });
    }
  });

  it("paints a drag immediately, settles a drop and removes a closed tab", async () => {
    const js = await run(Deno.execPath(), [
      "bundle",
      "--platform",
      "browser",
      "runtime/row-client/integration/presence-page.ts",
    ]);
    const sockets = new Set<WebSocket>();
    let number = 0n;
    await serve((request) => {
      const path = new URL(request.url).pathname;
      if (path === "/page.js") {
        return new Response(js, {
          headers: { "content-type": "text/javascript" },
        });
      }
      if (path !== "/live") {
        return new Response(
          `<output id="local"></output><output id="remote"></output>
        <button id="drag">Drag</button><button id="drop">Drop</button>
        <button id="commit">Commit</button><button id="refuse">Refuse</button>
        <script type="module" src="/page.js"></script>`,
          { headers: { "content-type": "text/html" } },
        );
      }
      const { socket, response } = Deno.upgradeWebSocket(request);
      const id = ++number;
      let room: PresenceRoom | undefined;
      function send(changed: PresenceEntry[]) {
        if (!room) return;
        const bytes = encodePresence({
          kind: "presence",
          status: "delta",
          room,
          changed,
          removed: changed.length ? [] : [id],
        });
        for (const other of sockets) {
          if (other !== socket && other.readyState === WebSocket.OPEN) {
            other.send(bytes);
          }
        }
      }
      socket.binaryType = "arraybuffer";
      sockets.add(socket);
      socket.onmessage = (event) => {
        const message = decodePresence(new Uint8Array(event.data));
        if (message.kind !== "present") return;
        room = message.room;
        send(
          message.value
            ? [{
              number: id,
              principal: id.toString().padStart(64, "0"),
              value: message.value,
            }]
            : [],
        );
      };
      socket.onclose = () => {
        sockets.delete(socket);
        send([]);
      };
      return response;
    }, (origin) =>
      chrome(async (alice) => {
        const bob = await alice.context().newPage();
        await alice.goto(origin + "/#" + "01".repeat(32));
        await bob.goto(origin + "/#" + "02".repeat(32));
        for (const page of [alice, bob]) {
          await page.locator("#local:text-is('empty')").waitFor();
        }
        await alice.locator("#drag").click();
        expect(await alice.locator("#local").textContent()).toBe("42");
        await bob.locator("#remote:text-is('42')").waitFor();
        await bob.locator("#drag").click();
        await alice.locator("#remote:text-is('42')").waitFor();
        await alice.locator("#drop").click();
        expect(await alice.locator("#local").textContent()).toBe("empty");
        expect(await bob.locator("#remote").textContent()).toBe("42");
        await alice.locator("#refuse").click();
        expect(await alice.locator("#local").textContent()).toBe("42");
        await alice.locator("#drop").click();
        await alice.locator("#commit").click();
        await bob.locator("#remote:text-is('empty')").waitFor();
        await bob.close();
        await alice.locator("#remote:text-is('empty')").waitFor();
      }));
  });
});
