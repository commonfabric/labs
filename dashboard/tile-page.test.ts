/**
 * Covers the page of a tile shown on its own: its title is text, its note is
 * markup at its foot, and a page with no note has no foot.
 */

import { assert, assertEquals, assertStringIncludes } from "@std/assert";
import { tilePageRoute } from "./tile-page.ts";
import type { TilePage } from "./types.ts";
import { test } from "@commonfabric/test-support/test";

async function rendered(page: TilePage): Promise<string> {
  const route = tilePageRoute("listed", page, () => ({ status: "good" }));
  assertEquals(route.path, page.path);
  assert(route.live, "the page follows the tile's views");
  const url = new URL(`http://dashboard${page.path}`);
  return await (await route.handler(new Request(url), url)).text();
}

test("tile page: the title is text, in the tab and at the top", async () => {
  const html = await rendered({ path: "/listed", title: "A <b> & C", icon: "≡" });
  assertStringIncludes(html, "<title>A &lt;b&gt; &amp; C</title>");
  assertStringIncludes(html, "<b>A &lt;b&gt; &amp; C</b>");
  assert(!html.includes("A <b> & C"), "the title's markup is never markup");
});

test("tile page: a note is markup at the foot, after the tile, and no note is no foot", async () => {
  const noted = await rendered({
    path: "/listed",
    title: "Listed",
    icon: "≡",
    note: `<span class="key">a <i>key</i></span>`,
  });
  assertStringIncludes(noted, `<p class="note"><span class="key">a <i>key</i></span></p>`);
  assert(noted.indexOf(`data-tile-label="listed"`) < noted.indexOf(`class="note"`));

  const plain = await rendered({ path: "/listed", title: "Listed", icon: "≡" });
  assert(!plain.includes(`class="note"`), "a page with no note has no foot");
});

test("tile page: the tile takes the whole width of the window", async () => {
  const html = await rendered({ path: "/listed", title: "Listed", icon: "≡" });
  // The page's own rule comes after the frame's width limit, and so wins.
  const limit = html.indexOf("max-width:1100px");
  assert(limit >= 0, "the frame limits the width of other pages");
  assert(limit < html.indexOf("body{max-width:none}"));
});
