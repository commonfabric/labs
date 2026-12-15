/**
 * The texture behind a tile, laid out in a browser with the dashboard's own
 * rules: it covers the whole of a tile up to one and a half times as tall as it
 * is wide, and the top of a taller one, and its turned layer reaches every
 * corner of what it covers.
 */

import { assert, assertAlmostEquals, assertEquals } from "@std/assert";
import { TILE_BOX_RULE } from "./chart-layout.ts";
import { MAX_TILE_ASPECT, textureRules } from "./texture.ts";
import { renderTile } from "./tile-render.ts";
import { test } from "@commonfabric/test-support/test";

// Lays out a red tile `width` pixels wide whose content is `height` pixels
// tall, and returns the tile, the box its texture covers, and the side of the
// texture's turned layer. The tile leaves the page once `check` has run.
function withTile(
  width: number,
  height: number,
  check: (tile: HTMLElement, box: DOMRect, layer: number) => void,
): void {
  const fixture = document.createElement("div");
  fixture.innerHTML = `<style>${TILE_BOX_RULE}${
    textureRules(["tile"])
  }</style><div style="width:${width}px">${
    renderTile("probe", {
      status: "bad",
      extra: `<div style="height:${height}px"></div>`,
    })
  }</div>`;
  document.body.append(fixture);
  try {
    const tile = fixture.querySelector<HTMLElement>(".tile")!;
    const texture = tile.querySelector<HTMLElement>(".texture")!;
    check(
      tile,
      texture.getBoundingClientRect(),
      parseFloat(getComputedStyle(texture, "::before").width),
    );
  } finally {
    fixture.remove();
  }
}

// The turned square layer covers its box when half its side reaches the box's
// corners from the center, which is the box's half-diagonal.
const covers = (layer: number, box: DOMRect) =>
  layer / 2 >= Math.hypot(box.width, box.height) / 2;

for (
  const [shape, width, height] of [
    ["of the usual shape", 300, 40],
    ["far wider than it is tall", 1060, 40],
    ["nearly one and a half times as tall as it is wide", 300, 340],
  ] as const
) {
  test(`texture: a tile ${shape} is covered whole`, () => {
    withTile(width, height, (tile, box, layer) => {
      assert(tile.clientHeight <= tile.clientWidth * MAX_TILE_ASPECT);
      assertEquals(box.width, tile.clientWidth);
      assertEquals(box.height, tile.clientHeight);
      assert(covers(layer, box), "the turned layer reaches the tile's corners");
    });
  });
}

test("texture: a tile much taller than it is wide is covered at its top alone", () => {
  withTile(300, 1500, (tile, box, layer) => {
    assertEquals(box.width, tile.clientWidth);
    assertAlmostEquals(box.height, tile.clientWidth * MAX_TILE_ASPECT, 1);
    assert(box.height < tile.clientHeight, "the texture stops short of the foot");
    assert(covers(layer, box), "the turned layer reaches the corners it covers");
  });
});
