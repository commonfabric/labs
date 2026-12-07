import { expect } from "@std/expect";
import { toFileUrl } from "@std/path";

import type { EntityDocument } from "@commonfabric/memory/v2";
import { applyCommit, close, open } from "@commonfabric/memory/v2/engine";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

import { openSpace, type SpaceDb } from "../db.ts";
import { candidatesMatching } from "../reconstruct.ts";

/** Text long enough that the engine stores a document holding it by value id. */
const PADDING = "padding that makes this document too long to store in its row";

/** The documents of the store `writeStore()` writes, by id. */
const DOCUMENTS: Record<string, EntityDocument> = {
  "of:by-value-id": {
    value: { setName: 1, setAvatar: 2, padding: PADDING },
  },
  "of:as-text": { value: { setName: 1, setAvatar: 2 } },
  "of:one-of-two": { value: { setName: 1, padding: PADDING } },
  "of:neither": { value: { title: "unrelated", padding: PADDING } },
};

/** Writes a store holding {@link DOCUMENTS}, one commit each, and returns its path. */
async function writeStore(dir: string): Promise<string> {
  const path = `${dir}/space.sqlite`;
  const engine = await open({ url: toFileUrl(path) });
  try {
    Object.entries(DOCUMENTS).forEach(([id, value], index) => {
      applyCommit(engine, {
        sessionId: "session:candidates",
        commit: {
          localSeq: index + 1,
          reads: { confirmed: [], pending: [] },
          operations: [{ op: "set", id, value }],
        },
      });
    });
  } finally {
    close(engine);
  }
  return path;
}

describe("candidatesMatching()", () => {
  let dir: string;
  let space: SpaceDb;

  /** The ids matching every pattern of `like`, in order. */
  const matching = (...like: string[]): string[] =>
    candidatesMatching(space, { branch: "", scope: "space", like }).sort();

  beforeEach(async () => {
    dir = await Deno.makeTempDir({ prefix: "candidates-matching-" });
    space = openSpace(await writeStore(dir));
  });

  afterEach(async () => {
    space.close();
    await Deno.remove(dir, { recursive: true });
  });

  it("returns the ids of the documents whose text matches the pattern, in either form", () => {
    // The store holds one of the two matching documents by value id and the
    // other as text.
    expect(
      space.all(
        `SELECT id, typeof(data) AS kind FROM revision
         WHERE id IN ('of:as-text', 'of:by-value-id') ORDER BY id`,
      ),
    ).toEqual([
      { id: "of:as-text", kind: "text" },
      { id: "of:by-value-id", kind: "integer" },
    ]);

    expect(matching("%setAvatar%")).toEqual(["of:as-text", "of:by-value-id"]);
  });

  it("returns only the ids whose text matches every pattern", () => {
    expect(matching("%setName%", "%setAvatar%")).toEqual([
      "of:as-text",
      "of:by-value-id",
    ]);
  });

  it("returns the ids whose text matches the pattern in another letter case", () => {
    expect(matching("%SETAVATAR%")).toEqual(["of:as-text", "of:by-value-id"]);
  });

  it("returns the ids whose text holds any one character where the pattern holds `_`", () => {
    expect(matching("%set_vatar%")).toEqual(["of:as-text", "of:by-value-id"]);
  });

  it("returns no id for a pattern no document's text matches", () => {
    expect(matching("%setNothing%")).toEqual([]);
  });

  it("returns no id for a pattern without `%` that matches only part of a text", () => {
    expect(matching("setAvatar")).toEqual([]);
  });
});
