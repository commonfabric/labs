import { expect } from "@std/expect";
import { stripAnsi } from "./ansi.ts";
import { describe, it } from "@commonfabric/test-support/test";

import { Canvas } from "./canvas.ts";
import { frame, menuBar, pullDown, scrollBar, statusLine } from "./widgets.ts";
import { span } from "./text.ts";

describe("widgets", () => {
  describe("statusLine()", () => {
    it("draws only the hints that fit whole, and the start of what is said at the right", () => {
      const canvas = new Canvas<string>(24, 1, [0, 0, 0]);
      const hints = [
        { key: "F1", label: "Help", act: "help" },
        { key: "F2", label: "Comment", act: "comment" },
      ];
      statusLine(canvas, hints, [span("ok ")]);

      expect(stripAnsi(canvas.paint()[0])).toBe(
        "  F1 Help".padEnd(21) + "ok ",
      );

      statusLine(canvas, hints, [
        span("Commenting on top/1 may not have finished"),
      ]);

      expect(stripAnsi(canvas.paint()[0])).toBe("Commenting on top/1 may ");
    });
  });

  describe("menuBar()", () => {
    it("draws the menus first, and what is said at the right in the room left", () => {
      const canvas = new Canvas<string>(16, 1, [0, 0, 0]);
      menuBar(
        canvas,
        [{ label: "File", hotkey: "F", items: [] }],
        undefined,
        () => "menu",
        [span("connecting to the board")],
      );

      expect(stripAnsi(canvas.paint()[0])).toBe("   File connecti");
    });
  });

  describe("frame()", () => {
    it("draws a frame with its title in the top edge, and none in a rectangle too small for one", () => {
      const canvas = new Canvas<string>(10, 3, [0, 0, 0]);
      const look = { title: "Oven", active: false, bg: [0, 0, 0] as const };
      frame(canvas, { x: 0, y: 0, width: 1, height: 3 }, look);
      frame(canvas, { x: 2, y: 0, width: 8, height: 1 }, look);

      expect(canvas.paint().map(stripAnsi)).toEqual([
        " ".repeat(10),
        " ".repeat(10),
        " ".repeat(10),
      ]);

      frame(canvas, { x: 0, y: 0, width: 10, height: 3 }, look);

      expect(canvas.paint().map(stripAnsi)[0]).toBe("┌─ Oven ─┐");
    });

    it("keeps its top right corner when a long title is shown with the window's number and zoom icon", () => {
      const canvas = new Canvas<string>(20, 3, [0, 0, 0]);
      frame(canvas, { x: 0, y: 0, width: 20, height: 3 }, {
        title: "A very long window title",
        active: true,
        bg: [0, 0, 0],
        number: 2,
        zoom: { zoomed: false, act: "zoom" },
      });

      const top = stripAnsi(canvas.paint()[0]);
      expect(top.length).toBe(20);
      expect(top.endsWith("2═[↑]═╗")).toBe(true);
    });
  });

  describe("scrollBar()", () => {
    it("draws the thumb at the bottom when what it scrolls is shown past its end", () => {
      const canvas = new Canvas<string>(1, 6, [0, 0, 0]);
      const acts = {
        up: "up",
        down: "down",
        pageUp: "pageUp",
        pageDown: "pageDown",
        thumb: "thumb",
      };
      scrollBar(canvas, 0, 0, 6, { total: 20, top: 99, visible: 6 }, acts, [
        0,
        0,
        0,
      ]);

      expect(canvas.paint().map(stripAnsi)).toEqual([
        "▲",
        "░",
        "░",
        "░",
        "█",
        "▼",
      ]);
      expect(canvas.at(0, 4).click).toBe("thumb");
      expect(canvas.at(0, 1).click).toBe("pageUp");
    });
  });

  describe("pullDown()", () => {
    it("draws each item's shortcut against the right border, and returns where it drew", () => {
      const canvas = new Canvas<string>(30, 6, [0, 0, 0]);
      const rect = pullDown(canvas, 0, 0, {
        label: "File",
        hotkey: "F",
        items: [
          { label: "Open", hotkey: "O", shortcut: "F3", act: "open" },
          "-",
          { label: "Exit", hotkey: "x", shortcut: "Alt-X", act: "exit" },
        ],
      }, 0);
      const rows = canvas.paint().map(stripAnsi);

      expect(rect).toEqual({ x: 0, y: 0, width: 15, height: 5 });
      expect(rows.slice(0, 5).map((row) => row.slice(0, 15))).toEqual([
        "┌─────────────┐",
        "│ Open     F3 │",
        "├─────────────┤",
        "│ Exit  Alt-X │",
        "└─────────────┘",
      ]);
      expect(canvas.at(9, 3).click).toBe("exit");
    });

    it("draws a menu with no items as an empty frame", () => {
      const canvas = new Canvas<string>(10, 3, [0, 0, 0]);
      const rect = pullDown(canvas, 0, 0, {
        label: "File",
        hotkey: "F",
        items: [],
      }, 0);

      expect(rect.height).toBe(2);
      expect(canvas.paint().map(stripAnsi)[0].trimEnd()).toMatch(/^┌─*┐$/);
    });
  });
});
