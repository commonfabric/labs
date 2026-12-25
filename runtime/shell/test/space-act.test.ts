/** A new room runs the plan of the release, or what its server made of it. */

import { expect } from "@std/expect";

import type { ResultValue } from "@commonfabric/client/protocol";
import type { DeviceConnection } from "@commonfabric/lib-shell/row";
import { describe, it } from "@commonfabric/test-support/test";

import { isRecompiled, runs } from "../src/row/space-act.ts";

const [released, compiled, again, saved] = ["a1", "b2", "c3", "d4"]
  .map((byte) => byte.repeat(32));

/** One replacement as view 8 gives it. */
function link(from: string, to: string, kind: "other" | "bundle" | "server") {
  return from + to + { other: "00", bundle: "01", server: "02" }[kind];
}

/** A connection to a space whose view 8 lists `lineages`. */
function connection(...lineages: [string, string, string][]) {
  const edits = lineages.flatMap(([lineage, plan, succession], at) => {
    const values = [[1, lineage], [2, plan], [6, succession]] as const;
    const fields = values.map(([id, hex]) => {
      const value: ResultValue = {
        kind: "bytes",
        value: Uint8Array.fromHex(hex),
      };
      return [id, { value }] as const;
    });
    const id = String(at);
    return [
      { kind: "update", id, fields: new Map(fields) },
      { kind: "place", id, at },
    ];
  });
  const driver = {
    spaceInstance: () => Promise.resolve("space"),
    describe: () => Promise.resolve({ exports: [{ id: 8, kind: "row" }] }),
    read: () => Promise.resolve({ edits, hasMore: false }),
  };
  return { driver } as unknown as DeviceConnection;
}

describe("space-act", () => {
  describe("isRecompiled()", () => {
    const first = link(released, compiled, "server");

    it("accepts what the server compiled from the source of the plan", () => {
      expect(isRecompiled(first, released)).toBe(true);
      const later = first + link(compiled, again, "server");
      expect(isRecompiled(later, released)).toBe(true);
      const earlier = link(saved, released, "other") + first;
      expect(isRecompiled(earlier, released)).toBe(true);
    });

    it("refuses a plan that somebody else installed", () => {
      for (const kind of ["other", "bundle"] as const) {
        const direct = link(released, saved, kind);
        expect(isRecompiled(direct, released)).toBe(false);
        expect(isRecompiled(first + link(compiled, saved, kind), released))
          .toBe(false);
        expect(isRecompiled(direct + link(saved, again, "server"), released))
          .toBe(false);
      }
    });

    it("refuses a history without the plan", () => {
      expect(isRecompiled("", released)).toBe(false);
      expect(isRecompiled(link(compiled, again, "server"), released)).toBe(
        false,
      );
    });
  });

  describe("runs()", () => {
    const room = "e5".repeat(32);
    const other: [string, string, string] = ["f6".repeat(32), released, ""];

    it("accepts the plan and what the server made of it", async () => {
      const first = link(released, compiled, "server");
      for (
        const [plan, succession] of [[released, ""], [compiled, first]] as const
      ) {
        const space = connection(other, [room, plan, succession]);
        expect(await runs(space, room, released)).toBe(true);
      }
    });

    it("refuses the plan of a later save", async () => {
      const saves = link(released, saved, "bundle");
      const space = connection([room, saved, saves], other);
      expect(await runs(space, room, released)).toBe(false);
    });

    it("finds no plan before the pattern is installed", async () => {
      expect(await runs(connection(other), room, released)).toBeUndefined();
    });
  });
});
