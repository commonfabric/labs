/**
 * A view session's watch addition and a planner selection's resolution
 * walked in slices (`Server`'s `watchWalkYield` option), each against the
 * same request walked in one piece. Every case ends a slice at every
 * position a walk hands over, and does what it is about from
 * `whileWaiting`, which the server calls each time a walk gives up the
 * thread, so what happens part way through a walk is ordered by the walk's
 * own turns.
 */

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
  type SessionSync,
  setServerExecutionConfig,
  type ViewInterest,
  type WatchAddResult,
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
  extendTrackedGraph,
  extendTrackedGraphInSlices,
  type TrackedGraphState,
  trackGraph,
  trackGraphInSlices,
} from "../v2/query.ts";
import { Server, SessionRegistry } from "../v2/server.ts";
import { resolveSpaceStoreUrl } from "../v2/storage-path.ts";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

const SPACE = "did:key:z6Mk-watch-extend-slices";
const PRINCIPAL = "did:key:z6Mk-watch-extend-slices-reader";
const COUNT = 30;

/** A link to the root of document `id` of `SPACE`. */
const link = (id: string): FabricValue => ({
  "/": { "link@1": { id, path: [], space: SPACE } },
});

/** A list is a document holding links to cards. */
const listSchema = {
  type: "object",
  properties: {
    cards: {
      type: "array",
      items: { type: "object", properties: { title: { type: "string" } } },
    },
  },
} as const;

const queryOf = (id: string) => ({
  roots: [{ id: id as URI, selector: { path: [], schema: listSchema } }],
});

const cardOf = (list: string, index: number) => `${list}-card-${index}`;

/** The list `id` and its `COUNT` cards. */
const listDocuments = (id: string): Record<string, FabricValue> => {
  const documents: Record<string, FabricValue> = {};
  const cards: FabricValue[] = [];
  for (let i = 0; i < COUNT; i++) {
    cards.push(link(cardOf(id, i)));
    documents[cardOf(id, i)] = { title: `${id} ${i}` };
  }
  documents[id] = { cards };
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
  return {
    tracker: [...state.tracker].map(([key, values]) =>
      [key, [...values]] as const
    ).toSorted(([a], [b]) => a.localeCompare(b)),
    trackedBy: sets(state.trackedBy),
    tracksOf: sets(state.tracksOf),
    roots: [...state.roots].toSorted(([a], [b]) => a.localeCompare(b)),
    entities: [...state.entities].toSorted(([a], [b]) => a.localeCompare(b)),
    schemaRefs: [...state.schemaRefs].toSorted(([a], [b]) =>
      a.localeCompare(b)
    ),
  };
};

/** The titles a sync delivers, by document. */
const titlesIn = (sync: SessionSync | undefined) =>
  Object.fromEntries(
    (sync?.upserts ?? []).flatMap((entry) => {
      const title = (entry.doc?.value as { title?: string } | undefined)
        ?.title;
      return title === undefined ? [] : [[entry.id, title]];
    }),
  );

describe("watch extension in slices", () => {
  describe("query", () => {
    let engine: Engine;

    beforeEach(async () => {
      engine = await open({
        url: new URL("memory://watch-extend-slices-engine"),
      });
      applyCommit(engine, {
        sessionId: "session:writer",
        commit: {
          localSeq: 1,
          reads: { confirmed: [], pending: [] },
          operations: setsOf({
            ...listDocuments("of:one"),
            ...listDocuments("of:two"),
          }),
        },
      });
    });

    afterEach(() => {
      close(engine);
    });

    describe("trackGraphInSlices()", () => {
      it("asks to pause once for each document it scans for schema refs, after the walk", () => {
        let asked = 0;
        const slices = trackGraphInSlices(
          SPACE,
          engine,
          queryOf("of:one"),
          () => {
            asked++;
            return false;
          },
        );
        const step = slices.next();

        expect(step.done).toBe(true);
        const { state, stats } = step.value!;
        expect(state.tracker.size).toBe(COUNT + 1);
        expect(stats.schemaRefScans).toBe(COUNT + 1);
        expect(asked).toBe(stats.nativeDepthHandoffs + state.tracker.size);
      });

      it("scans as many documents for schema refs as `trackGraph()` does", () => {
        const whole = trackGraph(SPACE, engine, queryOf("of:one"));

        const slices = trackGraphInSlices(
          SPACE,
          engine,
          queryOf("of:two"),
          () => true,
        );
        let step = slices.next();
        while (!step.done) step = slices.next();

        expect(step.value.stats.schemaRefScans).toBe(
          whole.stats.schemaRefScans,
        );
      });
    });

    describe("extendTrackedGraphInSlices()", () => {
      it("extends the graph as `extendTrackedGraph()` does", () => {
        const whole = trackGraph(SPACE, engine, queryOf("of:one")).state;
        const expected = extendTrackedGraph(
          SPACE,
          engine,
          whole,
          queryOf("of:two"),
        );
        const sliced = trackGraph(SPACE, engine, queryOf("of:one")).state;

        const slices = extendTrackedGraphInSlices(
          SPACE,
          engine,
          sliced,
          queryOf("of:two"),
          () => true,
        );
        let pauses = 0;
        let step = slices.next();
        for (; !step.done; step = slices.next()) pauses++;

        expect(pauses).toBeGreaterThan(COUNT);
        expect(expected.updates.size).toBe(COUNT + 1);
        expect([...step.value.updates].toSorted()).toEqual(
          [...expected.updates].toSorted(),
        );
        expect(step.value.serverSeq).toBe(expected.serverSeq);
        expect(heldBy(sliced)).toEqual(heldBy(whole));
      });

      it("records a root whose document is absent as `extendTrackedGraph()` does", () => {
        const whole = trackGraph(SPACE, engine, queryOf("of:one")).state;
        extendTrackedGraph(SPACE, engine, whole, queryOf("of:absent"));
        const sliced = trackGraph(SPACE, engine, queryOf("of:one")).state;

        const slices = extendTrackedGraphInSlices(
          SPACE,
          engine,
          sliced,
          queryOf("of:absent"),
          () => true,
        );
        while (!slices.next().done);

        expect(heldBy(sliced).roots).toHaveLength(2);
        expect(heldBy(sliced)).toEqual(heldBy(whole));
      });
    });
  });

  describe("server", () => {
    let server: Server;
    let turns: number;
    let whileWaiting: ((turn: number) => Promise<void> | void) | undefined;
    let requests: number;
    let closed: boolean;
    let registry: SessionRegistry | undefined;

    const view: ViewInterest = {
      id: "screen",
      revision: 0,
      query: queryOf("of:one"),
      mode: "speculate",
      componentContractVersion: "1",
    };
    const watchTwo: WatchSpec = {
      id: "two",
      kind: "graph",
      query: queryOf("of:two"),
    };

    /** A server whose store is named for `name`, walking in slices or not. */
    const serverNamed = (name: string, slices: boolean, enforced?: URL) =>
      new Server({
        ...(registry === undefined ? {} : { sessions: registry }),
        ...(enforced === undefined ? {} : { acl: { mode: "enforce" } }),
        store: enforced ?? new URL(`memory://watch-extend-slices-${name}`),
        subscriptionRefreshDelayMs: "manual",
        authorizeSessionOpen: (message) =>
          typeof message.invocation?.iss === "string"
            ? message.invocation.iss
            : undefined,
        sessionOpenAuth: { audience: "did:key:z6Mk-watch-extend-audience" },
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

    /** Opens a session on `SPACE` over a connection of its own. */
    const openSession = async (
      onServer: Server,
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
        space: SPACE,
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
      return { connection, messages, opened: opened.ok! };
    };

    type Session = Awaited<ReturnType<typeof openSession>>;

    /** Writes `documents` to `SPACE` as one transaction of `session`. */
    const transact = (
      onServer: Server,
      session: Session,
      documents: Record<string, FabricValue>,
    ) =>
      onServer.transact({
        type: "transact",
        requestId: `transact-${requests++}`,
        space: SPACE,
        sessionId: session.opened.sessionId,
        commit: {
          localSeq: requests,
          reads: { confirmed: [], pending: [] },
          operations: setsOf(documents),
        },
      });

    /** Adds `watches` to the session's. */
    const watchAdd = (
      onServer: Server,
      session: Session,
      watches: WatchSpec[],
    ) =>
      onServer.watchAdd({
        type: "session.watch.add",
        requestId: `add-${requests++}`,
        space: SPACE,
        sessionId: session.opened.sessionId,
        watches,
      }) as Promise<ResponseMessage<WatchAddResult>>;

    /** Commits `documents` as a serving loop does, and marks them dirty. */
    const commitAsServing = async (
      onServer: Server,
      documents: Record<string, FabricValue>,
    ) => {
      const engine = await onServer.engineForSpace(SPACE);
      const applied = applyCommit(engine, {
        sessionId: "session:serving",
        commit: {
          localSeq: ++requests,
          reads: { confirmed: [], pending: [] },
          operations: setsOf(documents),
        },
      });
      onServer.noteExecutorCommit({
        space: SPACE,
        seq: applied.seq,
        class: "derived",
        sessionId: "session:serving",
        writes: Object.keys(documents).map((id) => ({
          id,
          scopeKey: "space",
        })),
      });
      return applied.seq;
    };

    /** The graphs the server holds for the one session of `SPACE`. */
    const graphsHeld = (onServer: Server) => {
      const [session] = onServer.accessForTestingOnly.sessionsForSpace(SPACE);
      return [...session.graphs].map(([key, graph]) =>
        [key, heldBy(graph)] as const
      );
    };

    /** The titles the session's effects since `from` delivered. */
    const effectsOf = (session: Session, from = 0) =>
      session.messages.slice(from).flatMap((message) =>
        message.type === "session/effect" ? [titlesIn(message.effect)] : []
      );

    const lists = () => ({
      ...listDocuments("of:one"),
      ...listDocuments("of:two"),
      ...listDocuments("of:three"),
      ...listDocuments("of:four"),
    });

    /**
     * A server holding four lists, and a session on it whose views are
     * `views`, by default one that renders the first list, with every frame
     * it was owed delivered. With `seededElsewhere`, the server enforces
     * access to that store, which already holds the lists and the session's
     * grant.
     */
    const viewing = async (
      name: string,
      slices: boolean,
      views: ViewInterest[] = [view],
      seededElsewhere?: URL,
    ) => {
      const viewingServer = serverNamed(name, slices, seededElsewhere);
      const session = await openSession(viewingServer);
      if (seededElsewhere === undefined) {
        const seeded = await transact(viewingServer, session, lists());
        expect(seeded.error).toBeUndefined();
      }
      const watched = await viewingServer.watchSet({
        type: "session.watch.set",
        requestId: `watch-${requests++}`,
        space: SPACE,
        sessionId: session.opened.sessionId,
        watches: [],
        views,
      }) as ResponseMessage<WatchSetResult>;
      expect(watched.error).toBeUndefined();
      await viewingServer.flushSessions([SPACE]);
      const handles = viewingServer.viewInterestsForSpace(SPACE).map((
        interest,
      ) => interest.handle);
      turns = 0;
      return { viewingServer, session, handle: handles[0], handles };
    };

    /**
     * A planner's selection delivering the list `list`, by default the
     * third, to `handle`'s view.
     */
    const selectThree = (
      onServer: Server,
      handle: Awaited<ReturnType<typeof viewing>>["handle"],
      list = "of:three",
    ) =>
      onServer.setViewSelection(SPACE, handle, {
        generation: 1,
        delivery: [queryOf(list)],
      });

    beforeEach(() => {
      turns = 0;
      requests = 0;
      whileWaiting = undefined;
      closed = false;
      registry = undefined;
      setServerExecutionConfig(true);
    });

    afterEach(async () => {
      if (!closed) await server.close();
      resetServerExecutionConfig();
    });

    describe("session.watch.add of a session with views", () => {
      it("delivers the sync and holds the graphs that an addition walked in one piece does", async () => {
        const whole = await viewing("add-whole", false);
        const expected = await watchAdd(whole.viewingServer, whole.session, [
          watchTwo,
        ]);
        const expectedGraphs = graphsHeld(whole.viewingServer);
        await whole.viewingServer.close();
        const { viewingServer, session } = await viewing("add-sliced", true);
        server = viewingServer;

        const result = await watchAdd(server, session, [watchTwo]);

        expect(turns).toBeGreaterThan(COUNT);
        expect(expected.ok?.sync.upserts).toHaveLength(COUNT + 1);
        expect(result.ok).toEqual(expected.ok);
        expect(graphsHeld(server)).toEqual(expectedGraphs);
      });

      it("makes a growth a selection owes as an addition walked in one piece does", async () => {
        const whole = await viewing("grow-whole", false);
        expect(await selectThree(whole.viewingServer, whole.handle)).toBe(
          true,
        );
        await transact(whole.viewingServer, whole.session, {
          "of:later": { title: "Later" },
        });
        const expected = await watchAdd(whole.viewingServer, whole.session, [
          watchTwo,
        ]);
        const expectedGraphs = graphsHeld(whole.viewingServer);
        await whole.viewingServer.close();
        const { viewingServer, session, handle } = await viewing(
          "grow-sliced",
          true,
        );
        server = viewingServer;
        expect(await selectThree(server, handle)).toBe(true);
        // A commit after the resolution, so that the growth walks the
        // delivery and does not take the graphs the resolution kept.
        await transact(server, session, { "of:later": { title: "Later" } });
        turns = 0;

        const result = await watchAdd(server, session, [watchTwo]);

        expect(turns).toBeGreaterThan(2 * COUNT);
        expect(expected.ok?.sync.upserts).toHaveLength(2 * (COUNT + 1));
        expect(expected.ok?.sync.viewPlans?.[0].generation).toBe(1);
        expect(result.ok).toEqual(expected.ok);
        expect(graphsHeld(server)).toEqual(expectedGraphs);
        const [held] = server.accessForTestingOnly.sessionsForSpace(SPACE);
        expect(held.viewSupportGrown).toBe(false);
      });

      it("installs the graphs a selection's resolution kept as an addition walked in one piece does", async () => {
        const whole = await viewing("kept-whole", false);
        expect(await selectThree(whole.viewingServer, whole.handle)).toBe(
          true,
        );
        const expected = await watchAdd(whole.viewingServer, whole.session, [
          watchTwo,
        ]);
        const expectedGraphs = graphsHeld(whole.viewingServer);
        await whole.viewingServer.close();
        const { viewingServer, session, handle } = await viewing(
          "kept-sliced",
          true,
        );
        server = viewingServer;
        expect(await selectThree(server, handle)).toBe(true);
        const [held] = server.accessForTestingOnly.sessionsForSpace(SPACE);
        const [kept] = held.viewSupportResolved!.graphs.values();
        turns = 0;

        const result = await watchAdd(server, session, [watchTwo]);

        expect(turns).toBeGreaterThan(COUNT);
        expect(turns).toBeLessThan(3 * COUNT);
        expect(expected.ok?.sync.upserts).toHaveLength(2 * (COUNT + 1));
        expect(result.ok).toEqual(expected.ok);
        expect(graphsHeld(server)).toEqual(expectedGraphs);
        expect([...held.graphs.values()]).toContain(kept);
      });

      it("grows the graphs a selection's resolution kept by another view's selection as an addition walked in one piece does", async () => {
        const views: ViewInterest[] = [view, {
          ...view,
          id: "panel",
          query: queryOf("of:two"),
        }];
        const watchCard: WatchSpec = {
          id: "card",
          kind: "graph",
          query: {
            roots: [{
              id: cardOf("of:one", 0) as URI,
              selector: { path: [], schema: false as const },
            }],
          },
        };
        const selectBoth = async (
          onServer: Server,
          handles: Awaited<ReturnType<typeof viewing>>["handles"],
        ) => {
          expect(await selectThree(onServer, handles[0])).toBe(true);
          expect(await selectThree(onServer, handles[1], "of:four")).toBe(
            true,
          );
        };
        const whole = await viewing("two-whole", false, views);
        await selectBoth(whole.viewingServer, whole.handles);
        const expected = await watchAdd(whole.viewingServer, whole.session, [
          watchCard,
        ]);
        const expectedGraphs = graphsHeld(whole.viewingServer);
        await whole.viewingServer.close();
        const { viewingServer, session, handles } = await viewing(
          "two-sliced",
          true,
          views,
        );
        server = viewingServer;
        await selectBoth(server, handles);
        turns = 0;

        const result = await watchAdd(server, session, [watchCard]);

        // The growth walks the delivery the later resolution did not.
        expect(turns).toBeGreaterThan(COUNT);
        expect(turns).toBeLessThan(3 * COUNT);
        expect(expected.ok?.sync.upserts).toHaveLength(2 * (COUNT + 1));
        expect(result.ok).toEqual(expected.ok);
        expect(graphsHeld(server)).toEqual(expectedGraphs);
      });

      it("applies a transaction on the space after the addition, and delivers it after the addition's sync", async () => {
        const { viewingServer, session } = await viewing("add-transact", true);
        server = viewingServer;
        const writer = await openSession(server);
        const answered: string[] = [];
        let transacting: Promise<unknown> | undefined;
        whileWaiting = (turn) => {
          if (turn !== 3) return;
          // The transaction waits for the walk, so the walk cannot wait
          // for it.
          transacting = transact(server, writer, {
            [cardOf("of:two", COUNT - 1)]: { title: "Changed" },
          }).then((result) => {
            expect(result.error).toBeUndefined();
            answered.push("transaction");
          });
        };
        const from = session.messages.length;

        const result = await watchAdd(server, session, [watchTwo]).then(
          (result) => {
            answered.push("addition");
            return result;
          },
        );
        await transacting;
        await server.flushSessions([SPACE]);

        expect(answered).toEqual(["addition", "transaction"]);
        expect(titlesIn(result.ok?.sync)[cardOf("of:two", COUNT - 1)]).toBe(
          `of:two ${COUNT - 1}`,
        );
        expect(effectsOf(session, from)).toEqual([
          { [cardOf("of:two", COUNT - 1)]: "Changed" },
        ]);
      });

      it("delivers what a commit that lands while the walk waits wrote to a document already walked", async () => {
        const { viewingServer, session } = await viewing("add-commit", true);
        server = viewingServer;
        let landedAt: number | undefined;
        whileWaiting = async (turn) => {
          if (turn !== COUNT) return;
          landedAt = await commitAsServing(server, {
            [cardOf("of:two", 0)]: { title: "Changed" },
          });
        };

        const result = await watchAdd(server, session, [watchTwo]);

        expect(landedAt).toBeDefined();
        expect(result.ok?.serverSeq).toBe(landedAt);
        expect(titlesIn(result.ok?.sync)[cardOf("of:two", 0)]).toBe("Changed");
        expect(titlesIn(result.ok?.sync)[cardOf("of:two", 1)]).toBe(
          "of:two 1",
        );
      });

      it("leaves what a commit that lands while the walk waits wrote to a document only a held graph tracks to the next fan-out", async () => {
        const { viewingServer, session, handle } = await viewing(
          "add-held",
          true,
        );
        server = viewingServer;
        expect(await selectThree(server, handle)).toBe(true);
        await server.flushSessions([SPACE]);
        turns = 0;
        whileWaiting = async (turn) => {
          if (turn !== COUNT) return;
          await commitAsServing(server, {
            [cardOf("of:three", 0)]: { title: "Changed" },
          });
        };
        const from = session.messages.length;

        const result = await watchAdd(server, session, [watchTwo]);
        await server.flushSessions([SPACE]);

        expect(turns).toBeGreaterThan(COUNT);
        expect(result.ok?.sync.upserts).toHaveLength(COUNT + 1);
        expect(titlesIn(result.ok?.sync)[cardOf("of:three", 0)])
          .toBeUndefined();
        expect(effectsOf(session, from)).toEqual([
          { [cardOf("of:three", 0)]: "Changed" },
        ]);
      });

      for (
        const [what, end] of [
          [
            "is resumed elsewhere",
            (session: Session) => openSession(server, session.opened),
          ],
          ["has its connection close", (session: Session) => {
            session.connection.close();
          }],
          ["loses its routed authority", () => {
            const [held] = server.accessForTestingOnly.sessionsForSpace(
              SPACE,
            );
            held.routedAuthority = () => false;
          }],
        ] as const
      ) {
        it(`refuses the addition when the session ${what} while the walk waits`, async () => {
          const { viewingServer, session } = await viewing(
            `add-${what.replaceAll(" ", "-")}`,
            true,
          );
          server = viewingServer;
          let ending: Promise<unknown> | void = undefined;
          whileWaiting = (turn) => {
            // A resume waits for nothing the walk holds, and is not waited
            // for here.
            if (turn === 3) ending = end(session);
          };

          const result = await watchAdd(server, session, [watchTwo]);
          await ending;

          expect(result.error).toBeDefined();
          expect(turns).toBeLessThan(COUNT);
          const held = server.accessForTestingOnly.sessionsForSpace(SPACE);
          expect(
            held.every((state) =>
              [...state.graphs.keys()].every((key) => !key.includes("two"))
            ),
          ).toBe(true);
          expect(held.every((state) => state.watches.length === 0)).toBe(
            true,
          );
        });
      }
    });

    describe("setViewSelection()", () => {
      it("keeps the graphs that a resolution walked in one piece keeps, and the next fan-out delivers the same", async () => {
        const whole = await viewing("select-whole", false);
        expect(await selectThree(whole.viewingServer, whole.handle)).toBe(
          true,
        );
        const [wholeHeld] = whole.viewingServer.accessForTestingOnly
          .sessionsForSpace(SPACE);
        const expectedKept = [...wholeHeld.viewSupportResolved!.graphs].map((
          [key, graph],
        ) => [key, heldBy(graph)]);
        const wholeFrom = whole.session.messages.length;
        await whole.viewingServer.flushSessions([SPACE]);
        const expected = effectsOf(whole.session, wholeFrom);
        await whole.viewingServer.close();
        const { viewingServer, session, handle } = await viewing(
          "select-sliced",
          true,
        );
        server = viewingServer;

        const accepted = await selectThree(server, handle);

        expect(accepted).toBe(true);
        expect(turns).toBeGreaterThan(COUNT);
        const [held] = server.accessForTestingOnly.sessionsForSpace(SPACE);
        expect(
          [...held.viewSupportResolved!.graphs].map((
            [key, graph],
          ) => [key, heldBy(graph)]),
        ).toEqual(expectedKept);
        const from = session.messages.length;
        await server.flushSessions([SPACE]);
        expect(Object.keys(expected[0])).toHaveLength(COUNT);
        expect(effectsOf(session, from)).toEqual(expected);
      });

      it("applies a transaction on the space after the selection", async () => {
        const { viewingServer, session, handle } = await viewing(
          "select-transact",
          true,
        );
        server = viewingServer;
        const answered: string[] = [];
        let transacting: Promise<unknown> | undefined;
        whileWaiting = (turn) => {
          if (turn !== 3) return;
          transacting = transact(server, session, {
            [cardOf("of:three", COUNT - 1)]: { title: "Changed" },
          }).then(() => answered.push("transaction"));
        };

        const accepted = await selectThree(server, handle).then((accepted) => {
          answered.push("selection");
          return accepted;
        });
        await transacting;

        expect(accepted).toBe(true);
        expect(answered).toEqual(["selection", "transaction"]);
      });

      it("delivers what a commit that lands while the resolution waits wrote to a document already walked", async () => {
        const { viewingServer, session, handle } = await viewing(
          "select-commit",
          true,
        );
        server = viewingServer;
        let landedAt: number | undefined;
        whileWaiting = async (turn) => {
          if (turn !== COUNT) return;
          landedAt = await commitAsServing(server, {
            [cardOf("of:three", 0)]: { title: "Changed" },
          });
        };
        const from = session.messages.length;

        const accepted = await selectThree(server, handle);
        const [held] = server.accessForTestingOnly.sessionsForSpace(SPACE);
        const keptAt = held.viewSupportResolved?.serverSeq;
        await server.flushSessions([SPACE]);

        expect(accepted).toBe(true);
        expect(landedAt).toBeDefined();
        expect(keptAt).toBe(landedAt);
        const delivered = effectsOf(session, from);
        expect(delivered).toHaveLength(1);
        expect(delivered[0][cardOf("of:three", 0)]).toBe("Changed");
        expect(Object.keys(delivered[0])).toHaveLength(COUNT);
      });

      it("returns `false` when the session loses `READ` while the resolution waits", async () => {
        // The access list is written through a second connection to the
        // store, since a transaction that wrote it would wait for the walk.
        const directory = await Deno.makeTempDir({
          prefix: "watch-extend-acl-",
        });
        const store = toFileUrl(`${directory}/`);
        const opener = serverNamed("select-read-lost-opener", false, store);
        await opener.engineForSpace(SPACE);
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
          write(lists());
          await opener.close();
          const { viewingServer, handle } = await viewing(
            "select-read-lost",
            true,
            [view],
            store,
          );
          server = viewingServer;
          whileWaiting = (turn) => {
            if (turn !== 3) return;
            write({
              [`of:${SPACE}`]: {
                "did:key:z6Mk-watch-extend-slices-other": "OWNER",
              },
            });
          };

          const accepted = await selectThree(server, handle);

          expect(turns).toBeGreaterThan(COUNT);
          expect(accepted).toBe(false);
          const held = server.accessForTestingOnly.sessionsForSpace(SPACE);
          expect(held.every((state) => state.viewSelections.size === 0)).toBe(
            true,
          );
        } finally {
          close(other);
          await server.close();
          closed = true;
          await Deno.remove(directory, { recursive: true });
        }
      });

      it("returns `false` when the session's connection closes while the resolution waits", async () => {
        const { viewingServer, session, handle } = await viewing(
          "select-closed",
          true,
        );
        server = viewingServer;
        whileWaiting = (turn) => {
          if (turn === 3) session.connection.close();
        };

        const accepted = await selectThree(server, handle);

        expect(accepted).toBe(false);
        expect(turns).toBe(3);
        const [held] = server.accessForTestingOnly.sessionsForSpace(SPACE);
        expect(held.ownerConnectionId).toBeNull();
        expect(held.viewSelections.size).toBe(0);
        expect(held.viewSupportResolved).toBeUndefined();
        expect(held.viewSupportGrown).toBe(false);
      });

      it("returns `false` when the session's views are cleared while the resolution waits", async () => {
        // A routed context restored afresh has its session's interests
        // cleared in place, which leaves the session it was and the view the
        // selection was made for gone.
        registry = new SessionRegistry();
        const { viewingServer, session, handle } = await viewing(
          "select-cleared",
          true,
        );
        server = viewingServer;
        whileWaiting = (turn) => {
          if (turn === 3) {
            registry!.clearRoutedInterests(SPACE, session.opened.sessionId);
          }
        };

        const accepted = await selectThree(server, handle);

        expect(accepted).toBe(false);
        expect(turns).toBe(3);
        const [held] = server.accessForTestingOnly.sessionsForSpace(SPACE);
        expect(held.ownerConnectionId).not.toBeNull();
        expect(held.viewSelections.size).toBe(0);
        expect(held.viewSupportResolved).toBeUndefined();
      });

      it("returns `false` when the session is resumed elsewhere while the resolution waits", async () => {
        const { viewingServer, session, handle } = await viewing(
          "select-resumed",
          true,
        );
        server = viewingServer;
        let resuming: Promise<unknown> | undefined;
        whileWaiting = (turn) => {
          if (turn === 3) resuming = openSession(server, session.opened);
        };

        const accepted = await selectThree(server, handle);
        await resuming;

        expect(accepted).toBe(false);
        expect(turns).toBeLessThan(COUNT);
        const held = server.accessForTestingOnly.sessionsForSpace(SPACE);
        expect(held.every((state) => state.viewSelections.size === 0)).toBe(
          true,
        );
      });
    });
  });
});
