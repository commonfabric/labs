import { expect } from "@std/expect";
import { describe, it } from "@commonfabric/test-support/test";
import type { SourceDoc } from "../src/compilation-cache/cell-cache.ts";
import {
  type MutableStampedEdges,
  recordEdge,
  type StampedEdges,
} from "../src/module-delegations.ts";
import type { PieceSourceRevision } from "../src/runner.ts";
import {
  pieceSourceTransitions,
  replaySuccession,
  type SuccessionClosureLoader,
} from "../src/succession-replay.ts";

/** A source document naming `filename`, listing `delegated` if given. */
const doc = (filename: string, delegated?: string[]): SourceDoc =>
  ({
    kind: "source",
    filename,
    ...(delegated === undefined
      ? {}
      : { delegatedModuleIdentities: delegated }),
  }) as unknown as SourceDoc;

/** A loader over `closures`, by entry identity, counting its loads. */
const loader = (
  closures: Record<string, Record<string, SourceDoc>>,
): SuccessionClosureLoader & { loads: string[] } => {
  const loads: string[] = [];
  const load = (identity: string) => {
    loads.push(identity);
    const closure = closures[identity];
    return Promise.resolve(
      closure === undefined ? undefined : new Map(Object.entries(closure)),
    );
  };
  return Object.assign(load, { loads });
};

/** Stamped edges from `[successor, predecessor, stamp]` triples. */
const stamped = (
  triples: readonly (readonly [string, string, number])[],
): MutableStampedEdges => {
  const edges: MutableStampedEdges = new Map();
  for (const [identity, predecessor, stamp] of triples) {
    recordEdge(edges, identity, predecessor, stamp);
  }
  return edges;
};

/** `edges` as sorted `successor<-predecessor@stamps` strings. */
const listed = (edges: StampedEdges): string[] =>
  [...edges].flatMap(([identity, predecessors]) =>
    [...predecessors].map(([predecessor, { at, terminal }]) =>
      `${identity}<-${predecessor}@${at.join(",")}` +
      (terminal.length === 0 ? "" : `;${terminal.join(",")}`)
    )
  ).sort();

/** A history revision of `identity` made by `operation`. */
const revision = (
  identity: string,
  operation: PieceSourceRevision["operation"],
): PieceSourceRevision =>
  ({
    revisionId: `${identity}-${operation}`,
    timestamp: 0,
    pattern: { identity, symbol: "default" },
    operation,
  }) as unknown as PieceSourceRevision;

describe("succession-replay", () => {
  describe("pieceSourceTransitions()", () => {
    it("returns each revision's transition at one past the history's length before it", () => {
      expect(pieceSourceTransitions([
        revision("p0", "create"),
        revision("p1", "origin-update"),
        revision("p2", "edit"),
      ])).toEqual([
        { previous: "p0", next: "p1", position: 2 },
        { previous: "p1", next: "p2", position: 3 },
      ]);
    });

    it("returns a transition that appended a baseline from the baseline, one position lower", () => {
      // The transition into p3 read the two revisions before the baseline.
      expect(pieceSourceTransitions([
        revision("p0", "create"),
        revision("p1", "edit"),
        revision("p2", "baseline"),
        revision("p3", "origin-update"),
      ])).toEqual([
        { previous: "p0", next: "p1", position: 2 },
        { previous: "p2", next: "p3", position: 3 },
      ]);
    });

    it("returns no transition for a revision that keeps the pattern", () => {
      expect(pieceSourceTransitions([
        revision("p0", "create"),
        revision("p0", "detach"),
        revision("p1", "edit"),
      ])).toEqual([{ previous: "p0", next: "p1", position: 3 }]);
    });

    it("returns nothing for an empty history or one revision", () => {
      expect(pieceSourceTransitions([])).toEqual([]);
      expect(pieceSourceTransitions([revision("p0", "create")])).toEqual([]);
    });
  });

  describe("replaySuccession()", () => {
    // Two versions of one pattern: `e0` with writer `w0`, then `e1` with
    // writer `w1`, each module under the same file name.
    const closures = (e1Delegated?: string[]) => ({
      e0: { e0: doc("/app/main.tsx"), w0: doc("/app/writer.ts") },
      e1: {
        e1: doc("/app/main.tsx", e1Delegated),
        w1: doc("/app/writer.ts"),
      },
    });
    const transition = { previous: "e0", next: "e1", position: 2 };

    it("adds each module's edge to the one it succeeds, at the transition's position, where the next entry's document lists the previous entry", async () => {
      const { edges: replayed } = await replaySuccession(
        new Map(),
        [transition],
        loader(closures(["e0"])),
      );

      expect(listed(replayed)).toEqual(["e1<-e0@2", "w1<-w0@2"]);
    });

    it("adds nothing for a transition whose next entry's document does not list the previous entry, before the span the record's stamps cover", async () => {
      const { edges: replayed } = await replaySuccession(
        new Map(),
        [transition],
        loader(closures()),
      );

      expect(listed(replayed)).toEqual([]);
    });

    it("adds the edges of a transition within the record's span only where the record holds the entry edge at its position", async () => {
      // The record's earliest stamp is 2. The transition at 2 recorded its
      // entry edge and left the writer's out; the one at 3, though `e2`'s
      // document lists `e1`, recorded nothing, as a transition that is no
      // source update records nothing.
      const recorded = stamped([["e1", "e0", 2]]);
      const load = loader({
        ...closures(["e0"]),
        e2: {
          e2: doc("/app/main.tsx", ["e1"]),
          w2: doc("/app/writer.ts"),
        },
      });

      const { edges: replayed } = await replaySuccession(
        recorded,
        [transition, { previous: "e1", next: "e2", position: 3 }],
        load,
      );

      expect(listed(replayed)).toEqual(["e1<-e0@2", "w1<-w0@2"]);
      // Within the span, a transition without its entry edge is not loaded.
      expect(load.loads).toEqual(["e0", "e1"]);
    });

    it("adds nothing for a transition either of whose closures does not load, and reports the replay incomplete", async () => {
      const replayed = await replaySuccession(
        new Map(),
        [transition],
        loader({ e1: closures(["e0"]).e1 }),
      );

      expect(listed(replayed.edges)).toEqual([]);
      expect(replayed.complete).toBe(false);
    });

    it("adds nothing for any transition when one of them does not load, so that a later complete replay adds what one complete pass would", async () => {
      // Two transitions before any stamp the record holds, the later one's
      // closure missing at first. Keeping the earlier one's edges would put
      // a stamp at 2, and the next pass would then want the record's own
      // edge at 3, which no transition before the record left.
      const all = {
        ...closures(["e0"]),
        e2: {
          e2: doc("/app/main.tsx", ["e1"]),
          w2: doc("/app/writer.ts"),
        },
      };
      const transitions = [transition, {
        previous: "e1",
        next: "e2",
        position: 3,
      }];
      const onePass = await replaySuccession(
        new Map(),
        transitions,
        loader(all),
      );

      const partial = await replaySuccession(
        new Map(),
        transitions,
        loader(closures(["e0"])),
      );
      const retried = await replaySuccession(
        partial.edges,
        transitions,
        loader(all),
      );

      expect(partial.complete).toBe(false);
      expect(listed(partial.edges)).toEqual([]);
      expect(retried.complete).toBe(true);
      expect(listed(retried.edges)).toEqual(listed(onePass.edges));
      expect(listed(onePass.edges)).toEqual([
        "e1<-e0@2",
        "e2<-e1@3",
        "w1<-w0@2",
        "w2<-w1@3",
      ]);
    });

    it("reports the replay complete where every transition the record does not rule out loaded, though one it rules out would not", async () => {
      // `e2`'s closure is missing, and the transition into it recorded no
      // entry edge within the record's span, so it is never loaded.

      const replayed = await replaySuccession(
        stamped([["e1", "e0", 2]]),
        [transition, { previous: "e1", next: "e2", position: 3 }],
        loader(closures(["e0"])),
      );

      expect(listed(replayed.edges)).toEqual(["e1<-e0@2", "w1<-w0@2"]);
      expect(replayed.complete).toBe(true);
    });

    it("matches a module across a move the table of moved pattern keys records", async () => {
      const { edges: replayed } = await replaySuccession(
        new Map(),
        [transition],
        loader({
          e0: {
            e0: doc("/api/patterns/system/home.tsx"),
            c0: doc("/api/patterns/system/shared-space-catalog.ts"),
          },
          e1: {
            e1: doc("/api/patterns/system/home/home.tsx", ["e0"]),
            c1: doc(
              "/api/patterns/system/shared-space/shared-space-catalog.ts",
            ),
          },
        }),
      );

      expect(listed(replayed)).toEqual(["c1<-c0@2", "e1<-e0@2"]);
    });

    it("returns a copy holding every recorded edge, and leaves the record as it was", async () => {
      const recorded = stamped([["x1", "x0", 1], ["e1", "e0", 2]]);
      const before = listed(recorded);

      const { edges: replayed } = await replaySuccession(
        recorded,
        [transition],
        loader(closures()),
      );

      expect(listed(replayed)).toEqual([...before, "w1<-w0@2"].sort());
      expect(listed(recorded)).toEqual(before);
    });
  });
});
