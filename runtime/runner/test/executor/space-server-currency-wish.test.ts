import { expect } from "@std/expect";
import { Identity } from "@commonfabric/identity";
import { aclDocId } from "@commonfabric/memory/acl";
import { resolveScopeKey, scopeOfScopeKey } from "@commonfabric/memory/v2";
import * as Engine from "@commonfabric/memory/v2/engine";
import { waitForCellValue } from "@commonfabric/integration/wait-for-cell-value";
import {
  selectCurrencyPiece,
  selectCurrencyWriters,
} from "@commonfabric/memory/v2/currency-index";
import type * as MemoryV2Server from "@commonfabric/memory/v2/server";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";
import { clock } from "@commonfabric/test-support/fake-clock";
import { stub } from "@std/testing/mock";

import { ExecutorHost } from "../../src/executor/host.ts";
import type { CurrencyIndexMode } from "../../src/executor/store-currency.ts";
import type { RuntimeProgram } from "../../src/harness/types.ts";
import { resolveEntryIdentity } from "../../src/index.ts";
import type { Cell } from "../../src/cell.ts";
import type { NormalizedFullLink } from "../../src/link-types.ts";
import { rawMetaWriteAuthorization } from "../../src/meta-seam.ts";
import { RELEASED_AT_HEADER } from "../../src/pattern-release-time.ts";
import { Runtime, type RuntimeFetch } from "../../src/runtime.ts";
import type {
  PieceCurrencySlice,
  PieceCurrencySnapshot,
} from "../../src/scheduler/piece-currency.ts";
import type { MemorySpace } from "../../src/storage/interface.ts";
import { EmulatedStorageManager } from "../../src/storage/v2-emulate.ts";
import { newSharedServer } from "../memory-v2-test-utils.ts";
import { ArrivalLog, awaitEach } from "../support/serving-waits.ts";
import { sessionDemandOf } from "../support/session-demand.ts";

const spaceSigner = await Identity.fromPassphrase(
  "space-server currency wish space",
);
const space = spaceSigner.did() as MemorySpace;
const serviceSigner = await Identity.fromPassphrase(
  "space-server currency wish service",
);
const setupSigner = await Identity.fromPassphrase(
  "space-server currency wish setup",
);
const aliceSigner = await Identity.fromPassphrase(
  "space-server currency wish alice",
);
const home = aliceSigner.did() as MemorySpace;
const bobSigner = await Identity.fromPassphrase(
  "space-server currency wish bob",
);

/** The tag alice's one favorite carries. */
const FAVORITE_TAG = "currency_wish_favorite";

/** The interval, in seconds, of the clock the interval cases wish for. */
const INTERVAL_SECONDS = 60;

/**
 * A piece with one wish, called with `options`, and one derived output,
 * `reader`, that holds what the wish resolved to.
 */
const wishProgram = (options: string): RuntimeProgram => ({
  main: "/main.tsx",
  files: [{
    name: "/main.tsx",
    contents: [
      "import { computed, pattern, wish } from 'commonfabric';",
      "export default pattern<{ n?: number }, { reader: string }>(() => {",
      `  const found = wish<any>(${options});`,
      "  return {",
      "    reader: computed(() => JSON.stringify(found.result ?? null)),",
      "  };",
      "});",
    ].join("\n"),
  }],
});

/**
 * A piece whose wish reads the viewer's favorites, with one derived output,
 * `reader`, that holds what the wish resolved to, and a handler, `add`, that
 * appends to `notes`.
 */
const KEEPER_PROGRAM: RuntimeProgram = {
  main: "/main.tsx",
  files: [{
    name: "/main.tsx",
    contents: [
      "import {",
      "  computed,",
      "  handler,",
      "  pattern,",
      "  type Stream,",
      "  wish,",
      "  Writable,",
      "} from 'commonfabric';",
      "const add = handler<{ text: string }, { notes: Writable<string[]> }>(",
      "  (event, { notes }) => { notes.push(event.text); },",
      ");",
      "export default pattern<",
      "  { n?: number },",
      "  { reader: string; notes: string[]; add: Stream<{ text: string }> }",
      ">(() => {",
      "  const found = wish<any>({ query: '#favorites' });",
      "  const notes = new Writable<string[]>([]).for('notes');",
      "  return {",
      "    reader: computed(() => JSON.stringify(found.result ?? null)),",
      "    notes,",
      "    add: add({ notes }),",
      "  };",
      "});",
    ].join("\n"),
  }],
};

// A piece with one derived output, `out`, and one computation that writes
// twice its `value` through `sink`, a cell the piece was handed.
const SIDE_WRITER_PROGRAM: RuntimeProgram = {
  main: "/main.tsx",
  files: [{
    name: "/main.tsx",
    contents: [
      "import { computed, pattern, Writable } from 'commonfabric';",
      "export default pattern<",
      "  { value: number; sink: Writable<number> },",
      "  { out: number }",
      ">(({ value, sink }) => {",
      "  computed(() => {",
      "    sink.set(value * 2);",
      "  });",
      "  return { out: computed(() => value * 3) };",
      "});",
    ].join("\n"),
  }],
};

/** Where a serving runtime fetches the source of a home space's root. */
const HOME_PATH = "/api/patterns/system/home/home.tsx";

/**
 * The root a serving loop creates in a home space: a list of favorites,
 * which setup writes, and one derived output, so that the piece has a
 * computation to record.
 */
const HOME_SOURCE = [
  "import { computed, pattern, Writable } from 'commonfabric';",
  "export default pattern<Record<string, never>, { favorites: unknown[]; marker: string }>(() => ({",
  "  favorites: Writable.of<unknown[]>([]),",
  "  marker: computed(() => 'home'),",
  "}));",
  "",
].join("\n");

/**
 * The release time `homeFetch` sends beside the identity of `HOME_SOURCE`,
 * or `undefined` for none.
 */
let homeReleasedAt: string | undefined;

/**
 * Serves `HOME_SOURCE` at `HOME_PATH`, and its identity, with
 * `homeReleasedAt`, where the path is asked for one, and fetches anything
 * else as `fetch()` does.
 */
const homeFetch: RuntimeFetch = (input, init) => {
  const url = new URL(
    typeof input === "string"
      ? input
      : input instanceof URL
      ? input.href
      : input.url,
  );
  if (url.pathname !== HOME_PATH) return fetch(input, init);
  return url.searchParams.has("identity")
    ? resolveEntryIdentity(HOME_PATH, () => Promise.resolve(HOME_SOURCE))
      .then((identity) =>
        new Response(
          identity,
          homeReleasedAt === undefined
            ? undefined
            : { headers: { [RELEASED_AT_HEADER]: homeReleasedAt } },
        )
      )
    : Promise.resolve(new Response(HOME_SOURCE));
};

/**
 * Longer than the memory server keeps the session of a client that left.
 */
const DETACHED_SESSION_MS = 31_000;

/** The epoch the hosts of these tests record under. */
const EPOCH = "test-epoch";

describe("SpaceServer", () => {
  let server: MemoryV2Server.Server;
  let host: ExecutorHost | undefined;
  // The host makes a serving runtime for each space it serves, and it serves
  // alice's home space as well as the one the pieces are in.
  let servingRuntimes: Runtime[];
  let cycles: ArrivalLog<unknown>;
  const opened: { runtime: Runtime; manager: EmulatedStorageManager }[] = [];

  /**
   * A runtime over the shared server, acting for `as`. It runs the pieces it
   * is handed where `serverExecution` is `true`, as a browser client does.
   */
  const openRuntime = (as: Identity, serverExecution: boolean): Runtime => {
    const manager = EmulatedStorageManager.connectTo(server, { as });
    const runtime = new Runtime({
      apiUrl: new URL(import.meta.url),
      storageManager: manager,
      experimental: { serverExecution },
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
    servingRuntimes = [];
    cycles = new ArrivalLog();
    homeReleasedAt = undefined;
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

  /** A host serving the space, keeping the currency index as `mode` says. */
  const newHost = (mode: CurrencyIndexMode): ExecutorHost =>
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
          fetch: homeFetch,
        });
        servingRuntimes.push(runtime);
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
        currencyIndex: mode,
        currencyEpoch: EPOCH,
      },
      onWaveCycle: cycles.record,
    });

  /** Whether a serving runtime runs the piece rooted at `root`. */
  const serves = (root: NormalizedFullLink) =>
    servingRuntimes.some((runtime) =>
      runtime.runner.isRunning(runtime.getCellFromLink(root))
    );

  /** What the scheduler that runs the piece would record of it now. */
  const snapshotOf = (root: NormalizedFullLink) => {
    for (const runtime of servingRuntimes) {
      const taken = runtime.scheduler.pieceCurrencySnapshot(space, root.id);
      if (taken !== undefined) return taken;
    }
    return undefined;
  };

  /** The slices of `taken` at a key of `scope`. */
  const slicesAt = (
    taken: PieceCurrencySnapshot | undefined,
    scope: "space" | "user" | "session",
  ) =>
    (taken?.slices ?? []).filter((slice) =>
      scopeOfScopeKey(slice.key) === scope
    );

  /** The spaces other than the pieces' own that `slice` read. */
  const otherSpacesReadBy = (slice: PieceCurrencySlice): MemorySpace[] => [
    ...new Set(
      slice.reads.filter((read) => read.space !== space).map((read) =>
        read.space
      ),
    ),
  ];

  /** What the currency index holds of the piece's slice at `slice`. */
  const recordOf = async (root: NormalizedFullLink, slice = "space") =>
    selectCurrencyPiece(await server.engineForSpace(space), {
      piece: root.id,
      slice,
    });

  /** Commits a write to a document no piece reads. */
  const touchSpace = async () => {
    const writer = openRuntime(setupSigner, false);
    const cell = writer.getCell<number>(space, "currency wish touch", {
      type: "number",
    });
    await cell.sync();
    const tx = writer.edit();
    cell.withTx(tx).set(1);
    expect((await tx.commit().settled).error).toBeUndefined();
    await writer.storageManager.synced();
    await closeLastRuntime();
  };

  /**
   * Gives the home space of `viewer`, alice by default, one favorite, tagged
   * `FAVORITE_TAG`.
   */
  const seedHome = async (viewer = aliceSigner) => {
    const home = viewer.did() as MemorySpace;
    const writer = openRuntime(viewer, false);
    const tx = writer.edit();
    const favorite = writer.getCell(home, "favorite", undefined, tx);
    favorite.set({ name: "a favorite" });
    writer.getCell(home, home, undefined, tx).set({
      defaultPattern: {
        favorites: [{ cell: favorite, tags: [FAVORITE_TAG] }],
      },
    });
    expect((await tx.commit().settled).error).toBeUndefined();
    await writer.storageManager.synced();
    await closeLastRuntime();
  };

  /**
   * Runs `program` as alice's own client, which watches its result, and
   * resolves with the piece's root and that result once the serving loop
   * runs it and has stored a record. `argument` makes the piece's argument
   * inside the transaction that starts it.
   */
  const watch = async <Result = Record<string, unknown>>(
    program: RuntimeProgram,
    argument: (
      alice: Runtime,
      tx: ReturnType<Runtime["edit"]>,
    ) => Record<string, unknown> = () => ({}),
  ): Promise<
    { alice: Runtime; root: NormalizedFullLink; result: Cell<Result> }
  > => {
    const alice = openRuntime(aliceSigner, true);
    const compiled = await alice.patternManager.compilePattern(program, {
      space,
    });
    const argumentCell = alice.getCell<Record<string, unknown>>(
      space,
      "currency wish argument",
      compiled.argumentSchema,
    );
    const result = alice.getCell<Result>(
      space,
      "currency wish result",
      compiled.resultSchema,
    );
    await argumentCell.sync();
    await result.sync();
    const tx = alice.edit();
    argumentCell.withTx(tx).set(argument(alice, tx));
    alice.run(tx, compiled, argumentCell, result);
    expect((await tx.commit().settled).error).toBeUndefined();
    result.sink(() => {});
    const root = result.getAsNormalizedFullLink();
    await awaitEach(
      cycles,
      () => host!.stats().currency.recordsStored > 0 && serves(root),
    );
    return { alice, root, result };
  };

  /** Resolves once a slice of the piece at `root` read the space `read`. */
  const sliceReads = (root: NormalizedFullLink, read: MemorySpace) =>
    awaitEach(
      cycles,
      () =>
        slicesAt(snapshotOf(root), "user").some((slice) =>
          slice.reads.some((entry) => entry.space === read)
        ),
    );

  /**
   * Renames the favorite of `viewer`, alice by default, as a runtime that
   * runs nothing.
   */
  const renameFavorite = async (viewer = aliceSigner) => {
    const writer = openRuntime(viewer, false);
    const favorite = writer.getCell<{ name: string }>(
      viewer.did() as MemorySpace,
      "favorite",
      { type: "object", properties: { name: { type: "string" } } },
    );
    await favorite.sync();
    const tx = writer.edit();
    favorite.withTx(tx).key("name").set("another name");
    expect((await tx.commit().settled).error).toBeUndefined();
    await writer.storageManager.synced();
    await closeLastRuntime();
  };

  /** Resolves once the loop has left a root unloaded on a judgment. */
  const servedFromStore = () =>
    awaitEach(cycles, () => host!.stats().currency.servedFromStore > 0);

  /**
   * Moves the pattern pointer of the piece rooted at `root` to the pattern
   * `program` compiles to, as a runtime that runs nothing.
   */
  const movePatternPointer = async (
    root: NormalizedFullLink,
    program: RuntimeProgram,
  ) => {
    const writer = openRuntime(setupSigner, false);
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

  describe("instance members", () => {
    describe("recording a piece whose wish reads the viewer's home space", () => {
      for (
        const [target, options] of [
          ["#favorites", "{ query: '#favorites' }"],
          [
            "a hashtag among the viewer's favorites",
            `{ query: '#${FAVORITE_TAG}', scope: ['~'] }`,
          ],
          ["#profileName", "{ query: '#profileName' }"],
        ]
      ) {
        it(`files the reads in the home space under the viewer's slice, each at the seq it was read at, and stores that slice clean, for ${target}`, async () => {
          await seedHome();
          host = newHost("record");
          const { root } = await watch(wishProgram(options));
          await awaitEach(
            cycles,
            () =>
              slicesAt(snapshotOf(root), "user").some((slice) =>
                slice.reads.some((read) => read.space === home)
              ),
          );
          await host.whenQuiescent();

          const taken = snapshotOf(root)!;
          const [viewer] = slicesAt(taken, "user");
          const others = taken.slices.filter((slice) => slice !== viewer);
          expect(taken.unvouched).toEqual([]);
          expect(taken.slices.flatMap((slice) => slice.unvouched)).toEqual([]);
          expect(otherSpacesReadBy(viewer)).toEqual([home]);
          expect(
            viewer.reads.filter((read) => read.space === home).map((read) =>
              typeof read.seq
            ),
          ).not.toContain("undefined");
          expect(others.flatMap(otherSpacesReadBy)).toEqual([]);
          expect(host.stats().currency.unvouched).toEqual({});
          expect(await recordOf(root)).toEqual({ mark: 0, epoch: EPOCH });
          expect(await recordOf(root, viewer.key)).toEqual({
            mark: 0,
            epoch: EPOCH,
          });
        });
      }

      /**
       * Serves a piece that wishes for `#favorites` until alice's slice of
       * it is recorded, then parks the space, and returns the piece's root
       * with alice's runtime, which goes on watching it.
       */
      const serveAndPark = async (): Promise<
        { alice: Runtime; root: NormalizedFullLink }
      > => {
        const watched = await watch(wishProgram("{ query: '#favorites' }"));
        await sliceReads(watched.root, home);
        await host!.whenQuiescent();
        await host!.spaceServer(space)!.park("test-park");
        return watched;
      };

      it("counts a root that rests on the viewer's slice as one the store could serve, under `record`", async () => {
        await seedHome();
        host = newHost("record");
        const { root } = await serveAndPark();

        await touchSpace();
        await awaitEach(cycles, () => serves(root));
        await host.whenQuiescent();

        expect(host.stats().currency.servable).toBeGreaterThan(0);
        expect(host.stats().currency.refused["owner-not-clean"])
          .toBeUndefined();
        expect(host.stats().currency.falseClean).toBe(0);
      });

      it("refuses that root once the home space changed while nothing served the piece, under `record`", async () => {
        await seedHome();
        host = newHost("record");
        const { root } = await serveAndPark();

        await renameFavorite();
        await touchSpace();
        await awaitEach(cycles, () => serves(root));
        await host.whenQuiescent();

        expect(host.stats().currency.servable).toBe(0);
        expect(host.stats().currency.refused["owner-not-clean"])
          .toBeGreaterThan(0);
      });

      it("leaves the piece unstarted for a viewer whose home space has not changed, under `skip`", async () => {
        await seedHome();
        host = newHost("skip");
        const { root } = await serveAndPark();

        await touchSpace();
        await servedFromStore();
        await host.whenQuiescent();

        expect(serves(root)).toBe(false);
        expect(host.stats().currency.refused["owner-not-clean"])
          .toBeUndefined();
      });

      it("starts the piece once the viewer's home space changed while nothing served it, under `skip`", async () => {
        await seedHome();
        host = newHost("skip");
        const { root } = await serveAndPark();

        await renameFavorite();
        await touchSpace();
        await awaitEach(cycles, () => serves(root));
        await host.whenQuiescent();

        expect(host.stats().currency.servedFromStore).toBe(0);
      });

      it("starts a piece left unstarted once the home space of a viewer watching it changes, and the viewer reads the new value, under `skip`", async () => {
        await seedHome();
        host = newHost("skip");
        const { alice, root } = await serveAndPark();
        await touchSpace();
        await servedFromStore();
        await host.whenQuiescent();
        expect(serves(root)).toBe(false);

        await renameFavorite();

        await awaitEach(cycles, () => serves(root));
        await waitForCellValue(
          alice,
          alice.getCellFromLink<{ reader: string }>(root).key("reader"),
          (value: string | undefined) =>
            value?.includes("another name") === true,
          { stuckLabel: "alice's `reader` to hold the favorite's new name" },
        );
        expect(host.stats().currency.indexWakes).toBeGreaterThan(0);
      });

      it("leaves the piece unstarted when the home space of a viewer who is no longer watching changes, under `skip`", async () => {
        // The loop is told of the change and judges again, and asks nothing
        // of a space that no slice a session demands under has read.

        const bobHome = bobSigner.did() as MemorySpace;
        await seedHome();
        await seedHome(bobSigner);
        host = newHost("skip");
        const program = wishProgram("{ query: '#favorites' }");
        const { root } = await watch(program);
        await sliceReads(root, home);
        const bob = openRuntime(bobSigner, true);
        const compiled = await bob.patternManager.compilePattern(program, {
          space,
        });
        const bobResult = bob.getCell<Record<string, unknown>>(
          space,
          "currency wish result",
          compiled.resultSchema,
        );
        await bobResult.sync();
        bobResult.sink(() => {});
        await sliceReads(root, bobHome);
        await host.whenQuiescent();
        await host.spaceServer(space)!.park("test-park");
        await touchSpace();
        await servedFromStore();
        await host.whenQuiescent();
        // Bob's runtime is the one opened last. The session of a client
        // that left counts as demand until it expires.
        await closeLastRuntime();
        await clock.tick(DETACHED_SESSION_MS);
        await host.whenQuiescent();
        const wakes = host.stats().currency.indexWakes;

        await renameFavorite(bobSigner);

        await awaitEach(
          cycles,
          () => host!.stats().currency.indexWakes > wakes,
        );
        await host.whenQuiescent();
        expect(serves(root)).toBe(false);
      });
    });

    describe("recording a piece whose wish reads a home space its serving loop created", () => {
      // The loop that serves alice's home space makes its root, from
      // `HOME_SOURCE`, in a setup run, and starts and records the root's
      // piece: the root document, the piece's result and its list of
      // favorites are written in the loop's commit, and no computation
      // writes them. The wish reads those three.

      /**
       * Gives alice's home space an access list that names her its owner,
       * which is what has its serving loop create the root, and resolves
       * with alice's runtime once the home space's index holds a record of
       * the root's piece, and with that piece's result.
       */
      const createHome = async () => {
        await server.writeDocument(home, aclDocId(home), {
          [aliceSigner.did()]: "OWNER",
        });
        const alice = openRuntime(aliceSigner, true);
        const slot = alice.getCell(home, home).key("defaultPattern");
        await slot.sync();
        slot.sink(() => {});
        await waitForCellValue(
          alice,
          slot,
          (value: unknown) => value !== undefined,
          { stuckLabel: "alice's home space to hold a root" },
        );
        const piece = slot.resolveAsCell();
        await awaitEach(
          cycles,
          async () =>
            selectCurrencyPiece(await server.engineForSpace(home), {
              piece: piece.getAsNormalizedFullLink().id,
              slice: "space",
            }) !== undefined,
        );
        return { alice, piece };
      };

      /**
       * Serves a piece that wishes for `#favorites` until alice's slice of
       * it has read her home space and the loop is quiescent, and returns
       * the piece's root and that slice's key.
       */
      const serveReader = async () => {
        const { root } = await watch(wishProgram("{ query: '#favorites' }"));
        await awaitEach(
          cycles,
          () =>
            slicesAt(snapshotOf(root), "user").some((slice) =>
              slice.reads.some((read) => read.space === home)
            ),
        );
        await host!.whenQuiescent();
        const [viewer] = slicesAt(snapshotOf(root), "user");
        return { root, viewer };
      };

      it("stores clean the viewer's slice that read what the setup run wrote", async () => {
        host = newHost("skip");
        await createHome();

        const { root, viewer } = await serveReader();

        expect(otherSpacesReadBy(viewer)).toEqual([home]);
        expect(await recordOf(root, viewer.key)).toEqual({
          mark: 0,
          epoch: EPOCH,
        });
      });

      it("leaves the piece unstarted for that viewer while the home space has not changed, under `skip`", async () => {
        host = newHost("skip");
        await createHome();
        const { root } = await serveReader();
        await host.spaceServer(space)!.park("test-park");

        await touchSpace();
        await awaitEach(
          cycles,
          () => host!.stats().currency.servedFromStore > 0,
        );
        await host.whenQuiescent();

        expect(serves(root)).toBe(false);
        expect(host.stats().currency.refused["owner-not-clean"])
          .toBeUndefined();
      });

      it("leaves the piece unstarted after the home space's loop recorded a later release time of the same source on the Home piece, and starts it once the list changes, under `skip` (stored-output-currency-across-spaces.md test 28)", async () => {
        // The list of favorites stands in for the viewer's profile: the
        // wish reads it, and it is what a viewer changes.
        host = newHost("skip");
        const { alice, piece } = await createHome();
        const { root } = await serveReader();
        await host.spaceServer(space)!.park("test-park");
        await host.spaceServer(home)!.park("test-park");
        homeReleasedAt = "2026-11-28T12:00:00Z";
        const released = Date.parse(homeReleasedAt);
        const pieceId = piece.getAsNormalizedFullLink().id;
        /**
         * The release time the Home piece's reconciliation record holds, in
         * milliseconds since the epoch.
         */
        const confirmedAt = async () =>
          (Engine.read(await server.engineForSpace(home), {
            id: pieceId,
            scopeKey: "space",
          }) as
            | { pieceReconciliation?: { confirmed?: { releasedAt?: number } } }
            | undefined)?.pieceReconciliation?.confirmed?.releasedAt;

        // A demand in the home space has its loop follow the Home piece's
        // origin, which records the release time.
        const writer = openRuntime(aliceSigner, false);
        const touch = writer.getCell<number>(home, "currency wish home touch", {
          type: "number",
        });
        await touch.sync();
        const tx = writer.edit();
        touch.withTx(tx).set(1);
        expect((await tx.commit().settled).error).toBeUndefined();
        await writer.storageManager.synced();
        await awaitEach(cycles, async () => await confirmedAt() === released);
        await host.whenQuiescent();

        await touchSpace();
        await awaitEach(
          cycles,
          () => host!.stats().currency.servedFromStore > 0,
        );
        await host.whenQuiescent();

        expect(serves(root)).toBe(false);
        expect(host.stats().currency.refused["owner-not-clean"])
          .toBeUndefined();

        const change = alice.edit();
        piece.withTx(change).key("favorites").set([]);
        piece.withTx(change).key("favorites").push({ name: "a favorite" });
        expect((await change.commit().settled).error).toBeUndefined();
        await alice.storageManager.synced();
        await awaitEach(cycles, () => serves(root));
      });

      it("starts the piece once the list the setup run wrote changed while nothing served it, under `skip`", async () => {
        host = newHost("skip");
        const { alice, piece } = await createHome();
        const { root } = await serveReader();
        await host.spaceServer(space)!.park("test-park");

        const tx = alice.edit();
        piece.withTx(tx).key("favorites").set([]);
        piece.withTx(tx).key("favorites").push({ name: "a favorite" });
        expect((await tx.commit().settled).error).toBeUndefined();
        await alice.storageManager.synced();
        await touchSpace();
        await awaitEach(cycles, () => serves(root));
        await host.whenQuiescent();

        expect(host.stats().currency.servedFromStore).toBe(0);
      });
    });

    describe("carrying demand into the home space a piece's wish read", () => {
      /** The rows another space carries into alice's home space. */
      const carriedIntoHome = () =>
        server.demandForSpace(home).flatMap((share) => [
          ...share.rows.values(),
        ]).filter((row) => row.origin !== undefined);

      /**
       * Gives alice's home space an access list that names her its owner,
       * as a home space has: a demand is carried into a space with its
       * actor's pair only for an actor who may read it.
       */
      const ownHome = async () => {
        await server.writeDocument(home, aclDocId(home), {
          [aliceSigner.did()]: "OWNER",
        });
      };

      it("offers the viewer's demand for what the wish read there, none of which stands while the home space's index proves it current", async () => {
        await seedHome();
        await ownHome();
        host = newHost("record");
        await watch(wishProgram("{ query: '#favorites' }"));
        await awaitEach(cycles, () => host!.stats().currency.carried > 0);
        await host.whenQuiescent();

        expect(host.stats().currency.carriedRefused).toBe(0);
        expect(carriedIntoHome()).toEqual([]);
      });

      it("offers what the wish read in a home space with no access list, which refuses none of it", async () => {
        // A shared instance is read whoever the run is for, so its demand
        // is taken without the viewer's grant.

        await seedHome();
        host = newHost("record");
        await watch(wishProgram("{ query: '#favorites' }"));
        await awaitEach(cycles, () => host!.stats().currency.carried > 0);
        await host.whenQuiescent();

        expect(host.stats().currency.carriedRefused).toBe(0);
      });

      it("carries the viewer's demand alone where a session that names no viewer demands a document of the space too", async () => {
        await seedHome();
        await ownHome();
        const demandFor = server.demandForSpace.bind(server);
        using _demand = stub(
          server,
          "demandForSpace",
          (...args: Parameters<typeof server.demandForSpace>) => {
            const shares = demandFor(...args);
            return args[0] !== space ? shares : [
              ...shares,
              ...sessionDemandOf([{
                id: "of:currency-wish-anonymous",
                scope: "space",
                scopeKey: "space",
                root: false,
              }]),
            ];
          },
        );
        const carry = server.setCarriedDemand.bind(server);
        const origins = new Set<string | undefined>();
        using _carry = stub(
          server,
          "setCarriedDemand",
          (...args: Parameters<typeof server.setCarriedDemand>) => {
            for (const row of args[2]) origins.add(row.origin.sessionId);
            return carry(...args);
          },
        );
        host = newHost("record");
        await watch(wishProgram("{ query: '#favorites' }"));
        await awaitEach(cycles, () => host!.stats().currency.carried > 0);
        await host.whenQuiescent();

        expect(host.stats().currency.carriedRefused).toBe(0);
        expect(origins.size).toBe(1);
        expect(origins.has("")).toBe(false);
      });

      it("counts nothing as carried once the loop has parked", async () => {
        await seedHome();
        await ownHome();
        host = newHost("record");
        await watch(wishProgram("{ query: '#favorites' }"));
        await awaitEach(cycles, () => host!.stats().currency.carried > 0);
        await host.whenQuiescent();

        await host.spaceServer(space)!.park("test-park");

        expect(host.stats().currency.carried).toBe(0);
      });
    });

    describe("recording a piece whose wish reads nothing outside its space", () => {
      for (
        const [target, options] of [
          ["#default", "{ query: '#default' }"],
          ["the space's root", "{ query: '/' }"],
          ["the one-shot `#now`", "{ query: '#now' }"],
        ]
      ) {
        it(`vouches for every slice, for ${target}`, async () => {
          host = newHost("record");
          const { root } = await watch(wishProgram(options));
          await host.whenQuiescent();

          const taken = snapshotOf(root)!;
          expect(taken.unvouched).toEqual([]);
          expect(taken.slices.flatMap((slice) => slice.unvouched)).toEqual(
            [],
          );
          expect(host.stats().currency.unvouched).toEqual({});
          expect(await recordOf(root)).toEqual({ mark: 0, epoch: EPOCH });
        });
      }
    });

    describe("judging a document a wish keeps for each user, which a client watches as a root", () => {
      // A wish that reads the viewer's home space keeps what it found in a
      // document each user holds an instance of, which a computation of the
      // piece writes, and a client that watches the piece watches that
      // document as a root. A run with no demander writes the serving
      // identity's instance of it, with a back-link to the piece, and a
      // structure load of the root reads that instance and starts the piece.

      /** Runs `KEEPER_PROGRAM` as the serving identity's own client, and stops. */
      const runAsServingIdentity = async () => {
        const service = openRuntime(serviceSigner, false);
        const compiled = await service.patternManager.compilePattern(
          KEEPER_PROGRAM,
          { space },
        );
        const argument = service.getCell<Record<string, unknown>>(
          space,
          "currency wish argument",
          compiled.argumentSchema,
        );
        const result = service.getCell<Record<string, unknown>>(
          space,
          "currency wish result",
          compiled.resultSchema,
        );
        const tx = service.edit();
        argument.withTx(tx).set({});
        service.run(tx, compiled, argument, result);
        expect((await tx.commit().settled).error).toBeUndefined();
        await result.pull();
        service.runner.stop(result);
        await service.idle();
        await service.storageManager.synced();
        await closeLastRuntime();
      };

      /**
       * The ids of the documents no computation's id names that the
       * sessions of `principal` demand as roots at that user's own instance.
       */
      const userRootsOf = (principal: string): string[] => [
        ...new Set(
          server.demandForSpace(space, {
            excludePrincipal: serviceSigner.did(),
          }).flatMap((share) => [...share.rows.values()]).filter((row) =>
            row.root && row.scope === "user" &&
            row.identity?.principal === principal &&
            !row.id.startsWith("computed:")
          ).map((row) => row.id),
        ),
      ];

      /**
       * Seeds alice's home space, has the serving identity run the piece
       * with no demander, serves it to alice until her slice is recorded,
       * and parks the space. Returns what `watch()` does.
       */
      const serveAliceAndPark = async () => {
        await seedHome();
        await runAsServingIdentity();
        host = newHost("skip");
        const watched = await watch<
          { reader: string; notes: string[]; add: { text: string } }
        >(KEEPER_PROGRAM);
        await sliceReads(watched.root, home);
        await host.whenQuiescent();
        await host.spaceServer(space)!.park("test-park");
        return watched;
      };

      /**
       * Has the next tenure judge alice's roots, and resolves once it left
       * one unloaded and came to rest.
       */
      const returnAsAlice = async () => {
        await touchSpace();
        await servedFromStore();
        await host!.whenQuiescent();
      };

      it("holds the serving identity's instance of that document and the user's, and one record that writes it", async () => {
        const { root } = await serveAliceAndPark();
        const engine = await server.engineForSpace(space);

        const [kept, ...others] = userRootsOf(aliceSigner.did());
        expect(others).toEqual([]);
        expect(selectCurrencyWriters(engine, { space, id: kept })).toEqual([
          root.id,
        ]);
        for (const signer of [serviceSigner, aliceSigner]) {
          expect(
            Engine.read(engine, {
              id: kept,
              scopeKey: resolveScopeKey("user", { principal: signer.did() }),
            }),
          ).not.toBeNull();
        }
      });

      it("leaves the piece unstarted for a returning user, under `skip`", async () => {
        const { root } = await serveAliceAndPark();

        await returnAsAlice();

        expect(serves(root)).toBe(false);
        expect(host!.stats().currency.falseClean).toBe(0);
      });

      it("returns that document as a root the store can serve, judged as the piece, for a returning user", async () => {
        const { root } = await serveAliceAndPark();
        await returnAsAlice();
        const [kept] = userRootsOf(aliceSigner.did());

        expect(
          (await server.judgeCurrencyRoots(space, [kept], {
            excludePrincipal: serviceSigner.did(),
            epoch: EPOCH,
            scoped: [kept],
          })).servable,
        ).toEqual([{ root: kept, piece: root.id, origins: [] }]);
      });

      it("starts the piece for a user who has not visited, and counts that user's instance as not vouched for, under `skip`", async () => {
        const { root } = await serveAliceAndPark();
        await returnAsAlice();
        await seedHome(bobSigner);
        const bob = openRuntime(bobSigner, true);
        const result = bob.getCellFromLink(root);
        await result.sync();

        result.sink(() => {});

        await awaitEach(cycles, () => serves(root));
        await host!.whenQuiescent();
        expect(host!.stats().currency.refused["unvouched-instance"])
          .toBeGreaterThan(0);
        expect(
          (await recordOf(
            root,
            resolveScopeKey("user", { principal: bobSigner.did() }),
          ))?.mark,
        ).toBe(0);
      });

      it("starts the piece once the returning user's home space changes while it is left unstarted, under `skip`", async () => {
        const { alice, root } = await serveAliceAndPark();
        await returnAsAlice();
        expect(serves(root)).toBe(false);

        await renameFavorite();

        await awaitEach(cycles, () => serves(root));
        await waitForCellValue(
          alice,
          alice.getCellFromLink<{ reader: string }>(root).key("reader"),
          (value: string | undefined) =>
            value?.includes("another name") === true,
          { stuckLabel: "alice's `reader` to hold the favorite's new name" },
        );
      });

      it("starts the piece once its pattern pointer moves while it is left unstarted, under `skip`", async () => {
        const { root } = await serveAliceAndPark();
        await returnAsAlice();
        expect(serves(root)).toBe(false);
        const rearmed = host!.stats().currency.rearmed;

        await movePatternPointer(root, wishProgram("{ query: '#favorites' }"));

        await awaitEach(cycles, () => serves(root));
        expect(host!.stats().currency.rearmed).toBeGreaterThan(rearmed);
      });

      it("starts the piece for an event to its stream, and runs the handler, where it was left unstarted, under `skip`", async () => {
        const { result, root } = await serveAliceAndPark();
        await returnAsAlice();
        expect(serves(root)).toBe(false);

        result.key("add").send({ text: "sent while unstarted" });

        await awaitEach(cycles, () => serves(root));
        await host!.whenQuiescent();
        // Read as a runtime that runs nothing, which holds what the store
        // does and no preview of the handler's write.
        const reader = openRuntime(setupSigner, false);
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
      });
    });

    describe("recording a piece whose headless wish shares a hashtag resolver", () => {
      it("vouches for every slice, which reads what the resolver read", async () => {
        // The resolver is one computation for every wish of its query in the
        // space, and names no piece, so the slice that read its result takes
        // over its read of the space's root.

        host = newHost("record");
        const { alice, root } = await watch(
          wishProgram(
            `{ query: '#${FAVORITE_TAG}', scope: ['.'], headless: true }`,
          ),
        );
        await host.whenQuiescent();

        const taken = snapshotOf(root)!;
        expect(taken.slices.flatMap((slice) => slice.unvouched)).toEqual([]);
        expect(
          slicesAt(taken, "space")[0].reads.map((read) => read.id),
        ).toContain(alice.getCell(space, space).getAsNormalizedFullLink().id);
        expect(host.stats().currency.unvouched).toEqual({});
        expect(await recordOf(root)).toEqual({ mark: 0, epoch: EPOCH });
      });
    });

    describe("recording a piece whose wish reads the interval clock", () => {
      /** The time the interval clock holds at `at`, as `reader` shows it. */
      const tickAt = (at: number) =>
        JSON.stringify(
          Math.floor(at / (INTERVAL_SECONDS * 1000)) *
            (INTERVAL_SECONDS * 1000),
        );

      /**
       * Sets the clock piece up as a runtime that then stops it, so the
       * store holds its outputs with nothing running. Returns its root and
       * the document that holds `reader`.
       */
      const setUpClock = async (): Promise<
        { root: NormalizedFullLink; reader: NormalizedFullLink }
      > => {
        const setup = openRuntime(setupSigner, false);
        const compiled = await setup.patternManager.compilePattern(
          wishProgram(`{ query: '#now/${INTERVAL_SECONDS}' }`),
          { space },
        );
        const argument = setup.getCell<Record<string, unknown>>(
          space,
          "currency wish clock argument",
          compiled.argumentSchema,
        );
        const result = setup.getCell<Record<string, unknown>>(
          space,
          "currency wish clock result",
          compiled.resultSchema,
        );
        const tx = setup.edit();
        argument.withTx(tx).set({});
        setup.run(tx, compiled, argument, result);
        expect((await tx.commit().settled).error).toBeUndefined();
        await result.pull();
        const reader = result.key("reader").resolveAsCell()
          .getAsNormalizedFullLink();
        setup.runner.stop(result);
        await setup.idle();
        await setup.storageManager.synced();
        await closeLastRuntime();
        return {
          root: result.getAsNormalizedFullLink(),
          reader: { ...reader, path: [] } as NormalizedFullLink,
        };
      };

      /**
       * Resolves once the clock piece's stored `reader` holds a tick at or
       * after `at`, a time in milliseconds. A piece that is running goes on
       * ticking, so this waits for a time to be reached and not for one
       * value.
       */
      const readerReached = async (at: number) => {
        const reader = openRuntime(aliceSigner, false);
        const result = reader.getCell<{ reader: string }>(
          space,
          "currency wish clock result",
          { type: "object", properties: { reader: { type: "string" } } },
        );
        await result.sync();
        await waitForCellValue(
          reader,
          result.key("reader"),
          (value: string | undefined) =>
            value !== undefined && Number(value) >= Number(tickAt(at)),
          { stuckLabel: `the clock piece's \`reader\` to reach ${tickAt(at)}` },
        );
        await closeLastRuntime();
      };

      /**
       * Hands the loop the demand of one viewer who runs nothing, for the
       * clock piece once `piece.current` names it.
       */
      const demandFromAViewerWhoRunsNothing = (
        piece: {
          current?: { root: NormalizedFullLink; reader: NormalizedFullLink };
        },
      ) => {
        (server as { demandForSpace: unknown }).demandForSpace = () =>
          sessionDemandOf(
            (piece.current === undefined
              ? []
              : [piece.current.root, piece.current.reader]).map((link) => ({
                id: link.id,
                scope: link.scope ?? "space",
                scopeKey: "space",
                root: link === piece.current!.root,
                identity: {
                  principal: aliceSigner.did(),
                  sessionId: "viewer",
                },
              })),
          );
      };

      it("records the slice that read the clock as expiring at the clock's next tick, and vouches for it", async () => {
        host = newHost("record");
        const { root } = await watch(
          wishProgram(`{ query: '#now/${INTERVAL_SECONDS}' }`),
        );
        await host.whenQuiescent();

        const [shared] = slicesAt(snapshotOf(root), "space");
        const interval = INTERVAL_SECONDS * 1000;
        expect(shared.expiresAt).toBe(
          (Math.floor(Date.now() / interval) + 1) * interval,
        );
        expect(shared.unvouched).toEqual([]);
        expect(host.stats().currency.unvouched).toEqual({});
      });

      it("leaves the piece unstarted within the interval, and starts it when the interval passes while its root is left unstarted, under `skip`", async () => {
        // The session's demand is handed to the loop as rows, so no client
        // runtime holds the wish's timer, and only a start moves the clock.

        const piece: {
          current?: { root: NormalizedFullLink; reader: NormalizedFullLink };
        } = {};
        demandFromAViewerWhoRunsNothing(piece);
        host = newHost("skip");
        const { root, reader } = await setUpClock();
        await awaitEach(cycles, () => host?.spaceServer(space) !== undefined);
        piece.current = { root, reader };
        host.spaceServer(space)!.noteDemandChanged();
        await awaitEach(cycles, () => serves(root));
        await host.whenQuiescent();
        await host.spaceServer(space)!.park("test-park");
        await touchSpace();
        await awaitEach(
          cycles,
          () => host!.stats().currency.servedFromStore > 0,
        );
        await host.whenQuiescent();
        expect(serves(root)).toBe(false);

        await clock.tick(INTERVAL_SECONDS * 1000);
        const passed = Date.now();

        await awaitEach(cycles, () => serves(root));
        await readerReached(passed);
        expect(host.stats().currency.expiryWakes).toBeGreaterThan(0);
      });

      it("wakes nothing when the interval passes after the viewer stopped demanding the root it left unstarted, under `skip`", async () => {
        const piece: {
          current?: { root: NormalizedFullLink; reader: NormalizedFullLink };
        } = {};
        demandFromAViewerWhoRunsNothing(piece);
        host = newHost("skip");
        const { root, reader } = await setUpClock();
        await awaitEach(cycles, () => host?.spaceServer(space) !== undefined);
        piece.current = { root, reader };
        host.spaceServer(space)!.noteDemandChanged();
        await awaitEach(cycles, () => serves(root));
        await host.whenQuiescent();
        await host.spaceServer(space)!.park("test-park");
        await touchSpace();
        await awaitEach(
          cycles,
          () => host!.stats().currency.servedFromStore > 0,
        );
        await host.whenQuiescent();
        piece.current = undefined;
        host.spaceServer(space)!.noteDemandChanged();
        await host.whenQuiescent();
        const cyclesBefore = cycles.entries.length;

        await clock.tick(INTERVAL_SECONDS * 1000);
        await host.whenQuiescent();

        expect(host.stats().currency.expiryWakes).toBe(0);
        expect(cycles.entries.length).toBe(cyclesBefore);
        expect(serves(root)).toBe(false);
      });

      it("starts the piece for a session that runs nothing, when the interval passed while no loop served the space, under `skip`", async () => {
        const piece: {
          current?: { root: NormalizedFullLink; reader: NormalizedFullLink };
        } = {};
        demandFromAViewerWhoRunsNothing(piece);
        host = newHost("skip");
        const { root, reader } = await setUpClock();
        await awaitEach(cycles, () => host?.spaceServer(space) !== undefined);
        piece.current = { root, reader };
        host.spaceServer(space)!.noteDemandChanged();
        await awaitEach(cycles, () => serves(root));
        await host.whenQuiescent();
        await host.close();
        servingRuntimes = [];
        await clock.tick(2 * INTERVAL_SECONDS * 1000);

        const passed = Date.now();

        host = newHost("skip");
        await touchSpace();

        await awaitEach(cycles, () => serves(root));
        await readerReached(passed);
        expect(host.stats().currency.servedFromStore).toBe(0);
        expect(host.stats().currency.refused.marked).toBeGreaterThan(0);
      });
    });

    describe("recording a piece with a computation that writes through a cell it was handed", () => {
      it("records the piece clean, with no write row for the cell", async () => {
        // The computation's envelope names the slot that holds the link to
        // the cell, and its write surface, which is where a record's write
        // rows come from, names neither
        // (docs/plans/stored-output-currency-across-spaces.md, "What the
        // rows for an envelope need").

        host = newHost("record");
        let sink: NormalizedFullLink | undefined;
        const { root } = await watch(SIDE_WRITER_PROGRAM, (alice, tx) => {
          const cell = alice.getCell<number>(
            space,
            "currency wish sink",
            { type: "number" },
            tx,
          );
          cell.set(0);
          sink = cell.getAsNormalizedFullLink();
          return { value: 2, sink: cell };
        });
        await host.whenQuiescent();

        const taken = snapshotOf(root)!;
        expect(taken.slices.flatMap((slice) => slice.unvouched)).toEqual([]);
        expect(taken.writes).not.toContain(sink!.id);
        expect(
          slicesAt(taken, "space")[0].reads.map((read) => read.id),
        ).toContain(sink!.id);
        expect(await recordOf(root)).toEqual({ mark: 0, epoch: EPOCH });
      });
    });
  });
});
