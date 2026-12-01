import { expect } from "@std/expect";
import { fromFileUrl } from "@std/path";
import { Identity } from "@commonfabric/identity";
import { Runtime } from "@commonfabric/runner";
import { resolveLocalProgram } from "@commonfabric/runner/local-program.deno";
import { EmulatedStorageManager } from "@commonfabric/runner/storage/cache.deno";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

import type { MirrorData } from "./mirror.ts";
import { copySource, refreshMirror } from "./sync.ts";
import {
  type BoardServer,
  boardServer,
  memberReference,
} from "./board-fixture.ts";

const PATTERNS_ROOT = fromFileUrl(
  new URL("../../..", import.meta.url),
);
const BOARD_MAIN = fromFileUrl(
  new URL("../main.tsx", import.meta.url),
);

describe("the Topics pattern's storage, read through the copy", () => {
  let board: BoardServer;
  let storage: EmulatedStorageManager;
  let runtime: Runtime;

  beforeEach(async () => {
    board = await boardServer();
    storage = EmulatedStorageManager.connectTo(board.server, {
      // The server keeps a collection's database in a file named for the
      // space, so each run reads a space of its own.
      as: await Identity.generate(),
    });
    runtime = new Runtime({
      apiUrl: new URL("https://example.com"),
      storageManager: storage,
    });
  });

  afterEach(async () => {
    await runtime.dispose();
    await storage.close();
    await board.close();
  });

  /**
   * Runs this checkout's board pattern on the server, and returns the board
   * with what ends its run.
   */
  async function runBoard() {
    const space = storage.as.did();
    const program = await resolveLocalProgram(
      (resolver) => runtime.harness.resolve(resolver),
      { main: BOARD_MAIN, root: PATTERNS_ROOT },
    );
    const compiled = await runtime.patternManager.compilePattern(program, {
      space,
    });
    const tx = runtime.edit();
    const root = runtime.run(
      tx,
      compiled,
      {},
      runtime.getCell(space, "topics-tool-board", undefined, tx),
    );
    runtime.prepareTxForCommit(tx);
    expect((await tx.commit().settled).error).toBeUndefined();
    const cancel = root.sink(() => {});
    await runtime.idle();
    return { space, root, cancel };
  }

  /** Files a Topic titled `title` on the board `root`, and lets it settle. */
  async function file(
    root: Awaited<ReturnType<typeof runBoard>>["root"],
    title: string,
  ) {
    root.key("addTopic").send({
      title,
      body: "Fails when the oil is cold.",
      agentName: "Sol",
    });
    await runtime.idle();
    await storage.synced();
  }

  it("returns the Topics, comments, and links the board's own verbs wrote", async () => {
    // The fixture the other tests read is written by hand; this one is
    // written by the Topics pattern in this checkout, so a change to where
    // the pattern stores a Topic fails here.

    const { space, root, cancel } = await runBoard();
    await file(root, "Fryer test");
    const topic = root.key("topics").key(0).key("topic");
    topic.key("addComment").send({ body: "Reproduced.", agentName: "Bo" });
    topic.key("addLink").send({
      url: "https://example.com/pull/1",
      kind: "pr",
      label: "Fix",
      agentName: "Bo",
    });
    await runtime.idle();
    await storage.synced();
    cancel();

    const data: MirrorData = { pieces: {}, docs: {} };
    const source = await board.open(space);
    try {
      const { topics } = await refreshMirror(
        data,
        root.getAsNormalizedFullLink().id,
        source,
      );

      expect(topics.map((t) => ({
        number: t.number,
        title: t.title,
        body: t.body,
        createdBy: t.createdBy,
        comments: t.comments.map((c) => [c.author, c.body, c.removed]),
        links: t.links.map((l) => [l.kind, l.url, l.label, l.addedBy]),
      }))).toEqual([{
        number: "1",
        title: "Fryer test",
        body: "Fails when the oil is cold.",
        createdBy: "Sol (agent)",
        comments: [["Bo (agent)", "Reproduced.", false]],
        links: [["pr", "https://example.com/pull/1", "Fix", "Bo (agent)"]],
      }]);
      expect(topics[0].lastActivityAt).toBeGreaterThan(0);
    } finally {
      await source.close();
    }
  });

  it("reads the board's Topics from its collection, each addressed by its piece, and again from the copy alone", async () => {
    const { space, root, cancel } = await runBoard();
    await file(root, "Fryer test");
    const boardPiece = root.getAsNormalizedFullLink().id;
    const data: MirrorData = { pieces: {}, docs: {} };
    const source = await board.open(space);
    try {
      const first = await refreshMirror(data, boardPiece, source);
      await file(root, "Glaze ratios");
      cancel();
      const second = await refreshMirror(data, boardPiece, source);
      const offline = await refreshMirror(
        structuredClone(data),
        boardPiece,
        copySource(space),
      );
      const piece = root.key("topics").key(1).key("topic").resolveAsCell()
        .getAsNormalizedFullLink().id;

      expect(first.topics.map((t) => [t.number, t.title])).toEqual([
        ["1", "Fryer test"],
      ]);
      expect(second.topics.map((t) => [t.number, t.title])).toEqual([
        ["1", "Fryer test"],
        ["2", "Glaze ratios"],
      ]);
      expect(second.topics[1].address).toBe(piece);
      expect(second.topics[1].piece).toBe(piece);
      expect(Object.values(data.collection?.members ?? {})).toEqual([
        "1",
        "2",
      ]);
      expect(offline.topics).toEqual(second.topics);
    } finally {
      await source.close();
    }
  });

  it("stores a member's reference as the fixture's collection writes one", async () => {
    // The fixture's collection rows are written by hand, and a row is looked
    // up by its reference as a string, so the fixture's reference has to be
    // the runtime's to the byte.
    const { space, root, cancel } = await runBoard();
    await file(root, "Fryer test");
    cancel();
    const data: MirrorData = { pieces: {}, docs: {} };
    const source = await board.open(space);
    const { session } = await board.mount(space);
    try {
      await refreshMirror(data, root.getAsNormalizedFullLink().id, source);
      const piece = root.key("topics").key(0).key("topic").resolveAsCell()
        .getAsNormalizedFullLink().id;
      const db = data.collection?.db;
      if (db === undefined) throw new Error("The copy holds no collection.");
      const { rows } = await session.sqliteQuery(
        { id: db, tables: { topics: {} } },
        "SELECT member_cf_link FROM topics",
      );

      expect(rows).toEqual([{ member_cf_link: memberReference(piece, space) }]);
    } finally {
      await source.close();
    }
  });
});
