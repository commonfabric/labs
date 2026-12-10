import { expect } from "@std/expect";
import { valueEqual } from "@commonfabric/data-model";
import { Identity } from "@commonfabric/identity";
import { getLogger } from "@commonfabric/logger";
import { resolveScopeKey, type ScopeKey } from "@commonfabric/memory/v2";
import { waitForCellValue } from "@commonfabric/integration/wait-for-cell-value";
import {
  judgeCurrencyRoots,
  selectCurrencyPiece,
  selectCurrencyWriters,
} from "@commonfabric/memory/v2/currency-index";
import * as Engine from "@commonfabric/memory/v2/engine";
import type * as MemoryV2Server from "@commonfabric/memory/v2/server";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";
import { clock } from "@commonfabric/test-support/fake-clock";

import { spy, stub } from "@std/testing/mock";
import { ExecutorHost } from "../../src/executor/host.ts";
import { DEFAULT_CURRENCY_EPOCH } from "../../src/executor/space-server.ts";
import { readWatermarkSeq } from "../../src/executor/watermark-engine.ts";
import type { CurrencyIndexMode } from "../../src/executor/store-currency.ts";
import type { RuntimeProgram } from "../../src/harness/types.ts";
import type { NormalizedFullLink } from "../../src/link-types.ts";
import { rawMetaWriteAuthorization } from "../../src/meta-seam.ts";
import { RELEASED_AT_HEADER } from "../../src/pattern-release-time.ts";
import { getPieceReconciliation } from "../../src/piece-reconciliation.ts";
import { Runtime } from "../../src/runtime.ts";
import type { ReconcileOutcome } from "../../src/source-reconciler.ts";
import type { MemorySpace } from "../../src/storage/interface.ts";
import { EmulatedStorageManager } from "../../src/storage/v2-emulate.ts";
import { newSharedServer } from "../memory-v2-test-utils.ts";
import { ArrivalLog, awaitEach } from "../support/serving-waits.ts";
import { sessionDemandOf } from "../support/session-demand.ts";

const spaceSigner = await Identity.fromPassphrase(
  "space-server currency space",
);
const space = spaceSigner.did() as MemorySpace;
const serviceSigner = await Identity.fromPassphrase(
  "space-server currency service",
);
const setupSigner = await Identity.fromPassphrase(
  "space-server currency setup",
);
const aliceSigner = await Identity.fromPassphrase(
  "space-server currency alice",
);
const bobSigner = await Identity.fromPassphrase(
  "space-server currency bob",
);

// A piece with one derived output, `out`, three times its `value`.
const TRIPLER_PROGRAM: RuntimeProgram = {
  main: "/main.tsx",
  files: [{
    name: "/main.tsx",
    contents: [
      "import { computed, pattern } from 'commonfabric';",
      "",
      "export default pattern<{ value: number }, { out: number }>(",
      "  ({ value }) => ({ out: computed(() => value * 3) }),",
      ");",
    ].join("\n"),
  }],
};

// A piece with one derived output, `plus`, one more than the `out` it reads
// from another piece's result.
const READER_PROGRAM: RuntimeProgram = {
  main: "/main.tsx",
  files: [{
    name: "/main.tsx",
    contents: [
      "import { computed, pattern } from 'commonfabric';",
      "",
      "export default pattern<{ from: number }, { plus: number }>(",
      "  ({ from }) => ({ plus: computed(() => from + 1) }),",
      ");",
    ].join("\n"),
  }],
};

// A piece with one derived output, `out`, four times its `value`.
const QUADRUPLER_PROGRAM: RuntimeProgram = {
  main: "/main.tsx",
  files: [{
    name: "/main.tsx",
    contents: [
      "import { computed, pattern } from 'commonfabric';",
      "",
      "export default pattern<{ value: number }, { out: number }>(",
      "  ({ value }) => ({ out: computed(() => value * 4) }),",
      ");",
    ].join("\n"),
  }],
};

// A piece with a handler and no computation: `add` appends to `notes`.
const NOTES_PROGRAM: RuntimeProgram = {
  main: "/main.tsx",
  files: [{
    name: "/main.tsx",
    contents: [
      "import { handler, pattern, type Stream, Writable } from 'commonfabric';",
      "const add = handler<{ text: string }, { notes: Writable<string[]> }>(",
      "  (event, { notes }) => { notes.push(event.text); },",
      ");",
      "export default pattern<",
      "  { n?: number },",
      "  { notes: string[]; add: Stream<{ text: string }> }",
      ">(() => {",
      "  const notes = new Writable<string[]>([]).for('notes');",
      "  return { notes, add: add({ notes }) };",
      "});",
    ].join("\n"),
  }],
};

// A piece with a handler and no computation, other than `NOTES_PROGRAM`:
// `add` prepends to `notes`.
const PREPENDING_NOTES_PROGRAM: RuntimeProgram = {
  main: "/main.tsx",
  files: [{
    name: "/main.tsx",
    contents: [
      "import { handler, pattern, type Stream, Writable } from 'commonfabric';",
      "const add = handler<{ text: string }, { notes: Writable<string[]> }>(",
      "  (event, { notes }) => { notes.set([event.text, ...notes.get()]); },",
      ");",
      "export default pattern<",
      "  { n?: number },",
      "  { notes: string[]; add: Stream<{ text: string }> }",
      ">(() => {",
      "  const notes = new Writable<string[]>([]).for('notes');",
      "  return { notes, add: add({ notes }) };",
      "});",
    ].join("\n"),
  }],
};

// A piece with a handler and no computation that owns a per-session cell
// with an object default: `retitle` sets the session's `draft`.
const DRAFT_NOTES_PROGRAM: RuntimeProgram = {
  main: "/main.tsx",
  files: [{
    name: "/main.tsx",
    contents: [
      "import { handler, pattern, type Stream, Writable } from 'commonfabric';",
      "interface Draft { title: string }",
      "const EMPTY_DRAFT: Draft = { title: '' };",
      "const retitle = handler<{ title: string }, { draft: Writable<Draft> }>(",
      "  (event, { draft }) => { draft.set({ title: event.title }); },",
      ");",
      "export default pattern<",
      "  { n?: number },",
      "  { draft: Writable<Draft>; retitle: Stream<{ title: string }> }",
      ">(() => {",
      "  const draft = new Writable.perSession<Draft>(EMPTY_DRAFT);",
      "  return { draft, retitle: retitle({ draft }) };",
      "});",
    ].join("\n"),
  }],
};

// A piece whose `labels` joins the names its map's elements hold. Each
// element is a piece with no computation of its own, written by the map.
const CHIPS_PROGRAM: RuntimeProgram = {
  main: "/main.tsx",
  files: [{
    name: "/main.tsx",
    contents: [
      "import { computed, pattern } from 'commonfabric';",
      "const Chip = pattern<{ name: string }, { name: string }>(",
      "  ({ name }) => ({ name }),",
      ");",
      "export default pattern<",
      "  { names: { name: string }[] },",
      "  { chips: { name: string }[]; labels: string }",
      ">(({ names }) => {",
      "  const chips = names.map((each) => Chip({ name: each.name }));",
      "  return {",
      "    chips,",
      "    labels: computed(() => chips.map((chip) => chip.name).join(',')),",
      "  };",
      "});",
    ].join("\n"),
  }],
};

// A piece with no computation of its own that instantiates another, which
// derives `doubled`.
const WRAPPER_PROGRAM: RuntimeProgram = {
  main: "/main.tsx",
  files: [{
    name: "/main.tsx",
    contents: [
      "import { computed, pattern } from 'commonfabric';",
      "const Inner = pattern<{ value: number }, { doubled: number }>(",
      "  ({ value }) => ({ doubled: computed(() => value * 2) }),",
      ");",
      "export default pattern<",
      "  { value: number },",
      "  { inner: { doubled: number } }",
      ">(({ value }) => ({ inner: Inner({ value }) }));",
    ].join("\n"),
  }],
};

// A piece that owns a per-session cell with a default, as a draft a viewer
// types into is.
const DRAFT_PROGRAM: RuntimeProgram = {
  main: "/main.tsx",
  files: [{
    name: "/main.tsx",
    contents: [
      "import { computed, pattern, Writable } from 'commonfabric';",
      "interface Draft { title: string; members: string }",
      "const EMPTY_DRAFT: Draft = { title: '', members: '' };",
      "export default pattern<",
      "  { n?: number },",
      "  { draft: Writable<Draft>; echo: string }",
      ">(() => {",
      "  const draft = new Writable.perSession<Draft>(EMPTY_DRAFT);",
      "  return { draft, echo: computed(() => 'echo:' + draft.get().title) };",
      "});",
    ].join("\n"),
  }],
};

/**
 * A piece that owns a per-session note with a scalar default, beside a
 * derived output that reads none of it, as a board with a per-session field
 * a viewer types into is.
 */
const NOTE_PROGRAM: RuntimeProgram = {
  main: "/main.tsx",
  files: [{
    name: "/main.tsx",
    contents: [
      "import { computed, pattern, Writable } from 'commonfabric';",
      "export default pattern<",
      "  { n: number },",
      "  { note: Writable<string>; doubled: number }",
      ">(({ n }) => {",
      "  const note = new Writable.perSession<string>('');",
      "  return { note, doubled: computed(() => n * 2) };",
      "});",
    ].join("\n"),
  }],
};

/**
 * A piece whose per-session `note`, with a scalar default, is the output of a
 * computation.
 */
const COMPUTED_NOTE_PROGRAM: RuntimeProgram = {
  main: "/main.tsx",
  files: [{
    name: "/main.tsx",
    contents: [
      "import {",
      "  computed,",
      "  type Default,",
      "  lift,",
      "  pattern,",
      "  type PerSession,",
      "} from 'commonfabric';",
      "const noteOf = lift(",
      "  (n: number): PerSession<Default<string, ''>> => 'n is ' + n,",
      ");",
      "export default pattern<",
      "  { n: number },",
      "  { note: string; doubled: number }",
      ">(({ n }) => ({ note: noteOf(n), doubled: computed(() => n * 2) }));",
    ].join("\n"),
  }],
};

/**
 * A piece that encloses another whose result is each session's own: the
 * inner pattern is instantiated at the session's scope, so every session
 * holds an instance of its result document.
 */
const NESTED_PROGRAM: RuntimeProgram = {
  main: "/main.tsx",
  files: [{
    name: "/main.tsx",
    contents: [
      "import { computed, pattern } from 'commonfabric';",
      "const Inner = pattern<{ value: number }, { doubled: number }>(",
      "  ({ value }) => ({ doubled: computed(() => value * 2) }),",
      ");",
      "export default pattern<",
      "  { value: number },",
      "  { inner: { doubled: number }; tripled: number }",
      ">(({ value }) => ({",
      "  inner: Inner.asScope('session')({ value }),",
      "  tripled: computed(() => value * 3),",
      "}));",
    ].join("\n"),
  }],
};

/**
 * A piece that encloses another in the space, each with one derived output
 * from an input of its own: the outer piece's start instantiates the inner
 * one, and a change to `extra` is a change to the outer piece alone.
 */
const ENCLOSING_PROGRAM: RuntimeProgram = {
  main: "/main.tsx",
  files: [{
    name: "/main.tsx",
    contents: [
      "import { computed, pattern } from 'commonfabric';",
      "const Inner = pattern<{ value: number }, { doubled: number }>(",
      "  ({ value }) => ({ doubled: computed(() => value * 2) }),",
      ");",
      "export default pattern<",
      "  { value: number; extra: number },",
      "  { inner: { doubled: number }; tripled: number }",
      ">(({ value, extra }) => ({",
      "  inner: Inner({ value }),",
      "  tripled: computed(() => extra * 3),",
      "}));",
    ].join("\n"),
  }],
};

/**
 * A piece that encloses another and hands it no input: the inner piece derives
 * `doubled` from a cell of its own, `n`, so its stored argument holds no link
 * into the outer piece, and a load of the inner piece's root finds no piece
 * that encloses it.
 */
const UNLINKED_ENCLOSING_PROGRAM: RuntimeProgram = {
  main: "/main.tsx",
  files: [{
    name: "/main.tsx",
    contents: [
      "import { computed, pattern, Writable } from 'commonfabric';",
      "const Inner = pattern<",
      "  Record<string, never>,",
      "  { n: Writable<number>; doubled: number }",
      ">(() => {",
      "  const n = Writable.of<number>(2);",
      "  return { n, doubled: computed(() => n.get() * 2) };",
      "});",
      "export default pattern<",
      "  { extra: number },",
      "  { inner: { n: number; doubled: number }; tripled: number }",
      ">(({ extra }) => ({",
      "  inner: Inner({}),",
      "  tripled: computed(() => extra * 3),",
      "}));",
    ].join("\n"),
  }],
};

/**
 * A piece with one derived output, `items`, a list of two rows computed from
 * its `value`. The lift writes each row through `Writable.for(...).set()`,
 * which stores it as a document of its own that carries neither a back-link
 * nor a pattern pointer.
 */
const LIST_PROGRAM: RuntimeProgram = {
  main: "/main.tsx",
  files: [{
    name: "/main.tsx",
    contents: [
      "import { lift, pattern, Writable } from 'commonfabric';",
      "type Row = { n: number };",
      "const rowsOf = lift((value: number): Row[] => {",
      "  const rows: unknown[] = [];",
      "  for (const factor of [1, 2]) {",
      "    rows.push(Writable.for<Row>(`row ${factor}`).set({ n: value * factor }));",
      "  }",
      "  return rows as Row[];",
      "});",
      "export default pattern<{ value: number }, { items: Row[] }>(",
      "  ({ value }) => ({ items: rowsOf(value) }),",
      ");",
    ].join("\n"),
  }],
};

/**
 * One demanded document: a watch root, or a document a selector reaches, at
 * the space's instance unless `scopeKey` names another, demanded by the
 * session `viewer` of alice unless `session` names another session or
 * `principal` another viewer.
 */
type Demanded = {
  link: NormalizedFullLink;
  root: boolean;
  scopeKey?: ScopeKey;
  session?: string;
  principal?: string;
};

/** The epoch the hosts of these tests record under. */
const EPOCH = "test-epoch";

/** How many warnings the serving loop has logged under `key`. */
const warnings = (key: string): number =>
  getLogger("space-server").countsByKey[key]?.warn ?? 0;

describe("SpaceServer", () => {
  let server: MemoryV2Server.Server;
  let host: ExecutorHost | undefined;
  let servingRuntime: Runtime | undefined;
  let cycles: ArrivalLog<unknown>;
  let demanded: Demanded[];

  /**
   * What following a piece's origin answers on each serving runtime made
   * from here on, or `undefined` to follow origins for real.
   */
  let followOutcome: ReconcileOutcome | undefined;

  /** The pieces whose origin a serving runtime followed, and whether each ran. */
  let follows: Array<{ id: string; running: boolean }>;

  /**
   * The pattern identity a serving runtime's patterns route advertises for
   * any origin a real follow asks about, or `undefined` to fetch as usual.
   */
  let advertised: string | undefined;

  /**
   * The release time that patterns route states beside `advertised`, as its
   * header carries it, or `undefined` to state none.
   */
  let releasedAt: string | undefined;
  const opened: { runtime: Runtime; manager: EmulatedStorageManager }[] = [];

  /** A runtime over the shared server, acting for `as`, that runs nothing. */
  const openRuntime = (as: Identity): Runtime => {
    const manager = EmulatedStorageManager.connectTo(server, { as });
    const runtime = new Runtime({
      apiUrl: new URL(import.meta.url),
      storageManager: manager,
      experimental: { serverExecution: false },
    });
    opened.push({ runtime, manager });
    return runtime;
  };

  /** Disposes the runtime `openRuntime()` returned last. */
  const closeLastRuntime = async () => {
    const { runtime, manager } = opened.pop()!;
    await runtime.dispose();
    await manager.close();
  };

  beforeEach(() => {
    server = newSharedServer({ subscriptionRefreshDelayMs: 0 });
    servingRuntime = undefined;
    cycles = new ArrivalLog();
    demanded = [];
    followOutcome = undefined;
    follows = [];
    advertised = undefined;
    releasedAt = undefined;
    // The demand is the documents each case names, as one session of alice's
    // demands them.
    (server as { demandForSpace: unknown }).demandForSpace = () =>
      sessionDemandOf(
        demanded.map(({ link, root, scopeKey, session, principal }) => ({
          id: link.id,
          scope: link.scope ?? "space",
          scopeKey: scopeKey ?? "space",
          root,
          identity: {
            principal: principal ?? aliceSigner.did(),
            sessionId: session ?? "viewer",
          },
        })),
      );
  });

  afterEach(async () => {
    await host?.close();
    host = undefined;
    for (const { runtime, manager } of opened.splice(0)) {
      await runtime.dispose();
      await manager.close();
    }
    await server.close();
  });

  /**
   * A host serving the space, keeping the currency index as `mode` says and
   * under `epoch`, or with no epoch named where it is `null`.
   */
  const newHost = (
    mode: CurrencyIndexMode | undefined,
    epoch: string | null = EPOCH,
  ): ExecutorHost =>
    new ExecutorHost({
      server,
      serviceIdentity: serviceSigner.did(),
      createRuntime: () => {
        const manager = EmulatedStorageManager.connectTo(server, {
          as: serviceSigner,
        });
        const runtime = new Runtime({
          apiUrl: new URL(import.meta.url),
          storageManager: manager,
          servingPosture: true,
          experimental: { serverExecution: true },
          fetch: (input, init) => {
            const url = new URL(input instanceof Request ? input.url : input);
            return advertised !== undefined &&
                url.searchParams.has("identity")
              ? Promise.resolve(
                new Response(
                  advertised,
                  releasedAt === undefined
                    ? undefined
                    : { headers: { [RELEASED_AT_HEADER]: releasedAt } },
                ),
              )
              : fetch(input, init);
          },
        });
        servingRuntime = runtime;
        const reconcile = runtime.sourceReconciler.reconcile.bind(
          runtime.sourceReconciler,
        );
        stub(runtime.sourceReconciler, "reconcile", (cell, ...rest) => {
          follows.push({
            id: cell.getAsNormalizedFullLink().id,
            running: runtime.runner.isRunning(cell),
          });
          return followOutcome === undefined
            ? reconcile(cell, ...rest)
            : Promise.resolve(followOutcome);
        });
        return Promise.resolve({
          runtime,
          dispose: async () => {
            await runtime.dispose();
            await manager.close();
          },
        });
      },
      policy: {
        idleParkMs: 600_000,
        ...(mode !== undefined && { currencyIndex: mode }),
        ...(mode !== undefined && epoch !== null &&
          { currencyEpoch: epoch }),
      },
      onWaveCycle: cycles.record,
    });

  /**
   * Makes `documents` the space's whole demand, once the host serves the
   * space, and has its serving loop read it.
   */
  const demand = async (...documents: Demanded[]) => {
    await awaitEach(cycles, () => host?.spaceServer(space) !== undefined);
    demanded = documents;
    host!.spaceServer(space)!.noteDemandChanged();
  };

  /** Whether the serving runtime runs the piece rooted at `root`. */
  const serves = (root: NormalizedFullLink) =>
    servingRuntime?.runner.isRunning(servingRuntime.getCellFromLink(root)) ===
      true;

  /** What the currency index holds of the piece rooted at `root`. */
  const recordOf = async (root: NormalizedFullLink) =>
    selectCurrencyPiece(await server.engineForSpace(space), {
      piece: root.id,
    });

  /** Resolves once the serving loop is at rest with its records stored. */
  const settled = async () => {
    await host!.whenQuiescent();
  };

  /**
   * Sets up the tripler with `value` 2 as a runtime that then stops it, so
   * the store holds `out` as 6 with nothing running. Returns its root and
   * the document that holds `out`.
   */
  const setUpTripler = async (origin?: string): Promise<
    { root: NormalizedFullLink; out: NormalizedFullLink; identity: string }
  > => {
    const setup = openRuntime(setupSigner);
    const compiled = await setup.patternManager.compilePattern(
      TRIPLER_PROGRAM,
      { space },
    );
    const argument = setup.getCell<{ value: number }>(
      space,
      "currency tripler argument",
      compiled.argumentSchema,
    );
    const result = setup.getCell<{ out: number }>(
      space,
      "currency tripler result",
      compiled.resultSchema,
    );
    const tx = setup.edit();
    argument.withTx(tx).set({ value: 2 });
    setup.run(
      tx,
      compiled,
      argument,
      result,
      origin === undefined ? undefined : { sourceOrigin: origin },
    );
    expect((await tx.commit().settled).error).toBeUndefined();
    await result.pull();
    const out = result.key("out").resolveAsCell().getAsNormalizedFullLink();
    const identity = setup.patternManager.getArtifactEntryRef(compiled)!
      .identity;
    setup.runner.stop(result);
    await setup.idle();
    await setup.storageManager.synced();
    await closeLastRuntime();
    return {
      root: result.getAsNormalizedFullLink(),
      out: { ...out, path: [] } as NormalizedFullLink,
      identity,
    };
  };

  /** Sets the tripler's `value`, as a runtime that runs nothing. */
  const setValue = async (value: number) => {
    const writer = openRuntime(setupSigner);
    const argument = writer.getCell<{ value: number }>(
      space,
      "currency tripler argument",
      { type: "object", properties: { value: { type: "number" } } },
    );
    await argument.sync();
    const tx = writer.edit();
    argument.withTx(tx).key("value").set(value);
    expect((await tx.commit().settled).error).toBeUndefined();
    await writer.storageManager.synced();
    await closeLastRuntime();
  };

  /** Sets the list piece's `value`, as a runtime that runs nothing. */
  const setListValue = async (value: number) => {
    const writer = openRuntime(setupSigner);
    const argument = writer.getCell<{ value: number }>(
      space,
      "currency list argument",
      { type: "object", properties: { value: { type: "number" } } },
    );
    await argument.sync();
    const tx = writer.edit();
    argument.withTx(tx).key("value").set(value);
    expect((await tx.commit().settled).error).toBeUndefined();
    await writer.storageManager.synced();
    await closeLastRuntime();
  };

  /** Resolves with the tripler's stored `out` once it is `expected`. */
  const outIs = async (expected: number) => {
    const reader = openRuntime(aliceSigner);
    const result = reader.getCell<{ out: number }>(
      space,
      "currency tripler result",
      { type: "object", properties: { out: { type: "number" } } },
    );
    await result.sync();
    await waitForCellValue(
      reader,
      result.key("out"),
      (out: number | undefined) => out === expected,
      { stuckLabel: `the tripler's \`out\` to be ${expected}` },
    );
    await closeLastRuntime();
  };

  let touches = 0;

  /** Commits a write to a document no piece reads. */
  const touchSpace = async () => {
    const writer = openRuntime(setupSigner);
    const cell = writer.getCell<number>(space, "currency touch", {
      type: "number",
    });
    await cell.sync();
    const tx = writer.edit();
    cell.withTx(tx).set(++touches);
    expect((await tx.commit().settled).error).toBeUndefined();
    await writer.storageManager.synced();
    await closeLastRuntime();
  };

  /**
   * Moves the pattern pointer of the piece rooted at `root` to the pattern
   * `program` compiles to, as a runtime that runs nothing.
   */
  const movePatternPointer = async (
    root: NormalizedFullLink,
    program: RuntimeProgram,
  ) => {
    const writer = openRuntime(setupSigner);
    const compiled = await writer.patternManager.compilePattern(
      program,
      { space },
    );
    const ref = writer.patternManager.getArtifactEntryRef(compiled)!;
    const cell = writer.getCellFromLink(root);
    await cell.sync();
    const tx = writer.edit();
    cell.withTx(tx).setMetaRaw(
      "patternIdentity",
      { identity: ref.identity, symbol: ref.symbol },
      rawMetaWriteAuthorization,
    );
    expect((await tx.commit().settled).error).toBeUndefined();
    await writer.storageManager.synced();
    await closeLastRuntime();
  };

  /**
   * Serves the tripler until it has settled with `out` demanded, then parks
   * the space, so the next tenure starts from what the first one recorded.
   */
  const serveAndPark = async (
    piece: { root: NormalizedFullLink; out: NormalizedFullLink },
  ) => {
    await demand(
      { link: piece.root, root: true },
      { link: piece.out, root: false },
    );
    await awaitEach(cycles, () => serves(piece.root));
    await settled();
    await host!.spaceServer(space)!.park("test-park");
  };

  describe("instance members", () => {
    describe("serving a session's own watches", () => {
      it("judges servable a settled piece that a session watches through its result schema, and finds no false judgment, under `record`", async () => {
        // The demand here is the memory server's own reading of a client's
        // watches, where every other case hands the loop its rows.

        delete (server as { demandForSpace?: unknown }).demandForSpace;
        host = newHost("record");
        const manager = EmulatedStorageManager.connectTo(server, {
          as: aliceSigner,
        });
        const alice = new Runtime({
          apiUrl: new URL(import.meta.url),
          storageManager: manager,
          experimental: { serverExecution: true },
        });
        opened.push({ runtime: alice, manager });
        const compiled = await alice.patternManager.compilePattern(
          TRIPLER_PROGRAM,
          { space },
        );
        const argument = alice.getCell<{ value: number }>(
          space,
          "currency watched argument",
          compiled.argumentSchema,
        );
        const result = alice.getCell<{ out: number }>(
          space,
          "currency watched result",
          compiled.resultSchema,
        );
        await argument.sync();
        await result.sync();
        const tx = alice.edit();
        argument.withTx(tx).set({ value: 2 });
        alice.run(tx, compiled, argument, result);
        expect((await tx.commit().settled).error).toBeUndefined();
        const cancel = result.sink(() => {});
        const root = result.getAsNormalizedFullLink();
        await awaitEach(
          cycles,
          () => host!.stats().currency.recordsStored > 0 && serves(root),
        );
        await settled();
        expect(await recordOf(root)).toEqual({ mark: 0, epoch: EPOCH });
        await host.spaceServer(space)!.park("test-park");

        await touchSpace();
        await awaitEach(cycles, () => serves(root));
        await settled();

        // The session's watches make a root of the argument as well as of the
        // result, and both lead to the piece.
        expect(host.stats().currency.servable).toBeGreaterThan(0);
        expect(host.stats().currency.falseClean).toBe(0);
        cancel();
      });

      it("leaves unstarted a settled piece that a session watches through its result schema, under `skip`", async () => {
        delete (server as { demandForSpace?: unknown }).demandForSpace;
        host = newHost("skip");
        const manager = EmulatedStorageManager.connectTo(server, {
          as: aliceSigner,
        });
        const alice = new Runtime({
          apiUrl: new URL(import.meta.url),
          storageManager: manager,
          experimental: { serverExecution: true },
        });
        opened.push({ runtime: alice, manager });
        const compiled = await alice.patternManager.compilePattern(
          TRIPLER_PROGRAM,
          { space },
        );
        const argument = alice.getCell<{ value: number }>(
          space,
          "currency skipped argument",
          compiled.argumentSchema,
        );
        const result = alice.getCell<{ out: number }>(
          space,
          "currency skipped result",
          compiled.resultSchema,
        );
        await argument.sync();
        await result.sync();
        const tx = alice.edit();
        argument.withTx(tx).set({ value: 2 });
        alice.run(tx, compiled, argument, result);
        expect((await tx.commit().settled).error).toBeUndefined();
        const cancel = result.sink(() => {});
        const root = result.getAsNormalizedFullLink();
        await awaitEach(
          cycles,
          () => host!.stats().currency.recordsStored > 0 && serves(root),
        );
        await settled();
        await host.spaceServer(space)!.park("test-park");

        await touchSpace();
        await awaitEach(
          cycles,
          () => host!.stats().currency.servedFromStore > 0,
        );
        await settled();

        expect(serves(root)).toBe(false);
        expect(host.stats().currency.rearmed).toBe(0);
        cancel();
      });

      it("leaves unstarted a settled piece that encloses one whose result is the session's own, under `skip`", async () => {
        // The session watches the outer piece through its result schema,
        // which reaches the session's instance of the inner piece's result.

        delete (server as { demandForSpace?: unknown }).demandForSpace;
        host = newHost("skip");
        const manager = EmulatedStorageManager.connectTo(server, {
          as: aliceSigner,
        });
        const alice = new Runtime({
          apiUrl: new URL(import.meta.url),
          storageManager: manager,
          experimental: { serverExecution: true },
        });
        opened.push({ runtime: alice, manager });
        const compiled = await alice.patternManager.compilePattern(
          NESTED_PROGRAM,
          { space },
        );
        const argument = alice.getCell<{ value: number }>(
          space,
          "currency nested argument",
          compiled.argumentSchema,
        );
        const result = alice.getCell<
          { inner: { doubled: number }; tripled: number }
        >(
          space,
          "currency nested result",
          compiled.resultSchema,
        );
        await argument.sync();
        await result.sync();
        const tx = alice.edit();
        argument.withTx(tx).set({ value: 2 });
        alice.run(tx, compiled, argument, result);
        expect((await tx.commit().settled).error).toBeUndefined();
        const cancel = result.sink(() => {});
        const root = result.getAsNormalizedFullLink();
        await awaitEach(
          cycles,
          () => host!.stats().currency.recordsStored > 0 && serves(root),
        );
        await waitForCellValue(
          alice,
          result.key("inner").key("doubled"),
          (doubled: number | undefined) => doubled === 4,
          { stuckLabel: "the inner piece's `doubled` to be 4" },
        );
        await settled();
        expect(host.stats().currency.unvouched).toEqual({});
        await host.spaceServer(space)!.park("test-park");

        await touchSpace();
        await awaitEach(
          cycles,
          () => host!.stats().currency.servedFromStore > 0,
        );
        await settled();

        expect(serves(root)).toBe(false);
        expect(host.stats().currency.falseClean).toBe(0);
        cancel();
      });
    });

    describe("noteDemandChanged()", () => {
      it("records nothing of a piece it starts where the policy keeps no currency index", async () => {
        host = newHost(undefined);
        const piece = await setUpTripler();
        await demand(
          { link: piece.root, root: true },
          { link: piece.out, root: false },
        );

        await awaitEach(cycles, () => serves(piece.root));
        await settled();

        expect(await recordOf(piece.root)).toBeUndefined();
        expect(host.stats().currency).toEqual({
          recordsStored: 0,
          unvouched: {},
          judged: 0,
          servable: 0,
          refused: {},
          servedFromStore: 0,
          plainRoots: 0,
          rearmed: 0,
          indexWakes: 0,
          expiryWakes: 0,
          carried: 0,
          carriedRefused: 0,
          heldUpstream: 0,
          upstreamAbandoned: 0,
          falseClean: 0,
          falseCleanUndecided: 0,
          pathSpared: 0,
          pathWhole: {},
          pathRowsWhole: {},
          pathRowsShortened: 0,
          pathBytes: 0,
          advancePathMicros: 0,
        });
      });

      it("records clean a piece that settled, under `record`", async () => {
        host = newHost("record");
        const piece = await setUpTripler();
        await demand(
          { link: piece.root, root: true },
          { link: piece.out, root: false },
        );

        await awaitEach(cycles, () => serves(piece.root));
        await settled();

        expect(await recordOf(piece.root)).toEqual({ mark: 0, epoch: EPOCH });
        expect(host.stats().currency.servable).toBe(0);
      });

      it("starts a piece the store could serve, counts it, and finds no false judgment, under `record`", async () => {
        host = newHost("record");
        const piece = await setUpTripler();
        await serveAndPark(piece);

        await touchSpace();
        await awaitEach(cycles, () => serves(piece.root));
        await settled();

        expect(host.stats().currency.servable).toBe(1);
        expect(host.stats().currency.servedFromStore).toBe(0);
        expect(host.stats().currency.falseClean).toBe(0);
      });

      it("records under the default epoch, and leaves unstarted a piece recorded under it, under `skip` with no epoch named", async () => {
        host = newHost("skip", null);
        const piece = await setUpTripler();
        await serveAndPark(piece);
        expect(await recordOf(piece.root)).toEqual({
          mark: 0,
          epoch: DEFAULT_CURRENCY_EPOCH,
        });

        await touchSpace();
        await awaitEach(
          cycles,
          () => host!.stats().currency.servedFromStore === 1,
        );
        await settled();

        expect(serves(piece.root)).toBe(false);
        await outIs(6);
      });

      it("starts a piece recorded under another epoch, under `skip` with no epoch named", async () => {
        host = newHost("skip", "earlier-epoch");
        const piece = await setUpTripler();
        await serveAndPark(piece);
        expect(await recordOf(piece.root)).toEqual({
          mark: 0,
          epoch: "earlier-epoch",
        });
        await host.close();

        host = newHost("skip", null);
        await touchSpace();
        await awaitEach(cycles, () => serves(piece.root));
        await settled();

        expect(host.stats().currency.servedFromStore).toBe(0);
        expect(host.stats().currency.refused).toEqual({ "other-epoch": 1 });
      });

      it("leaves unstarted a piece whose record is clean and vouches for what is demanded, under `skip`", async () => {
        host = newHost("skip");
        const piece = await setUpTripler();
        await serveAndPark(piece);

        await touchSpace();
        await awaitEach(
          cycles,
          () => host!.stats().currency.servedFromStore === 1,
        );
        await settled();

        expect(serves(piece.root)).toBe(false);
        await outIs(6);
      });

      it("starts a recorded piece whose input changed while nothing served the space, under `skip`", async () => {
        host = newHost("skip");
        const piece = await setUpTripler();
        await serveAndPark(piece);

        await setValue(5);
        await awaitEach(cycles, () => serves(piece.root));

        expect(host.stats().currency.servedFromStore).toBe(0);
        await outIs(15);
      });

      it("starts a piece left unstarted when an input of it changes, under `skip`", async () => {
        host = newHost("skip");
        const piece = await setUpTripler();
        await serveAndPark(piece);
        await touchSpace();
        await awaitEach(
          cycles,
          () => host!.stats().currency.servedFromStore === 1,
        );
        expect(serves(piece.root)).toBe(false);

        await setValue(5);
        // The watermark, read at the end of each cycle the root is still
        // unstarted in, never reaches the commit that changed the input.
        const engine = await server.engineForSpace(space);
        const changedAt = Engine.serverSeq(engine);
        const covered: number[] = [];
        await awaitEach(cycles, () => {
          if (serves(piece.root)) return true;
          covered.push(readWatermarkSeq(engine));
          return false;
        });

        expect(covered.every((seq) => seq < changedAt)).toBe(true);
        expect(host.stats().currency.rearmed).toBe(1);
        await outIs(15);
      });

      it("starts a recorded piece, and seeds the session, when a session demands an owned cell with an object default it holds no instance of, under `skip`", async () => {
        host = newHost("skip");
        const setup = openRuntime(setupSigner);
        const compiled = await setup.patternManager.compilePattern(
          DRAFT_PROGRAM,
          { space },
        );
        const argument = setup.getCell<{ n?: number }>(
          space,
          "currency draft argument",
          compiled.argumentSchema,
        );
        const result = setup.getCell<{ echo: string }>(
          space,
          "currency draft result",
          compiled.resultSchema,
        );
        const tx = setup.edit();
        argument.withTx(tx).set({ n: 1 });
        setup.run(tx, compiled, argument, result);
        expect((await tx.commit().settled).error).toBeUndefined();
        await result.pull();
        const root = result.getAsNormalizedFullLink();
        const draft = {
          ...result.key("draft" as never).resolveAsCell()
            .getAsNormalizedFullLink(),
          path: [],
        } as NormalizedFullLink;
        setup.runner.stop(result);
        await setup.idle();
        await setup.storageManager.synced();
        await closeLastRuntime();
        const sessionKey = (session: string) =>
          resolveScopeKey("session", {
            principal: aliceSigner.did(),
            sessionId: session,
          });
        const first = [
          { link: root, root: true },
          { link: draft, root: false, scopeKey: sessionKey("viewer") },
        ];
        await demand(...first);
        await awaitEach(
          cycles,
          () => serves(root) && host!.stats().demand.ownedDefaultSeeds > 0,
        );
        await settled();
        await host.spaceServer(space)!.park("test-park");
        await touchSpace();
        await awaitEach(
          cycles,
          () => host!.stats().currency.servedFromStore === 1,
        );
        expect(serves(root)).toBe(false);
        const seeds = host.stats().demand.ownedDefaultSeeds;

        await demand(
          ...first,
          { link: root, root: true, session: "second" },
          {
            link: draft,
            root: false,
            scopeKey: sessionKey("second"),
            session: "second",
          },
        );

        await awaitEach(
          cycles,
          () => host!.stats().demand.ownedDefaultSeeds > seeds,
        );
        expect(serves(root)).toBe(true);
        expect(host.stats().currency.rearmed).toBe(1);
      });

      it("leaves a piece unstarted for a returning viewer whose record another viewer's visit left in place, under `skip`", async () => {
        host = newHost("skip");
        const setup = openRuntime(setupSigner);
        const compiled = await setup.patternManager.compilePattern(
          DRAFT_PROGRAM,
          { space },
        );
        const argument = setup.getCell<{ n?: number }>(
          space,
          "currency viewers argument",
          compiled.argumentSchema,
        );
        const result = setup.getCell<{ echo: string }>(
          space,
          "currency viewers result",
          compiled.resultSchema,
        );
        const tx = setup.edit();
        argument.withTx(tx).set({ n: 1 });
        setup.run(tx, compiled, argument, result);
        expect((await tx.commit().settled).error).toBeUndefined();
        await result.pull();
        const root = result.getAsNormalizedFullLink();
        const documentOf = (key: string) =>
          ({
            ...result.key(key as never).resolveAsCell()
              .getAsNormalizedFullLink(),
            path: [],
          }) as NormalizedFullLink;
        const draft = documentOf("draft");
        const echo = documentOf("echo");
        setup.runner.stop(result);
        await setup.idle();
        await setup.storageManager.synced();
        await closeLastRuntime();

        /** What one session of `principal` demands of the piece. */
        const viewOf = (principal: string): Demanded[] => {
          const identity = { principal, sessionId: "viewer" };
          const session = resolveScopeKey("session", identity);
          return [
            { link: root, root: true, principal },
            { link: draft, root: false, scopeKey: session, principal },
            // The derived document is declared in the space and computed
            // for each session, so a session demands its shared slot, its
            // user's and its own.
            { link: { ...echo, scope: "space" }, root: false, principal },
            {
              link: { ...echo, scope: "user" },
              root: false,
              scopeKey: resolveScopeKey("user", identity),
              principal,
            },
            {
              link: { ...echo, scope: "session" },
              root: false,
              scopeKey: session,
              principal,
            },
          ];
        };
        /** The mark of the piece's slice for the session of `principal`. */
        const sessionMarkOf = async (principal: string) =>
          selectCurrencyPiece(await server.engineForSpace(space), {
            piece: root.id,
            slice: resolveScopeKey("session", {
              principal,
              sessionId: "viewer",
            }),
          })?.mark;

        await demand(...viewOf(aliceSigner.did()));
        await awaitEach(cycles, () => serves(root));
        await settled();
        expect(await sessionMarkOf(aliceSigner.did())).toBe(0);
        await host.spaceServer(space)!.park("test-park");

        // Bob holds no instance of the piece, so his visit starts it.
        demanded = viewOf(bobSigner.did());
        await touchSpace();
        await awaitEach(cycles, () => serves(root));
        await settled();
        expect(await sessionMarkOf(bobSigner.did())).toBe(0);
        expect(await sessionMarkOf(aliceSigner.did())).toBe(0);
        await host.spaceServer(space)!.park("test-park");
        const served = host.stats().currency.servedFromStore;

        demanded = viewOf(aliceSigner.did());
        await touchSpace();

        await awaitEach(
          cycles,
          () => host!.stats().currency.servedFromStore > served,
        );
        await settled();
        expect(serves(root)).toBe(false);
      });

      describe("with a piece that owns a per-session cell", () => {
        /**
         * Sets up `program` with `argument` as a runtime that then stops it,
         * and returns its root and the document that holds `note`.
         */
        const setUpNote = async (
          program: RuntimeProgram,
          argument: Record<string, unknown>,
        ): Promise<{ root: NormalizedFullLink; note: NormalizedFullLink }> => {
          const setup = openRuntime(setupSigner);
          const compiled = await setup.patternManager.compilePattern(program, {
            space,
          });
          const input = setup.getCell<Record<string, unknown>>(
            space,
            "currency note argument",
            compiled.argumentSchema,
          );
          const result = setup.getCell<{ doubled: number }>(
            space,
            "currency note result",
            compiled.resultSchema,
          );
          const tx = setup.edit();
          input.withTx(tx).set(argument);
          setup.run(tx, compiled, input, result);
          expect((await tx.commit().settled).error).toBeUndefined();
          await result.pull();
          const note = {
            ...result.key("note" as never).resolveAsCell()
              .getAsNormalizedFullLink(),
            path: [],
          } as NormalizedFullLink;
          setup.runner.stop(result);
          await setup.idle();
          await setup.storageManager.synced();
          await closeLastRuntime();
          return { root: result.getAsNormalizedFullLink(), note };
        };

        /** What the session `session` of alice demands of the piece. */
        const viewOf = (
          piece: { root: NormalizedFullLink; note: NormalizedFullLink },
          session: string,
        ): Demanded[] => [
          { link: piece.root, root: true, session },
          {
            link: piece.note,
            root: false,
            scopeKey: resolveScopeKey("session", {
              principal: aliceSigner.did(),
              sessionId: session,
            }),
            session,
          },
        ];

        /**
         * Serves the piece to alice's session `first` until it has settled
         * and the session is seeded, parks the space, and has the next
         * tenure leave the piece unstarted for that session.
         */
        const serveFirstSession = async (
          piece: { root: NormalizedFullLink; note: NormalizedFullLink },
        ) => {
          await demand(...viewOf(piece, "first"));
          await awaitEach(
            cycles,
            () =>
              serves(piece.root) &&
              host!.stats().demand.ownedDefaultSeeds > 0,
          );
          await settled();
          await host!.spaceServer(space)!.park("test-park");
          await touchSpace();
          await awaitEach(
            cycles,
            () => host!.stats().currency.servedFromStore === 1,
          );
          expect(serves(piece.root)).toBe(false);
        };

        it("leaves a piece unstarted for a new session whose instance of a cell with a scalar default the store does not hold, under `skip`", async () => {
          host = newHost("skip");
          const piece = await setUpNote(NOTE_PROGRAM, { n: 2 });
          await serveFirstSession(piece);
          const { servable } = host.stats().currency;
          const seeds = host.stats().demand.ownedDefaultSeeds;

          await demand(
            ...viewOf(piece, "first"),
            ...viewOf(piece, "second"),
          );

          await awaitEach(
            cycles,
            () => host!.stats().currency.servable > servable,
          );
          await settled();
          expect(serves(piece.root)).toBe(false);
          expect(host.stats().currency.refused["absent-owned"]).toBeUndefined();
          expect(host.stats().currency.rearmed).toBe(0);
          expect(host.stats().demand.ownedDefaultSeeds).toBe(seeds);
          expect(host.stats().currency.falseClean).toBe(0);
        });

        it("leaves unloaded the root each session makes of its own instance of a cell with a scalar default, which the store holds for one of them, under `skip`", async () => {
          host = newHost("skip");
          const piece = await setUpNote(NOTE_PROGRAM, { n: 2 });
          await serveFirstSession(piece);
          const { judged, servedFromStore } = host.stats().currency;
          const refused = { ...host.stats().currency.refused };
          /** What `session` demands where it watches the note as a root. */
          const watchingNote = (session: string): Demanded[] =>
            viewOf(piece, session).map((row) => ({ ...row, root: true }));

          await demand(...watchingNote("first"), ...watchingNote("second"));

          await awaitEach(
            cycles,
            () => host!.stats().currency.judged > judged,
          );
          await settled();
          expect(piece.note.scope).toBe("session");
          expect(serves(piece.root)).toBe(false);
          expect(host.stats().currency.servedFromStore - servedFromStore)
            .toBe(2);
          expect(host.stats().structureLoadTerminal).toBe(0);
          expect(host.stats().currency.refused).toEqual(refused);
        });

        it("reads the default of a cell with a scalar default, in a session whose instance of it the store does not hold", async () => {
          host = newHost("skip");
          const piece = await setUpNote(NOTE_PROGRAM, { n: 2 });
          await serveFirstSession(piece);

          // A client in a session of its own, which holds no instance of
          // the note, reads it through the piece's result.
          const reader = openRuntime(aliceSigner);
          const result = reader.getCellFromLink<{ note: string }>(piece.root);
          await result.sync();
          const note = result.key("note").resolveAsCell();
          await note.sync();

          expect(note.getAsNormalizedFullLink().scope).toBe("session");
          expect(note.getRaw()).toBeUndefined();
          expect(note.get()).toBe("");
        });

        it("starts a piece for a new session whose instance of a cell with a scalar default that a computation writes the store does not hold, under `skip`", async () => {
          host = newHost("skip");
          const piece = await setUpNote(COMPUTED_NOTE_PROGRAM, { n: 2 });
          await serveFirstSession(piece);
          const writers = selectCurrencyWriters(
            await server.engineForSpace(space),
            { space, id: piece.note.id },
          );

          await demand(
            ...viewOf(piece, "first"),
            ...viewOf(piece, "second"),
          );

          await awaitEach(cycles, () => serves(piece.root));
          expect(writers).toEqual([piece.root.id]);
          expect(piece.note.scope).toBe("session");
          expect(host.stats().currency.refused["unvouched-instance"]).toBe(1);
        });
      });

      it("starts a recorded piece when a session demands an output it never vouched for, under `skip`", async () => {
        host = newHost("skip");
        const piece = await setUpTripler();
        await demand({ link: piece.root, root: true });
        await awaitEach(cycles, () => serves(piece.root));
        await settled();
        await host.spaceServer(space)!.park("test-park");

        await touchSpace();
        await awaitEach(
          cycles,
          () => host!.stats().currency.servedFromStore === 1,
        );
        expect(serves(piece.root)).toBe(false);
        await demand(
          { link: piece.root, root: true },
          { link: piece.out, root: false },
        );

        await awaitEach(cycles, () => serves(piece.root));
        expect(host.stats().currency.rearmed).toBe(1);
      });

      describe("with a demanded document a structure load starts no piece from", () => {
        /**
         * Writes, as a client, a document that carries neither a back-link
         * nor a pattern pointer, and returns its link.
         */
        const writeData = async (): Promise<NormalizedFullLink> => {
          const writer = openRuntime(setupSigner);
          const data = writer.getCell<{ title: string }>(
            space,
            "currency plain data",
            { type: "object", properties: { title: { type: "string" } } },
          );
          await data.sync();
          const tx = writer.edit();
          data.withTx(tx).set({ title: "typed" });
          expect((await tx.commit().settled).error).toBeUndefined();
          await writer.storageManager.synced();
          const link = data.getAsNormalizedFullLink();
          await closeLastRuntime();
          return link;
        };

        /** Gives the document at `data` a `result` back-link to `root`. */
        const linkToPiece = async (
          data: NormalizedFullLink,
          root: NormalizedFullLink,
        ) => {
          const writer = openRuntime(setupSigner);
          const document = writer.getCellFromLink(data);
          await document.sync();
          const tx = writer.edit();
          document.withTx(tx).setMetaRaw(
            "result",
            writer.getCellFromLink(root).getAsWriteRedirectLink({
              includeSchema: true,
            }),
            rawMetaWriteAuthorization,
          );
          expect((await tx.commit().settled).error).toBeUndefined();
          await writer.storageManager.synced();
          await closeLastRuntime();
        };

        it("parks it unloaded, as a load that finds no piece would, and brings it into the serving replica, under `skip`", async () => {
          host = newHost("skip");
          const data = await writeData();

          await demand({ link: data, root: true });
          await awaitEach(
            cycles,
            () => host!.stats().currency.plainRoots === 1,
          );
          await settled();

          const stats = host.stats();
          expect(stats.structureLoadTerminal).toBe(0);
          expect(stats.currency.servedFromStore).toBe(0);
          expect(stats.currency.refused).toEqual({});
          // A read that does not sync finds what the load's sync would have
          // put in the replica.
          expect(servingRuntime!.getCellFromLink(data).getRaw()).toEqual({
            title: "typed",
          });
        });

        it("loads it, and brings it into the serving replica, where syncing it for the park fails, under `skip`", async () => {
          host = newHost("skip");
          const data = await writeData();
          await awaitEach(cycles, () => host?.spaceServer(space) !== undefined);
          // The first sync of the document on the serving runtime fails, as
          // the pull before the pass's loads makes it.
          const runtime = servingRuntime!;
          const cellFor = runtime.getCellFromLink.bind(runtime);
          let failed = false;
          using _sync = stub(
            runtime,
            "getCellFromLink",
            ((...args: Parameters<typeof runtime.getCellFromLink>) => {
              const cell = cellFor(...args);
              if (failed || cell.getAsNormalizedFullLink().id !== data.id) {
                return cell;
              }
              failed = true;
              return new Proxy(cell, {
                get: (target, property, receiver) =>
                  property === "sync"
                    ? () => Promise.reject(new Error("sync failed"))
                    : Reflect.get(target, property, receiver),
              });
            }) as typeof runtime.getCellFromLink,
          );

          await demand({ link: data, root: true });
          await awaitEach(
            cycles,
            () => host!.stats().structureLoadTerminal === 1,
          );

          expect(failed).toBe(true);
          expect(host.stats().currency.plainRoots).toBe(1);
          expect(runtime.getCellFromLink(data).getRaw()).toEqual({
            title: "typed",
          });
        });

        it("parks it unloaded where the space holds no instance of it, under `skip`", async () => {
          host = newHost("skip");
          const absent = {
            ...await writeData(),
            id: "of:currency-plain-absent",
          } as NormalizedFullLink;

          await demand({ link: absent, root: true });
          await awaitEach(
            cycles,
            () => host!.stats().currency.plainRoots === 1,
          );
          await settled();

          expect(host.stats().structureLoadTerminal).toBe(0);
          expect(host.stats().currency.refused).toEqual({});
        });

        it("parks unloaded an element a lift writes in the loop's derivation, where the one piece recorded as writing it was marked, under `skip`", async () => {
          host = newHost("skip");
          const setup = openRuntime(setupSigner);
          const compiled = await setup.patternManager.compilePattern(
            LIST_PROGRAM,
            { space },
          );
          const argument = setup.getCell<{ value: number }>(
            space,
            "currency list argument",
            compiled.argumentSchema,
          );
          const result = setup.getCell<{ items: Array<{ n: number }> }>(
            space,
            "currency list result",
            compiled.resultSchema,
          );
          const tx = setup.edit();
          argument.withTx(tx).set({ value: 2 });
          setup.run(tx, compiled, argument, result);
          expect((await tx.commit().settled).error).toBeUndefined();
          await result.pull();
          const documentOf = (cell: { getAsNormalizedFullLink(): unknown }) =>
            ({
              ...cell.getAsNormalizedFullLink() as NormalizedFullLink,
              path: [],
            }) as NormalizedFullLink;
          const root = result.getAsNormalizedFullLink();
          const input = argument.getAsNormalizedFullLink().id;
          const items = documentOf(result.key("items").resolveAsCell());
          const element = documentOf(
            result.key("items").key(0).resolveAsCell(),
          );
          setup.runner.stop(result);
          await setup.idle();
          await setup.storageManager.synced();
          await closeLastRuntime();
          expect(element.id).not.toBe(items.id);
          expect(element.id.startsWith("computed:")).toBe(false);

          // The serving loop runs the piece, whose derivation writes the
          // element again for the new value.
          const engine = await server.engineForSpace(space);
          const stored = () =>
            Engine.read(engine, { id: element.id as never, scopeKey: "space" })
              ?.value;
          await demand(
            { link: root, root: true },
            { link: items, root: false },
            { link: element, root: false },
          );
          await awaitEach(cycles, () => serves(root));
          await setListValue(3);
          await awaitEach(cycles, () => valueEqual(stored(), { n: 3 }));
          await settled();
          await host.spaceServer(space)!.park("test-park");
          // A write made through `Writable.for()` is outside the lift's
          // declared surface, so the record names no writer of the element.
          // This one records the piece as its one writer.
          await server.storeCurrencyRecords(space, {
            asOf: Engine.serverSeq(engine),
            seen: [],
            epoch: EPOCH,
            records: [{
              piece: root.id,
              under: [],
              vouched: true,
              writes: [element.id],
              owned: [],
              slices: [{
                key: "space",
                vouched: true,
                reads: [{
                  space,
                  id: input,
                  scopeKey: "space",
                  derived: false,
                }],
                vouches: [element.id],
              }],
            }],
          });
          expect(selectCurrencyWriters(engine, { space, id: element.id }))
            .toEqual([root.id]);

          // A viewer demands the element alone, and the next commit marks the
          // piece that writes it.
          const before = structuredClone(host.stats());
          demanded = [{ link: element, root: true }];
          await setListValue(4);
          await awaitEach(
            cycles,
            () => host!.stats().currency.plainRoots === 1,
          );
          await settled();

          expect(serves(root)).toBe(false);
          expect((await recordOf(root))?.mark).toBeGreaterThan(0);
          expect(host.stats().structureLoadTerminal).toBe(
            before.structureLoadTerminal,
          );
          expect(host.stats().currency.refused).toEqual(
            before.currency.refused,
          );
        });

        it("loads it once a client commits to it, and starts the piece it then leads to, under `skip`", async () => {
          host = newHost("skip");
          const piece = await setUpTripler();
          const data = await writeData();
          await demand({ link: data, root: true });
          await awaitEach(
            cycles,
            () => host!.stats().currency.plainRoots === 1,
          );
          expect(serves(piece.root)).toBe(false);

          await linkToPiece(data, piece.root);

          await awaitEach(cycles, () => serves(piece.root));
          expect(host.stats().structureLoadRearmed).toBe(1);
        });

        it("loads it, and starts the piece it then leads to, where a client commits to it while the judgment runs, under `skip`", async () => {
          host = newHost("skip");
          const piece = await setUpTripler();
          const data = await writeData();
          await awaitEach(cycles, () => host?.spaceServer(space) !== undefined);
          const loop = host.spaceServer(space)!;
          // Resolves once the serving loop's feed holds a commit to `data`.
          const { promise: fed, resolve: feed } = Promise.withResolvers<void>();
          const enqueue = loop.enqueueCommit.bind(loop);
          using _feed = stub(loop, "enqueueCommit", (notice) => {
            enqueue(notice);
            if (notice.writes.some((write) => write.id === data.id)) feed();
          });
          const judge = server.judgeCurrencyRoots.bind(server);
          let raced = false;
          using _judge = stub(
            server,
            "judgeCurrencyRoots",
            async (...args: Parameters<typeof server.judgeCurrencyRoots>) => {
              const judged = await judge(...args);
              if (!raced && judged.plain?.includes(data.id) === true) {
                raced = true;
                await linkToPiece(data, piece.root);
                await fed;
              }
              return judged;
            },
          );

          await demand({ link: data, root: true });
          await awaitEach(cycles, () => serves(piece.root));

          expect(raced).toBe(true);
          expect(host.stats().structureLoadRearmed).toBe(0);
        });

        it("loads it, and parks it once the load finds no piece, where its demand is narrower than the space, under `skip`", async () => {
          host = newHost("skip");
          const data = await writeData();

          await demand({
            link: { ...data, scope: "user" } as NormalizedFullLink,
            root: true,
          });
          await awaitEach(
            cycles,
            () => host!.stats().structureLoadTerminal === 1,
          );

          expect(host.stats().currency.plainRoots).toBe(0);
        });

        it("loads it, and parks it once the load finds no piece, under `record`", async () => {
          host = newHost("record");
          const data = await writeData();

          await demand({ link: data, root: true });
          await awaitEach(
            cycles,
            () => host!.stats().structureLoadTerminal === 1,
          );

          expect(host.stats().currency.plainRoots).toBe(1);
        });
      });

      it("keeps the record of a piece an enclosing piece's start instantiates and no session demands, under `skip`", async () => {
        host = newHost("skip");
        const setup = openRuntime(setupSigner);
        const compiled = await setup.patternManager.compilePattern(
          ENCLOSING_PROGRAM,
          { space },
        );
        const argument = setup.getCell<{ value: number; extra: number }>(
          space,
          "currency enclosing argument",
          compiled.argumentSchema,
        );
        const result = setup.getCell<
          { inner: { doubled: number }; tripled: number }
        >(space, "currency enclosing result", compiled.resultSchema);
        const tx = setup.edit();
        argument.withTx(tx).set({ value: 2, extra: 1 });
        setup.run(tx, compiled, argument, result);
        expect((await tx.commit().settled).error).toBeUndefined();
        await result.pull();
        const documentOf = (cell: { getAsNormalizedFullLink(): unknown }) =>
          ({
            ...cell.getAsNormalizedFullLink() as NormalizedFullLink,
            path: [],
          }) as NormalizedFullLink;
        const outer = result.getAsNormalizedFullLink();
        const inner = documentOf(result.key("inner").resolveAsCell());
        const tripled = documentOf(result.key("tripled").resolveAsCell());
        const doubled = documentOf(
          result.key("inner").key("doubled").resolveAsCell(),
        );
        setup.runner.stop(result);
        await setup.idle();
        await setup.storageManager.synced();
        await closeLastRuntime();

        // The first viewer watches the inner piece as a root of its own, as
        // a board's viewer watches each piece the board lists.
        const innerView: Demanded[] = [
          { link: inner, root: true },
          { link: doubled, root: false },
        ];
        /** The roots the store can serve of the inner piece, for that view. */
        const innerServable = async () =>
          judgeCurrencyRoots(await server.engineForSpace(space), {
            space,
            roots: [inner.id],
            rows: innerView.map(({ link }) => ({
              id: link.id,
              scopeKey: "space",
            })),
            epoch: EPOCH,
          }).servable;
        await demand({ link: outer, root: true }, ...innerView);
        await awaitEach(cycles, () => serves(outer));
        await settled();
        expect(await innerServable()).toEqual([inner.id]);
        await host.spaceServer(space)!.park("test-park");

        // The second viewer demands nothing of the inner piece. The outer
        // piece never vouched for `tripled`, so it starts, and its start
        // instantiates the inner piece with none of its computations live.
        const stored = host.stats().currency.recordsStored;
        demanded = [
          { link: outer, root: true },
          { link: tripled, root: false },
        ];
        await touchSpace();
        await awaitEach(
          cycles,
          () => serves(outer) && host!.stats().currency.recordsStored > stored,
        );
        await settled();

        expect(await innerServable()).toEqual([inner.id]);
      });

      it("starts an enclosing piece for a stale piece beneath it that an earlier tenure started alone, under `skip`", async () => {
        host = newHost("skip");
        const setup = openRuntime(setupSigner);
        const compiled = await setup.patternManager.compilePattern(
          UNLINKED_ENCLOSING_PROGRAM,
          { space },
        );
        const argument = setup.getCell<{ extra: number }>(
          space,
          "currency unlinked argument",
          compiled.argumentSchema,
        );
        const result = setup.getCell<
          { inner: { n: number; doubled: number }; tripled: number }
        >(space, "currency unlinked result", compiled.resultSchema);
        const tx = setup.edit();
        argument.withTx(tx).set({ extra: 1 });
        setup.run(tx, compiled, argument, result);
        expect((await tx.commit().settled).error).toBeUndefined();
        await result.pull();
        const documentOf = (cell: { getAsNormalizedFullLink(): unknown }) =>
          ({
            ...cell.getAsNormalizedFullLink() as NormalizedFullLink,
            path: [],
          }) as NormalizedFullLink;
        const outer = result.getAsNormalizedFullLink();
        const inner = documentOf(result.key("inner").resolveAsCell());
        const tripled = documentOf(result.key("tripled").resolveAsCell());
        const doubled = documentOf(
          result.key("inner").key("doubled").resolveAsCell(),
        );
        const n = result.key("inner").key("n").resolveAsCell()
          .getAsNormalizedFullLink();
        setup.runner.stop(result);
        await setup.idle();
        await setup.storageManager.synced();
        await closeLastRuntime();

        /** Sets the inner piece's `n`, as a runtime that runs nothing. */
        const setSource = async (value: number) => {
          const writer = openRuntime(setupSigner);
          const cell = writer.getCellFromLink<number>(
            { space, id: n.id, path: n.path } as NormalizedFullLink,
            { type: "number" },
          );
          await cell.sync();
          const tx = writer.edit();
          cell.withTx(tx).set(value);
          expect((await tx.commit().settled).error).toBeUndefined();
          await writer.storageManager.synced();
          await closeLastRuntime();
        };
        /** What the store holds of the inner piece's `doubled`. */
        const storedDoubled = async () =>
          (Engine.read(await server.engineForSpace(space), {
            id: doubled.id,
            scopeKey: "space",
          }) as { value?: unknown } | null)?.value;
        /** The pieces the index records as enclosing the inner piece. */
        const enclosing = async () =>
          ((await server.engineForSpace(space)).prepare(
            "SELECT root FROM currency_under WHERE piece = :piece",
          ).all({ piece: inner.id }) as Array<{ root: string }>).map((row) =>
            row.root
          );

        // The first viewer watches the outer piece, and reaches the inner
        // piece's output through it: the inner piece is no root of theirs.
        const outerView: Demanded[] = [
          { link: outer, root: true },
          { link: tripled, root: false },
          { link: doubled, root: false },
        ];
        await demand(...outerView);
        await awaitEach(cycles, () => serves(outer));
        await settled();
        expect(await enclosing()).toEqual([outer.id]);
        await host.spaceServer(space)!.park("test-park");

        // The second viewer watches the inner piece alone, after its input
        // changed, so the inner piece starts with no piece enclosing it in
        // that tenure.
        demanded = [
          { link: inner, root: true },
          { link: doubled, root: false },
        ];
        const first = servingRuntime;
        await setSource(3);
        await awaitEach(
          cycles,
          () => servingRuntime !== first && serves(inner),
        );
        await settled();
        expect(serves(outer)).toBe(false);
        expect(await storedDoubled()).toBe(6);
        await host.spaceServer(space)!.park("test-park");

        // The first viewer returns after the inner piece's input changed
        // again. Only a start of the outer piece runs the inner one for
        // them, so the store cannot serve the outer root.
        const served = host.stats().currency.servedFromStore;
        const second = servingRuntime;
        demanded = outerView;
        await setSource(4);
        await awaitEach(
          cycles,
          () =>
            servingRuntime !== second &&
            (serves(outer) ||
              host!.stats().currency.servedFromStore > served),
        );
        await settled();

        expect({
          outerRuns: serves(outer),
          doubled: await storedDoubled(),
          servedFromStore: host.stats().currency.servedFromStore - served,
        }).toEqual({ outerRuns: true, doubled: 8, servedFromStore: 0 });
        expect(await enclosing()).toEqual([outer.id]);
      });

      it("records a piece that a tenure started alone beneath the piece that encloses it, once that piece starts in the same tenure", async () => {
        host = newHost("record");
        const setup = openRuntime(setupSigner);
        const compiled = await setup.patternManager.compilePattern(
          UNLINKED_ENCLOSING_PROGRAM,
          { space },
        );
        const argument = setup.getCell<{ extra: number }>(
          space,
          "currency same-tenure argument",
          compiled.argumentSchema,
        );
        const result = setup.getCell<
          { inner: { n: number; doubled: number }; tripled: number }
        >(space, "currency same-tenure result", compiled.resultSchema);
        const tx = setup.edit();
        argument.withTx(tx).set({ extra: 1 });
        setup.run(tx, compiled, argument, result);
        expect((await tx.commit().settled).error).toBeUndefined();
        await result.pull();
        const documentOf = (cell: { getAsNormalizedFullLink(): unknown }) =>
          ({
            ...cell.getAsNormalizedFullLink() as NormalizedFullLink,
            path: [],
          }) as NormalizedFullLink;
        const outer = result.getAsNormalizedFullLink();
        const inner = documentOf(result.key("inner").resolveAsCell());
        const tripled = documentOf(result.key("tripled").resolveAsCell());
        const doubled = documentOf(
          result.key("inner").key("doubled").resolveAsCell(),
        );
        setup.runner.stop(result);
        await setup.idle();
        await setup.storageManager.synced();
        await closeLastRuntime();
        /** The pieces the index records as enclosing the inner piece. */
        const enclosing = async () =>
          ((await server.engineForSpace(space)).prepare(
            "SELECT root FROM currency_under WHERE piece = :piece",
          ).all({ piece: inner.id }) as Array<{ root: string }>).map((row) =>
            row.root
          );

        // The inner piece's stored argument holds no link into the outer
        // piece, so the load of its root finds no piece that encloses it.
        await demand(
          { link: inner, root: true },
          { link: doubled, root: false },
        );
        await awaitEach(cycles, () => serves(inner));
        await settled();
        const tenure = servingRuntime;
        expect(serves(outer)).toBe(false);
        expect(await recordOf(inner)).toBeDefined();
        expect(await enclosing()).toEqual([]);

        await demand(
          { link: outer, root: true },
          { link: tripled, root: false },
          { link: doubled, root: false },
        );
        await awaitEach(cycles, () => serves(outer));
        await settled();

        expect(servingRuntime).toBe(tenure);
        expect(await enclosing()).toEqual([outer.id]);
      });

      describe("with a piece that has a handler and no computation", () => {
        /**
         * Sets up the notes piece as a runtime that then stops it, so the
         * store holds it with nothing running, and records `origin` on its
         * root as its source origin where one is given. Returns its root.
         */
        const setUpNotes = async (
          origin?: string,
        ): Promise<NormalizedFullLink> => {
          const setup = openRuntime(setupSigner);
          const compiled = await setup.patternManager.compilePattern(
            NOTES_PROGRAM,
            { space },
          );
          const argument = setup.getCell<{ n?: number }>(
            space,
            "currency notes argument",
            compiled.argumentSchema,
          );
          const result = setup.getCell<{ notes: string[] }>(
            space,
            "currency notes result",
            compiled.resultSchema,
          );
          const tx = setup.edit();
          argument.withTx(tx).set({});
          setup.run(tx, compiled, argument, result);
          if (origin !== undefined) {
            result.withTx(tx).setMetaRaw(
              "patternSource",
              origin,
              rawMetaWriteAuthorization,
            );
          }
          expect((await tx.commit().settled).error).toBeUndefined();
          await result.pull();
          setup.runner.stop(result);
          await setup.idle();
          await setup.storageManager.synced();
          await closeLastRuntime();
          return result.getAsNormalizedFullLink();
        };

        /**
         * Serves the notes piece rooted at `root` until it has settled, then
         * parks the space, so the next tenure starts from what this one
         * recorded.
         */
        const serveNotesAndPark = async (root: NormalizedFullLink) => {
          await demand({ link: root, root: true });
          await awaitEach(cycles, () => serves(root));
          await settled();
          await host!.spaceServer(space)!.park("test-park");
        };

        it("records it clean once it has started and settled, under `record`", async () => {
          host = newHost("record");
          const root = await setUpNotes();
          await demand({ link: root, root: true });

          await awaitEach(cycles, () => serves(root));
          await settled();

          expect(await recordOf(root)).toEqual({ mark: 0, epoch: EPOCH });
          expect(host.stats().currency.unvouched).toEqual({});
        });

        it("records it clean again when its pattern pointer moves while it runs, under `record`", async () => {
          host = newHost("record");
          const root = await setUpNotes();
          await demand({ link: root, root: true });
          await awaitEach(cycles, () => serves(root));
          await settled();
          const stored = host.stats().currency.recordsStored;

          await movePatternPointer(root, PREPENDING_NOTES_PROGRAM);
          await awaitEach(
            cycles,
            () => host!.stats().currency.recordsStored > stored,
          );
          await settled();

          expect(await recordOf(root)).toEqual({ mark: 0, epoch: EPOCH });
        });

        it("leaves it unstarted in a later tenure, under `skip`", async () => {
          host = newHost("skip");
          const root = await setUpNotes();
          await serveNotesAndPark(root);
          expect(await recordOf(root)).toEqual({ mark: 0, epoch: EPOCH });
          // The first tenure found no record of the piece, and started it.
          const refused = { ...host.stats().currency.refused };

          await touchSpace();
          await awaitEach(
            cycles,
            () => host!.stats().currency.servedFromStore === 1,
          );
          await settled();

          expect(serves(root)).toBe(false);
          expect(host.stats().currency.refused).toEqual(refused);
        });

        it("starts it when its pattern pointer moves, and records it clean again, under `skip`", async () => {
          host = newHost("skip");
          const root = await setUpNotes();
          await serveNotesAndPark(root);
          await touchSpace();
          await awaitEach(
            cycles,
            () => host!.stats().currency.servedFromStore === 1,
          );
          await settled();

          await movePatternPointer(root, PREPENDING_NOTES_PROGRAM);
          await awaitEach(cycles, () => serves(root));
          await settled();

          expect(host.stats().currency.rearmed).toBe(1);
          expect(await recordOf(root)).toEqual({ mark: 0, epoch: EPOCH });
        });

        it("follows its origin while it is stopped and leaves it unstarted where the origin has not moved, under `skip`", async () => {
          followOutcome = "current";
          host = newHost("skip");
          const root = await setUpNotes("system:system/probe/probe.tsx");
          await serveNotesAndPark(root);
          follows.length = 0;

          await touchSpace();
          await awaitEach(
            cycles,
            () =>
              host!.stats().currency.servedFromStore === 1 &&
              follows.length === 1,
          );
          await settled();

          expect(follows).toEqual([{ id: root.id, running: false }]);
          expect(serves(root)).toBe(false);
        });

        it("starts it where it adopted new source when its origin was followed, under `skip`", async () => {
          followOutcome = "current";
          host = newHost("skip");
          const root = await setUpNotes("system:system/probe/probe.tsx");
          await serveNotesAndPark(root);
          expect(await recordOf(root)).toEqual({ mark: 0, epoch: EPOCH });
          followOutcome = "updated";

          await touchSpace();
          await awaitEach(cycles, () => serves(root));

          expect(serves(root)).toBe(true);
        });

        it("starts it for an event to its stream, and runs the handler, where it was left unstarted, under `skip`", async () => {
          // The demand is the memory server's own reading of the client's
          // watches, and the event is one that client sends.

          delete (server as { demandForSpace?: unknown }).demandForSpace;
          host = newHost("skip");
          const manager = EmulatedStorageManager.connectTo(server, {
            as: aliceSigner,
          });
          const alice = new Runtime({
            apiUrl: new URL(import.meta.url),
            storageManager: manager,
            experimental: { serverExecution: true },
          });
          opened.push({ runtime: alice, manager });
          const compiled = await alice.patternManager.compilePattern(
            NOTES_PROGRAM,
            { space },
          );
          const argument = alice.getCell<{ n?: number }>(
            space,
            "currency sent notes argument",
            compiled.argumentSchema,
          );
          const result = alice.getCell<
            { notes: string[]; add: { text: string } }
          >(space, "currency sent notes result", compiled.resultSchema);
          await argument.sync();
          await result.sync();
          const tx = alice.edit();
          argument.withTx(tx).set({});
          alice.run(tx, compiled, argument, result);
          expect((await tx.commit().settled).error).toBeUndefined();
          const cancel = result.sink(() => {});
          const root = result.getAsNormalizedFullLink();
          await awaitEach(
            cycles,
            () => host!.stats().currency.recordsStored > 0 && serves(root),
          );
          await settled();
          await host.spaceServer(space)!.park("test-park");
          await touchSpace();
          await awaitEach(
            cycles,
            () => host!.stats().currency.servedFromStore > 0,
          );
          await settled();
          expect(serves(root)).toBe(false);

          result.key("add").send({ text: "sent while unstarted" });
          await awaitEach(cycles, () => serves(root));
          await settled();

          // Read as a runtime that runs nothing, which holds what the store
          // does and no preview of the handler's write.
          const reader = openRuntime(setupSigner);
          const stored = reader.getCellFromLink(root).asSchema<
            { notes: string[] }
          >({
            type: "object",
            properties: {
              notes: { type: "array", items: { type: "string" } },
            },
          });
          await waitForCellValue(
            reader,
            stored.key("notes"),
            (notes: string[] | undefined) => notes?.length === 1,
            { stuckLabel: "the handler's note in the store" },
          );
          expect(stored.key("notes").get()).toEqual(["sent while unstarted"]);
          cancel();
        });

        it("starts it, and seeds the session, when a session demands an owned cell with an object default it holds no instance of, under `skip`", async () => {
          host = newHost("skip");
          const setup = openRuntime(setupSigner);
          const compiled = await setup.patternManager.compilePattern(
            DRAFT_NOTES_PROGRAM,
            { space },
          );
          const argument = setup.getCell<{ n?: number }>(
            space,
            "currency draft notes argument",
            compiled.argumentSchema,
          );
          const result = setup.getCell<{ draft: { title: string } }>(
            space,
            "currency draft notes result",
            compiled.resultSchema,
          );
          const tx = setup.edit();
          argument.withTx(tx).set({});
          setup.run(tx, compiled, argument, result);
          expect((await tx.commit().settled).error).toBeUndefined();
          await result.pull();
          const root = result.getAsNormalizedFullLink();
          const draft = {
            ...result.key("draft").resolveAsCell().getAsNormalizedFullLink(),
            path: [],
          } as NormalizedFullLink;
          setup.runner.stop(result);
          await setup.idle();
          await setup.storageManager.synced();
          await closeLastRuntime();
          const sessionKey = (session: string) =>
            resolveScopeKey("session", {
              principal: aliceSigner.did(),
              sessionId: session,
            });
          const first = [
            { link: root, root: true },
            { link: draft, root: false, scopeKey: sessionKey("viewer") },
          ];
          await demand(...first);
          await awaitEach(
            cycles,
            () => serves(root) && host!.stats().demand.ownedDefaultSeeds > 0,
          );
          await settled();
          await host.spaceServer(space)!.park("test-park");
          await touchSpace();
          await awaitEach(
            cycles,
            () => host!.stats().currency.servedFromStore === 1,
          );
          expect(serves(root)).toBe(false);
          const seeds = host.stats().demand.ownedDefaultSeeds;

          await demand(
            ...first,
            { link: root, root: true, session: "second" },
            {
              link: draft,
              root: false,
              scopeKey: sessionKey("second"),
              session: "second",
            },
          );

          await awaitEach(
            cycles,
            () => host!.stats().demand.ownedDefaultSeeds > seeds,
          );
          expect(serves(root)).toBe(true);
          expect(host.stats().currency.rearmed).toBe(1);
        });
      });

      describe("with a piece with no computation of its own that instantiates another", () => {
        /**
         * Sets up the wrapper with `value` 2 as a runtime that then stops
         * it. Returns its root and the document that holds the inner piece's
         * `doubled`.
         */
        const setUpWrapper = async () => {
          const setup = openRuntime(setupSigner);
          const compiled = await setup.patternManager.compilePattern(
            WRAPPER_PROGRAM,
            { space },
          );
          const argument = setup.getCell<{ value: number }>(
            space,
            "currency wrapper argument",
            compiled.argumentSchema,
          );
          const result = setup.getCell<{ inner: { doubled: number } }>(
            space,
            "currency wrapper result",
            compiled.resultSchema,
          );
          const tx = setup.edit();
          argument.withTx(tx).set({ value: 2 });
          setup.run(tx, compiled, argument, result);
          expect((await tx.commit().settled).error).toBeUndefined();
          await result.pull();
          const doubled = {
            ...result.key("inner").key("doubled").resolveAsCell()
              .getAsNormalizedFullLink(),
            path: [],
          } as NormalizedFullLink;
          setup.runner.stop(result);
          await setup.idle();
          await setup.storageManager.synced();
          await closeLastRuntime();
          return { root: result.getAsNormalizedFullLink(), doubled };
        };

        /** Sets the wrapper's `value`, as a runtime that runs nothing. */
        const setWrapperValue = async (value: number) => {
          const writer = openRuntime(setupSigner);
          const argument = writer.getCell<{ value: number }>(
            space,
            "currency wrapper argument",
            { type: "object", properties: { value: { type: "number" } } },
          );
          await argument.sync();
          const tx = writer.edit();
          argument.withTx(tx).key("value").set(value);
          expect((await tx.commit().settled).error).toBeUndefined();
          await writer.storageManager.synced();
          await closeLastRuntime();
        };

        it("records it clean, and leaves it unstarted in a later tenure while the piece beneath it is current, under `skip`", async () => {
          host = newHost("skip");
          const piece = await setUpWrapper();
          const demanded = [
            { link: piece.root, root: true },
            { link: piece.doubled, root: false },
          ];
          await demand(...demanded);
          await awaitEach(cycles, () => serves(piece.root));
          await settled();
          expect(await recordOf(piece.root)).toEqual({
            mark: 0,
            epoch: EPOCH,
          });
          await host.spaceServer(space)!.park("test-park");

          await touchSpace();
          await awaitEach(
            cycles,
            () => host!.stats().currency.servedFromStore === 1,
          );
          await settled();

          expect(serves(piece.root)).toBe(false);
        });

        it("starts it when an input of the piece beneath it changed while nothing served the space, under `skip`", async () => {
          host = newHost("skip");
          const piece = await setUpWrapper();
          await demand(
            { link: piece.root, root: true },
            { link: piece.doubled, root: false },
          );
          await awaitEach(cycles, () => serves(piece.root));
          await settled();
          await host.spaceServer(space)!.park("test-park");

          await setWrapperValue(5);
          await awaitEach(cycles, () => serves(piece.root));
          await settled();

          const reader = openRuntime(aliceSigner);
          const doubled = reader.getCellFromLink(piece.doubled).asSchema<
            number
          >({ type: "number" });
          await waitForCellValue(
            reader,
            doubled,
            (value: number | undefined) => value === 10,
            { stuckLabel: "the inner piece's `doubled` to be 10" },
          );
          expect(host.stats().currency.servedFromStore).toBe(0);
        });
      });

      it("stores clean a piece whose computation reads the results of map elements with no computation of their own, and leaves it unstarted in a later tenure, under `skip`", async () => {
        host = newHost("skip");
        const setup = openRuntime(setupSigner);
        const compiled = await setup.patternManager.compilePattern(
          CHIPS_PROGRAM,
          { space },
        );
        const argument = setup.getCell<{ names: { name: string }[] }>(
          space,
          "currency chips argument",
          compiled.argumentSchema,
        );
        const result = setup.getCell<{ labels: string }>(
          space,
          "currency chips result",
          compiled.resultSchema,
        );
        const tx = setup.edit();
        argument.withTx(tx).set({ names: [{ name: "a" }, { name: "b" }] });
        setup.run(tx, compiled, argument, result);
        expect((await tx.commit().settled).error).toBeUndefined();
        await result.pull();
        const root = result.getAsNormalizedFullLink();
        const labels = {
          ...result.key("labels").resolveAsCell().getAsNormalizedFullLink(),
          path: [],
        } as NormalizedFullLink;
        setup.runner.stop(result);
        await setup.idle();
        await setup.storageManager.synced();
        await closeLastRuntime();
        await demand({ link: root, root: true }, { link: labels, root: false });
        await awaitEach(cycles, () => serves(root));
        await settled();
        expect(await recordOf(root)).toEqual({ mark: 0, epoch: EPOCH });
        await host.spaceServer(space)!.park("test-park");

        await touchSpace();
        await awaitEach(
          cycles,
          () => host!.stats().currency.servedFromStore === 1,
        );
        await settled();

        expect(serves(root)).toBe(false);
        expect(await recordOf(root)).toEqual({ mark: 0, epoch: EPOCH });
      });

      describe("with pieces with no computation of their own beneath a root left unstarted", () => {
        // A piece that only instantiates a piece with a handler, `inner`.
        const NESTED_NOTES: RuntimeProgram = {
          main: "/main.tsx",
          files: [{
            name: "/main.tsx",
            contents: [
              "import { handler, pattern, type Stream, Writable } from 'commonfabric';",
              "const add = handler<{ text: string }, { notes: Writable<string[]> }>(",
              "  (event, { notes }) => { notes.push(event.text); },",
              ");",
              "const Inner = pattern<",
              "  { n?: number },",
              "  { notes: string[]; add: Stream<{ text: string }> }",
              ">(() => {",
              "  const notes = new Writable<string[]>([]).for('notes');",
              "  return { notes, add: add({ notes }) };",
              "});",
              "export default pattern<",
              "  { n?: number },",
              "  { inner: { notes: string[]; add: Stream<{ text: string }> } }",
              ">(() => ({ inner: Inner({}) }));",
            ].join("\n"),
          }],
        };

        // A piece whose `total` sums the `count` of its map's elements, each
        // a piece with a handler, `bump`, and no computation.
        const COUNTERS: RuntimeProgram = {
          main: "/main.tsx",
          files: [{
            name: "/main.tsx",
            contents: [
              "import {",
              "  computed, handler, pattern, type Stream, Writable,",
              "} from 'commonfabric';",
              "const bump = handler<{ by: number }, { count: Writable<number> }>(",
              "  (event, { count }) => { count.set(count.get() + event.by); },",
              ");",
              "const Item = pattern<",
              "  { name: string },",
              "  { name: string; count: number; bump: Stream<{ by: number }> }",
              ">(({ name }) => {",
              "  const count = new Writable<number>(0).for('count');",
              "  return { name, count, bump: bump({ count }) };",
              "});",
              "export default pattern<",
              "  { names: { name: string }[] },",
              "  {",
              "    items: {",
              "      name: string;",
              "      count: number;",
              "      bump: Stream<{ by: number }>;",
              "    }[];",
              "    total: number;",
              "    labels: string;",
              "  }",
              ">(({ names }) => {",
              "  const items = names.map((each) => Item({ name: each.name }));",
              "  return {",
              "    items,",
              "    total: computed(() =>",
              "      items.reduce((sum, item) => sum + item.count, 0)",
              "    ),",
              "    labels: computed(() => items.map((item) => item.name).join(',')),",
              "  };",
              "});",
            ].join("\n"),
          }],
        };

        /** A client of alice's whose watches are the space's demand. */
        const openAlice = () => {
          delete (server as { demandForSpace?: unknown }).demandForSpace;
          const manager = EmulatedStorageManager.connectTo(server, {
            as: aliceSigner,
          });
          const alice = new Runtime({
            apiUrl: new URL(import.meta.url),
            storageManager: manager,
            experimental: { serverExecution: true },
          });
          opened.push({ runtime: alice, manager });
          return alice;
        };

        it("runs the handler of a piece nested in a piece left unstarted, for an event to its stream, under `skip`", async () => {
          host = newHost("skip");
          const alice = openAlice();
          const compiled = await alice.patternManager.compilePattern(
            NESTED_NOTES,
            { space },
          );
          const argument = alice.getCell<{ n?: number }>(
            space,
            "currency beneath nested argument",
            compiled.argumentSchema,
          );
          const result = alice.getCell<
            { inner: { notes: string[]; add: { text: string } } }
          >(space, "currency beneath nested result", compiled.resultSchema);
          await argument.sync();
          await result.sync();
          const tx = alice.edit();
          argument.withTx(tx).set({});
          alice.run(tx, compiled, argument, result);
          expect((await tx.commit().settled).error).toBeUndefined();
          const cancel = result.sink(() => {});
          const root = result.getAsNormalizedFullLink();
          await awaitEach(
            cycles,
            () => host!.stats().currency.recordsStored > 0 && serves(root),
          );
          await settled();
          const inner = {
            ...result.key("inner").resolveAsCell().getAsNormalizedFullLink(),
            path: [],
          } as NormalizedFullLink;
          await host.spaceServer(space)!.park("test-park");
          await touchSpace();
          await awaitEach(
            cycles,
            () => host!.stats().currency.servedFromStore > 0,
          );
          await settled();
          expect(serves(root)).toBe(false);

          result.key("inner").key("add").send({ text: "nested" });

          const reader = openRuntime(setupSigner);
          const stored = reader.getCellFromLink(inner).asSchema<
            { notes: string[] }
          >({
            type: "object",
            properties: {
              notes: { type: "array", items: { type: "string" } },
            },
          });
          await waitForCellValue(
            reader,
            stored.key("notes"),
            (notes: string[] | undefined) => notes?.length === 1,
            { stuckLabel: "the nested handler's note in the store" },
          );
          expect(stored.key("notes").get()).toEqual(["nested"]);
          cancel();
        });

        it("recomputes a piece left unstarted once the handler of one of its map's elements writes a cell its computation reads, under `skip`", async () => {
          host = newHost("skip");
          const alice = openAlice();
          const compiled = await alice.patternManager.compilePattern(
            COUNTERS,
            { space },
          );
          const argument = alice.getCell<{ names: { name: string }[] }>(
            space,
            "currency beneath counters argument",
            compiled.argumentSchema,
          );
          const result = alice.getCell<
            {
              items: { name: string; count: number; bump: { by: number } }[];
              total: number;
              labels: string;
            }
          >(space, "currency beneath counters result", compiled.resultSchema);
          await argument.sync();
          await result.sync();
          const tx = alice.edit();
          argument.withTx(tx).set({ names: [{ name: "a" }, { name: "b" }] });
          alice.run(tx, compiled, argument, result);
          expect((await tx.commit().settled).error).toBeUndefined();
          const cancel = result.sink(() => {});
          const root = result.getAsNormalizedFullLink();
          await awaitEach(
            cycles,
            () => host!.stats().currency.recordsStored > 0 && serves(root),
          );
          await settled();
          await host.spaceServer(space)!.park("test-park");
          await touchSpace();
          await awaitEach(
            cycles,
            () => host!.stats().currency.servedFromStore > 0,
          );
          await settled();
          expect(serves(root)).toBe(false);

          result.key("items").key(1).key("bump").send({ by: 5 });

          const reader = openRuntime(setupSigner);
          const stored = reader.getCellFromLink(root).asSchema<
            { total: number }
          >({
            type: "object",
            properties: { total: { type: "number" } },
          });
          await waitForCellValue(
            reader,
            stored.key("total"),
            (total: number | undefined) => total === 5,
            { stuckLabel: "the piece's `total` to follow the element's count" },
          );
          expect(stored.key("total").get()).toBe(5);
          cancel();
        });

        it("starts a piece it left unstarted when an input of the piece beneath it changes, and the inner output follows, under `skip`", async () => {
          host = newHost("skip");
          const setup = openRuntime(setupSigner);
          const compiled = await setup.patternManager.compilePattern(
            WRAPPER_PROGRAM,
            { space },
          );
          const argument = setup.getCell<{ value: number }>(
            space,
            "currency beneath wrapper argument",
            compiled.argumentSchema,
          );
          const result = setup.getCell<{ inner: { doubled: number } }>(
            space,
            "currency beneath wrapper result",
            compiled.resultSchema,
          );
          const tx = setup.edit();
          argument.withTx(tx).set({ value: 2 });
          setup.run(tx, compiled, argument, result);
          expect((await tx.commit().settled).error).toBeUndefined();
          await result.pull();
          const doubled = {
            ...result.key("inner").key("doubled").resolveAsCell()
              .getAsNormalizedFullLink(),
            path: [],
          } as NormalizedFullLink;
          const root = result.getAsNormalizedFullLink();
          setup.runner.stop(result);
          await setup.idle();
          await setup.storageManager.synced();
          await closeLastRuntime();
          await demand({ link: root, root: true }, {
            link: doubled,
            root: false,
          });
          await awaitEach(cycles, () => serves(root));
          await settled();
          await host.spaceServer(space)!.park("test-park");
          await touchSpace();
          await awaitEach(
            cycles,
            () => host!.stats().currency.servedFromStore === 1,
          );
          await settled();
          expect(serves(root)).toBe(false);

          const writer = openRuntime(setupSigner);
          const arg = writer.getCell<{ value: number }>(
            space,
            "currency beneath wrapper argument",
            { type: "object", properties: { value: { type: "number" } } },
          );
          await arg.sync();
          const wtx = writer.edit();
          arg.withTx(wtx).key("value").set(7);
          expect((await wtx.commit().settled).error).toBeUndefined();
          await writer.storageManager.synced();
          await closeLastRuntime();

          const reader = openRuntime(aliceSigner);
          const cell = reader.getCellFromLink(doubled).asSchema<number>({
            type: "number",
          });
          await waitForCellValue(
            reader,
            cell,
            (value: number | undefined) => value === 14,
            { stuckLabel: "the inner piece's `doubled` to be 14" },
          );
          expect(host.stats().currency.rearmed).toBe(1);
        });
      });

      describe("with a piece that records a source origin", () => {
        /**
         * Sets up the tripler with a source origin recorded on its root, as
         * a piece created from a served source carries one.
         */
        const setUpTriplerWithOrigin = async () => {
          const piece = await setUpTripler();
          const writer = openRuntime(setupSigner);
          const root = writer.getCellFromLink(piece.root);
          await root.sync();
          const tx = writer.edit();
          root.withTx(tx).setMetaRaw(
            "patternSource",
            "system:system/probe/probe.tsx",
            rawMetaWriteAuthorization,
          );
          expect((await tx.commit().settled).error).toBeUndefined();
          await writer.storageManager.synced();
          await closeLastRuntime();
          return piece;
        };

        it("follows the origin while the piece is stopped and leaves the piece unstarted where the origin has not moved, under `skip`", async () => {
          followOutcome = "current";
          host = newHost("skip");
          const piece = await setUpTriplerWithOrigin();
          await serveAndPark(piece);
          follows.length = 0;

          await touchSpace();
          await awaitEach(
            cycles,
            () =>
              host!.stats().currency.servedFromStore === 1 &&
              follows.length === 1,
          );
          await settled();

          expect(follows).toEqual([{ id: piece.root.id, running: false }]);
          expect(serves(piece.root)).toBe(false);
          await outIs(6);
        });

        it("starts the piece where it adopted new source when its origin was followed, under `skip`", async () => {
          followOutcome = "current";
          host = newHost("skip");
          const piece = await setUpTriplerWithOrigin();
          await serveAndPark(piece);
          followOutcome = "updated";

          await touchSpace();
          await awaitEach(cycles, () => serves(piece.root));

          expect(serves(piece.root)).toBe(true);
        });

        it("leaves a piece created from its origin unstarted when its first follow finds what it runs, under `skip`", async () => {
          // The first tenure does not follow the origin, as a tenure that
          // never starts the piece does not. The second follows it for real,
          // and finds the source the piece was created with: creation
          // recorded that conclusion, so the follow writes nothing to the
          // result document every slice of the piece read.
          followOutcome = "current";
          host = newHost("skip");
          const piece = await setUpTripler("system:system/probe/probe.tsx");
          await serveAndPark(piece);
          followOutcome = undefined;
          advertised = piece.identity;
          follows.length = 0;

          await touchSpace();
          await awaitEach(
            cycles,
            () =>
              host!.stats().currency.servedFromStore === 1 &&
              follows.length === 1,
          );
          await settled();

          expect(follows).toEqual([{ id: piece.root.id, running: false }]);
          expect(serves(piece.root)).toBe(false);
          expect(await recordOf(piece.root)).toEqual({ mark: 0, epoch: EPOCH });
        });

        describe("and a piece of its space that reads its result", () => {
          /**
           * Sets up a piece that reads the `out` of `source`'s result, as a
           * runtime that then stops it. Returns its root and the document
           * that holds its `plus`.
           */
          const setUpReader = async (
            source: { root: NormalizedFullLink },
          ): Promise<
            { root: NormalizedFullLink; plus: NormalizedFullLink }
          > => {
            const setup = openRuntime(setupSigner);
            const compiled = await setup.patternManager.compilePattern(
              READER_PROGRAM,
              { space },
            );
            const argument = setup.getCell<{ from: number }>(
              space,
              "currency reader argument",
              compiled.argumentSchema,
            );
            const result = setup.getCell<{ plus: number }>(
              space,
              "currency reader result",
              compiled.resultSchema,
            );
            const from = setup.getCellFromLink(source.root);
            await from.sync();
            const tx = setup.edit();
            argument.withTx(tx).set({ from: from.key("out") as never });
            setup.run(tx, compiled, argument, result);
            expect((await tx.commit().settled).error).toBeUndefined();
            await result.pull();
            const plus = result.key("plus").resolveAsCell()
              .getAsNormalizedFullLink();
            setup.runner.stop(result);
            await setup.idle();
            await setup.storageManager.synced();
            await closeLastRuntime();
            return {
              root: result.getAsNormalizedFullLink(),
              plus: { ...plus, path: [] } as NormalizedFullLink,
            };
          };

          /**
           * The release time the reconciliation record of the piece rooted
           * at `root` confirms its source at, as a runtime that runs nothing
           * reads it.
           */
          const confirmedAt = async (root: NormalizedFullLink) => {
            const reader = openRuntime(setupSigner);
            const cell = reader.getCellFromLink(root);
            await cell.sync();
            const confirmed = getPieceReconciliation(cell)?.confirmed;
            await closeLastRuntime();
            return confirmed?.releasedAt;
          };

          it("leaves both unstarted once the follow records a later release time of the same source, and starts both when the followed piece's pattern pointer moves, under `skip` (stored-output-currency.md test 40)", async () => {
            // The first tenure records both pieces without following the
            // origin. The second follows it for real, and finds the source
            // the piece runs offered at a release time the piece's record
            // does not hold, which the follow writes into the reconciliation
            // record of the piece's result document.
            followOutcome = "current";
            host = newHost("skip");
            const piece = await setUpTripler("system:system/probe/probe.tsx");
            const reader = await setUpReader(piece);
            await demand(
              { link: piece.root, root: true },
              { link: piece.out, root: false },
              { link: reader.root, root: true },
              { link: reader.plus, root: false },
            );
            await awaitEach(
              cycles,
              () => serves(piece.root) && serves(reader.root),
            );
            await settled();
            await host.spaceServer(space)!.park("test-park");
            followOutcome = undefined;
            advertised = piece.identity;
            releasedAt = "2026-11-28T12:00:00Z";
            follows.length = 0;

            await touchSpace();
            await awaitEach(
              cycles,
              () =>
                host!.stats().currency.servedFromStore === 2 &&
                follows.length === 1,
            );
            await settled();

            expect(follows).toEqual([{ id: piece.root.id, running: false }]);
            expect(await confirmedAt(piece.root)).toBe(
              Date.parse(releasedAt),
            );
            expect(serves(piece.root)).toBe(false);
            expect(serves(reader.root)).toBe(false);
            expect(await recordOf(piece.root)).toEqual({
              mark: 0,
              epoch: EPOCH,
            });
            expect(await recordOf(reader.root)).toEqual({
              mark: 0,
              epoch: EPOCH,
            });
            expect(host.stats().currency.pathSpared).toBeGreaterThan(0);
            expect(host.stats().currency.rearmed).toBe(0);

            await movePatternPointer(piece.root, QUADRUPLER_PROGRAM);
            await awaitEach(
              cycles,
              () => serves(piece.root) && serves(reader.root),
            );
          });

          it("finds no false judgment of either once the follow records a later release time of the same source, under `record`", async () => {
            followOutcome = "current";
            host = newHost("record");
            const piece = await setUpTripler("system:system/probe/probe.tsx");
            const reader = await setUpReader(piece);
            const demanded = [
              { link: piece.root, root: true },
              { link: piece.out, root: false },
              { link: reader.root, root: true },
              { link: reader.plus, root: false },
            ];
            await demand(...demanded);
            await awaitEach(
              cycles,
              () => serves(piece.root) && serves(reader.root),
            );
            await settled();
            await host.spaceServer(space)!.park("test-park");
            followOutcome = undefined;
            advertised = piece.identity;
            releasedAt = "2026-11-28T12:00:00Z";
            follows.length = 0;
            const stored = host.stats().currency.recordsStored;

            await touchSpace();
            await awaitEach(
              cycles,
              () =>
                serves(piece.root) && serves(reader.root) &&
                host!.stats().currency.recordsStored > stored,
            );
            await settled();

            expect(await confirmedAt(piece.root)).toBe(
              Date.parse(releasedAt),
            );
            expect(host.stats().currency.servable).toBe(2);
            expect(host.stats().currency.falseClean).toBe(0);
            expect(host.stats().currency.falseCleanUndecided).toBe(0);
          });
        });
      });
    });

    describe("park()", () => {
      // Each case holds one request the loop makes of the currency index
      // until the tenure that made it has parked. The parked tenure acts on
      // nothing the request returns, and the next tenure serves the space.

      /**
       * A gate for one request: `pass()` holds the first call made through
       * it until `release()`, and `entered` resolves once that call is made.
       */
      const gate = () => {
        const entered = Promise.withResolvers<void>();
        const released = Promise.withResolvers<void>();
        let held = false;
        return {
          entered: entered.promise,
          release: () => released.resolve(),
          pass: async () => {
            if (held) return;
            held = true;
            entered.resolve();
            await released.promise;
          },
        };
      };

      /** Parks the space's tenure while `release` lets its request go. */
      const parkAcross = async (release: () => void) => {
        const loop = host!.spaceServer(space)!;
        const parking = loop.park("test-park");
        expect(loop.active).toBe(false);
        release();
        await parking;
        await loop.whenParked;
      };

      it("ends the demand pass on a judgment that returns after the tenure parked, under `skip`", async () => {
        host = newHost("skip");
        const piece = await setUpTripler();
        await serveAndPark(piece);
        const judging = gate();
        const judge = server.judgeCurrencyRoots.bind(server);
        using _judge = stub(
          server,
          "judgeCurrencyRoots",
          async (...args: Parameters<typeof server.judgeCurrencyRoots>) => {
            await judging.pass();
            return await judge(...args);
          },
        );
        const failures = warnings("structure-load-pass-failed");

        await touchSpace();
        await judging.entered;
        await parkAcross(judging.release);
        await touchSpace();
        await awaitEach(
          cycles,
          () => host!.stats().currency.servedFromStore === 2,
        );
        await settled();

        expect(warnings("structure-load-pass-failed")).toBe(failures);
        expect(serves(piece.root)).toBe(false);
        await outIs(6);
      });

      it("ends the wave on an advance of the marks that returns after the tenure parked, under `skip`", async () => {
        host = newHost("skip");
        const piece = await setUpTripler();
        await serveAndPark(piece);
        await touchSpace();
        await awaitEach(
          cycles,
          () => host!.stats().currency.servedFromStore === 1,
        );
        await settled();
        const advancing = gate();
        const advance = server.advanceCurrency.bind(server);
        using _advance = stub(
          server,
          "advanceCurrency",
          async (...args: Parameters<typeof server.advanceCurrency>) => {
            await advancing.pass();
            return await advance(...args);
          },
        );

        await setValue(5);
        await advancing.entered;
        const parked = servingRuntime!;
        using settles = spy(parked, "idle");
        await parkAcross(advancing.release);
        await clock.settle();

        // The parked tenure's wave settles nothing on its runtime.
        expect(settles.calls.length).toBe(0);
        await touchSpace();
        await awaitEach(cycles, () => serves(piece.root));
        await outIs(15);
      });
    });
  });
});
