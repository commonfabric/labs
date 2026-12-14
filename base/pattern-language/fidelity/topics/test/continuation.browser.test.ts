/** Exercises imported reply sections through the signed directory in Chrome. */

import { expect } from "@std/expect";
import { fromFileUrl } from "@std/path";

import { describe, it } from "@commonfabric/test-support/test";

import { provision } from "../../../../../runtime/row-client/demo/serve.ts";
import {
  chrome,
  unitOnly,
  withShell,
} from "../../../../../runtime/row-client/integration/browser.ts";
import { commitGesture } from "../../../../../runtime/row-client/scripts/browser-transfers.ts";

describe("Topics", () => {
  it(
    "pages through a reply larger than two text fields",
    { ignore: unitOnly },
    async () => {
      // deno-lint-ignore cf-imports/no-inline-module-import -- TypeScript reads the process environment outside the unit runner's permissions.
      const { build } = await import(
        "../../../../../runtime/row-client/scripts/build-browser.ts"
      );
      // deno-lint-ignore cf-imports/no-inline-module-import -- The snapshot reader loads the same compiler.
      const { seed } = await import("./snapshot.ts");
      await using resources = new AsyncDisposableStack();
      const dir = await Deno.makeTempDir();
      resources.defer(() => Deno.remove(dir, { recursive: true }));
      const args = await build(
        fromFileUrl(new URL("../main.tsx", import.meta.url)),
        dir,
        "127.0.0.1:0",
        undefined,
        false,
        undefined,
        "rust",
      );
      const author = { name: "Sam" };
      const first = "a".repeat(32767);
      const middle = "🌿" + "b".repeat(32766);
      const last = "End of the reply.";
      {
        await using setup = new AsyncDisposableStack();
        const { child, ids, signers } = await provision(setup, [{ dir }], dir);
        await seed(child.native + "/spaces/" + ids[0], dir, [{
          id: "top/1",
          numericId: 1,
          title: "Long thread",
          body: "A short question",
          author,
          confidentiality: "public",
          comments: [
            { author, body: first + middle + last },
            { author, body: "c".repeat(32768) + "Another reply." },
          ],
          links: [],
          mentions: [],
        }], signers);
      }
      await chrome((page) =>
        withShell(args, async (host) => {
          const button = (name: string) =>
            page.getByRole("button", { name, exact: true });
          const [socket] = await Promise.all([
            page.waitForEvent("websocket"),
            page.goto("http://" + host + "/?viewer=0"),
          ]);
          await page.locator("body[data-ready]").waitFor();
          await button("Open").click();
          const more = button("Continue reading");
          await more.nth(1).waitFor();
          await commitGesture(socket, () => more.first().click());
          await button("Next part").waitFor();
          expect(await page.locator("body").textContent()).toContain(middle);
          await button("Next part").click();
          await button("Previous part").waitFor();
          expect(await page.locator("body").textContent()).toContain(last);
          await button("Previous part").click();
          await button("Next part").waitFor();
          expect(await page.locator("body").textContent()).toContain(middle);
          await commitGesture(socket, () => more.click());
          await page.getByText("Another reply.", { exact: true }).waitFor();
          expect(await page.locator("body").textContent()).not.toContain(
            middle,
          );
        })
      );
    },
  );
});
