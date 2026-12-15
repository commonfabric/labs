/**
 * Tests for control-character substitution and grapheme-cluster boundaries in
 * `runtime/cli/lib/tui/display.ts`.
 */

import { assertEquals } from "@std/assert";
import { characterAt, glyphFor } from "../lib/tui/display.ts";
import { test } from "@commonfabric/test-support/test";

test("glyphFor maps C0 controls, DEL, and C1 controls to Control Pictures", () => {
  assertEquals(glyphFor("\x00"), "␀");
  assertEquals(glyphFor("\t"), "␉");
  assertEquals(glyphFor("\r"), "␍");
  assertEquals(glyphFor("\x1b"), "␛");
  assertEquals(glyphFor("\x7f"), "␡");
  assertEquals(glyphFor("\u0080"), "␦");
  assertEquals(glyphFor("\u009f"), "␦");
});

test("glyphFor leaves printable characters and empty strings unchanged", () => {
  assertEquals(glyphFor("a"), "a");
  assertEquals(glyphFor(" "), " ");
  assertEquals(glyphFor("日"), "日");
  assertEquals(glyphFor("😀"), "😀");
  assertEquals(glyphFor(""), "");
});

test("characterAt groups combining marks, emoji clusters, and flags", () => {
  // Base letter + combining acute accent
  const accented = [..."ae\u0301b"];
  assertEquals(characterAt(accented, 0), { start: 0, end: 1 });
  assertEquals(characterAt(accented, 1), { start: 1, end: 3 });
  assertEquals(characterAt(accented, 2), { start: 1, end: 3 });
  assertEquals(characterAt(accented, 3), { start: 3, end: 4 });
  assertEquals(characterAt(accented, 4), { start: 4, end: 4 });

  // Regional indicator flag (two code points, one grapheme)
  const flag = [..."x🇺🇸y"];
  assertEquals(characterAt(flag, 1), { start: 1, end: 3 });
  assertEquals(characterAt(flag, 2), { start: 1, end: 3 });

  // ZWJ emoji sequence
  const family = [..."a👨‍👩‍👧b"];
  assertEquals(characterAt(family, 1), { start: 1, end: 6 });
  assertEquals(characterAt(family, 3), { start: 1, end: 6 });
  assertEquals(characterAt(family, 6), { start: 6, end: 7 });
});
