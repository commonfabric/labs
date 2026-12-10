import { expect } from "@std/expect";
import { toFileUrl } from "@std/path";

import {
  deepFreeze,
  type FabricPlainObject,
  isDeepFrozen,
} from "@commonfabric/data-model";
import { internSchemaAsTaggedHashString } from "@commonfabric/data-model-schema";
import { describe, it } from "@commonfabric/test-support/test";

import {
  applyCommit,
  close,
  type Engine,
  evictDocumentCacheEntries,
  open,
  read,
} from "../../v2/engine.ts";
import {
  SharedLabelMaps,
  SharedLabels,
  sharedPaths,
} from "../../v2/shared-label-values.ts";
import { encodeMemoryBoundary, type EntityDocument } from "../../v2.ts";

/** A deep-frozen label naming `reader`, a new object at every call. */
const labelFor = (reader: string) =>
  deepFreeze({ confidentiality: [[reader]], integrity: [{ by: reader }] });

/** A deep-frozen stored document whose label map holds `entries`. */
const documentWith = (entries: unknown[]): EntityDocument =>
  deepFreeze({
    value: { title: "t" },
    cfc: { version: 2, schemaHash: "h", labelMap: { version: 1, entries } },
  }) as EntityDocument;

/** The label-map entries of `document`, as records. */
const entriesOf = (
  document: EntityDocument | null,
): Record<string, unknown>[] =>
  (document as { cfc: { labelMap: { entries: Record<string, unknown>[] } } })
    .cfc.labelMap.entries;

describe("shared-label-values", () => {
  describe("SharedLabels", () => {
    describe("instance members", () => {
      describe("share()", () => {
        it("returns the label given when no equal label is held", () => {
          const labels = new SharedLabels<FabricPlainObject>();
          const label = labelFor("alice");

          expect(labels.share(label)).toBe(label);
          expect(labels.size).toBe(1);
        });

        it("returns the copy held of an equal label, not the one given", () => {
          const labels = new SharedLabels<FabricPlainObject>();
          const first = labels.share(labelFor("alice"));

          expect(labels.share(labelFor("alice"))).toBe(first);
          expect(labels.size).toBe(1);
        });

        it("returns the copy held of a label whose members are in another order", () => {
          const labels = new SharedLabels<FabricPlainObject>();
          const first = labels.share(
            deepFreeze({ confidentiality: [["a"]], integrity: ["i"] }),
          );

          expect(
            labels.share(
              deepFreeze({ integrity: ["i"], confidentiality: [["a"]] }),
            ),
          ).toBe(first);
        });

        it("returns each of two different labels as given", () => {
          const labels = new SharedLabels<FabricPlainObject>();
          const alice = labelFor("alice");
          const bob = labelFor("bob");
          labels.share(alice);

          expect(labels.share(bob)).toBe(bob);
          expect(labels.size).toBe(2);
        });

        it("returns a label that is not deep-frozen as given, and holds no copy of it", () => {
          const labels = new SharedLabels<FabricPlainObject>();
          const thawed = { confidentiality: [["alice"]] };

          expect(labels.share(thawed)).toBe(thawed);
          expect(labels.size).toBe(0);
        });

        it("returns the frozen copy for a frozen label equal to one given thawed", () => {
          const labels = new SharedLabels<FabricPlainObject>();
          labels.share({ confidentiality: [["alice"]] });
          const frozen = deepFreeze({ confidentiality: [["alice"]] });

          expect(labels.share(frozen)).toBe(frozen);
        });
      });
    });
  });

  describe("sharedPaths()", () => {
    it("returns the first array given for every array holding the same segments", () => {
      const share = sharedPaths();
      const first = Object.freeze(["value", "title"]);

      expect(share(first)).toBe(first);
      expect(share(Object.freeze(["value", "title"]))).toBe(first);
    });

    it("returns each of two different paths as given", () => {
      const share = sharedPaths();
      share(Object.freeze(["value", "title"]));
      const other = Object.freeze(["value", "body"]);

      expect(share(other)).toBe(other);
    });

    it("keeps apart paths that differ only in where one segment ends", () => {
      const share = sharedPaths();
      share(Object.freeze(["a", "b"]));
      const joined = Object.freeze(['a","b']);
      const prefix = Object.freeze(["a"]);

      expect(share(joined)).toBe(joined);
      expect(share(prefix)).toBe(prefix);
    });

    it("returns an array that is not frozen as given, and shares no later path with it", () => {
      const share = sharedPaths();
      const thawed = ["value", "title"];
      const frozen = Object.freeze(["value", "title"]);

      expect(share(thawed)).toBe(thawed);
      expect(share(frozen)).toBe(frozen);
      expect(share(["value", "title"])).not.toBe(frozen);
    });

    it("shares nothing between two functions", () => {
      const first = Object.freeze(["value"]);
      const second = Object.freeze(["value"]);
      sharedPaths()(first);

      expect(sharedPaths()(second)).toBe(second);
    });
  });

  describe("SharedLabelMaps", () => {
    describe("instance members", () => {
      describe("share()", () => {
        it("gives the entries of two documents one object for an equal label", () => {
          const maps = new SharedLabelMaps();
          const first = maps.share(
            documentWith([{ path: ["a"], label: labelFor("alice") }]),
          );
          const second = maps.share(
            documentWith([
              { path: ["b"], label: labelFor("alice") },
              { path: ["c"], label: labelFor("bob") },
            ]),
          );

          expect(entriesOf(second)[0].label).toBe(entriesOf(first)[0].label);
          expect(entriesOf(second)[1].label).not.toBe(
            entriesOf(first)[0].label,
          );
          expect(maps.labels).toBe(2);
        });

        it("gives the entries of one document one object for a label held by reference", () => {
          const maps = new SharedLabelMaps();
          const shared = maps.share(
            documentWith([
              { path: ["a"], label: { $ref: "cid:fid1:one" } },
              { path: ["b"], label: { $ref: "cid:fid1:one" } },
              { path: ["c"], label: { $ref: "cid:fid1:two" } },
            ]),
          );

          const [a, b, c] = entriesOf(shared);
          expect(b.label).toBe(a.label);
          expect(c.label).not.toBe(a.label);
        });

        it("gives the entries at one path of a document one array", () => {
          const maps = new SharedLabelMaps();
          const shared = maps.share(
            documentWith([
              { path: ["a", "b"], observes: "value", label: {} },
              { path: ["a", "b"], observes: "shape", label: {} },
              { path: ["a"], observes: "value", label: {} },
            ]),
          );

          const [value, shape, parent] = entriesOf(shared);
          expect(shape.path).toBe(value.path);
          expect(parent.path).not.toBe(value.path);
        });

        it("shares no path between two documents", () => {
          const maps = new SharedLabelMaps();
          const first = maps.share(documentWith([{ path: ["a"], label: {} }]));
          const second = maps.share(documentWith([{ path: ["a"], label: {} }]));

          expect(entriesOf(second)[0].path).not.toBe(entriesOf(first)[0].path);
        });

        it("returns a deep-frozen document that holds and encodes what the one given does", () => {
          const maps = new SharedLabelMaps();
          maps.share(documentWith([{ path: ["z"], label: labelFor("alice") }]));
          const document = documentWith([
            {
              path: ["a"],
              origin: "derived",
              observes: "value",
              label: labelFor("alice"),
            },
            { path: ["a"], observes: "shape", label: {} },
            { path: ["b"], label: { $ref: "cid:fid1:one" } },
          ]);

          const shared = maps.share(document);

          expect(shared).not.toBe(document);
          expect(shared).toEqual(document);
          expect(encodeMemoryBoundary(shared)).toBe(
            encodeMemoryBoundary(document),
          );
          expect(entriesOf(shared).map((entry) => Object.keys(entry)))
            .toEqual(entriesOf(document).map((entry) => Object.keys(entry)));
          expect(isDeepFrozen(shared)).toBe(true);
        });

        it("returns the document given when its entries already share everything", () => {
          const maps = new SharedLabelMaps();
          const shared = maps.share(
            documentWith([
              { path: ["a"], label: labelFor("alice") },
              { path: ["a"], observes: "shape", label: labelFor("alice") },
            ]),
          );

          expect(maps.share(shared)).toBe(shared);
        });

        it("returns the document given when it stores no label map", () => {
          const maps = new SharedLabelMaps();
          const plain = deepFreeze({ value: { title: "t" } }) as EntityDocument;
          const odd = deepFreeze({
            value: 1,
            cfc: { version: 2, labelMap: { entries: "none" } },
          }) as EntityDocument;

          expect(maps.share(plain)).toBe(plain);
          expect(maps.share(odd)).toBe(odd);
        });

        it("returns the document given when it is not deep-frozen", () => {
          const maps = new SharedLabelMaps();
          const thawed = {
            value: 1,
            cfc: {
              version: 2,
              schemaHash: "h",
              labelMap: {
                version: 1,
                entries: [
                  { path: ["a"], label: {} },
                  { path: ["a"], label: {} },
                ],
              },
            },
          } as EntityDocument;

          expect(maps.share(thawed)).toBe(thawed);
        });

        it("returns the document given, with its value still unfrozen, when only its label map is deep-frozen", () => {
          const maps = new SharedLabelMaps();
          const value = { title: "t", tags: ["x"] };
          const document = {
            value,
            cfc: deepFreeze({
              version: 2,
              schemaHash: "h",
              labelMap: {
                version: 1,
                entries: [
                  { path: ["a"], label: labelFor("alice") },
                  { path: ["a"], label: labelFor("alice") },
                ],
              },
            }),
          } as EntityDocument;

          expect(maps.share(document)).toBe(document);
          expect(Object.isFrozen(value)).toBe(false);
          expect(Object.isFrozen(value.tags)).toBe(false);
        });

        it("keeps an entry as stored where its label is no record or its path no list of strings", () => {
          const maps = new SharedLabelMaps();
          const entries = [
            { path: ["a"], label: 3 },
            { path: 4, label: {} },
            { path: ["a", 5], label: {} },
            { label: {} },
            { path: ["a"] },
            "entry",
            { path: ["a"], label: {} },
          ];
          const document = documentWith(entries);

          const shared = maps.share(document);

          expect(shared).toEqual(document);
          expect(entriesOf(shared).map((entry) => Object.keys(entry)))
            .toEqual(entries.map((entry) => Object.keys(entry)));
          // The last entry shares its path with the first, whose label is
          // kept, and its label with the three records before it.
          expect(entriesOf(shared)[6].path).toBe(entriesOf(shared)[0].path);
          expect(entriesOf(shared)[6].label).toBe(entriesOf(shared)[1].label);
          expect(entriesOf(shared)[0].label).toBe(3);
          expect(entriesOf(shared)[1].path).toBe(4);
        });
      });
    });
  });

  describe("the engine's document cache", () => {
    /** Runs `fn` over an engine on a temporary store. */
    const withEngine = async (fn: (engine: Engine) => void): Promise<void> => {
      const path = await Deno.makeTempFile({ suffix: ".sqlite" });
      const engine = await open({ url: toFileUrl(path) });
      try {
        fn(engine);
      } finally {
        close(engine);
        await Deno.remove(path);
      }
    };

    const schema = { type: "object" } as const;
    const schemaHash = internSchemaAsTaggedHashString(schema);

    /** The envelope stored with a document whose label map holds `entries`. */
    const envelope = (entries: unknown[]) => ({
      version: 2,
      schemaHash,
      labelMap: { version: 1, entries },
    });

    /** Commits `operations` as one commit of session `s:a`. */
    const commit = (engine: Engine, localSeq: number, operations: unknown[]) =>
      applyCommit(engine, {
        sessionId: "s:a",
        commit: {
          localSeq,
          reads: { confirmed: [], pending: [] },
          operations,
        },
      } as never);

    /** A `set` of document `id` holding `title` under `entries`. */
    const setDocument = (id: string, title: string, entries: unknown[]) => ({
      op: "set",
      id,
      value: { value: { title }, cfc: envelope(entries) },
    });

    const label = { confidentiality: [["did:key:alice"]] };

    it("serves two documents holding an equal label with one object for it", async () => {
      await withEngine((engine) => {
        commit(engine, 1, [
          { op: "set", id: `cid:${schemaHash}`, value: { value: schema } },
          setDocument("of:first", "one", [
            { path: ["title"], observes: "value", label },
            { path: ["title"], observes: "shape", label },
          ]),
        ]);
        commit(engine, 2, [
          setDocument("of:second", "two", [{ path: [], label }]),
        ]);
        // Decoded again from the stored rows, as a read after a restart is.
        evictDocumentCacheEntries(engine, Number.MAX_SAFE_INTEGER);

        const first = read(engine, { id: "of:first" } as never);
        const second = read(engine, { id: "of:second" } as never);

        expect(entriesOf(first)[1].label).toBe(entriesOf(first)[0].label);
        expect(entriesOf(second)[0].label).toBe(entriesOf(first)[0].label);
        expect(entriesOf(first)[1].path).toBe(entriesOf(first)[0].path);
        expect(first).toEqual({
          value: { title: "one" },
          cfc: envelope([
            { path: ["title"], observes: "value", label },
            { path: ["title"], observes: "shape", label },
          ]),
        });
      });
    });

    it("serves a document whose label map a patch replaced with the labels it shared before", async () => {
      await withEngine((engine) => {
        commit(engine, 1, [
          { op: "set", id: `cid:${schemaHash}`, value: { value: schema } },
          setDocument("of:first", "one", [{ path: ["title"], label }]),
        ]);
        const before = read(engine, { id: "of:first" } as never);
        commit(engine, 2, [{
          op: "patch",
          id: "of:first",
          patches: [{
            op: "replace",
            path: "/cfc",
            value: envelope([
              { path: ["title"], label },
              { path: ["body"], label },
            ]),
          }],
        }]);

        const after = read(engine, { id: "of:first" } as never);

        expect(entriesOf(after).map((entry) => entry.path)).toEqual([
          ["title"],
          ["body"],
        ]);
        expect(entriesOf(after)[0].label).toBe(entriesOf(before)[0].label);
        expect(entriesOf(after)[1].label).toBe(entriesOf(before)[0].label);
      });
    });

    it("serves the document it cached when a patch leaves its label map alone", async () => {
      await withEngine((engine) => {
        commit(engine, 1, [
          { op: "set", id: `cid:${schemaHash}`, value: { value: schema } },
          setDocument("of:first", "one", [{ path: ["title"], label }]),
        ]);
        const before = read(engine, { id: "of:first" } as never);
        commit(engine, 2, [{
          op: "patch",
          id: "of:first",
          patches: [{ op: "replace", path: "/value/title", value: "two" }],
        }]);

        const after = read(engine, { id: "of:first" } as never);

        expect(after?.value).toEqual({ title: "two" });
        expect(after?.cfc).toBe(before?.cfc);
      });
    });
  });
});
