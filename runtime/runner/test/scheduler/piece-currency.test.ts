import { expect } from "@std/expect";
import {
  resolveScopeKey,
  type ScopeKey,
  type ScopeKeyIdentity,
} from "@commonfabric/memory/v2";
import { ANY_INSTANCE } from "@commonfabric/memory/v2/currency-keys";
import { describe, it } from "@commonfabric/test-support/test";
import type { CellScope } from "../../src/builder/types.ts";
import type { SchedulerLivenessState } from "../../src/scheduler/dependency-graph.ts";
import {
  fanOutRunFinished,
  fanOutRunOpened,
  fanOutSlotChanged,
  newFanOutNodeState,
} from "../../src/scheduler/fan-out.ts";
import {
  NodeRegistry,
  type NodeStatus,
} from "../../src/scheduler/node-record.ts";
import {
  clockDocumentKey,
  type PieceCurrencyState,
  snapshotPieceCurrency,
} from "../../src/scheduler/piece-currency.ts";
import { entityNameKey } from "../../src/scheduler/keys.ts";
import type {
  Action,
  ReactivityLog,
  SpaceScopeAndURI,
  TelemetryAnnotations,
} from "../../src/scheduler/types.ts";
import type {
  IMemorySpaceAddress,
  MemorySpace,
} from "../../src/storage/interface.ts";

const SPACE = "did:key:z6Mk-piece-currency-test-space" as MemorySpace;
const FAR = "did:key:z6Mk-another-space" as MemorySpace;
const PIECE = "of:piece";
const ALICE: ScopeKeyIdentity = {
  principal: "did:key:alice",
  sessionId: "session-one",
};
const BOB: ScopeKeyIdentity = {
  principal: "did:key:bob",
  sessionId: "session-two",
};

/**
 * One read of a run, with the space these tests' piece is in by default, at
 * the document's root unless `path` names another path, and deep unless it
 * is `shallow`.
 */
type Read = Pick<IMemorySpaceAddress, "id"> & {
  space?: MemorySpace;
  scope?: CellScope;
  scopeKey?: ScopeKey;
  path?: string[];
  shallow?: boolean;
};

describe("piece-currency", () => {
  /** The registry the last `snapshotOf()` built. */
  let registry: NodeRegistry;

  /** The computations that name no piece in that registry, in order. */
  let unattributedWriters: Action[];

  /** The piece's own computation in that registry. */
  let pieceComputation: Action;

  /**
   * A snapshot of a piece with one live computation, of `status`, that
   * declares a write of `computed:out` at `declared`. `instances` are the
   * fan-out instances the computation ran at, each resolved under its own
   * identity and holding the reads given for it, of which those in `clean`
   * are current. With none, the computation has no fan-out state, and
   * `reads` is what its one run read. `clocks` are the documents of the
   * space that a clock writes, each with the interval of the clock and the
   * tick the document holds, and `sourceSeqs` the seq the replica holds
   * each document of another space at, by id. `changed` is the latest
   * change to an instance of `computed:out`: the key the instance is at,
   * and the key of the instance whose run made it, after every instance
   * ran. `root` is the scope key of the instance of the piece's result
   * document that the runtime registered the piece under, `space` unless
   * given. Each of `unattributed` is a
   * computation that names no piece, clean and live unless it says
   * otherwise, with the document it writes and what it read. Each of
   * `attributed` is a document a computation of another piece writes, and
   * `foreignWrite` a document of another space that the piece's computation
   * declares a write of besides `computed:out`. With `live: false` the
   * piece's computation is registered and not live. `written` is the path
   * the computation declares it writes `computed:out` at, its root unless
   * given.
   */
  const snapshotOf = (options: {
    declared?: CellScope;
    written?: string[];
    instances?: Array<
      { key: ScopeKey; identity?: ScopeKeyIdentity; reads?: Read[] }
    >;
    clean?: ScopeKey[];
    changed?: { at: ScopeKey; by: ScopeKey };
    root?: ScopeKey;
    status?: NodeStatus;
    live?: boolean;
    reads?: Read[];
    clocks?: Record<string, { intervalMs: number; tick?: number }>;
    sourceSeqs?: Record<string, number>;
    unattributed?: Array<
      { writes: Read["id"]; reads: Read[]; status?: NodeStatus; live?: boolean }
    >;
    attributed?: Read["id"][];
    foreignWrite?: Read["id"];
  } = {}, paths: "full" | "store" = "full") => {
    const instances = options.instances ?? [];
    const nodes = new NodeRegistry();
    registry = nodes;
    unattributedWriters = [];
    const action: Action & Partial<TelemetryAnnotations> = function writer() {};
    action.schedulerObservationIdentity = {
      pieceId: `${options.root ?? "space"}:${PIECE}`,
      pieceRootId: PIECE,
    };
    pieceComputation = action;
    const node = nodes.register(action, "computation");
    nodes.setStatus(action, options.status ?? "clean");
    node.liveRefs = options.live === false ? 0 : 1;
    const addressOf = ({ shallow: _, ...read }: Read) =>
      ({
        space: SPACE,
        type: "application/json",
        path: [],
        ...read,
      }) as IMemorySpaceAddress;
    const logOf = (reads: Read[] = []): ReactivityLog => ({
      reads: reads.filter((read) => read.shallow !== true).map(addressOf),
      shallowReads: reads.filter((read) => read.shallow === true).map(
        addressOf,
      ),
      writes: [],
    });
    if (instances.length > 0) {
      node.fanOut = newFanOutNodeState();
      for (const { key, identity, reads } of instances) {
        node.fanOut.instances.set(key, {
          identity: identity ?? ALICE,
          log: logOf(reads),
        });
      }
      for (const key of options.clean ?? instances.map(({ key }) => key)) {
        node.fanOut.clean.add(key);
      }
      if (options.changed !== undefined) {
        const { at, by } = options.changed;
        const transaction = {};
        const run = {
          key: by,
          identity: instances.find(({ key }) => key === by)?.identity ?? ALICE,
        };
        node.fanOut.narrowed = true;
        fanOutRunOpened(node.fanOut, run, transaction);
        fanOutRunFinished(node.fanOut, run, {
          discovered: "user",
          startGen: 0,
          log: undefined,
          transaction,
        });
        fanOutSlotChanged(node.fanOut, at, "computed:out", transaction);
      }
    }
    const surface: IMemorySpaceAddress[] = [{
      space: SPACE,
      id: "computed:out",
      type: "application/json",
      path: options.written ?? [],
      scope: options.declared ?? "space",
    } as IMemorySpaceAddress];
    if (options.foreignWrite !== undefined) {
      surface.push({
        space: FAR,
        id: options.foreignWrite,
        type: "application/json",
        path: [],
      });
    }
    const dependencies = new WeakMap<Action, ReactivityLog>();
    if (options.reads !== undefined) {
      dependencies.set(action, logOf(options.reads));
    }
    const writersByEntity = new Map<SpaceScopeAndURI, Set<Action>>();
    for (const writer of options.unattributed ?? []) {
      const write: Action = function unattributedWriter() {};
      unattributedWriters.push(write);
      const written = nodes.register(write, "computation");
      nodes.setStatus(write, writer.status ?? "clean");
      written.liveRefs = writer.live === false ? 0 : 1;
      dependencies.set(write, logOf(writer.reads));
      writersByEntity.set(
        entityNameKey({ space: SPACE, id: writer.writes, scope: "space" }),
        new Set([write]),
      );
    }
    for (const id of options.attributed ?? []) {
      const write: Action & Partial<TelemetryAnnotations> = function other() {};
      write.schedulerObservationIdentity = {
        pieceId: "space:of:other-piece",
        pieceRootId: "of:other-piece",
      };
      writersByEntity.set(
        entityNameKey({ space: SPACE, id, scope: "space" }),
        new Set([write]),
      );
    }
    const state: PieceCurrencyState = {
      nodes,
      liveness: {
        nodes,
        materializerIndex: { isMaterializer: () => false },
      } as unknown as SchedulerLivenessState,
      dependencies,
      writeIndex: {
        writersByEntity,
        getSchedulingWrites: (of) => of === action ? surface : [],
      },
      clockDocuments: new Map(
        Object.entries(options.clocks ?? {}).map((
          [id, { intervalMs, tick }],
        ) => [
          clockDocumentKey({ space: SPACE, id: id as Read["id"] }),
          { intervalMs, read: () => tick },
        ]),
      ),
      sourceSeqOf: ({ id }) => options.sourceSeqs?.[id],
    };
    return snapshotPieceCurrency(state, SPACE, PIECE, paths)!;
  };

  /**
   * The state of a scheduler that registered `nodes` and holds no
   * dependencies, declared writes, writers, or clocks.
   */
  const bareStateOf = (nodes: NodeRegistry): PieceCurrencyState => ({
    nodes,
    liveness: {
      nodes,
      materializerIndex: { isMaterializer: () => false },
    } as unknown as SchedulerLivenessState,
    dependencies: new WeakMap(),
    writeIndex: {
      writersByEntity: new Map(),
      getSchedulingWrites: () => [],
    },
    clockDocuments: new Map(),
    sourceSeqOf: () => undefined,
  });

  /** The slice of `snapshot` at `key`. */
  const sliceOf = (
    snapshot: ReturnType<typeof snapshotOf>,
    key: ScopeKey,
  ) => snapshot.slices.find((slice) => slice.key === key);

  /**
   * Where `computed:out` is answered for, for a computation that declares it
   * at `declared` and ran clean at `keys`: each slice that answers for an
   * instance of it, with the key that instance is at, sorted.
   */
  const answersOf = (declared: CellScope, keys: ScopeKey[] = []) =>
    snapshotOf({ declared, instances: keys.map((key) => ({ key })) }).slices
      .flatMap((slice) => [
        ...(slice.vouches.includes("computed:out")
          ? [{ slice: slice.key, at: slice.key }]
          : []),
        ...slice.decides.filter(({ id }) => id === "computed:out").map((
          { scopeKey },
        ) => ({ slice: slice.key, at: scopeKey })),
      ]).sort((a, b) =>
        `${a.slice} ${a.at}`.localeCompare(`${b.slice} ${b.at}`)
      );

  const user = resolveScopeKey("user", ALICE);
  const session = resolveScopeKey("session", ALICE);
  const bobUser = resolveScopeKey("user", BOB);

  /**
   * A read of the instance `scopeKey` of `id`, in `space`, at the document's
   * root, which is the path each read of `snapshotOf()` is made at.
   */
  const rootRead = (id: string, scopeKey: string, space = SPACE) => ({
    space,
    id,
    scopeKey,
    paths: { deep: [[]], shallow: [] },
  });

  describe("snapshotPieceCurrency()", () => {
    describe("the slice that answers for a write", () => {
      it("is the space slice for a space write, for a computation with no fan-out state", () => {
        expect(answersOf("space")).toEqual([{ slice: "space", at: "space" }]);
      });

      it("is none for a user write, for a computation with no fan-out state", () => {
        expect(answersOf("user")).toEqual([]);
      });

      it("is the run's slice, for the value and for the redirect at each broader key, for a space write of a run at a session instance", () => {
        // What the redirects hold was decided by the run, whose reads are in
        // its own slice.

        expect(answersOf("space", [session])).toEqual([
          { slice: session, at: session },
          { slice: session, at: "space" },
          { slice: session, at: user },
        ]);
      });

      it("is the space slice, for the user's instance, for a user write of a run at the space instance", () => {
        expect(answersOf("user", ["space"])).toEqual([
          { slice: "space", at: user },
        ]);
      });

      it("is the user slice, for the session's instance, for a session write of a run at a user instance", () => {
        expect(answersOf("session", [user])).toEqual([
          { slice: user, at: session },
        ]);
      });

      it("is none for a session write of a run at the space instance whose identity names no session, and the user slice for a user write of that run", () => {
        const sessionless: ScopeKeyIdentity = { principal: ALICE.principal };
        const answers = (declared: CellScope) =>
          snapshotOf({
            declared,
            instances: [{ key: "space", identity: sessionless }],
          }).slices.map(({ key, vouches, decides }) => ({
            key,
            vouches,
            decides,
          }));

        expect(answers("session")).toEqual([
          { key: "space", vouches: [], decides: [] },
        ]);
        expect(answers("user")).toEqual([
          {
            key: "space",
            vouches: [],
            decides: [{ id: "computed:out", scopeKey: user }],
          },
        ]);
      });

      it("is the run's slice, for the value and for the redirect at the user's key, for a user write of a run at a session instance", () => {
        expect(answersOf("user", [session])).toEqual([
          { slice: session, at: session },
          { slice: session, at: user },
        ]);
      });
    });

    describe("the reads of a slice", () => {
      it("files each instance's reads under the slice at its key, each at the instance its identity names", () => {
        const taken = snapshotOf({
          instances: [
            {
              key: user,
              reads: [{ id: "of:prefs", scope: "user" }, { id: "of:shared" }],
            },
            {
              key: bobUser,
              identity: BOB,
              reads: [{ id: "of:prefs", scope: "user" }],
            },
          ],
        });

        expect(sliceOf(taken, user)?.reads).toEqual([
          { ...rootRead("of:prefs", user), derived: false },
          { ...rootRead("of:shared", "space"), derived: false },
        ]);
        expect(sliceOf(taken, bobUser)?.reads).toEqual([
          { ...rootRead("of:prefs", bobUser), derived: false },
        ]);
      });

      it("names the instance a read carries over the one its scope resolves to", () => {
        const taken = snapshotOf({
          instances: [{
            key: user,
            reads: [{ id: "of:prefs", scope: "user", scopeKey: bobUser }],
          }],
        });

        expect(sliceOf(taken, user)?.reads).toEqual([
          { ...rootRead("of:prefs", bobUser), derived: false },
        ]);
      });

      it("names no instance for a scoped read of a run that carries no identity", () => {
        const taken = snapshotOf({
          reads: [{ id: "of:prefs", scope: "user" }],
        });

        expect(sliceOf(taken, "space")?.reads).toEqual([
          { ...rootRead("of:prefs", ANY_INSTANCE), derived: false },
        ]);
      });

      it("reports a read in another space as a reason its slice alone is not vouched for", () => {
        const taken = snapshotOf({
          instances: [
            {
              key: user,
              reads: [{
                space: "did:key:z6Mk-another-space" as MemorySpace,
                id: "of:far",
              }],
            },
            { key: bobUser, identity: BOB },
          ],
        });

        expect(sliceOf(taken, user)?.unvouched).toEqual(["foreign-read"]);
        expect(sliceOf(taken, bobUser)?.unvouched).toEqual([]);
        expect(taken.unvouched).toEqual([]);
      });

      it("names the seq of a read of another space's shared instance that the replica holds, and gives it as no reason", () => {
        const far = "did:key:z6Mk-another-space" as MemorySpace;
        const taken = snapshotOf({
          reads: [
            { space: far, id: "of:far" },
            { space: far, id: "of:prefs", scope: "user" },
          ],
          sourceSeqs: { "of:far": 7, "of:prefs": 9 },
        });

        expect(sliceOf(taken, "space")?.reads).toEqual([
          { ...rootRead("of:far", "space", far), derived: false, seq: 7 },
          { ...rootRead("of:prefs", ANY_INSTANCE, far), derived: false },
        ]);
        expect(sliceOf(taken, "space")?.unvouched).toEqual(["foreign-read"]);
        expect(
          sliceOf(
            snapshotOf({
              reads: [{ space: far, id: "of:far" }],
              sourceSeqs: { "of:far": 7 },
            }),
            "space",
          )?.unvouched,
        ).toEqual([]);
      });

      it("names the seq of a read of the run's own user's instance in another space that the replica holds, and gives it as no reason", () => {
        const far = "did:key:z6Mk-another-space" as MemorySpace;
        const taken = snapshotOf({
          instances: [{
            key: user,
            reads: [{ space: far, id: "of:prefs", scope: "user" }],
          }],
          sourceSeqs: { "of:prefs": 9 },
        });

        expect(sliceOf(taken, user)?.reads).toEqual([
          { ...rootRead("of:prefs", user, far), derived: false, seq: 9 },
        ]);
        expect(sliceOf(taken, user)?.unvouched).toEqual([]);
      });

      it("names the seq of a read of the run's own session's instance in another space that the replica holds, and gives it as no reason", () => {
        const far = "did:key:z6Mk-another-space" as MemorySpace;
        const taken = snapshotOf({
          instances: [{
            key: session,
            reads: [{ space: far, id: "of:draft", scope: "session" }],
          }],
          sourceSeqs: { "of:draft": 4 },
        });

        expect(sliceOf(taken, session)?.reads).toEqual([
          { ...rootRead("of:draft", session, far), derived: false, seq: 4 },
        ]);
        expect(sliceOf(taken, session)?.unvouched).toEqual([]);
      });

      it("gives a slice that read a document a clock writes the tick after the one the document holds as the time it expires at, and leaves it vouched for", () => {
        const taken = snapshotOf({
          instances: [
            { key: user, reads: [{ id: "of:tick" }, { id: "of:shared" }] },
            { key: bobUser, identity: BOB, reads: [{ id: "of:shared" }] },
          ],
          clocks: { "of:tick": { intervalMs: 60_000, tick: 60_000 } },
        });

        expect(sliceOf(taken, user)?.expiresAt).toBe(120_000);
        expect(sliceOf(taken, user)?.unvouched).toEqual([]);
        expect(sliceOf(taken, bobUser)?.expiresAt).toBeUndefined();
        expect(taken.unvouched).toEqual([]);
      });

      it("gives a slice that read two clocks the earlier of the times their ticks are out of date at", () => {
        const taken = snapshotOf({
          instances: [
            { key: user, reads: [{ id: "of:minute" }, { id: "of:hour" }] },
          ],
          clocks: {
            "of:minute": { intervalMs: 60_000, tick: 3_480_000 },
            "of:hour": { intervalMs: 3_600_000, tick: 0 },
          },
        });

        expect(sliceOf(taken, user)?.expiresAt).toBe(3_540_000);
      });

      it("gives a slice that read a clock's document which holds no tick a time that has passed", () => {
        const taken = snapshotOf({
          instances: [{ key: user, reads: [{ id: "of:tick" }] }],
          clocks: { "of:tick": { intervalMs: 60_000 } },
        });

        expect(sliceOf(taken, user)?.expiresAt).toBe(0);
      });

      it("takes over what a clean writer that names no piece read, and reports the document it wrote as an input", () => {
        const taken = snapshotOf({
          reads: [{ id: "of:shared" }],
          unattributed: [{ writes: "of:shared", reads: [{ id: "of:source" }] }],
        });

        expect(sliceOf(taken, "space")).toEqual({
          key: "space",
          unvouched: [],
          reads: [
            { ...rootRead("of:shared", "space"), derived: false },
            { ...rootRead("of:source", "space"), derived: false },
          ],
          vouches: ["computed:out"],
          vouchPaths: { "computed:out": [[]] },
          decides: [],
          superseded: [],
        });
      });

      it("names the paths each instance was read at, deep and shallow apart, those taken over from a writer that names no piece among them (stored-output-currency.md test 39)", () => {
        const taken = snapshotOf({
          reads: [
            { id: "of:shared", path: ["value", "title"] },
            { id: "of:shared", path: ["value"], shallow: true },
            { id: "of:source", path: ["value", "a"] },
          ],
          unattributed: [{
            writes: "of:shared",
            reads: [
              { id: "of:source", path: ["value", "b"] },
              { id: "of:source", path: ["argument"], shallow: true },
            ],
          }],
        });

        expect(
          sliceOf(taken, "space")?.reads.map(({ id, paths }) => ({
            id,
            paths,
          })),
        ).toEqual([
          {
            id: "of:shared",
            paths: { deep: [["value", "title"]], shallow: [["value"]] },
          },
          {
            id: "of:source",
            paths: {
              deep: [["value", "a"], ["value", "b"]],
              shallow: [["argument"]],
            },
          },
        ]);
      });

      it("collects only the index depth for a store snapshot, including inherited and shallow root reads", () => {
        const taken = snapshotOf({
          reads: [
            { id: "of:shared", path: ["value", "a"] },
            { id: "of:shared", path: ["value", "b"] },
            { id: "of:shared", path: [], shallow: true },
          ],
          unattributed: [{
            writes: "of:shared",
            reads: [{ id: "of:source", path: ["", "child"], shallow: true }],
          }],
        }, "store");
        expect(sliceOf(taken, "space")?.reads.map(({ paths }) => paths))
          .toEqual([
            { deep: [["value"]], shallow: [[]] },
            { deep: [], shallow: [[""]] },
          ]);
      });

      it("takes over what a writer that names no piece read through a second such writer", () => {
        const taken = snapshotOf({
          reads: [{ id: "of:shared" }],
          unattributed: [
            { writes: "of:shared", reads: [{ id: "of:middle" }] },
            { writes: "of:middle", reads: [{ id: "of:source" }] },
          ],
        });

        expect(sliceOf(taken, "space")?.unvouched).toEqual([]);
        expect(sliceOf(taken, "space")?.reads.map((read) => read.id)).toEqual(
          ["of:shared", "of:middle", "of:source"],
        );
      });

      it("names a read once that the slice made itself and a writer that names no piece made too", () => {
        const taken = snapshotOf({
          reads: [{ id: "of:shared" }, { id: "of:source" }],
          unattributed: [{ writes: "of:shared", reads: [{ id: "of:source" }] }],
        });

        expect(sliceOf(taken, "space")?.reads.map((read) => read.id)).toEqual(
          ["of:shared", "of:source"],
        );
      });

      it("has the registry report the piece as changed when a writer that names no piece, whose output it read, has its status written", () => {
        snapshotOf({
          reads: [{ id: "of:shared" }],
          unattributed: [{
            writes: "of:shared",
            reads: [{ id: "of:source" }],
            status: "invalid",
          }],
        });
        registry.trackChangedPieces();

        registry.setStatus(unattributedWriters[0], "clean");

        expect(registry.takeChangedPieces()).toEqual([PIECE]);
      });

      it("has the registry stop reporting the piece for a writer whose output a later snapshot of it did not read", () => {
        snapshotOf({
          reads: [{ id: "of:shared" }],
          unattributed: [{ writes: "of:shared", reads: [] }],
        });
        const [before] = unattributedWriters;
        const nodes = registry;
        snapshotPieceCurrency(bareStateOf(nodes), SPACE, PIECE);
        nodes.trackChangedPieces();

        nodes.setStatus(before, "invalid");

        expect(nodes.takeChangedPieces()).toEqual([]);
      });

      it("is no snapshot for a piece no computation names, and has the registry stop reporting the piece for a writer an earlier snapshot of it answered for", () => {
        snapshotOf({
          reads: [{ id: "of:shared" }],
          unattributed: [{ writes: "of:shared", reads: [] }],
        });
        const [before] = unattributedWriters;
        const nodes = registry;
        nodes.remove(pieceComputation);

        expect(snapshotPieceCurrency(bareStateOf(nodes), SPACE, PIECE))
          .toBeUndefined();
        nodes.trackChangedPieces();
        nodes.setStatus(before, "invalid");

        expect(nodes.takeChangedPieces()).toEqual([]);
      });

      for (
        const [what, given] of [
          ["is not clean", { status: "invalid" }],
          ["is not live", { live: false }],
        ] as const
      ) {
        it(`reports a read of a document whose writer names no piece and ${what} as a reason its slice is not vouched for`, () => {
          const taken = snapshotOf({
            reads: [{ id: "of:shared" }],
            unattributed: [{
              writes: "of:shared",
              reads: [{ id: "of:source" }],
              ...given,
            }],
          });

          expect(sliceOf(taken, "space")).toEqual({
            key: "space",
            unvouched: ["unattributed-writer"],
            reads: [{ ...rootRead("of:shared", "space"), derived: true }],
            vouches: ["computed:out"],
            vouchPaths: { "computed:out": [[]] },
            decides: [],
            superseded: [],
          });
        });
      }
    });

    describe("the paths a vouch names", () => {
      it("are the paths the computation declares it writes the document at", () => {
        const taken = snapshotOf({ written: ["value", "out"] });

        expect(sliceOf(taken, "space")?.vouchPaths).toEqual({
          "computed:out": [["value", "out"]],
        });
      });
    });

    describe("a write in another space", () => {
      it("keeps every slice of the piece from being vouched for, and is neither among its writes nor vouched for", () => {
        const taken = snapshotOf({
          foreignWrite: "of:far",
          instances: [{ key: user }],
        });

        expect(taken.unvouched).toEqual(["foreign-write"]);
        expect(taken.writes).toEqual(["computed:out"]);
        expect(sliceOf(taken, user)?.vouches).toEqual(["computed:out"]);
        expect(sliceOf(taken, user)?.decides).toEqual([
          { id: "computed:out", scopeKey: "space" },
        ]);
      });

      it("is not vouched for by a run with no fan-out state", () => {
        const taken = snapshotOf({ foreignWrite: "of:far" });

        expect(taken.unvouched).toEqual(["foreign-write"]);
        expect(sliceOf(taken, "space")?.vouches).toEqual(["computed:out"]);
        expect(snapshotOf().unvouched).toEqual([]);
      });
    });

    describe("a read of the output of a piece that is not started", () => {
      it("is reported for a read of a derived document no registered computation writes", () => {
        expect(snapshotOf({ reads: [{ id: "computed:far" }] }).readsUnstarted)
          .toBe(true);
      });

      it("is not reported for a read of the piece's own derived document", () => {
        expect(snapshotOf({ reads: [{ id: "computed:out" }] }).readsUnstarted)
          .toBe(false);
      });

      it("is not reported for a read of a derived document a computation of another piece writes, which is reported as derived", () => {
        const taken = snapshotOf({
          reads: [{ id: "computed:theirs" }],
          attributed: ["computed:theirs"],
        });

        expect(taken.readsUnstarted).toBe(false);
        expect(sliceOf(taken, "space")?.reads).toEqual([
          { ...rootRead("computed:theirs", "space"), derived: true },
        ]);
        expect(sliceOf(taken, "space")?.unvouched).toEqual([]);
      });

      it("is not reported for a read of a document that is no derived one", () => {
        expect(snapshotOf({ reads: [{ id: "of:input" }] }).readsUnstarted)
          .toBe(false);
      });
    });

    describe("the scope of the piece's root", () => {
      it("is the space for a piece registered under the space's instance of its result document", () => {
        expect(snapshotOf().rootScope).toBe("space");
      });

      it("is the user's for a piece registered under a user's instance", () => {
        expect(snapshotOf({ root: user }).rootScope).toBe("user");
      });

      it("is the session's for a piece registered under a session's instance", () => {
        expect(snapshotOf({ root: session }).rootScope).toBe("session");
      });

      it("keeps no slice of the piece from being vouched for", () => {
        const taken = snapshotOf({
          root: session,
          instances: [{ key: session }],
        });

        expect(taken.unvouched).toEqual([]);
        expect(sliceOf(taken, session)?.unvouched).toEqual([]);
      });
    });

    describe("the slices it names", () => {
      it("are none for a piece whose one computation is registered and not live", () => {
        const taken = snapshotOf({ live: false, reads: [{ id: "of:input" }] });

        expect(taken.slices).toEqual([]);
        expect(taken.writes).toEqual(["computed:out"]);
      });

      it("are the `space` slice alone for a live computation with no fan-out state", () => {
        const taken = snapshotOf({ reads: [{ id: "of:input" }] });

        expect(taken.slices.map(({ key }) => key)).toEqual(["space"]);
      });

      it("are the viewers' slices, and no `space` slice, for a live computation that ran at viewers' instances alone", () => {
        const taken = snapshotOf({
          instances: [{ key: user }, { key: bobUser, identity: BOB }],
        });

        expect(taken.slices.map(({ key }) => key)).toEqual([user, bobUser]);
      });
    });

    it("reports the `space` slice of a piece with a live computation that is invalid as not clean, and vouches for nothing", () => {
      const taken = snapshotOf({ status: "invalid" });

      expect(sliceOf(taken, "space")).toEqual({
        key: "space",
        unvouched: ["not-clean"],
        reads: [],
        vouches: [],
        vouchPaths: {},
        decides: [],
        superseded: [],
      });
    });

    it("vouches for a clean instance of a computation whose status is invalid for another instance", () => {
      const taken = snapshotOf({
        status: "invalid",
        instances: [{ key: user }, { key: bobUser, identity: BOB }],
        clean: [user],
      });

      expect(sliceOf(taken, user)).toEqual({
        key: user,
        unvouched: [],
        reads: [],
        vouches: ["computed:out"],
        vouchPaths: { "computed:out": [[]] },
        decides: [{ id: "computed:out", scopeKey: "space" }],
        superseded: [],
      });
      expect(sliceOf(taken, bobUser)?.unvouched).toEqual(["not-clean"]);
    });

    it("reports the slice of a stale instance as not clean, and vouches for what the clean one wrote", () => {
      const taken = snapshotOf({
        instances: [{ key: user }, { key: bobUser, identity: BOB }],
        clean: [user],
      });

      expect(sliceOf(taken, bobUser)).toEqual({
        key: bobUser,
        unvouched: ["not-clean"],
        reads: [],
        vouches: [],
        vouchPaths: {},
        decides: [],
        superseded: [],
      });
      expect(sliceOf(taken, user)?.unvouched).toEqual([]);
      expect(
        taken.slices.filter((slice) =>
          slice.vouches.length > 0 || slice.decides.length > 0
        ).map((slice) => slice.key),
      ).toEqual([user]);
    });

    it("names an instance at another key as decided in the slice of the run that changed it last, and as superseded in a slice whose run came before", () => {
      // Both viewers' runs write the instance at the space's key, and
      // Bob's changed it after Alice's ran: it holds what Bob's run wrote.

      const taken = snapshotOf({
        instances: [{ key: user }, { key: bobUser, identity: BOB }],
        changed: { at: "space", by: bobUser },
      });

      expect(sliceOf(taken, bobUser)?.decides).toEqual([
        { id: "computed:out", scopeKey: "space" },
      ]);
      expect(sliceOf(taken, bobUser)?.superseded).toEqual([]);
      expect(sliceOf(taken, user)?.decides).toEqual([]);
      expect(sliceOf(taken, user)?.superseded).toEqual([
        { id: "computed:out", scopeKey: "space" },
      ]);
      expect(sliceOf(taken, user)?.vouches).toEqual(["computed:out"]);
    });
  });
});
