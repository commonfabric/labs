import { assert, assertEquals } from "@std/assert";
import { CSI, RESET, sgr, stripAnsi, term } from "../lib/tui/ansi.ts";
import { test } from "@commonfabric/test-support/test";

test("sgr emits the italic code (3)", () => {
  assertEquals(sgr({ italic: true }), `${CSI}3m`);
});

test("sgr emits the underline code (4)", () => {
  assertEquals(sgr({ underline: true }), `${CSI}4m`);
});

test("sgr combines bold/dim/italic/underline in order", () => {
  // Codes are pushed in declaration order: bold(1), dim(2), italic(3),
  // underline(4), then any fg/bg.
  assertEquals(
    sgr({ bold: true, dim: true, italic: true, underline: true }),
    `${CSI}1;2;3;4m`,
  );
  assertEquals(
    sgr({ italic: true, underline: true, fg: [7, 8, 9] }),
    `${CSI}3;4;38;2;7;8;9m`,
  );
  assertEquals(
    stripAnsi(`${sgr({ italic: true, underline: true })}hi${RESET}`),
    "hi",
  );
});

test("term.moveTo builds a 1-based cursor-position escape", () => {
  assertEquals(term.moveTo(1, 1), `${CSI}1;1H`);
  assertEquals(term.moveTo(12, 40), `${CSI}12;40H`);
  // Row precedes column in the CSI ... H sequence.
  assertEquals(term.moveTo(3, 7), `${CSI}3;7H`);
  assert(term.moveTo(5, 9).endsWith("H"), "ends with the cursor-position verb");
});

test("term.setDefaultBg and resetDefaultBg emit OSC 11 / 111", () => {
  assertEquals(term.setDefaultBg([0x14, 0x16, 0x1b]), "\x1b]11;#14161b\x07");
  assertEquals(term.resetDefaultBg, "\x1b]111\x07");
});
