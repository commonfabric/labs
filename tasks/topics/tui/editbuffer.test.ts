import { assert, assertEquals } from "@std/assert";
import { EditBuffer } from "./editbuffer.ts";
import { decodeKeys } from "./keys.ts";
import { test } from "@commonfabric/test-support/test";

function at(b: EditBuffer): [number, number] {
  return [b.row, b.col];
}

//
// motion
//

test("editbuffer: left/right cross line boundaries", () => {
  const b = new EditBuffer("ab\ncd");
  b.row = 0;
  b.col = 2; // end of "ab"
  b.moveRight();
  assertEquals(at(b), [1, 0], "right at line end goes to next line start");
  b.moveLeft();
  assertEquals(at(b), [0, 2], "left at line start goes to prev line end");
});

test("editbuffer: left and right step over a whole character as a reader sees it", () => {
  // An accented letter written with a combining mark, then an emoji with a
  // skin tone: two characters of two code points each.
  const b = new EditBuffer("e\u0301👍🏽x");
  const cols: number[] = [];
  for (let i = 0; i < 3; i++) {
    b.moveRight();
    cols.push(b.col);
  }
  for (let i = 0; i < 3; i++) {
    b.moveLeft();
    cols.push(b.col);
  }

  assertEquals(cols, [2, 4, 5, 4, 2, 0]);
});

test("editbuffer: Backspace and Delete remove a whole character as a reader sees it", () => {
  const backspaced = new EditBuffer("ae\u0301b");
  backspaced.col = 3;
  backspaced.deleteBackward();
  const deleted = new EditBuffer("ae\u0301b");
  deleted.col = 1;
  deleted.deleteForward();
  const plain = new EditBuffer("abc");
  plain.col = 2;
  plain.deleteBackward();

  assertEquals([backspaced.lines[0], backspaced.col], ["ab", 1]);
  assertEquals([deleted.lines[0], deleted.col], ["ab", 1]);
  assertEquals([plain.lines[0], plain.col], ["ac", 1]);
});

test("editbuffer: a mark in a long line is stepped over by looking only near it", () => {
  // Plain letters either side of the accented e bound the stretch looked at.
  const b = new EditBuffer(`${"x".repeat(50)}e\u0301${"y".repeat(50)}`);
  b.col = 50;
  b.moveRight();
  const after = b.col;
  b.moveLeft();

  assertEquals([after, b.col], [52, 50]);
});

test("editbuffer: a mark after a control character joins the control's picture, as it is drawn", () => {
  const b = new EditBuffer("\x01\u0301z");
  b.moveRight();

  assertEquals(b.col, 2);
});

test("editbuffer: Backspace with the cursor inside a joined character removes the whole character", () => {
  // The cursor is put between the e and its combining accent.
  const b = new EditBuffer("ae\u0301b");
  b.col = 2;
  b.deleteBackward();

  assertEquals([b.lines[0], b.col], ["ab", 1]);
});

test("editbuffer: line and word motion", () => {
  const b = new EditBuffer("  foo.bar baz");
  b.moveLineEnd();
  assertEquals(b.col, 13);
  b.moveLineStart();
  assertEquals(b.col, 0);
  b.moveWordForward();
  assertEquals(b.col, 5, "past `foo`");
  b.moveWordForward();
  assertEquals(b.col, 9, "past `bar`");
  b.moveWordBackward();
  assertEquals(b.col, 6, "back to start of `bar`");
});

test("editbuffer: word motion keeps a combining mark with its letter", () => {
  const b = new EditBuffer("cafe\u0301 x");
  b.moveWordForward();
  assertEquals(b.col, 5, "past the accent on `e`");
  b.moveWordBackward();
  assertEquals(b.col, 0);
});

//
// insertion / deletion
//

test("editbuffer: insert characters and a newline", () => {
  const b = new EditBuffer("ac");
  b.col = 1;
  b.insert("b");
  assertEquals(b.text(), "abc");
  assertEquals(at(b), [0, 2]);
  b.insertNewline();
  assertEquals(b.text(), "ab\nc");
  assertEquals(at(b), [1, 0]);
});

test("editbuffer: backspace joins lines, delete-forward too", () => {
  const b = new EditBuffer("ab\ncd");
  b.row = 1;
  b.col = 0;
  b.deleteBackward(); // join
  assertEquals(b.text(), "abcd");
  assertEquals(at(b), [0, 2]);
  b.col = 4;
  b.deleteForward(); // at very end: no-op
  assertEquals(b.text(), "abcd");
  b.col = 1;
  b.deleteForward();
  assertEquals(b.text(), "acd");
});

//
// kill / yank
//

test("editbuffer: kill-line then yank round-trips", () => {
  const b = new EditBuffer("hello world");
  b.col = 6;
  b.killLine(); // kills "world"
  assertEquals(b.text(), "hello ");
  b.yank();
  assertEquals(b.text(), "hello world");
});

test("editbuffer: kill-whole-line removes the line", () => {
  const b = new EditBuffer("a\nb\nc");
  b.row = 1;
  b.killWholeLine();
  assertEquals(b.text(), "a\nc");
  assertEquals(b.row, 1);
  b.yank();
  assertEquals(b.text(), "a\nb\nc");
});

test("editbuffer: kill-whole-line of the last line keeps no trailing newline", () => {
  // A single line with no terminating newline: kill it, then yank it back. The
  // round-trip must reproduce the original text verbatim.
  const b = new EditBuffer("only");
  b.killWholeLine();
  assertEquals(b.killRing[0], "only", "no spurious newline on the ring entry");
  b.yank();
  assertEquals(b.text(), "only");

  // The last line of a multi-line buffer also has no terminating newline.
  const c = new EditBuffer("a\nb");
  c.row = 1; // on "b", the last line
  c.killWholeLine();
  assertEquals(c.killRing[0], "\nb");
  c.yank();
  assertEquals(c.text(), "a\nb");

  // A non-last line does have a terminating newline, which must be preserved.
  const d = new EditBuffer("x\ny");
  d.row = 0; // on "x", followed by "y"
  d.killWholeLine();
  assertEquals(d.killRing[0], "x\n", "a non-last line keeps its newline");
  d.yank();
  assertEquals(d.text(), "x\ny");
});

test("editbuffer: consecutive kills accrete into one ring entry", () => {
  const b = new EditBuffer("abcdef");
  b.col = 0;
  b.killWordForward(); // "abcdef" is one word → kills all
  const b2 = new EditBuffer("foo bar");
  b2.col = 0;
  b2.killWordForward(); // "foo"
  b2.killWordForward(); // " bar" — accretes
  assertEquals(b2.killRing.length, 1, "one accreted entry");
  b2.yank();
  assertEquals(b2.text(), "foo bar");
  assert(b.text() === "", "single word fully killed");
});

test("editbuffer: backward kill word prepends and moves point", () => {
  const b = new EditBuffer("alpha beta");
  b.moveLineEnd();
  b.killWordBackward(); // kills "beta"
  assertEquals(b.text(), "alpha ");
  assertEquals(b.col, 6);
});

test("delete inside a displayed cluster removes the whole character", () => {
  for (const base of ["a", "\u202e", "\u200f"]) {
    const b = new EditBuffer("x" + base + "\u0301y");
    b.place(0, 2);
    b.deleteForward();
    assertEquals(b.text(), "xy");
    assertEquals(b.col, 1);
  }
});

test("edits before a mark invalidate its saved position", () => {
  const b = new EditBuffer("abc\ndef");
  b.moveBufferEnd();
  b.setMark();
  b.moveBufferStart();
  b.insertNewline();
  b.killRegion();
  assertEquals(b.text(), "\nabc\ndef");
  b.moveBufferEnd();
  b.setMark();
  b.deleteBackward();
  assertEquals(b.mark, null);
});

test("editbuffer: kill region between mark and point", () => {
  const b = new EditBuffer("0123456789");
  b.col = 2;
  b.setMark();
  b.col = 7;
  b.killRegion(); // removes "23456"
  assertEquals(b.text(), "01789");
  assertEquals(b.col, 2);
  b.yank();
  assertEquals(b.text(), "0123456789", "yank restores at point");
});

test("editbuffer: yank-pop cycles through the ring", () => {
  const b = new EditBuffer("");
  // Seed three independent kills (non-consecutive so they are separate).
  for (const word of ["one", "two", "three"]) {
    const k = new EditBuffer(word);
    k.moveLineEnd();
    k.col = 0;
    k.killLine();
    b.killRing.unshift(k.killRing[0]); // newest first: three, two, one... build manually
  }
  // Ring is ["one","two","three"] after the unshifts above reverse order; just
  // assert yank then yank-pop changes what is inserted.
  b.killRing = ["A", "B", "C"];
  b.yank();
  assertEquals(b.text(), "A");
  b.yankPop();
  assertEquals(b.text(), "B", "yank-pop replaces with the next entry");
  b.yankPop();
  assertEquals(b.text(), "C");
  b.yankPop();
  assertEquals(b.text(), "A", "wraps around the ring");
});

//
// non-BMP
//

test("editbuffer: cursor steps whole code points past an emoji", () => {
  const b = new EditBuffer("a😀b");
  b.col = 0;
  b.moveRight();
  b.moveRight(); // over the emoji as one column
  assertEquals(b.col, 2);
  b.insert("X");
  assertEquals(b.text(), "a😀Xb");
  b.deleteBackward();
  assertEquals(b.text(), "a😀b");
  b.moveLeft();
  b.deleteForward(); // deletes the emoji as one unit
  assertEquals(b.text(), "ab");
});

test("editbuffer: place clamps row and col into range", () => {
  const b = new EditBuffer("one\ntwo");
  b.place(99, 99);
  assertEquals(at(b), [1, 3]);
  b.place(-5, -2);
  assertEquals(at(b), [0, 0]);
});

//
// key decoding
//

function decode1(bytes: number[]) {
  const { keys } = decodeKeys(new Uint8Array(bytes));
  return keys;
}

test("keys: Alt+arrow carries the alt modifier", () => {
  // ESC [ 1 ; 3 A  == Alt+Up
  const [k] = decode1([0x1b, 0x5b, 0x31, 0x3b, 0x33, 0x41]);
  assertEquals(k.name, "up");
  assertEquals(k.alt, true);
});

test("keys: Alt+letter and Alt+backspace", () => {
  assertEquals(decode1([0x1b, 0x66])[0], { name: "f", alt: true } as never);
  const back = decode1([0x1b, 0x7f])[0];
  assertEquals(back.name, "backspace");
  assertEquals(back.alt, true);
});

test("keys: F3 from SS3 and from the tilde form", () => {
  assertEquals(decode1([0x1b, 0x4f, 0x52])[0].name, "f3"); // ESC O R
  assertEquals(decode1([0x1b, 0x5b, 0x31, 0x33, 0x7e])[0].name, "f3"); // ESC [ 13 ~
});

test("keys: plain ESC is Escape, ESC ESC is Escape", () => {
  assertEquals(decode1([0x1b])[0].name, "escape");
  assertEquals(decode1([0x1b, 0x1b])[0].name, "escape");
});

test("keys: ctrl chords decode for the editor bindings", () => {
  assertEquals(decode1([0x18])[0].name, "ctrl-x");
  assertEquals(decode1([0x13])[0].name, "ctrl-s");
  assertEquals(decode1([0x19])[0].name, "ctrl-y");
  assertEquals(decode1([0x17])[0].name, "ctrl-w");
  assertEquals(decode1([0x0b])[0].name, "ctrl-k");
});
