/**
 * Two members of one space on a native server. One member clicks an element
 * that shows a note only that member may read, bound to a handler that asks
 * for the element's text; the other member must not read the note.
 */

import { fromFileUrl, join } from "@std/path";
import { expect } from "@std/expect";

import type { Page } from "playwright-core";

import { describe, it } from "@commonfabric/test-support/test";

import { provision } from "../demo/serve.ts";
import { commitGesture } from "../scripts/browser-transfers.ts";
import { build } from "../scripts/build-browser.ts";
import { decodeClientMessage } from "../src/protocol/mod.ts";
import { chrome, root, unitOnly } from "./browser.ts";

describe("event fields", { ignore: unitOnly }, () => {
  it("send no element text from one member's view to another member", async () => {
    await using resources = new AsyncDisposableStack();
    const dir = await Deno.makeTempDir();
    resources.defer(() => Deno.remove(dir, { recursive: true }));
    await build(
      fromFileUrl(
        new URL("runtime/row-client/integration/event-fields.tsx", root),
      ),
      dir,
      "127.0.0.1:0",
    );
    const { child, ids, signers } = await provision(resources, [{ dir }], dir);
    await chrome(async (ada) => {
      const ben = await ada.context().newPage();
      const origin = child.native;
      const visit = async (page: Page, index: number) => {
        await page.addInitScript(({ origin, value }) => {
          if (location.origin === origin) {
            sessionStorage.setItem("row-fixture", value);
          }
        }, {
          origin,
          value: JSON.stringify({
            seed: (await Deno.readFile(join(dir, "viewer-" + index + ".seed")))
              .toHex(),
            identity: signers.identity,
            space: ids[0],
          }),
        });
        const ready = page.waitForEvent("websocket");
        await page.goto(origin + "/?viewer=" + index);
        await page.locator("cf-input input").waitFor();
        return await ready;
      };
      const socket = await visit(ada, 0);
      await visit(ben, 1);
      const secret = "only-ada-reads-this";
      const input = ada.locator("cf-input input");
      await input.fill(secret);
      await commitGesture(socket, () => input.press("Enter"));
      await ada.locator("cf-card", { hasText: secret }).waitFor();
      expect(await ben.locator("cf-card").textContent()).toBe("");

      // Count the events Ada's page sends from the card's click through a
      // later click whose commit shows that everything before it arrived.
      let sent = 0;
      socket.on("framesent", ({ payload }) => {
        if (typeof payload === "string") return;
        if (decodeClientMessage(new Uint8Array(payload)).kind === "event") {
          sent++;
        }
      });
      await ada.locator("cf-card").click();
      await commitGesture(
        socket,
        () => ada.getByRole("button", { name: "Mark" }).click(),
      );
      expect(sent).toBe(1);

      // A fresh first screen shows what the server releases to Ben.
      await visit(ben, 1);
      expect(await ben.locator("span.marks").textContent()).toBe("1");
      expect(await ben.locator("span.shared").textContent()).toBe("");
    });
  });
});
