/**
 * What a nested piece's demand-root chain decides in a serving runtime, where
 * the order its enclosing pieces start in varies. Each case sets the pieces
 * up in one runtime, closes it, and starts them in a second one over the same
 * store, since a runtime keeps the chains it has seen for as long as it
 * lives.
 */

import { expect } from "@std/expect";
import { Identity } from "@commonfabric/identity";
import type { ScopeKeyIdentity } from "@commonfabric/memory/v2";
import type * as MemoryV2Server from "@commonfabric/memory/v2/server";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

import { stampWaveRunContext } from "../src/executor/wave.ts";
import type { RuntimeProgram } from "../src/harness/types.ts";
import type { NormalizedFullLink } from "../src/link-types.ts";
import { PATTERNS_ROUTE_PREFIX } from "../src/pattern-source-scheme.ts";
import { getPatternSource } from "../src/runner.ts";
import { Runtime, type ServerRunInfo } from "../src/runtime.ts";
import type { RuntimeTelemetryEvent } from "../src/telemetry.ts";
import type {
  IExtendedStorageTransaction,
  MemorySpace,
} from "../src/storage/interface.ts";
import { EmulatedStorageManager } from "../src/storage/v2-emulate.ts";
import { newSharedServer } from "./memory-v2-test-utils.ts";

const signer = await Identity.fromPassphrase("demand root chain");
const space = signer.did() as MemorySpace;

const alice: ScopeKeyIdentity = {
  principal: "did:key:demand-root-chain-alice",
  sessionId: "alice-s1" as never,
};
const bob: ScopeKeyIdentity = {
  principal: "did:key:demand-root-chain-bob",
  sessionId: "bob-s1" as never,
};
const carol: ScopeKeyIdentity = {
  principal: "did:key:demand-root-chain-carol",
  sessionId: "carol-s1" as never,
};

// Three pieces, each instantiating the next and passing it nothing, so no
// stored argument links one to another. The inner piece's `doubled` reads a
// per-user cell, so its derivation runs once for each principal that demands
// one of its demand roots, and once for none where none does.
const NESTED_PROGRAM: RuntimeProgram = {
  main: "/main.tsx",
  files: [{
    name: "/main.tsx",
    contents: [
      "import { computed, handler, pattern, Stream, Writable } from 'commonfabric';",
      "const bump = handler<unknown, { n: Writable<number> }>((_, { n }) => {",
      "  n.set(n.get() + 1);",
      "});",
      "type InnerResult = {",
      "  n: Writable<number>;",
      "  doubled: number;",
      "  bump: Stream<unknown>;",
      "};",
      "const Inner = pattern<Record<string, never>, InnerResult>(() => {",
      "  const n = Writable.of<number>(2);",
      "  const mine = new Writable.perUser<number>(0);",
      "  return {",
      "    n,",
      "    doubled: computed(() => n.get() * 2 + mine.get()),",
      "    bump: bump({ n }),",
      "  };",
      "});",
      "const Middle = pattern<Record<string, never>, { inner: InnerResult }>(",
      "  () => ({ inner: Inner({}) }),",
      ");",
      "export default pattern<",
      "  Record<string, never>,",
      "  { middle: { inner: InnerResult } }",
      ">(() => ({ middle: Middle({}) }));",
    ].join("\n"),
  }],
};

// An outer piece that follows a `system:` origin, and a piece nested in it
// whose handler makes a child from a module the patterns route serves.
const ORIGIN_DIR = `${PATTERNS_ROUTE_PREFIX}system/`;
const ORIGIN_PROGRAM: RuntimeProgram = {
  main: `${ORIGIN_DIR}outer.tsx`,
  files: [
    {
      name: `${ORIGIN_DIR}outer.tsx`,
      contents: [
        "import { pattern } from 'commonfabric';",
        "import Nested from './nested.tsx';",
        "export default pattern(() => ({ nested: Nested({}) }));",
      ].join("\n"),
    },
    {
      name: `${ORIGIN_DIR}nested.tsx`,
      contents: [
        "import { computed, handler, pattern, Writable } from 'commonfabric';",
        "import Child from './child.tsx';",
        "const spawn = handler<unknown, { spawned: Writable<unknown[]> }>(",
        "  (_, { spawned }) => {",
        "    spawned.push(Child({}));",
        "  },",
        ");",
        "export default pattern(() => {",
        "  const spawned = new Writable<unknown[]>([]).for('spawned');",
        "  const count = computed(() => spawned.get().length);",
        "  return { spawned, count, spawn: spawn({ spawned }) };",
        "});",
      ].join("\n"),
    },
    {
      name: `${ORIGIN_DIR}child.tsx`,
      contents: [
        "import { computed, pattern } from 'commonfabric';",
        "export default pattern<Record<string, never>, { marker: string }>(",
        "  () => ({ marker: computed(() => 'child') }),",
        ");",
      ].join("\n"),
    },
  ],
};

/** The addresses of `NESTED_PROGRAM`'s pieces and of the inner one's parts. */
interface Nested {
  /** The outer piece's root. */
  outer: NormalizedFullLink;

  /** The middle piece's root. */
  middle: NormalizedFullLink;

  /** The inner piece's root. */
  inner: NormalizedFullLink;

  /** The inner piece's `n`. */
  n: NormalizedFullLink;

  /** The inner piece's `doubled`. */
  doubled: NormalizedFullLink;

  /** The inner piece's `bump` stream. */
  bump: NormalizedFullLink;
}

describe("demand-root-chain", () => {
  let server: MemoryV2Server.Server;
  const opened: { runtime: Runtime; manager: EmulatedStorageManager }[] = [];

  /** The demanders the serving runtime's registry holds, by root id. */
  let demanders: Map<string, ScopeKeyIdentity[]>;

  /** Every run the serving runtime stamped, in order. */
  let stamped: ServerRunInfo[];

  /** The roots of each question the run supply put to the registry. */
  let asked: string[][];

  /** A runtime over the shared store, serving or not. */
  const openRuntime = (serving: boolean): Runtime => {
    const manager = EmulatedStorageManager.connectTo(server, { as: signer });
    const runtime = new Runtime({
      apiUrl: new URL(import.meta.url),
      storageManager: manager,
      ...(serving
        ? { servingPosture: true, experimental: { serverExecution: true } }
        : {}),
    });
    opened.push({ runtime, manager });
    return runtime;
  };

  /** Disposes the runtime `openRuntime()` returned last. */
  const closeLastRuntime = async () => {
    const { runtime, manager } = opened.pop()!;
    runtime.clearSealDestination();
    await runtime.dispose();
    await manager.close();
  };

  beforeEach(() => {
    server = newSharedServer({ subscriptionRefreshDelayMs: 0 });
    demanders = new Map();
    stamped = [];
    asked = [];
  });

  afterEach(async () => {
    while (opened.length > 0) await closeLastRuntime();
    await server.close();
  });

  /** The document `cell` is in. */
  const documentOf = (
    cell: { getAsNormalizedFullLink(): NormalizedFullLink },
  ): NormalizedFullLink => ({ ...cell.getAsNormalizedFullLink(), path: [] });

  /** Sets `NESTED_PROGRAM` up in a runtime of its own, and stops it. */
  const setUpNested = async (): Promise<Nested> => {
    const setup = openRuntime(false);
    const compiled = await setup.patternManager.compilePattern(
      NESTED_PROGRAM,
      { space },
    );
    const result = setup.getCell<
      { middle: { inner: { n: number; doubled: number; bump: unknown } } }
    >(space, "demand root chain result", compiled.resultSchema);
    const tx = setup.edit();
    setup.run(tx, compiled, {}, result);
    expect((await tx.commit().settled).error).toBeUndefined();
    await result.pull();
    const inner = result.key("middle").key("inner");
    const links: Nested = {
      outer: documentOf(result),
      middle: documentOf(result.key("middle").resolveAsCell()),
      inner: documentOf(inner.resolveAsCell()),
      n: inner.key("n").resolveAsCell().getAsNormalizedFullLink(),
      doubled: inner.key("doubled").resolveAsCell().getAsNormalizedFullLink(),
      bump: inner.key("bump").resolveAsCell().getAsNormalizedFullLink(),
    };
    setup.runner.stop(result);
    await setup.idle();
    await setup.storageManager.synced();
    await closeLastRuntime();
    return links;
  };

  /**
   * A serving runtime over the store, whose run supply resolves demanders
   * from `demanders` and records each run it stamps in `stamped`.
   */
  const openServing = (): Runtime => {
    const runtime = openRuntime(true);
    runtime.installSealDestination({
      seal: (tx: IExtendedStorageTransaction) => tx.tx.commit().settled,
    }, {
      runStamper: (tx, info) => {
        stamped.push(info);
        stampWaveRunContext(tx, {
          actionId: info.actionId,
          kind: info.kind,
          ...(info.eventId !== undefined ? { eventId: info.eventId } : {}),
          ...(info.scopeKeyIdentity !== undefined
            ? { scopeKeyIdentity: info.scopeKeyIdentity }
            : {}),
          ...(info.actionScopeKey !== undefined
            ? { actionScopeKey: info.actionScopeKey }
            : {}),
        });
      },
      runDemanderResolver: (rootIds) => {
        asked.push([...rootIds]);
        return [...new Set(rootIds.flatMap((id) => demanders.get(id) ?? []))];
      },
    });
    return runtime;
  };

  /** Starts the piece rooted at `root`, which is not running, in `runtime`. */
  const start = async (runtime: Runtime, root: NormalizedFullLink) => {
    const cell = runtime.getCellFromLink(root);
    await cell.sync();
    expect(await runtime.start(cell)).toBe(true);
    await runtime.idle();
  };

  /**
   * Pulls the inner piece's `doubled`, and returns the principal each run of
   * its derivation was stamped with since the last call, in order. Undefined
   * is a run for no demander, under the serving runtime's own identity.
   */
  const derivedFor = async (runtime: Runtime, links: Nested) => {
    await runtime.getCellFromLink(links.doubled).pull();
    await runtime.idle();
    return stamped.splice(0)
      .filter((info) =>
        info.kind === "derivation" && info.actionId.includes("__cfLift")
      )
      .map((info) => info.scopeKeyIdentity?.principal)
      .toSorted();
  };

  /**
   * Returns a count of the runs of the inner piece's derivation that
   * `runtime` begins from here on, whoever they are for.
   */
  const derivationRuns = (runtime: Runtime): () => number => {
    let runs = 0;
    runtime.telemetry.addEventListener("telemetry", (event) => {
      const marker = (event as RuntimeTelemetryEvent).marker;
      if (
        marker.type === "scheduler.run" &&
        marker.actionId.includes("__cfLift")
      ) runs += 1;
    });
    return () => runs;
  };

  /** Sets the inner piece's `n` in `runtime`. */
  const setN = async (runtime: Runtime, links: Nested, value: number) => {
    const n = runtime.getCellFromLink<number>(links.n, { type: "number" });
    await n.sync();
    const tx = runtime.edit();
    n.withTx(tx).set(value);
    expect((await tx.commit().settled).error).toBeUndefined();
    await runtime.idle();
  };

  describe("the demanders a nested piece's derivation runs for", () => {
    it("are those of an enclosing root when the enclosing pieces start it", async () => {
      const links = await setUpNested();
      demanders.set(links.outer.id, [alice, bob]);
      const runtime = openServing();
      await start(runtime, links.outer);

      expect(await derivedFor(runtime, links)).toEqual([
        alice.principal,
        bob.principal,
      ]);
    });

    it("are none while the piece runs alone and only an enclosing root is demanded", async () => {
      const links = await setUpNested();
      demanders.set(links.outer.id, [alice, bob]);
      const runtime = openServing();
      await start(runtime, links.inner);

      expect(await derivedFor(runtime, links)).toEqual([undefined]);
    });

    it("are those of an enclosing root that starts after the piece was started alone, with no change to what the derivation reads", async () => {
      const links = await setUpNested();
      demanders.set(links.outer.id, [alice, bob]);
      const runtime = openServing();
      await start(runtime, links.inner);
      await derivedFor(runtime, links);
      await start(runtime, links.outer);

      expect(runtime.runner.isRunning(runtime.getCellFromLink(links.inner)))
        .toBe(true);
      expect(await derivedFor(runtime, links)).toEqual([
        alice.principal,
        bob.principal,
      ]);
    });

    it("are those of an enclosing root that starts after the piece was started alone, when what the derivation reads changes afterward", async () => {
      const links = await setUpNested();
      demanders.set(links.outer.id, [alice, bob]);
      const runtime = openServing();
      await start(runtime, links.inner);
      await start(runtime, links.outer);
      await derivedFor(runtime, links);
      await setN(runtime, links, 5);

      expect(await derivedFor(runtime, links)).toEqual([
        alice.principal,
        bob.principal,
      ]);
    });

    it("stay those of the enclosing root when the piece is started alone after its enclosing pieces started it", async () => {
      const links = await setUpNested();
      demanders.set(links.outer.id, [alice, bob]);
      const runtime = openServing();
      await start(runtime, links.outer);
      const inner = runtime.getCellFromLink(links.inner);
      await inner.sync();
      await runtime.start(inner);
      await runtime.idle();
      await derivedFor(runtime, links);
      await setN(runtime, links, 5);

      expect(await derivedFor(runtime, links)).toEqual([
        alice.principal,
        bob.principal,
      ]);
    });

    it("are those of each enclosing root, as each of two enclosing pieces starts after the one beneath it", async () => {
      const links = await setUpNested();
      demanders.set(links.middle.id, [alice]);
      demanders.set(links.outer.id, [bob]);
      const runtime = openServing();
      await start(runtime, links.inner);
      expect(await derivedFor(runtime, links)).toEqual([undefined]);

      await start(runtime, links.middle);
      expect(await derivedFor(runtime, links)).toEqual([alice.principal]);

      // The outer piece's start finds the middle piece running, and the
      // inner piece is beneath the middle one.
      await start(runtime, links.outer);
      expect(await derivedFor(runtime, links)).toEqual([bob.principal]);
      await setN(runtime, links, 5);
      expect(await derivedFor(runtime, links)).toEqual([
        alice.principal,
        bob.principal,
      ]);
    });

    it("are none, with no further run, when an enclosing root with no demander starts after the piece was started alone, until a demand arrives there", async () => {
      const links = await setUpNested();
      const runtime = openServing();
      const runs = derivationRuns(runtime);
      await start(runtime, links.inner);
      expect(await derivedFor(runtime, links)).toEqual([undefined]);
      const alone = runs();
      expect(alone).toBeGreaterThan(0);

      await start(runtime, links.outer);
      expect(await derivedFor(runtime, links)).toEqual([]);
      expect(runs()).toBe(alone);

      demanders.set(links.outer.id, [alice]);
      runtime.scheduler.invalidateActionsForDemandRoots([links.outer.id]);
      expect(await derivedFor(runtime, links)).toEqual([alice.principal]);
    });

    it("are resolved through each enclosing root once where a piece is named as beneath itself and beneath a piece it encloses", async () => {
      const links = await setUpNested();
      demanders.set(links.outer.id, [alice]);
      const runtime = openServing();
      const compiled = await runtime.patternManager.compilePattern(
        NESTED_PROGRAM,
        { space },
      );
      await start(runtime, links.outer);
      await derivedFor(runtime, links);
      const outer = runtime.getCellFromLink(links.outer);
      for (const parentPieceRootId of [links.outer.id, links.inner.id]) {
        const tx = runtime.edit();
        runtime.runner.run(tx, compiled, {}, outer.withTx(tx), {
          parentPieceRootId,
        });
        expect((await tx.commit().settled).error).toBeUndefined();
        await runtime.idle();
      }
      asked.length = 0;
      await setN(runtime, links, 5);

      expect(await derivedFor(runtime, links)).toEqual([alice.principal]);
      const chains = asked.filter((roots) => roots.includes(links.inner.id));
      expect(chains.length).toBeGreaterThan(0);
      for (const roots of chains) {
        expect(roots.toSorted()).toEqual(
          [links.outer.id, links.middle.id, links.inner.id].toSorted(),
        );
      }
    });

    it("are those of its own root and of the enclosing root after an enclosing piece that started later stops", async () => {
      // A chain only grows, so the stopped piece's root stays one of the
      // inner piece's demand roots for the rest of the runtime's life.

      const links = await setUpNested();
      demanders.set(links.inner.id, [carol]);
      demanders.set(links.outer.id, [alice]);
      const runtime = openServing();
      await start(runtime, links.inner);
      await start(runtime, links.outer);
      await derivedFor(runtime, links);
      runtime.runner.stop(runtime.getCellFromLink(links.outer));
      await runtime.idle();
      expect(runtime.runner.isRunning(runtime.getCellFromLink(links.middle)))
        .toBe(false);
      expect(runtime.runner.isRunning(runtime.getCellFromLink(links.inner)))
        .toBe(true);
      await setN(runtime, links, 5);

      expect(await derivedFor(runtime, links)).toEqual([
        alice.principal,
        carol.principal,
      ]);
    });
  });

  describe("a nested piece's derivation on a runtime that serves nothing", () => {
    it("does not run again when an enclosing piece starts after the piece was started alone", async () => {
      const links = await setUpNested();
      const runtime = openRuntime(false);
      const runs = derivationRuns(runtime);
      const doubled = runtime.getCellFromLink(links.doubled);
      await start(runtime, links.inner);
      await doubled.pull();
      await runtime.idle();
      const alone = runs();
      expect(alone).toBeGreaterThan(0);

      await start(runtime, links.outer);
      await doubled.pull();
      await runtime.idle();
      expect(runs()).toBe(alone);

      // The count follows a run that a changed input causes.
      await setN(runtime, links, 5);
      await doubled.pull();
      await runtime.idle();
      expect(runs()).toBeGreaterThan(alone);
    });
  });

  describe("a demand that arrives at an enclosing root", () => {
    it("re-arms the derivation of a piece that was started alone before the enclosing pieces started", async () => {
      const links = await setUpNested();
      demanders.set(links.outer.id, [alice]);
      const runtime = openServing();
      await start(runtime, links.inner);
      await start(runtime, links.outer);
      expect(await derivedFor(runtime, links)).toEqual([alice.principal]);

      demanders.set(links.outer.id, [alice, bob]);
      expect(
        runtime.scheduler.invalidateActionsForDemandRoots([links.outer.id]),
      ).toBe(1);
      expect(await derivedFor(runtime, links)).toEqual([bob.principal]);
    });
  });

  describe("a served event queued for a nested piece's handler", () => {
    it("counts its actor as a demander of an enclosing root that started after the piece was started alone", async () => {
      const links = await setUpNested();
      const runtime = openServing();
      await start(runtime, links.inner);
      await start(runtime, links.outer);
      const committed = Promise.withResolvers<void>();
      runtime.scheduler.queueEvent(
        links.bump,
        {},
        false,
        () => committed.resolve(),
        false,
        {
          eventId: "demand-root-chain-bump",
          served: {
            firedAt: { user: alice.principal!, session: "alice-s1" },
          },
        },
      );

      expect(runtime.scheduler.transientEventDemandersFor([links.outer.id]))
        .toEqual([alice]);
      expect(runtime.scheduler.hasQueuedEventFor(space, links.outer.id))
        .toBe(true);
      expect(runtime.scheduler.hasQueuedEventFor(space, "of:no-such-piece"))
        .toBe(false);
      // The handler's commit settles before the runtime closes.
      await committed.promise;
      await runtime.idle();
    });
  });

  describe("a child that a nested piece's handler makes", () => {
    it("claims a `system:` origin beneath an enclosing piece that follows one and started after the nested piece was started alone", async () => {
      const setup = openRuntime(false);
      const compiled = await setup.patternManager.compilePattern(
        ORIGIN_PROGRAM,
        { space },
      );
      const result = setup.getCell<{ nested: { spawned: unknown[] } }>(
        space,
        "demand root chain origin result",
        compiled.resultSchema,
      );
      const tx = setup.edit();
      setup.runner.run(tx, compiled, {}, result, {
        sourceOrigin: "system:system/outer.tsx",
      });
      setup.prepareTxForCommit(tx);
      expect((await tx.commit().settled).error).toBeUndefined();
      await result.pull();
      const outer = documentOf(result);
      const nested = documentOf(result.key("nested").resolveAsCell());
      setup.runner.stop(result);
      await setup.idle();
      await setup.storageManager.synced();
      await closeLastRuntime();

      // Compiled here too, so that this runtime knows which module each
      // pattern came from, as a runtime that loaded them from source does.
      const runtime = openRuntime(false);
      await runtime.patternManager.compilePattern(ORIGIN_PROGRAM, { space });
      await start(runtime, nested);
      await start(runtime, outer);
      const piece = runtime.getCellFromLink<
        { spawned: unknown[]; spawn: unknown }
      >(nested);
      const spawnTx = runtime.edit();
      piece.withTx(spawnTx).key("spawn").send({});
      expect((await spawnTx.commit().settled).error).toBeUndefined();
      await piece.pull();
      await runtime.idle();
      await piece.pull();

      const [spawned] = piece.key("spawned").asSchema({
        type: "array",
        items: { type: "unknown", asCell: ["cell"] },
        // deno-lint-ignore no-explicit-any
      } as any).get() as any[];
      const child = runtime.getCellFromLink(
        spawned.getAsNormalizedFullLink(),
        {},
      );
      await child.sync();
      expect(getPatternSource(child.resolveAsCell())).toBe(
        "system:system/child.tsx",
      );
    });
  });
});
