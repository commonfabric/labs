/** Verifies complete imported replies in the installed Topics application. */

import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { bindFixture, chrome, unitOnly } from "./browser.ts";

describe("Topics", () => {
  it(
    "renders every section of a reply larger than two text fields",
    { ignore: unitOnly },
    async () => {
      // deno-lint-ignore cf-imports/no-inline-module-import -- The compiler reads the process environment outside the unit runner's permissions.
      const { importTopics } = await import(
        "../scripts/import-topics-snapshot.ts"
      );
      await using resources = new AsyncDisposableStack();
      const dir = await Deno.makeTempDir();
      resources.defer(() => Deno.remove(dir, { recursive: true }));
      const author = { name: "Sam" };
      // The surrogate pair crosses the first field boundary.
      const replies = [
        "a".repeat(32767) + "🌿" + "b".repeat(32766) + "End of the reply.",
        "c".repeat(32768) + "Another reply.",
      ];
      await importTopics(dir, [{
        id: "top/1",
        numericId: 1,
        title: "Long thread",
        body: "A short question",
        author,
        confidentiality: "public",
        comments: replies.map((body) => ({ author, body })),
        links: [],
        mentions: [],
      }], (origin, credentials) =>
        chrome(async (page) => {
          await bindFixture(page, origin, await credentials(0));
          await page.goto(origin + "/?viewer=0");
          await page.getByRole("button", { name: /#1 Long thread/ }).click();
          const comments = page.locator("article ol li p");
          await comments.nth(1).waitFor();
          expect(await comments.allTextContents()).toEqual(replies);
        }));
    },
  );
});
