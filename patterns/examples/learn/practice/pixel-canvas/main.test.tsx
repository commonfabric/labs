/**
 * Two people paint on one sheet. `cf test` cannot drag, so the squares of a line
 * are sent here as the page sends them for the button "Paint this square".
 */

import { button, test } from "@commonfabric/pattern-language/test";

import PixelCanvas from "./main.tsx";

export const together = test("two people paint on the same sheet", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const canvas = PixelCanvas({});
  return [
    ada.presses(button("Begin a new sheet")),
    ada.sends(canvas.join, { name: "Ada" }),
    ada.sends(canvas.paint, ({ read }) => ({
      sheet: read(canvas.pictures)[2].sheet,
      squares: [0, 1],
      color: "r",
    })),
    ben.sends(canvas.paint, ({ read }) => ({
      sheet: read(canvas.pictures)[2].sheet,
      squares: [1, 2],
      color: "b",
    })),
    ada.sees(canvas.picture, (lines) => lines[0] === "rbb............."),
    ada.sees(canvas.painters, [
      { name: "Ada", squares: 2 },
      { name: "Somebody", squares: 2 },
    ]),
    // Painting a square in the color that it has changes nothing.
    ben.sends(canvas.paint, ({ read }) => ({
      sheet: read(canvas.pictures)[2].sheet,
      squares: [1, 2],
      color: "b",
    })),
    ben.sees(canvas.painters, (p) => p[1].squares === 2),
    ben.sends(canvas.paint, ({ read }) => ({
      sheet: read(canvas.pictures)[2].sheet,
      squares: [3],
      color: "b",
    })),
    ben.sees(canvas.painters, (p) => p[1].squares === 3),
  ];
});

export const buttons = test("paints without a pointer", (t) => {
  const ada = t.owner("Ada");
  const canvas = PixelCanvas({});
  return [
    ada.presses(button("Begin a new sheet")),
    ada.lacks(button("Paint this square")),
    ada.presses(button("Right")),
    ada.presses(button("Left")),
    ada.presses(button("Up")),
    ada.presses(button("Green")),
    ada.presses(button("Paint this square")),
    ada.sees(canvas.picture, (lines) => lines[6] === "......g........."),
    ada.sees(canvas.painters, [{ squares: 1 }]),
  ];
});

export const again = test("a new sheet keeps the old picture", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const canvas = PixelCanvas({});
  return [
    ada.presses(button("Begin a new sheet")),
    // Ben pressed at the same time. There is still one blank sheet.
    ben.sends(canvas.newSheet, undefined),
    ada.sees(canvas.pictures, (p) => p.length === 3),
    // Ben's line began on the old sheet, and lands there.
    ben.sends(canvas.paint, ({ read }) => ({
      sheet: read(canvas.pictures)[0].sheet,
      squares: [0],
      color: "g",
    })),
    ada.sees(canvas.picture, (lines) => lines[0] === "................"),
    ada.presses(button("Paint on picture 1 again")),
    ben.sees(canvas.picture, (lines) => lines[0] === "g.............yy"),
  ];
});

export const stroll = test("the wall shows a few pictures at once", (t) => {
  const ada = t.owner("Ada");
  const canvas = PixelCanvas({
    sheets: [
      { pixels: "r" },
      { pixels: "r" },
      { pixels: "r" },
      { pixels: "r" },
      { pixels: "r" },
      { pixels: "r" },
    ],
  });
  return [
    ada.sees(canvas.pictures, (p) => p.length === 6),
    // The first one is on the easel, and the newest ones come first.
    ada.sees(button("Paint on picture 6 again").count, 1),
    ada.sees(button("Paint on picture 3 again").count, 1),
    ada.lacks(button("Paint on picture 2 again")),
    ada.lacks(button("Newer pictures")),
    ada.presses(button("Older pictures")),
    ada.sees(button("Paint on picture 2 again").count, 1),
    ada.lacks(button("Paint on picture 3 again")),
    ada.lacks(button("Older pictures")),
    ada.presses(button("Newer pictures")),
    ada.sees(button("Paint on picture 6 again").count, 1),
  ];
});

export const odd = test("refuses other colors, squares and readers", (t) => {
  const ada = t.owner("Ada");
  const kim = t.reader("Kim");
  const canvas = PixelCanvas({});
  return [
    ada.sends(canvas.paint, ({ read }) => ({
      sheet: read(canvas.pictures)[0].sheet,
      squares: [0],
      color: "ry",
    })).refused("handler"),
    ada.sends(canvas.paint, ({ read }) => ({
      sheet: read(canvas.pictures)[0].sheet,
      squares: [256, -1, 0.5],
      color: "r",
    })),
    ada.sees(canvas.painters, []),
    kim.lacks(button("Begin a new sheet")),
    kim.sends(canvas.newSheet, undefined).refused("role"),
  ];
});
