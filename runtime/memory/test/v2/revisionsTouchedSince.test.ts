import { expect } from "@std/expect";
import { toFileUrl } from "@std/path";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";
import type { Operation, PatchOp } from "../../v2.ts";
import {
  applyCommit,
  close,
  type Engine,
  open,
  revisionsTouchedSince,
} from "../../v2/engine.ts";

const SPACE = "did:key:z6Mk-revisions-touched-since-test-space";
const LIMIT = { revisions: 64, bytes: 256 * 1024 };

describe("revisionsTouchedSince()", () => {
  let engine: Engine;
  let path: string;
  let localSeq: number;

  beforeEach(async () => {
    path = await Deno.makeTempFile({ suffix: ".sqlite" });
    engine = await open({ url: toFileUrl(path) });
    localSeq = 0;
  });

  afterEach(async () => {
    close(engine);
    await Deno.remove(path);
  });

  /** Commits `operations`, and returns the commit's seq. */
  const commit = (...operations: Operation[]): number => {
    localSeq += 1;
    return applyCommit(engine, {
      sessionId: "session-one",
      principal: "did:key:alice",
      space: SPACE,
      commit: {
        localSeq,
        reads: { confirmed: [], pending: [] },
        operations,
      },
    }).seq;
  };

  /** Commits `patches` to `of:doc`, and returns the commit's seq. */
  const patch = (...patches: PatchOp[]): number =>
    commit({ op: "patch", id: "of:doc", patches });

  /** What the revisions of `of:doc` above `afterSeq` wrote. */
  const touched = (afterSeq: number, throughSeq?: number) =>
    revisionsTouchedSince(engine, {
      id: "of:doc",
      scopeKey: "space",
      afterSeq,
      ...(throughSeq !== undefined && { throughSeq }),
      limit: LIMIT,
    });

  /** What `touched` returns where it touched not every path. */
  const paths = (afterSeq: number) => {
    const found = touched(afterSeq);
    if (found === undefined || found.whole) {
      throw new Error("Expected revisions that touched not every path");
    }
    return found;
  };

  it("returns `undefined` where no revision is above the seq", () => {
    const created = commit({
      op: "set",
      id: "of:doc",
      value: { value: { a: 1 } },
    });

    expect(touched(created)).toBeUndefined();
  });

  it("returns the newest revision that touched a path a deep read overlaps, and none for a sibling", () => {
    const created = commit({
      op: "set",
      id: "of:doc",
      value: { value: { a: 1, b: 2 } },
    });
    const first = patch({ op: "replace", path: "/value/a", value: 3 });
    const second = patch({ op: "replace", path: "/value/a", value: 4 });

    const found = paths(created);

    expect(found.newestMatching(["value"], false)).toBe(second);
    expect(found.newestMatching(["value", "a", "deeper"], false)).toBe(second);
    expect(found.newestMatching(["value", "b"], false)).toBeUndefined();
    expect(found.roots).toEqual(new Map([["value", second]]));
    const through = touched(created, first);
    expect(
      through?.whole === false && through.newestMatching(["value"], false),
    ).toBe(first);
  });

  it("matches a shallow read at a path whose key an operation adds, and not at one whose value it replaces beneath", () => {
    const created = commit({
      op: "set",
      id: "of:doc",
      value: { value: { a: 1 } },
    });
    const added = patch({ op: "add", path: "/value/b", value: 2 });
    const replaced = patch({ op: "replace", path: "/value/a", value: 3 });

    const found = paths(created);

    expect(found.newestMatching(["value"], true)).toBe(added);
    expect(paths(added).newestMatching(["value"], true)).toBeUndefined();
    expect(paths(added).newestMatching(["value"], false)).toBe(replaced);
  });

  it("names the document's root as the empty root field for a patch at the root", () => {
    const created = commit({
      op: "set",
      id: "of:doc",
      value: { value: 1 },
    });
    const replaced = patch({ op: "replace", path: "", value: { value: 2 } });

    expect(paths(created).roots).toEqual(new Map([["", replaced]]));
  });

  it("returns that every path was touched by a `set`, a `delete`, and the first revision of an instance", () => {
    const created = patch({ op: "add", path: "/value", value: 1 });
    const set = commit({ op: "set", id: "of:doc", value: { value: 2 } });
    patch({ op: "replace", path: "/value", value: 3 });
    const deleted = commit({ op: "delete", id: "of:doc" });
    const recreated = patch({ op: "add", path: "/value", value: 4 });

    expect(touched(0)).toEqual({ whole: true, seq: deleted, reason: "delete" });
    expect(touched(0, set)).toEqual({ whole: true, seq: set, reason: "set" });
    expect(touched(0, created)).toEqual({
      whole: true,
      seq: created,
      reason: "first",
    });
    expect(touched(deleted)).toEqual({
      whole: true,
      seq: recreated,
      reason: "first",
    });
  });

  it("returns that every path was touched past the bound on revisions or on bytes of patch data", () => {
    const created = commit({ op: "set", id: "of:doc", value: { value: 0 } });
    let newest = created;
    for (let at = 1; at <= 3; at += 1) {
      newest = patch({ op: "replace", path: "/value", value: at });
    }

    expect(
      revisionsTouchedSince(engine, {
        id: "of:doc",
        scopeKey: "space",
        afterSeq: created,
        limit: { revisions: 2, bytes: LIMIT.bytes },
      }),
    ).toEqual({ whole: true, seq: newest, reason: "revisions" });
    expect(
      revisionsTouchedSince(engine, {
        id: "of:doc",
        scopeKey: "space",
        afterSeq: created,
        limit: { revisions: LIMIT.revisions, bytes: 8 },
      }),
    ).toEqual({ whole: true, seq: newest, reason: "revisions" });
  });

  it("reads a patch the store holds as a value object, and counts its whole size against the bound on bytes", () => {
    const created = commit({
      op: "set",
      id: "of:doc",
      value: { value: { a: "" } },
    });
    const replaced = patch({
      op: "replace",
      path: "/value/a",
      value: "x".repeat(512),
    });
    expect(
      engine.database.prepare(
        `SELECT typeof(data) AS stored FROM revision WHERE seq = ?`,
      ).all<{ stored: string }>(replaced),
    ).toEqual([{ stored: "integer" }]);

    expect(paths(created).newestMatching(["value", "a"], false)).toBe(
      replaced,
    );
    expect(
      revisionsTouchedSince(engine, {
        id: "of:doc",
        scopeKey: "space",
        afterSeq: created,
        limit: { revisions: LIMIT.revisions, bytes: 256 },
      }),
    ).toEqual({ whole: true, seq: replaced, reason: "revisions" });
  });

  it("returns that every path was touched by a revision that names a value object the store does not hold", () => {
    const created = commit({ op: "set", id: "of:doc", value: { value: 0 } });
    const dangling = patch({ op: "replace", path: "/value", value: 1 });
    engine.prepare(`UPDATE revision SET data = 4000000000 WHERE seq = :seq`)
      .run({ seq: dangling });

    expect(touched(created)).toEqual({
      whole: true,
      seq: dangling,
      reason: "unreadable",
    });
  });

  it("returns that every path was touched by a revision whose operations it cannot read, or of a kind it does not read", () => {
    const created = commit({ op: "set", id: "of:doc", value: { value: 0 } });
    const undecodable = patch({ op: "replace", path: "/value", value: 1 });
    const unknown = patch({ op: "replace", path: "/value", value: 2 });
    engine.prepare(`UPDATE revision SET data = 'not a patch' WHERE seq = :seq`)
      .run({ seq: undecodable });
    engine.prepare(`UPDATE revision SET op = 'unknown' WHERE seq = :seq`)
      .run({ seq: unknown });

    expect([touched(created, undecodable), touched(undecodable)]).toEqual([
      { whole: true, seq: undecodable, reason: "unreadable" },
      { whole: true, seq: unknown, reason: "unreadable" },
    ]);
  });
});
