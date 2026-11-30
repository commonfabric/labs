import { expect } from "@std/expect";
import { Database } from "@db/sqlite";

import { describe, it } from "@commonfabric/test-support/test";

import { prefixRange } from "../v2/prefix-range.ts";

/** The string of the code points `codePoints`, each written by its number. */
const text = (...codePoints: (string | number)[]): string =>
  codePoints.map((point) =>
    typeof point === "string" ? point : String.fromCodePoint(point)
  ).join("");

describe("prefixRange()", () => {
  it("returns the prefix and the prefix with its last character advanced by one", () => {
    expect(prefixRange("of:stream-events:")).toEqual({
      lo: "of:stream-events:",
      hi: "of:stream-events;",
    });
  });

  it("returns a range that SQLite holds every stored string beginning with the prefix in, and no other", () => {
    // SQLite compares stored text by its UTF-8 bytes, so the strings include
    // characters past ASCII on both sides of each prefix's last character,
    // one of them outside the Basic Multilingual Plane.

    const acute = 0xe9;
    const smile = 0x1f600;
    const privateUse = 0xe000;
    const strings = [
      "of:",
      "of:did:",
      "of:did:key:a",
      "of:did;",
      "of:dID:key:a",
      "OF:DID:key:a",
      text("of:did:", acute),
      text("of:did:", smile),
      text("of:dic", smile),
      text("caf", acute),
      text("caf", acute, ":x"),
      text("caf", acute, smile),
      text("caf", acute + 1),
      text("caf", acute - 1, "z"),
      text(privateUse, "a"),
      text(privateUse + 1),
      text(smile),
    ];
    const db = new Database(":memory:");
    try {
      db.exec("CREATE TABLE ids (id TEXT PRIMARY KEY)");
      const insert = db.prepare("INSERT INTO ids VALUES (?)");
      for (const string of strings) insert.run(string);
      for (const prefix of ["of:did:", text("caf", acute), text(privateUse)]) {
        const { lo, hi } = prefixRange(prefix);
        const selected = db
          .prepare("SELECT id FROM ids WHERE id >= ? AND id < ?")
          .all<{ id: string }>(lo, hi)
          .map(({ id }) => id);
        expect(selected.sort()).toEqual(
          strings.filter((string) => string.startsWith(prefix)).sort(),
        );
      }
    } finally {
      db.close();
    }
  });

  it("throws for an empty prefix", () => {
    expect(() => prefixRange("")).toThrow(TypeError);
  });

  it("throws for a prefix ending in a character whose successor is a surrogate half or past U+FFFF", () => {
    for (const last of [0xd7ff, 0xd800, 0x1f600, 0xffff]) {
      expect(() => prefixRange(text("a", last))).toThrow(TypeError);
    }
  });
});
