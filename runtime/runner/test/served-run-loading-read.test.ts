/**
 * A served computation that reads, through a link, a document whose load is
 * still in flight reads the schema's default, or nothing, in place of what
 * the document holds. Its run is withdrawn: it commits nothing, so the result
 * it holds stays as it is, and it runs again once the load settles, whether
 * the load delivers the document, finds it absent, or fails. A client's
 * computation is not withdrawn.
 */

import { expect } from "@std/expect";

import { Identity } from "@commonfabric/identity";
import type { MemorySpace } from "@commonfabric/memory/interface";
import type * as MemoryV2Server from "@commonfabric/memory/v2/server";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

import { toMemorySpaceAddress } from "../src/link-utils.ts";
import { Runtime } from "../src/runtime.ts";
import type { IExtendedStorageTransaction } from "../src/storage/interface.ts";
import { internalVerifierRead } from "../src/storage/reactivity-log.ts";
import { EmulatedStorageManager } from "../src/storage/v2-emulate.ts";
import { newSharedServer } from "./memory-v2-test-utils.ts";

const owner = await Identity.fromPassphrase("served-run-loading-read owner");
const inputSigner = await Identity.fromPassphrase(
  "served-run-loading-read input space",
);
const space = owner.did() as MemorySpace;
const inputSpace = inputSigner.did() as MemorySpace;

/**
 * A piece whose one computation is `body`, an expression over `holder`, a
 * document in the piece's space that links to others.
 */
const patternOf = (body: string) =>
  [
    "import { computed, pattern, Writable } from 'commonfabric';",
    "type Named = { name: string };",
    "type Holder = Writable<{ target?: Named }>;",
    "export default pattern<{ holder: Holder }, { out: string }>(",
    "  ({ holder }) => {",
    `    const out = computed(() => ${body});`,
    "    return { out };",
    "  },",
    ");",
  ].join("\n");

/** Names the document `holder` links to, or `none` where it reads nothing. */
const NAME = "'out:' + (holder.get().target?.name ?? 'none')";

/** Names the document `holder` links to, and throws where it reads nothing. */
const THROWING = "'out:' + (holder.get().target?.name ?? " +
  "(() => { throw new Error('no name'); })())";

describe("served-run-loading-read", () => {
  let server: MemoryV2Server.Server;
  let opened: { runtime: Runtime; storage: EmulatedStorageManager }[];
  let inputSpaceHeld: PromiseWithResolvers<void> | undefined;
  let inputSpaceFails: boolean;
  let errors: unknown[];

  /**
   * A runtime of its own over the shared server, acting as `owner`: one that
   * serves the piece's space when `serving` is set, and a client otherwise.
   */
  const open = (serving: boolean): Runtime => {
    const storage = EmulatedStorageManager.connectTo(server, {
      as: owner,
      ...(serving ? { servingHomeSpace: space } : {}),
    });
    const runtime = new Runtime({
      apiUrl: new URL(import.meta.url),
      storageManager: storage,
      servingPosture: serving,
      errorHandlers: [(error) => errors.push(error)],
    });
    runtime.scheduler.setActionRunTraceEnabled(true);
    opened.push({ runtime, storage });
    return runtime;
  };

  beforeEach(() => {
    opened = [];
    errors = [];
    inputSpaceHeld = undefined;
    inputSpaceFails = false;
    server = newSharedServer({ subscriptionRefreshDelayMs: 0 });
    // A session on the input space opens only once the test lets it, so a
    // document there that a run reaches through a link stays loading.
    const openSession = server.openSession.bind(server);
    server.openSession = async (message, connection) => {
      if (message.space === inputSpace) {
        await inputSpaceHeld?.promise;
        if (inputSpaceFails) throw new Error("The input space is out of reach");
      }
      return openSession(message, connection);
    };
  });

  afterEach(async () => {
    inputSpaceHeld?.resolve();
    for (const { runtime, storage } of opened.splice(0)) {
      await runtime.dispose();
      await storage.close();
    }
    await server.close();
  });

  /** Each value the store has held for the document `id`, in order. */
  const storedValues = async (id: string): Promise<string[]> => {
    const engine = await server.engineForSpace(space);
    return (engine.database.prepare(
      `SELECT data FROM revision WHERE id = :id ORDER BY seq, op_index`,
    ).all({ id }) as Array<{ data: string }>).map((row) =>
      (JSON.parse(row.data.slice(row.data.indexOf(":") + 1)) as Array<
        { value?: unknown }
      >)[0]?.value
    ).filter((value): value is string => typeof value === "string");
  };

  /** How many times `runtime` has run the piece's computation. */
  const outRuns = (runtime: Runtime): number =>
    runtime.scheduler.getActionRunTrace().filter((entry) =>
      entry.actionType === "computation"
    ).length;

  /**
   * Writes, from a client, a document named `abc` in the piece's space and
   * one named `def` in the input space, and a holder that links to the first
   * under `target`. Has the client run the piece whose
   * computation is `body` over the holder, store its result and stop it, and
   * starts the piece on a runtime that serves when `serving` is set. Returns that runtime, its result cell, what a
   * subscription to `out` has seen, the id of the document `out` is stored
   * in, and `point()`, which holds the input space and then has the runtime
   * write `links` into the holder and settle, with the input space still out
   * of reach.
   */
  const standUp = async (body: string, serving: boolean) => {
    const client = open(false);
    const compiled = await client.patternManager.compilePattern({
      main: "/main.tsx",
      files: [{ name: "/main.tsx", contents: patternOf(body) }],
    }, { space });
    const local = client.getCell<{ name: string }>(space, "local");
    const holder = client.getCell<Record<string, unknown>>(space, "holder");
    {
      const tx = client.edit();
      client.getCell<{ name: string }>(inputSpace, "input").withTx(tx).set({
        name: "def",
      });
      expect((await tx.commit().settled).error).toBeUndefined();
    }
    {
      const tx = client.edit();
      local.withTx(tx).set({ name: "abc" });
      holder.withTx(tx).set({ target: local });
      expect((await tx.commit().settled).error).toBeUndefined();
    }
    // The client runs the piece and stops it, so the runtime under test
    // starts a piece whose result is stored.
    const stored = client.getCell<Record<string, unknown>>(
      space,
      "result",
      compiled.resultSchema,
    );
    {
      const tx = client.edit();
      client.run(tx, compiled, { holder }, stored);
      expect((await tx.commit().settled).error).toBeUndefined();
    }
    expect(await stored.key("out").pull()).toBe("out:abc");
    await client.idle();
    await client.storageManager.synced();
    client.runner.stop(stored);

    const runtime = open(serving);
    const result = runtime.getCell<Record<string, unknown>>(
      space,
      "result",
      compiled.resultSchema,
    );
    await result.sync();
    expect(await runtime.start(result)).toBe(true);
    const seen: unknown[] = [];
    const cancel = result.key("out").sink((value) => {
      seen.push(value);
    });
    await runtime.idle();
    await runtime.storageManager.synced();
    const outId = result.key("out").resolveAsCell().getAsNormalizedFullLink()
      .id;

    const point = async (
      links: (cells: {
        local: unknown;
        input: unknown;
        missing: unknown;
      }) => Record<string, unknown>,
    ): Promise<void> => {
      inputSpaceHeld = Promise.withResolvers<void>();
      const tx = runtime.edit();
      runtime.getCell<Record<string, unknown>>(space, "holder").withTx(tx).set(
        links({
          local: runtime.getCell(space, "local"),
          input: runtime.getCell(inputSpace, "input"),
          missing: runtime.getCell(inputSpace, "never-written"),
        }),
      );
      expect((await tx.commit().settled).error).toBeUndefined();
      await runtime.idle();
    };
    return { runtime, result, seen, cancel, outId, point };
  };

  /** Lets the input space open, and waits for `runtime` to settle. */
  const releaseInput = async (runtime: Runtime): Promise<void> => {
    inputSpaceHeld!.resolve();
    await runtime.idle();
    await runtime.storageManager.synced();
    await runtime.idle();
  };

  describe("a served computation", () => {
    it("keeps the result it holds while a document it reads through a link is loading, and commits the document's result once it arrives", async () => {
      const { runtime, result, seen, cancel, outId, point } = await standUp(
        NAME,
        true,
      );
      expect(await storedValues(outId)).toEqual(["out:abc"]);
      const runsBefore = outRuns(runtime);

      await point(({ input }) => ({ target: input }));
      expect(outRuns(runtime)).toBe(runsBefore + 1);
      expect(result.key("out").get()).toBe("out:abc");
      expect(await storedValues(outId)).toEqual(["out:abc"]);

      await releaseInput(runtime);
      expect(result.key("out").get()).toBe("out:def");
      expect(await storedValues(outId)).toEqual(["out:abc", "out:def"]);
      expect(seen).toEqual(["out:abc", "out:def"]);
      cancel();
    });

    it("commits what it derives from the document's absence once the load finds none", async () => {
      const { runtime, result, cancel, outId, point } = await standUp(
        NAME,
        true,
      );

      await point(({ missing }) => ({ target: missing }));
      expect(result.key("out").get()).toBe("out:abc");
      expect(await storedValues(outId)).toEqual(["out:abc"]);

      await releaseInput(runtime);
      expect(result.key("out").get()).toBe("out:none");
      expect(await storedValues(outId)).toEqual(["out:abc", "out:none"]);
      cancel();
    });

    it("commits what it derives from the document's absence once the load fails, and is withdrawn for the document once", async () => {
      const { runtime, result, cancel, outId, point } = await standUp(
        NAME,
        true,
      );
      const runsBefore = outRuns(runtime);

      await point(({ input }) => ({ target: input }));
      expect(outRuns(runtime)).toBe(runsBefore + 1);
      expect(await storedValues(outId)).toEqual(["out:abc"]);

      inputSpaceFails = true;
      await releaseInput(runtime);
      expect(outRuns(runtime)).toBe(runsBefore + 2);
      expect(result.key("out").get()).toBe("out:none");
      expect(await storedValues(outId)).toEqual(["out:abc", "out:none"]);
      cancel();
    });

    it("reports nothing a run threw while the document was loading", async () => {
      const { runtime, result, cancel, point } = await standUp(
        THROWING,
        true,
      );

      await point(({ input }) => ({ target: input }));
      expect(result.key("out").get()).toBe("out:abc");
      expect(errors).toEqual([]);

      await releaseInput(runtime);
      expect(result.key("out").get()).toBe("out:def");
      expect(errors).toEqual([]);
      cancel();
    });

    it("is not clean for the currency index while it waits for the load", async () => {
      const { runtime, result, cancel, point } = await standUp(NAME, true);
      const piece = result.getAsNormalizedFullLink().id;
      const unvouched = () =>
        runtime.scheduler.pieceCurrencySnapshot(space, piece)!.slices.flatMap(
          (slice) => slice.unvouched,
        );
      expect(unvouched()).not.toContain("not-clean");

      await point(({ input }) => ({ target: input }));
      expect(unvouched()).toContain("not-clean");

      await releaseInput(runtime);
      expect(unvouched()).not.toContain("not-clean");
      cancel();
    });
  });

  describe("a served run that reads a linked document by address, as `profileOwnerOf()` does", () => {
    /**
     * Subscribes, on a serving runtime, an action that asks for the load of
     * the input space's document `id`, reads its `name` by address, and
     * writes the names it read, none where the document reads as absent, to
     * `live`, which holds `initial` when given. The input space is held from
     * before the action's first run. The action is annotated as a JavaScript
     * derivation's, or as `moduleType` names. Returns the runtime, `live`, and how
     * many times the action has run.
     */
    const subscribeReader = async (
      id: string,
      initial?: string[],
      moduleType = "javascript",
    ) => {
      const client = open(false);
      {
        const tx = client.edit();
        client.getCell<{ name: string }>(inputSpace, "input").withTx(tx).set({
          name: "def",
        });
        expect((await tx.commit().settled).error).toBeUndefined();
      }
      const runtime = open(true);
      const live = runtime.getCell<string[]>(space, "live");
      if (initial !== undefined) {
        const tx = runtime.edit();
        live.withTx(tx).set(initial);
        expect((await tx.commit().settled).error).toBeUndefined();
      }
      inputSpaceHeld = Promise.withResolvers<void>();
      const target = runtime.getCell(inputSpace, id).getAsNormalizedFullLink();
      let runs = 0;
      const reader = (tx: IExtendedStorageTransaction) => {
        runs += 1;
        runtime.ensureLinkedDocLoaded(
          { ...target, path: [], schema: { type: "unknown" } },
          space,
          tx.tx.scopeKeyIdentity,
        );
        const name = tx.readValueOrThrow(
          { ...target, path: ["name"] },
          { meta: internalVerifierRead },
        );
        live.withTx(tx).set(typeof name === "string" ? [name] : []);
      };
      // The annotation a JavaScript derivation's action carries, or a
      // builtin's when the case names another type.
      Object.assign(reader, { module: { type: moduleType } });
      runtime.scheduler.subscribe(reader, {
        reads: [],
        shallowReads: [],
        writes: [toMemorySpaceAddress(live.getAsNormalizedFullLink())],
      }, { isEffect: true });
      await runtime.idle();
      return { runtime, live, runs: () => runs };
    };

    it("keeps the list it holds while the document is loading, and writes the document's once it arrives", async () => {
      const { runtime, live, runs } = await subscribeReader("input", ["abc"]);
      expect(runs()).toBe(1);
      expect(live.get()).toEqual(["abc"]);

      await releaseInput(runtime);
      expect(runs()).toBe(2);
      expect(live.get()).toEqual(["def"]);
    });

    it("writes nothing on its first run while the document is loading, and writes the document's list once it arrives", async () => {
      const { runtime, live, runs } = await subscribeReader("input");
      expect(runs()).toBe(1);
      expect(live.get()).toBeUndefined();

      await releaseInput(runtime);
      expect(runs()).toBe(2);
      expect(live.get()).toEqual(["def"]);
    });

    it("writes an empty list once the load finds the document absent", async () => {
      const { runtime, live, runs } = await subscribeReader("never-written", [
        "abc",
      ]);
      expect(live.get()).toEqual(["abc"]);

      await releaseInput(runtime);
      expect(runs()).toBe(2);
      expect(live.get()).toEqual([]);
    });

    it("writes what it derives while the document is loading when it is not a JavaScript derivation", async () => {
      const { live, runs } = await subscribeReader("input", ["abc"], "raw");
      expect(runs()).toBe(1);
      expect(live.get()).toEqual([]);
    });

    it("commits a run that writes the document it read while the document was loading", async () => {
      const runtime = open(true);
      inputSpaceHeld = Promise.withResolvers<void>();
      const target = runtime.getCell<{ name: string }>(inputSpace, "made");
      const link = target.getAsNormalizedFullLink();
      const maker = (tx: IExtendedStorageTransaction) => {
        runtime.ensureLinkedDocLoaded(
          { ...link, path: [], schema: { type: "unknown" } },
          space,
          tx.tx.scopeKeyIdentity,
        );
        if (target.withTx(tx).get() === undefined) {
          target.withTx(tx).set({ name: "made" });
        }
      };
      Object.assign(maker, { module: { type: "javascript" } });
      runtime.scheduler.subscribe(maker, {
        reads: [],
        shallowReads: [],
        writes: [toMemorySpaceAddress(link)],
      }, { isEffect: true });
      await runtime.idle();

      // The replica holds the write of a run that committed; a withdrawn
      // run's transaction is aborted, and leaves none.
      expect(target.get()).toEqual({ name: "made" });
    });

    it("writes an empty list once the load fails, and is withdrawn for the document once", async () => {
      const { runtime, live, runs } = await subscribeReader("input", ["abc"]);
      expect(live.get()).toEqual(["abc"]);

      inputSpaceFails = true;
      await releaseInput(runtime);
      expect(runs()).toBe(2);
      expect(live.get()).toEqual([]);
    });
  });

  describe("a client computation", () => {
    it("commits what it derives while a document it reads through a link is loading", async () => {
      const { runtime, result, cancel, outId, point } = await standUp(
        NAME,
        false,
      );

      await point(({ input }) => ({ target: input }));
      expect(result.key("out").get()).toBe("out:none");

      await releaseInput(runtime);
      expect(result.key("out").get()).toBe("out:def");
      expect(await storedValues(outId)).toEqual([
        "out:abc",
        "out:none",
        "out:def",
      ]);
      cancel();
    });
  });
});
