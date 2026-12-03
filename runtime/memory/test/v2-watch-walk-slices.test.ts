import { expect } from "@std/expect";
import { toFileUrl } from "@std/path";

import type { FabricValue } from "@commonfabric/data-model";

import type { URI } from "../interface.ts";
import {
  encodeMemoryBoundary,
  getMemoryProtocolFlags,
  type HelloOkMessage,
  MEMORY_PROTOCOL,
  resetServerExecutionConfig,
  type ResponseMessage,
  type ServerMessage,
  type SessionOpenResult,
  setServerExecutionConfig,
  type ViewInterest,
  type WatchSetResult,
  type WatchSpec,
} from "../v2.ts";
import {
  applyCommit,
  close,
  type Engine,
  open,
  serverSeq,
} from "../v2/engine.ts";
import {
  createQueryEvaluationCache,
  toDirtyKey,
  type TrackedGraphState,
  trackGraph,
  trackGraphInSlices,
} from "../v2/query.ts";
import { Server } from "../v2/server.ts";
import { resolveSpaceStoreUrl } from "../v2/storage-path.ts";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

const SPACE = "did:key:z6Mk-watch-walk-slices";
const OTHER_SPACE = "did:key:z6Mk-watch-walk-slices-other";
const PRINCIPAL = "did:key:z6Mk-watch-walk-slices-reader";
const BOARD = "of:board" as URI;
const CARD_COUNT = 30;

const cardId = (index: number) => `of:card-${index}` as URI;

/** A link to the root of document `id` of `SPACE`. */
const link = (id: URI): FabricValue => ({
  "/": { "link@1": { id, path: [], space: SPACE } },
});

/** A board is a list of cards, each of which may name a further card. */
const boardSchema = {
  $defs: {
    card: {
      type: "object",
      properties: {
        title: { type: "string" },
        blockedBy: { $ref: "#/$defs/card" },
      },
    },
  },
  type: "object",
  properties: {
    cards: { type: "array", items: { $ref: "#/$defs/card" } },
  },
} as const;

const boardQuery = {
  roots: [{ id: BOARD, selector: { path: [], schema: boardSchema } }],
};

/**
 * The board and its `CARD_COUNT` cards, each blocked by the next and the
 * last by one that is absent.
 */
const boardDocuments = (): Record<string, FabricValue> => {
  const documents: Record<string, FabricValue> = {};
  const cards: FabricValue[] = [];
  for (let i = 0; i < CARD_COUNT; i++) {
    cards.push(link(cardId(i)));
    documents[cardId(i)] = {
      title: `Card ${i}`,
      blockedBy: link(cardId(i + 1)),
    };
  }
  documents[BOARD] = { cards };
  return documents;
};

/** The set operations that write `documents`. */
const setsOf = (documents: Record<string, FabricValue>) =>
  Object.entries(documents).map(([id, value]) => ({
    op: "set" as const,
    id: id as URI,
    value: { value },
  }));

/** What a graph holds, in a form two graphs compare by. */
const heldBy = (state: TrackedGraphState) => {
  const sets = (map: Map<string, Set<string>>) =>
    [...map].map(([key, values]) => [key, [...values].toSorted()] as const)
      .toSorted(([a], [b]) => a.localeCompare(b));
  const selectors = (
    tracker: TrackedGraphState["tracker"],
  ) =>
    [...tracker].map(([key, values]) => [key, [...values]] as const)
      .toSorted(([a], [b]) => a.localeCompare(b));
  return {
    branch: state.branch,
    tracker: selectors(state.tracker),
    missed: selectors(state.missed),
    missedBy: sets(state.missedBy),
    missesOf: sets(state.missesOf),
    crossings: selectors(state.crossings),
    trackedBy: sets(state.trackedBy),
    coveredBy: sets(state.coveredBy),
    tracksOf: sets(state.tracksOf),
    roots: [...state.roots].toSorted(([a], [b]) => a.localeCompare(b)),
    entities: [...state.entities].toSorted(([a], [b]) => a.localeCompare(b)),
  };
};

describe("watch walk in slices", () => {
  describe("trackGraphInSlices()", () => {
    let engine: Engine;
    let localSeq: number;

    /** Commits `documents` to the engine. */
    const write = (documents: Record<string, FabricValue>): void => {
      localSeq++;
      applyCommit(engine, {
        sessionId: "session:writer",
        commit: {
          localSeq,
          reads: { confirmed: [], pending: [] },
          operations: setsOf(documents),
        },
      });
    };

    beforeEach(async () => {
      localSeq = 0;
      engine = await open({
        url: new URL("memory://watch-walk-slices-engine"),
      });
      write(boardDocuments());
    });

    afterEach(() => {
      close(engine);
    });

    it("returns the graph `trackGraph()` returns", () => {
      const whole = trackGraph(SPACE, engine, boardQuery);

      const slices = trackGraphInSlices(SPACE, engine, boardQuery, () => true);
      let pauses = 0;
      let step = slices.next();
      for (; !step.done; step = slices.next()) pauses++;

      expect(pauses).toBeGreaterThan(CARD_COUNT);
      expect(whole.state.entities.size).toBe(CARD_COUNT + 1);
      expect(whole.state.missed.size).toBe(1);
      expect(step.value.serverSeq).toBe(whole.serverSeq);
      expect(heldBy(step.value.state)).toEqual(heldBy(whole.state));
    });

    it("keeps the graph in the evaluation cache when no commit lands while it waits", () => {
      const evaluationCache = createQueryEvaluationCache();

      const slices = trackGraphInSlices(
        SPACE,
        engine,
        boardQuery,
        () => true,
        undefined,
        { evaluationCache },
      );
      while (!slices.next().done);

      expect(evaluationCache.entries.size).toBe(1);
    });

    it("returns the graph the evaluation cache holds without walking", () => {
      const evaluationCache = createQueryEvaluationCache();
      const whole = trackGraph(SPACE, engine, boardQuery, undefined, {
        evaluationCache,
      });

      const slices = trackGraphInSlices(
        SPACE,
        engine,
        boardQuery,
        () => true,
        undefined,
        { evaluationCache },
      );
      const step = slices.next();

      expect(evaluationCache.hitsPure).toBe(1);
      expect(step.done).toBe(true);
      expect(step.value && heldBy(step.value.state)).toEqual(
        heldBy(whole.state),
      );
    });

    it("reports the later sequence, and keeps the graph out of the evaluation cache, when a commit lands while it waits", () => {
      const evaluationCache = createQueryEvaluationCache();
      const before = trackGraph(SPACE, engine, boardQuery).serverSeq;

      const slices = trackGraphInSlices(
        SPACE,
        engine,
        boardQuery,
        () => true,
        undefined,
        { evaluationCache },
      );
      expect(slices.next().done).toBe(false);
      write({ [cardId(0)]: { title: "Changed" } });
      let step = slices.next();
      while (!step.done) step = slices.next();

      expect(step.value.serverSeq).toBeGreaterThan(before);
      expect(evaluationCache.entries.size).toBe(0);
    });
  });

  describe("session.watch.set", () => {
    // Each case walks the board in slices that end at every position the
    // walk hands over, and does what it is about from `whileWaiting`, which
    // the server calls each time the walk gives up the thread.

    let server: Server;
    let turns: number;
    let whileWaiting: ((turn: number) => Promise<void> | void) | undefined;
    let requests: number;
    let closed: boolean;

    const watch: WatchSpec = { id: "board", kind: "graph", query: boardQuery };

    /** A server whose stores are named for `name`, walking in slices or not. */
    const serverNamed = (name: string, slices: boolean, enforced?: URL) =>
      new Server({
        ...(enforced === undefined ? {} : { acl: { mode: "enforce" } }),
        store: enforced ?? new URL(`memory://watch-walk-slices-${name}`),
        subscriptionRefreshDelayMs: "manual",
        authorizeSessionOpen: (message) =>
          typeof message.invocation?.iss === "string"
            ? message.invocation.iss
            : undefined,
        sessionOpenAuth: { audience: "did:key:z6Mk-watch-walk-audience" },
        ...(slices
          ? {
            watchWalkYield: {
              sliceMs: 0,
              turn: async () => {
                turns++;
                await whileWaiting?.(turns);
              },
            },
          }
          : {}),
      });

    /** Opens a session on `space` over a connection of its own. */
    const openSession = async (
      onServer: Server,
      space: string,
      resume?: SessionOpenResult,
    ) => {
      const messages: ServerMessage[] = [];
      const connection = onServer.connect((message) => messages.push(message));
      await connection.receive(encodeMemoryBoundary({
        type: "hello",
        protocol: MEMORY_PROTOCOL,
        flags: getMemoryProtocolFlags(),
      }));
      const hello = messages[0] as HelloOkMessage;
      await connection.receive(encodeMemoryBoundary({
        type: "session.open",
        requestId: "open",
        space,
        session: resume === undefined ? {} : {
          sessionId: resume.sessionId,
          sessionToken: resume.sessionToken,
        },
        invocation: {
          iss: PRINCIPAL,
          aud: hello.sessionOpen!.audience,
          challenge: hello.sessionOpen!.challenge.value,
        },
      }));
      const opened = messages.find((message) =>
        message.type === "response" && message.requestId === "open"
      ) as ResponseMessage<SessionOpenResult>;
      expect(opened.error).toBeUndefined();
      return { connection, messages, opened: opened.ok!, space };
    };

    /** Writes `documents` to the session's space as one transaction. */
    const transact = (
      onServer: Server,
      session: Awaited<ReturnType<typeof openSession>>,
      documents: Record<string, FabricValue>,
    ) =>
      onServer.transact({
        type: "transact",
        requestId: `transact-${requests++}`,
        space: session.space,
        sessionId: session.opened.sessionId,
        commit: {
          localSeq: requests,
          reads: { confirmed: [], pending: [] },
          operations: setsOf(documents),
        },
      });

    /** Sets the session's watches to the board, with `views` if given. */
    const watchBoard = (
      onServer: Server,
      session: Awaited<ReturnType<typeof openSession>>,
      views?: ViewInterest[],
    ) =>
      onServer.watchSet({
        type: "session.watch.set",
        requestId: `watch-${requests++}`,
        space: session.space,
        sessionId: session.opened.sessionId,
        watches: views === undefined ? [watch] : [],
        ...(views === undefined ? {} : { views }),
      }) as Promise<ResponseMessage<WatchSetResult>>;

    /** The titles a sync delivers, by document. */
    const titlesIn = (sync: WatchSetResult["sync"] | undefined) =>
      Object.fromEntries(
        (sync?.upserts ?? []).flatMap((entry) => {
          const title = (entry.doc?.value as { title?: string } | undefined)
            ?.title;
          return title === undefined ? [] : [[entry.id, title]];
        }),
      );

    /** The graphs the server holds for the one session of `SPACE`. */
    const graphsHeld = (onServer: Server) => {
      const [session] = onServer.accessForTestingOnly.sessionsForSpace(SPACE);
      return [...session.graphs].map(([key, graph]) =>
        [key, heldBy(graph)] as const
      );
    };

    /** A server holding the board, and a session on it. */
    const seeded = async (name: string, slices: boolean) => {
      const seededServer = serverNamed(name, slices);
      const session = await openSession(seededServer, SPACE);
      const result = await transact(seededServer, session, boardDocuments());
      expect(result.error).toBeUndefined();
      return { seededServer, session };
    };

    beforeEach(() => {
      turns = 0;
      requests = 0;
      whileWaiting = undefined;
      closed = false;
    });

    afterEach(async () => {
      if (!closed) await server.close();
      resetServerExecutionConfig();
    });

    it("delivers the sync and holds the graphs that a walk in one piece does", async () => {
      const whole = await seeded("whole", false);
      const expected = await watchBoard(whole.seededServer, whole.session);
      const expectedGraphs = graphsHeld(whole.seededServer);
      await whole.seededServer.close();
      const { seededServer, session } = await seeded("sliced", true);
      server = seededServer;

      const result = await watchBoard(server, session);

      expect(turns).toBeGreaterThan(CARD_COUNT);
      expect(expected.ok?.sync.upserts).toHaveLength(CARD_COUNT + 1);
      expect(result.ok).toEqual(expected.ok);
      expect(graphsHeld(server)).toEqual(expectedGraphs);
    });

    it("delivers the sync and holds the graphs that a walk in one piece does for a session with views", async () => {
      setServerExecutionConfig(true);
      const views: ViewInterest[] = [{
        id: "screen",
        revision: 0,
        query: boardQuery,
        mode: "speculate",
        componentContractVersion: "1",
      }];
      const whole = await seeded("whole-views", false);
      const expected = await watchBoard(
        whole.seededServer,
        whole.session,
        views,
      );
      const expectedGraphs = graphsHeld(whole.seededServer);
      await whole.seededServer.close();
      const { seededServer, session } = await seeded("sliced-views", true);
      server = seededServer;

      const result = await watchBoard(server, session, views);

      expect(turns).toBeGreaterThan(CARD_COUNT);
      expect(expected.ok?.sync.upserts).toHaveLength(CARD_COUNT + 1);
      // A view's epoch is drawn at random for each session.
      const withoutEpochs = (ok: WatchSetResult | undefined) => ({
        ...ok,
        sync: { ...ok?.sync, viewEpochs: undefined },
      });
      expect(withoutEpochs(result.ok)).toEqual(withoutEpochs(expected.ok));
      expect(graphsHeld(server)).toEqual(expectedGraphs);
    });

    it("answers a request for another space while the walk waits", async () => {
      const { seededServer, session } = await seeded("other-space", true);
      server = seededServer;
      const elsewhere = await openSession(server, OTHER_SPACE);
      const answered: string[] = [];
      whileWaiting = async (turn) => {
        if (turn !== 3) return;
        const result = await transact(server, elsewhere, {
          "of:note": { title: "Elsewhere" },
        });
        expect(result.error).toBeUndefined();
        answered.push("other space");
      };

      const result = await watchBoard(server, session);
      answered.push("walk");

      expect(result.error).toBeUndefined();
      expect(answered).toEqual(["other space", "walk"]);
    });

    it("applies a transaction on the space after the walk, and delivers it after the walk's sync", async () => {
      const { seededServer, session } = await seeded("same-space", true);
      server = seededServer;
      const writer = await openSession(server, SPACE);
      const answered: string[] = [];
      let transacting: Promise<unknown> | undefined;
      whileWaiting = (turn) => {
        if (turn !== 3) return;
        // The transaction waits for the walk, so the walk cannot wait for
        // it.
        transacting = transact(server, writer, {
          [cardId(CARD_COUNT - 1)]: { title: "Changed" },
        }).then((result) => {
          expect(result.error).toBeUndefined();
          answered.push("transaction");
        });
      };

      const result = await watchBoard(server, session).then((result) => {
        answered.push("walk");
        return result;
      });
      await transacting;
      await server.flushSessions([SPACE]);

      expect(answered).toEqual(["walk", "transaction"]);
      expect(titlesIn(result.ok?.sync)[cardId(CARD_COUNT - 1)]).toBe(
        `Card ${CARD_COUNT - 1}`,
      );
      const effects = session.messages.filter((message) =>
        message.type === "session/effect"
      );
      expect(effects.map((message) => titlesIn(message.effect))).toEqual([
        { [cardId(CARD_COUNT - 1)]: "Changed" },
      ]);
    });

    it("delivers what a commit that lands while the walk waits wrote to a document already walked", async () => {
      const { seededServer, session } = await seeded("commit-lands", true);
      server = seededServer;
      const engine = await server.engineForSpace(SPACE);
      let landedAt: number | undefined;
      whileWaiting = (turn) => {
        if (turn !== CARD_COUNT) return;
        // A commit of the serving loop's, which goes to the engine without
        // taking the space's turn.
        const applied = applyCommit(engine, {
          sessionId: "session:serving",
          commit: {
            localSeq: 1,
            reads: { confirmed: [], pending: [] },
            operations: setsOf({
              [cardId(0)]: {
                title: "Changed",
                blockedBy: link("of:new" as URI),
              },
              "of:new": { title: "New" },
            }),
          },
        });
        landedAt = applied.seq;
        server.noteExecutorCommit({
          space: SPACE,
          seq: applied.seq,
          class: "derived",
          sessionId: "session:serving",
          writes: [cardId(0), "of:new"].map((id) => ({
            id,
            scopeKey: "space",
          })),
        });
      };

      const result = await watchBoard(server, session);

      expect(landedAt).toBeDefined();
      expect(result.ok?.serverSeq).toBe(landedAt);
      const titles = titlesIn(result.ok?.sync);
      expect(titles[cardId(0)]).toBe("Changed");
      expect(titles["of:new"]).toBe("New");
      expect(titles[cardId(2)]).toBe("Card 2");
      const [held] = server.accessForTestingOnly.sessionsForSpace(SPACE);
      expect(held.trackedIds.has(toDirtyKey("of:new", "space"))).toBe(true);
      expect(held.trackedIds.has(toDirtyKey(cardId(1), "space"))).toBe(true);
    });

    it("delivers what a commit whose marks come after the walk wrote at the fan-out they schedule", async () => {
      const { seededServer, session } = await seeded("marks-later", true);
      server = seededServer;
      // The marks of the transaction that wrote the board are consumed.
      await server.flushSessions([SPACE]);
      session.messages.length = 0;
      const engine = await server.engineForSpace(SPACE);
      let landedAt: number | undefined;
      whileWaiting = (turn) => {
        if (turn !== CARD_COUNT) return;
        landedAt = applyCommit(engine, {
          sessionId: "session:serving",
          commit: {
            localSeq: 1,
            reads: { confirmed: [], pending: [] },
            operations: setsOf({ [cardId(0)]: { title: "Changed" } }),
          },
        }).seq;
      };

      const result = await watchBoard(server, session);
      expect(landedAt).toBeDefined();
      expect(titlesIn(result.ok?.sync)[cardId(0)]).toBe("Card 0");
      server.noteExecutorCommit({
        space: SPACE,
        seq: landedAt!,
        class: "derived",
        sessionId: "session:serving",
        writes: [{ id: cardId(0), scopeKey: "space" }],
      });
      await server.flushSessions([SPACE]);

      const effects = session.messages.filter((message) =>
        message.type === "session/effect"
      );
      expect(effects.map((message) => titlesIn(message.effect))).toEqual([
        { [cardId(0)]: "Changed" },
      ]);
    });

    it("holds what a commit that lands while the walk waits wrote in a view session's demand", async () => {
      setServerExecutionConfig(true);
      const { seededServer, session } = await seeded("commit-views", true);
      server = seededServer;
      const engine = await server.engineForSpace(SPACE);
      whileWaiting = (turn) => {
        if (turn !== CARD_COUNT) return;
        const applied = applyCommit(engine, {
          sessionId: "session:serving",
          commit: {
            localSeq: 1,
            reads: { confirmed: [], pending: [] },
            operations: setsOf({
              [cardId(0)]: {
                title: "Changed",
                blockedBy: link("of:new" as URI),
              },
              "of:new": { title: "New" },
            }),
          },
        });
        server.noteExecutorCommit({
          space: SPACE,
          seq: applied.seq,
          class: "derived",
          sessionId: "session:serving",
          writes: [cardId(0), "of:new"].map((id) => ({
            id,
            scopeKey: "space",
          })),
        });
      };

      const result = await watchBoard(server, session, [{
        id: "screen",
        revision: 0,
        query: boardQuery,
        mode: "speculate",
        componentContractVersion: "1",
      }]);

      const titles = titlesIn(result.ok?.sync);
      expect(titles[cardId(0)]).toBe("Changed");
      expect(titles["of:new"]).toBe("New");
      const [held] = server.accessForTestingOnly.sessionsForSpace(SPACE);
      const demanded = [...held.viewDemandEntities.values()].map((entry) =>
        entry.id
      );
      expect(demanded).toContain("of:new");
      expect(demanded).toContain(cardId(1));
    });

    it("accepts a view's first selection issued while the walk waits after the walk, and delivers its support at the next fan-out", async () => {
      setServerExecutionConfig(true);
      const views: ViewInterest[] = [{
        id: "screen",
        revision: 0,
        query: boardQuery,
        mode: "speculate",
        componentContractVersion: "1",
      }];
      const { seededServer, session } = await seeded("selection", true);
      server = seededServer;
      expect((await watchBoard(server, session, views)).error).toBeUndefined();
      // A commit after the first walk, so that the next is not served from
      // the evaluation cache.
      const seededExtra = await transact(server, session, {
        "of:extra": { title: "Extra" },
      });
      expect(seededExtra.error).toBeUndefined();
      await server.flushSessions([SPACE]);
      session.messages.length = 0;
      const [{ handle }] = server.viewInterestsForSpace(SPACE);
      // A space dirtied without a batch has a replacement of the session's
      // views evaluated whole, which is the evaluation that walks in slices.
      server.markSpaceDirty(SPACE);
      turns = 0;
      const answered: string[] = [];
      let selecting: Promise<boolean> | undefined;
      whileWaiting = (turn) => {
        if (turn !== 3) return;
        // The selection waits for the walk, so the walk cannot wait for it.
        selecting = server.setViewSelection(SPACE, handle, {
          generation: 1,
          delivery: [{
            roots: [{
              id: "of:extra",
              selector: { path: [], schema: false as const },
            }],
          }],
        }).then((accepted) => {
          answered.push("selection");
          return accepted;
        });
      };

      const result = await watchBoard(server, session, views).then(
        (result) => {
          answered.push("walk");
          return result;
        },
      );
      const accepted = await selecting;

      expect(turns).toBeGreaterThan(CARD_COUNT);
      expect(result.error).toBeUndefined();
      expect(titlesIn(result.ok?.sync)["of:extra"]).toBeUndefined();
      expect(accepted).toBe(true);
      expect(answered).toEqual(["walk", "selection"]);
      const [held] = server.accessForTestingOnly.sessionsForSpace(SPACE);
      expect(held.viewSupportGrown).toBe(true);
      expect(held.viewSupportResolved?.graphs.size).toBe(1);
      await server.flushSessions([SPACE]);
      const effects = session.messages.filter((message) =>
        message.type === "session/effect"
      );
      expect(effects.map((message) => titlesIn(message.effect))).toEqual([
        { "of:extra": "Extra" },
      ]);
      expect(held.viewSupportGrown).toBe(false);
    });

    it("refuses the request when the session loses `READ` while the walk waits", async () => {
      // The access list is written through a second connection to the
      // store, since a transaction that wrote it would wait for the walk.
      const directory = await Deno.makeTempDir({ prefix: "watch-walk-acl-" });
      const store = toFileUrl(`${directory}/`);
      server = serverNamed("read-lost", true, store);
      await server.engineForSpace(SPACE);
      const other = await open({
        url: resolveSpaceStoreUrl(store, SPACE as `did:${string}:${string}`),
      });
      const write = (documents: Record<string, FabricValue>) =>
        applyCommit(other, {
          sessionId: "session:elsewhere",
          commit: {
            localSeq: serverSeq(other) + 1,
            reads: { confirmed: [], pending: [] },
            operations: setsOf(documents),
          },
        });
      try {
        write({ [`of:${SPACE}`]: { [PRINCIPAL]: "OWNER" } });
        write(boardDocuments());
        const session = await openSession(server, SPACE);
        whileWaiting = (turn) => {
          if (turn !== 3) return;
          write({
            [`of:${SPACE}`]: {
              "did:key:z6Mk-watch-walk-slices-other": "OWNER",
            },
          });
        };

        const result = await watchBoard(server, session);

        expect(turns).toBeGreaterThan(CARD_COUNT);
        expect(result.error?.name).toBe("AuthorizationError");
        const held = server.accessForTestingOnly.sessionsForSpace(SPACE);
        expect(held.every((state) => state.graphs.size === 0)).toBe(true);
      } finally {
        close(other);
        await server.close();
        closed = true;
        await Deno.remove(directory, { recursive: true });
      }
    });

    it("refuses the request when the session is resumed elsewhere while the walk waits", async () => {
      const { seededServer, session } = await seeded("resumed", true);
      server = seededServer;
      let resuming: Promise<unknown> | undefined;
      whileWaiting = (turn) => {
        if (turn === 3) resuming = openSession(server, SPACE, session.opened);
      };

      const result = await watchBoard(server, session);
      await resuming;

      expect(result.error?.name).toBe("SessionError");
      expect(turns).toBeLessThan(CARD_COUNT);
      const [held] = server.accessForTestingOnly.sessionsForSpace(SPACE);
      expect(held.graphs.size).toBe(0);
    });

    it("refuses the request when the session's connection closes while the walk waits", async () => {
      const { seededServer, session } = await seeded("closed", true);
      server = seededServer;
      whileWaiting = (turn) => {
        if (turn === 3) session.connection.close();
      };

      const result = await watchBoard(server, session);

      expect(result.error?.name).toBe("SessionError");
      expect(turns).toBe(3);
      const [held] = server.accessForTestingOnly.sessionsForSpace(SPACE);
      expect(held.graphs.size).toBe(0);
    });

    it("refuses the request when the session's routed authority ends while the walk waits", async () => {
      const { seededServer, session } = await seeded("revoked", true);
      server = seededServer;
      const [held] = server.accessForTestingOnly.sessionsForSpace(SPACE);
      whileWaiting = (turn) => {
        if (turn === 3) held.routedAuthority = () => false;
      };

      const result = await watchBoard(server, session);

      expect(result.error).toBeDefined();
      expect(turns).toBe(3);
      expect(held.graphs.size).toBe(0);
    });
  });
});
