import { expect } from "@std/expect";
import { Database } from "@db/sqlite";

import { describe, it } from "@commonfabric/test-support/test";

import { prefixRange } from "../v2/prefix-range.ts";

/** The string of the code points `codePoints`, each written by its number. */
const text = (...codePoints: (string | number)[]): string =>
  codePoints.map((point) =>
    typeof point === "string" ? point : String.fromCodePoint(point)
  ).join("");

const smile = 0x1f600;

describe("prefixRange()", () => {
  it("returns the prefix and the prefix with its last character advanced by one", () => {
    expect(prefixRange("of:stream-events:")).toEqual({
      lo: "of:stream-events:",
      hi: "of:stream-events;",
    });
  });

  it("advances a last character past U+FFFF by one code point", () => {
    expect(prefixRange(text("of:", smile))).toEqual({
      lo: text("of:", smile),
      hi: text("of:", smile + 1),
    });
    // The last UTF-16 code unit of U+1F7FF is the last low surrogate, so the
    // next code point differs from it in both units.
    expect(prefixRange(text("of:", 0x1f7ff)).hi).toBe(text("of:", 0x1f800));
  });

  it("advances U+D7FF to U+E000, past the surrogate code points", () => {
    expect(prefixRange(text("a", 0xd7ff)).hi).toBe(text("a", 0xe000));
  });

  it("advances U+FFFF to U+10000", () => {
    expect(prefixRange(text("a", 0xffff)).hi).toBe(text("a", 0x10000));
  });

  it("drops each trailing U+10FFFF and advances the code point before them", () => {
    expect(prefixRange(text("ab", 0x10ffff, 0x10ffff))).toEqual({
      lo: text("ab", 0x10ffff, 0x10ffff),
      hi: "ac",
    });
  });

  it("returns a range that SQLite holds every stored string beginning with the prefix in, and no other", () => {
    // SQLite compares stored text by its UTF-8 bytes, which is the order of
    // its code points. JavaScript compares by UTF-16 code units, which puts
    // U+E000 through U+FFFF after every code point past U+FFFF, so the
    // strings straddle each boundary where the two orders part, and each
    // place a code point's UTF-8 form grows by a byte.

    const boundaries = [
      0x41,
      0x7f,
      0x80,
      0xe9,
      0x7ff,
      0x800,
      0xd7ff,
      0xe000,
      0xfffd,
      0xffff,
      0x10000,
      smile,
      smile + 1,
      0x1f7ff,
      0x1f800,
      0x10fffe,
      0x10ffff,
    ];
    const strings = new Set([
      "of:",
      "of;",
      "of:did:",
      "of:did:key:a",
      "of:did;",
      "of:dID:key:a",
      "OF:DID:key:a",
      text("of:did:", smile),
      text("of:dic", smile),
    ]);
    for (const first of boundaries) {
      strings.add(text("of:", first));
      for (const second of boundaries) {
        strings.add(text("of:", first, second));
      }
    }
    const prefixes = [
      "of:did:",
      "of:",
      ...boundaries.map((point) => text("of:", point)),
      text("of:", smile, 0x10ffff),
    ];
    const db = new Database(":memory:");
    try {
      db.exec("CREATE TABLE ids (id TEXT PRIMARY KEY)");
      const insert = db.prepare("INSERT INTO ids VALUES (?)");
      for (const string of strings) insert.run(string);
      const select = db.prepare("SELECT id FROM ids WHERE id >= ? AND id < ?");
      for (const prefix of prefixes) {
        const { lo, hi } = prefixRange(prefix);
        const selected = select.all<{ id: string }>(lo, hi).map(({ id }) => id);
        expect({ prefix, selected: selected.sort() }).toEqual({
          prefix,
          selected: [...strings].filter((string) => string.startsWith(prefix))
            .sort(),
        });
      }
    } finally {
      db.close();
    }
  });

  it("throws for a prefix no string bounds from above: the empty one, or one of nothing but U+10FFFF", () => {
    expect(() => prefixRange("")).toThrow(TypeError);
    expect(() => prefixRange(text(0x10ffff, 0x10ffff))).toThrow(TypeError);
  });

  it("throws for a prefix holding a lone surrogate, which SQLite stores as U+FFFD", () => {
    for (const prefix of ["a\ud800", "a\udc00", "a\ud800b", "\udfffa"]) {
      expect(() => prefixRange(prefix)).toThrow(TypeError);
    }
  });
});
