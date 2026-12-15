/**
 * The script of the page of a tile shown on its own, exercised in a browser
 * against the page's markup and the live client's own update: the times on the
 * page are in the reader's time zone, and a reader's keyboard focus stays on
 * the same link as fresh renderings arrive.
 */

import { assert, assertEquals } from "@std/assert";
import { updateMain } from "./live-page-client.ts";
import { TILE_PAGE_HOLDER, TILE_PAGE_SCRIPT } from "./tile-page-client.ts";
import { renderTile } from "./tile-render.ts";
import { test } from "@commonfabric/test-support/test";

const FIRST = "2024-01-02T17:05:00Z";
const SECOND = "2024-01-02T03:40:00Z";

// A row as the recent commits tile writes it: its time, in UTC until the
// browser formats it, and a link carrying a focus key.
const row = (iso: string, name: string) =>
  `<div class="ev"><time class="t" datetime="${iso}" data-viewer-time>${
    iso.slice(11, 16)
  } UTC</time><a data-focus-key="arrow-${name}" href="https://example.com/${name}">${name}</a></div>`;

const local = (iso: string) =>
  new Intl.DateTimeFormat(undefined, {
    hour: "2-digit",
    minute: "2-digit",
    hourCycle: "h23",
  }).format(Date.parse(iso));

// A rendering's `<main>`, holding a tile with `rows`.
const mainOf = (rows: string[]): HTMLElement =>
  new DOMParser().parseFromString(
    `<main><div class="top">Listed</div><div id="${TILE_PAGE_HOLDER}">${
      renderTile("listed", { status: "good", extra: rows.join("") })
    }</div></main>`,
    "text/html",
  ).querySelector("main")!;

// A page holding `rows`, with its script run, or not, with the fixture
// standing in for the document.
function arrange(rows: string[], script = true): HTMLElement {
  document.getElementById("tile-page-fixture")?.remove();
  const fixture = document.createElement("div");
  fixture.id = "tile-page-fixture";
  fixture.append(mainOf(rows));
  document.body.append(fixture);
  if (script) new Function("document", TILE_PAGE_SCRIPT)(fixture);
  return fixture;
}

// What the page's live client does with a fresh rendering holding `rows`.
const update = (fixture: HTMLElement, rows: string[]) =>
  updateMain<Element>(fixture.querySelector("main")!, mainOf(rows));

const times = (fixture: HTMLElement) =>
  [...fixture.querySelectorAll("time")].map((time) => time.textContent);

const link = (fixture: HTMLElement, name: string) =>
  fixture.querySelector<HTMLElement>(`[data-focus-key="arrow-${name}"]`)!;

test("tile page: the times on the page are in the reader's time zone", () => {
  assertEquals(times(arrange([row(FIRST, "a")])), [local(FIRST)]);
});

test("tile page: without the script, a time stays as the server wrote it", () => {
  assertEquals(times(arrange([row(FIRST, "a")], false)), ["17:05 UTC"]);
});

test("tile page: a fresh rendering's times are formatted, and a tile that has not changed is kept", () => {
  const fixture = arrange([row(FIRST, "a")]);
  const tile = fixture.querySelector(".tile");
  update(fixture, [row(FIRST, "a")]);
  assertEquals(times(fixture), [local(FIRST)]);
  assert(fixture.querySelector(".tile") === tile, "the unchanged tile is kept");

  update(fixture, [row(SECOND, "b"), row(FIRST, "a")]);
  assertEquals(times(fixture), [local(SECOND), local(FIRST)]);
});

test("tile page: focus stays on a row's link when a new row pushes it down", () => {
  const fixture = arrange([row(FIRST, "c"), row(SECOND, "b")]);
  link(fixture, "b").focus();
  update(fixture, [row(FIRST, "d"), row(FIRST, "c"), row(SECOND, "b")]);
  assertEquals(document.activeElement, link(fixture, "b"));
  assert(fixture.contains(document.activeElement));
});

test("tile page: without the script, focus is lost when a new row pushes it down", () => {
  const fixture = arrange([row(FIRST, "c"), row(SECOND, "b")], false);
  link(fixture, "b").focus();
  update(fixture, [row(FIRST, "d"), row(FIRST, "c"), row(SECOND, "b")]);
  assert(!fixture.contains(document.activeElement));
});
