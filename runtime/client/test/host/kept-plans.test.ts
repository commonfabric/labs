import { expect } from "@std/expect";

import { sha256 } from "@commonfabric/content-hash";
import { describe, it } from "@commonfabric/test-support/test";

import {
  forgetPlans,
  KeptPlans,
  preparePlans,
  updatePlanOwner,
} from "../../src/host/kept-plans.ts";
import { binaryRecords, recordBytes } from "../../src/host/records.ts";
import type { Bytes } from "../../src/protocol/binary.ts";
import {
  readPlanTable,
  writePlanTable,
} from "../../src/protocol/plan-table.ts";

const listKey = "cf.row.plans";
const linkKey = "link";

/** Returns a plan of `size` bytes whose content is `value` repeated. */
function plan(value: number, size = 8) {
  const bytes = new Uint8Array(size).fill(value);
  return [sha256(bytes).toHex(), bytes] as const;
}

/** Returns a table, whose plans have bytes unless `named` is true. */
function table(plans: (readonly [string, Bytes])[], named = false) {
  return writePlanTable(
    new Map(
      plans.map(([hash, bytes]) => [hash, named ? new Uint8Array() : bytes]),
    ),
  );
}

/** Returns a browser's storage, to which the device `link` is signed in. */
async function browser(link = "ada") {
  const scope = {};
  await binaryRecords(scope).write(linkKey, link);
  return scope;
}

/** Reads the plans as a new page does. */
async function page(scope: object, {
  link = "ada",
  principal = "did:ada",
  server = "did:server",
  space = "aa",
} = {}) {
  const kept = new KeptPlans(scope, { server, principal, space }, {
    keys: [linkKey],
    holds: ([record]) => record === link,
  });
  await kept.loaded;
  return kept;
}

const hashes = (kept: KeptPlans) => kept.hashes().map((hash) => hash.toHex());

/** Returns the keys of the records with plans that `scope` lists. */
async function records(scope: object) {
  const list = await binaryRecords(scope).read(listKey);
  return Array.isArray(list) ? list.map(String) : [];
}

describe("kept-plans", () => {
  describe("KeptPlans", () => {
    describe("instance members", () => {
      describe("hashes()", () => {
        it("returns nothing before the record is read", async () => {
          const scope = await browser();
          await (await page(scope)).keep(table([plan(1)]));
          const kept = new KeptPlans(
            scope,
            { server: "did:server", principal: "did:ada", space: "aa" },
            { keys: [linkKey], holds: () => true },
          );

          expect(kept.hashes()).toEqual([]);
          await kept.loaded;
          expect(kept.hashes()).toHaveLength(1);
        });

        it("returns the hashes of the last page in increasing order", async () => {
          const scope = await browser();
          const plans = [plan(1), plan(2), plan(3)];
          await (await page(scope)).keep(table(plans));

          expect(hashes(await page(scope))).toEqual(
            plans.map(([hash]) => hash).sort(),
          );
        });

        it("leaves out a plan whose stored bytes are damaged", async () => {
          const scope = await browser();
          const [good, bad] = [plan(1), plan(2)];
          await (await page(scope)).keep(table([good, bad]));
          const [key] = await records(scope);
          await binaryRecords(scope).update(key, (record) => {
            if (!recordBytes(record)) throw new Error("Expected a table");
            record[record.length - 1] ^= 1;
            return record;
          });

          const kept = await page(scope);

          expect(hashes(kept)).toEqual([good[0]]);
          expect(() => kept.fill(table([bad], true))).toThrow("not kept");
        });

        it("returns nothing for a record that is not a table", async () => {
          for (const record of ["text", Uint8Array.of(9, 9, 9, 9), {}]) {
            const scope = await browser();
            await (await page(scope)).keep(table([plan(1)]));
            const [key] = await records(scope);
            await binaryRecords(scope).write(key, record);

            const kept = await page(scope);
            expect(kept.hashes()).toEqual([]);

            // The next page replaces it.
            await kept.keep(table([plan(1)]));
            expect(hashes(await page(scope))).toEqual([plan(1)[0]]);
          }
        });

        it("returns nothing to another person, for another space or from another deployment", async () => {
          const scope = await browser();
          await (await page(scope)).keep(table([plan(1)]));

          for (
            const other of [
              { principal: "did:bob" },
              { space: "bb" },
              { server: "did:other" },
            ]
          ) {
            expect((await page(scope, other)).hashes()).toEqual([]);
          }
        });
      });

      describe("fill()", () => {
        it("returns the table with the bytes of the plans that it only names", async () => {
          const scope = await browser();
          const [one, two, three] = [plan(1), plan(2), plan(3)];
          await (await page(scope)).keep(table([one, two]));
          const answer = writePlanTable(
            new Map([[two[0], new Uint8Array()], three, [
              one[0],
              new Uint8Array(),
            ]]),
          );

          const filled = (await page(scope)).fill(answer);

          expect(filled).toEqual(table([two, three, one]));
        });

        it("returns a table with all of its bytes unchanged", async () => {
          const whole = table([plan(1)]);

          expect((await page(await browser())).fill(whole)).toBe(whole);
        });
      });

      describe("keep()", () => {
        it("keeps the plans of the space's other pages", async () => {
          const scope = await browser();
          await (await page(scope)).keep(table([plan(1), plan(2)]));
          await (await page(scope)).keep(table([plan(2), plan(3)]));

          expect(hashes(await page(scope))).toEqual(
            [plan(1), plan(2), plan(3)].map(([hash]) => hash).sort(),
          );
        });

        it("keeps at most 64 plans, the last page's first", async () => {
          const scope = await browser();
          const older = Array.from({ length: 60 }, (_, i) => plan(i));
          const newer = Array.from({ length: 30 }, (_, i) => plan(100 + i));
          await (await page(scope)).keep(table(older));
          await (await page(scope)).keep(table(newer));

          const kept = new Set(hashes(await page(scope)));

          expect(kept.size).toBe(64);
          expect(newer.every(([hash]) => kept.has(hash))).toBe(true);
        });

        it("keeps at most 1 MiB for a space", async () => {
          const scope = await browser();
          const large = plan(1, 700_000);
          const [other, small] = [plan(2, 700_000), plan(3)];
          await (await page(scope)).keep(table([large, other, small]));

          expect(hashes(await page(scope))).toEqual(
            [large[0], small[0]].sort(),
          );
        });

        it("keeps the plans of the 16 spaces that were used last", async () => {
          const scope = await browser();
          const spaces = Array.from({ length: 17 }, (_, i) => "space" + i);
          for (const space of spaces.slice(0, 16)) {
            await (await page(scope, { space })).keep(table([plan(1)]));
          }
          // The page has nothing new, and its use still counts.
          await (await page(scope, { space: spaces[0] }))
            .keep(table([plan(1)]));
          const [, removed] = (await records(scope)).toReversed();
          await (await page(scope, { space: spaces[16] }))
            .keep(table([plan(1)]));

          const counts = await Promise.all(
            spaces.map(async (space) =>
              (await page(scope, { space })).hashes().length
            ),
          );

          expect(counts).toEqual(spaces.map((_, i) => i === 1 ? 0 : 1));
          expect(await records(scope)).toHaveLength(16);
          expect(await records(scope)).toContain(removed);
        });

        it("merges the plans of two pages opened together", async () => {
          const scope = await browser();
          const [first, second] = await Promise.all([page(scope), page(scope)]);
          await first.keep(table([plan(1)]));
          await second.keep(table([plan(2)]));

          expect(hashes(await page(scope))).toEqual(
            [plan(1)[0], plan(2)[0]].sort(),
          );
        });

        it("discards a wrong digest before writing the record", async () => {
          const scope = await browser();
          await (await page(scope)).keep(table([[plan(1)[0], plan(2)[1]]]));

          expect(await records(scope)).toEqual([]);
        });

        it("keeps a page used again after other spaces evict it", async () => {
          const scope = await browser();
          const plans = table([plan(1)]);
          await (await page(scope)).keep(plans);
          const open = await page(scope);
          for (let i = 0; i < 16; i++) {
            await (await page(scope, { space: "space" + i })).keep(plans);
          }
          expect(hashes(await page(scope))).toEqual([]);

          await open.keep(plans);

          expect(hashes(await page(scope))).toEqual([plan(1)[0]]);
          expect(await records(scope)).toHaveLength(16);
        });

        it("keeps the last page first even when its plans were already stored", async () => {
          const scope = await browser();
          const first = plan(1, 550_000);
          const second = plan(2, 400_000);
          const third = plan(3, 450_000);
          await (await page(scope)).keep(table([first, second]));
          await (await page(scope)).keep(table([second]));
          await (await page(scope)).keep(table([third]));

          expect(hashes(await page(scope))).toEqual(
            [second[0], third[0]].sort(),
          );
        });

        it("keeps the plans of a table whose buffer is transferred away", async () => {
          const scope = await browser();
          const plans = table([plan(1)]);
          const done = (await page(scope)).keep(plans);
          structuredClone(plans, { transfer: [plans.buffer] });
          await done;

          expect(hashes(await page(scope))).toEqual([plan(1)[0]]);
        });

        it("keeps nothing after the person has signed out in another tab", async () => {
          const scope = await browser();
          const open = await page(scope);
          await updatePlanOwner(
            scope,
            [linkKey],
            () => ({ link: [], plansStay: false }),
          );
          await open.keep(table([plan(1)]));

          expect(await records(scope)).toEqual([]);
          expect((await page(scope)).hashes()).toEqual([]);
        });
      });

      describe("forgetSpace()", () => {
        it("removes the plans of its space only", async () => {
          const scope = await browser();
          await (await page(scope, { space: "bb" })).keep(table([plan(1)]));
          await (await page(scope)).keep(table([plan(2)]));
          const [key] = await records(scope);

          await (await page(scope)).forgetSpace();

          expect(await binaryRecords(scope).read(key)).toBeUndefined();
          expect(await records(scope)).toHaveLength(1);
          expect(hashes(await page(scope, { space: "bb" }))).toEqual([
            plan(1)[0],
          ]);
        });

        it("allows a page of another space to keep its plans", async () => {
          const scope = await browser();
          const other = await page(scope, { space: "bb" });

          await (await page(scope)).forgetSpace();
          await other.keep(table([plan(1)]));

          expect(hashes(await page(scope, { space: "bb" }))).toEqual([
            plan(1)[0],
          ]);
        });

        it("keeps the plans in memory that the open session named", async () => {
          const scope = await browser();
          await (await page(scope)).keep(table([plan(1)]));
          const kept = await page(scope);

          await kept.forgetSpace();

          expect(kept.fill(table([plan(1)], true))).toEqual(table([plan(1)]));
        });

        it("keeps every page from writing that was open before", async () => {
          const scope = await browser();
          await (await page(scope)).keep(table([plan(1)]));
          const [kept, other] = [await page(scope), await page(scope)];

          await kept.forgetSpace();
          await kept.keep(table([plan(2)]));
          await other.keep(table([plan(2)]));

          expect(await records(scope)).toEqual([]);
          expect(hashes(await page(scope))).toEqual([]);
          // A page that opens later has an answer from after the removal.
          await (await page(scope)).keep(table([plan(2)]));
          expect(hashes(await page(scope))).toEqual([plan(2)[0]]);
        });
      });

      describe("forget()", () => {
        it("removes the plans of every space and keeps none after that", async () => {
          const scope = await browser();
          await (await page(scope, { space: "bb" })).keep(table([plan(1)]));
          const kept = await page(scope);
          await kept.keep(table([plan(2)]));
          const keys = await records(scope);
          expect(keys).toHaveLength(2);

          const other = await page(scope);
          await kept.forget();
          await other.keep(table([plan(3)]));
          await kept.keep(table([plan(2)]));

          expect(await records(scope)).toEqual([]);
          for (const key of keys) {
            expect(await binaryRecords(scope).read(key)).toBeUndefined();
          }
          expect(await binaryRecords(scope).read(linkKey)).toBe("ada");
        });
      });
    });
  });

  describe("preparePlans()", () => {
    const owner = { keys: [linkKey], holds: () => true };
    const reader = { server: "did:server", principal: "did:ada", space: "aa" };

    it("lets the next instance name its plans at once", async () => {
      const scope = await browser();
      await (await page(scope)).keep(table([plan(1)]));
      await (await page(scope, { space: "bb" })).keep(table([plan(2)]));

      await preparePlans(scope, [linkKey], () => "aa");

      const other = new KeptPlans(scope, { ...reader, space: "bb" }, owner);
      expect(other.hashes()).toEqual([]);
      expect(hashes(new KeptPlans(scope, reader, owner))).toEqual([plan(1)[0]]);
      // A later connection reads what the storage has by then.
      expect(new KeptPlans(scope, reader, owner).hashes()).toEqual([]);
    });

    it("gives an instance the plans that it is still reading", async () => {
      const scope = await browser();
      await (await page(scope)).keep(table([plan(1)]));
      preparePlans(
        scope,
        [linkKey],
        ([link]) => link === "ada" ? "aa" : undefined,
      );

      expect(hashes(await page(scope))).toEqual([plan(1)[0]]);
    });

    it("leaves the read to the instance when it fails", async () => {
      const scope = await browser();
      await (await page(scope)).keep(table([plan(1)]));
      await preparePlans(scope, [linkKey], () => {
        throw new Error("not a link");
      });

      expect(hashes(await page(scope))).toEqual([plan(1)[0]]);
    });

    it("does not write back plans that were removed after it", async () => {
      const scope = await browser();
      await (await page(scope)).keep(table([plan(1)]));
      const other = await page(scope);
      await preparePlans(scope, [linkKey], () => "aa");
      const prepared = await page(scope);
      await preparePlans(scope, [linkKey], () => "aa");
      await other.forgetSpace();

      await prepared.keep(table([plan(2)]));

      expect(await records(scope)).toEqual([]);
      expect(hashes(await page(scope))).toEqual([]);
    });

    it("preserves plans of a newer link when the old one expires", async () => {
      const scope = await browser("bob");
      await (await page(scope, { link: "bob" })).keep(table([plan(1)]));

      await forgetPlans(scope, {
        keys: [linkKey],
        holds: ([link]) => link === "ada",
      });

      expect(hashes(await page(scope, { link: "bob" }))).toEqual([plan(1)[0]]);
    });

    it("holds nothing after the person has signed out", async () => {
      const scope = await browser();
      await (await page(scope)).keep(table([plan(1)]));
      await preparePlans(scope, [linkKey], () => "aa");

      await forgetPlans(scope);

      expect((await page(scope)).hashes()).toEqual([]);
    });
  });

  describe("updatePlanOwner()", () => {
    it("changes the link and removes the plans", async () => {
      const scope = await browser();
      await (await page(scope)).keep(table([plan(1)]));
      const [key] = await records(scope);

      await updatePlanOwner(scope, [linkKey], ([link]) => {
        expect(link).toBe("ada");
        return { link: ["bob"], plansStay: false };
      });

      expect(await binaryRecords(scope).read(key)).toBeUndefined();
      expect(await binaryRecords(scope).read(linkKey)).toBe("bob");
      expect(await records(scope)).toEqual([]);
    });

    it("changes the link and leaves the plans of the same owner", async () => {
      const scope = await browser();
      await (await page(scope)).keep(table([plan(1)]));
      const before = await records(scope);

      await updatePlanOwner(
        scope,
        [linkKey],
        () => ({ link: ["ada, renewed"], plansStay: true }),
      );

      expect(await binaryRecords(scope).read(linkKey)).toBe("ada, renewed");
      expect(before).toHaveLength(1);
      expect(await records(scope)).toEqual(before);
    });
  });

  it("stores the plans as a table that `readPlanTable()` reads", async () => {
    const scope = await browser();
    await (await page(scope)).keep(table([plan(1)]));
    const [key] = await records(scope);
    const record = await binaryRecords(scope).read(key);

    if (!recordBytes(record)) throw new Error("Expected a table");
    expect([...readPlanTable(record)]).toEqual([plan(1)]);
  });
});
