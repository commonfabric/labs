/**
 * A served computation that reads, through a link, a document still in
 * transit to the serving replica derives the schema's default, or nothing,
 * in place of what the document holds. When its output already holds a
 * value, the run writes nothing, so the value stays, and it runs again once
 * the load settles, whether the load delivers the document, finds it absent,
 * or fails. A run whose output holds nothing yet commits what it derived, and
 * so does a client's.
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

import { stub } from "@std/testing/mock";

import { toMemorySpaceAddress } from "../src/link-utils.ts";
import { Runtime } from "../src/runtime.ts";
import type { IExtendedStorageTransaction } from "../src/storage/interface.ts";
import { EmulatedStorageManager } from "../src/storage/v2-emulate.ts";
import { newSharedServer } from "./memory-v2-test-utils.ts";

const owner = await Identity.fromPassphrase("served-run-loading-read owner");
const inputSigner = await Identity.fromPassphrase(
  "served-run-loading-read input space",
);
const space = owner.did() as MemorySpace;
const inputSpace = inputSigner.did() as MemorySpace;

/**
 * A piece over `holder`, a document in the piece's space that links to
 * others, whose computations are `lines`. Its result is `out`.
 */
const patternOf = (...lines: string[]) =>
  [
    "import { computed, pattern, Writable } from 'commonfabric';",
    "type Named = { name: string };",
    "type Holder = Writable<{ target?: Named; prefix?: string }>;",
    "export default pattern<{ holder: Holder }, { out: string }>(",
    "  ({ holder }) => {",
    ...lines,
    "    return { out };",
    "  },",
    ");",
  ].join("\n");

/** Names the document `holder` links to, or `none` where it reads nothing,
 * after `holder`'s prefix. */
const NAME = patternOf(
  "const out = computed(() => (holder.get().prefix ?? 'out') + ':' +",
  "  (holder.get().target?.name ?? 'none'));",
);

/** The same value as {@link NAME} without the prefix, derived in two steps:
 * `out` reads what a first computation read of the document. */
const DEPENDENT = patternOf(
  "const name = computed(() => holder.get().target?.name);",
  "const out = computed(() => 'out:' + (name ?? 'none'));",
);

/**
 * A piece whose one computation writes its value into a document it makes,
 * and returns that document as its result.
 */
const MAKES = [
  "import { Cell, lift, pattern, Writable } from 'commonfabric';",
  "type Holder = { target?: { name: string } };",
  "const make = lift<{ holder: Holder }, Writable<string>>(",
  "  (input) => Cell.for<string>('made').set(",
  "    'out:' + (input.holder?.target?.name ?? 'none')));",
  "export default pattern<{ holder: Holder }, { out: string }>(({ holder }) => {",
  "  const made = make({ holder });",
  "  const out: Writable<string> = made as never;",
  "  return { out };",
  "});",
].join("\n");

/**
 * A piece that makes, from what `holder` links to, a document whose content
 * carries a confidentiality label, and renders it beside the label.
 */
const LABELED = [
  "import { Cell, type Confidential, lift, pattern, UI, type VNode, Writable } from 'commonfabric';",
  "const ATOM = { type: 'https://commonfabric.org/cfc/atom/Resource', class: 'SourceProvenance', subject: 'did:example:labeled' } as const;",
  "type L = readonly [typeof ATOM];",
  "type Holder = { target?: { name: string } };",
  "const make = lift<{ id: string; holder: Holder }, Writable<Confidential<string, L>>>(",
  "  (input) => Cell.for<Confidential<string, L>>(input.id).set(",
  "    ('made:' + (input.holder?.target?.name ?? 'none')) as Confidential<string, L>));",
  "function Card({ value, shown }: { value: Writable<string>; shown: string }) {",
  "  return (<cf-card><cf-heading level={3}>Labeled Card</cf-heading>",
  "    <div>{shown}</div><cf-cfc-label $value={value} /></cf-card>);",
  "}",
  "export default pattern<{ holder: Holder }, { [UI]: VNode }>(({ holder }) => {",
  "  const made = make({ id: 'labeled-doc', holder });",
  "  const value: Writable<string> = made as never;",
  "  return { [UI]: (<div>{Card({ value, shown: 'content' })}</div>) };",
  "});",
].join("\n");

describe("served-run-loading-read", () => {
  let server: MemoryV2Server.Server;
  let opened: { runtime: Runtime; storage: EmulatedStorageManager }[];
  let inputSpaceHeld: PromiseWithResolvers<void> | undefined;
  let inputSpaceFails: boolean;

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
    });
    runtime.scheduler.setActionRunTraceEnabled(true);
    opened.push({ runtime, storage });
    return runtime;
  };

  /**
   * Has a session on the input space open only once the test lets it, so that
   * a document there that a run reaches through a link stays in transit, and
   * fail to open when the test says so.
   */
  const holdInputSpace = (): void => {
    const openSession = server.openSession.bind(server);
    server.openSession = async (message, connection) => {
      if (message.space === inputSpace) {
        await inputSpaceHeld?.promise;
        if (inputSpaceFails) throw new Error("The input space is out of reach");
      }
      return openSession(message, connection);
    };
  };

  beforeEach(() => {
    opened = [];
    inputSpaceHeld = undefined;
    inputSpaceFails = false;
    server = newSharedServer({ subscriptionRefreshDelayMs: 0 });
    holdInputSpace();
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

  /** How many times `runtime` has run one of the piece's computations. */
  const outRuns = (runtime: Runtime): number =>
    runtime.scheduler.getActionRunTrace().filter((entry) =>
      entry.actionType === "computation"
    ).length;

  /**
   * Writes, from `client`, a document named `abc` in the piece's space and
   * one named `def` in the input space, and a holder that links, under
   * `target`, to the second when `toInput` is set and to the first otherwise.
   */
  const seed = async (client: Runtime, toInput: boolean): Promise<void> => {
    const local = client.getCell<{ name: string }>(space, "local");
    const input = client.getCell<{ name: string }>(inputSpace, "input");
    {
      const tx = client.edit();
      input.withTx(tx).set({ name: "def" });
      expect((await tx.commit().settled).error).toBeUndefined();
    }
    {
      const tx = client.edit();
      local.withTx(tx).set({ name: "abc" });
      client.getCell<Record<string, unknown>>(space, "holder").withTx(tx).set({
        target: toInput ? input : local,
      });
      expect((await tx.commit().settled).error).toBeUndefined();
    }
    await client.storageManager.synced();
  };

  /**
   * Seeds the documents (`seed()`) with the holder linking to the local one.
   * Has a client run the piece `source` over the holder, store its result,
   * `out:abc`, and stop it, and starts the piece on a runtime that serves
   * when `serving` is set. Returns that runtime, its result cell, what a
   * subscription to `out` has seen, the id of the document `out` is stored
   * in, and `point()`, which holds the input space and then has the runtime
   * write `links` into the holder and settle, with the input space still out
   * of reach.
   */
  const standUp = async (source: string, serving: boolean) => {
    const client = open(false);
    const compiled = await client.patternManager.compilePattern({
      main: "/main.tsx",
      files: [{ name: "/main.tsx", contents: source }],
    }, { space });
    await seed(client, false);
    const holder = client.getCell<Record<string, unknown>>(space, "holder");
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
      hold = true,
    ): Promise<void> => {
      if (hold) inputSpaceHeld = Promise.withResolvers<void>();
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

  describe("a served computation whose output holds a value", () => {
    it("keeps the value while a document it reads through a link is in transit, and commits the document's result once it arrives, in one run more than a client takes", async () => {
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
      // The run that kept the value, the run the document's arrival starts,
      // and the run the settled load starts (`#keepsResultInTransit()`).
      expect(outRuns(runtime)).toBe(runsBefore + 3);
      cancel();
    });

    it("leaves a computation that reads its output nothing derived from the absence to commit", async () => {
      const { runtime, result, seen, cancel, outId, point } = await standUp(
        DEPENDENT,
        true,
      );

      await point(({ input }) => ({ target: input }));
      expect(result.key("out").get()).toBe("out:abc");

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

    it("commits what it derives from the document's absence once the load fails, and follows each later change of another input in one run", async () => {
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

      await point(({ input }) => ({ target: input, prefix: "first" }), false);
      expect(result.key("out").get()).toBe("first:none");
      expect(outRuns(runtime)).toBe(runsBefore + 3);
      await point(({ input }) => ({ target: input, prefix: "second" }), false);
      expect(result.key("out").get()).toBe("second:none");
      expect(outRuns(runtime)).toBe(runsBefore + 4);
      await runtime.storageManager.synced();
      expect(await storedValues(outId)).toEqual([
        "out:abc",
        "out:none",
        "first:none",
        "second:none",
      ]);
      cancel();
    });

    it("commits, as a client's does, when it wrote a document besides its result", async () => {
      const { runtime, result, cancel, point } = await standUp(MAKES, true);
      const piece = result.getAsNormalizedFullLink().id;
      expect(result.key("out").get()).toBe("out:abc");

      // The run wrote the document it makes, so it kept nothing: its whole
      // transaction commits, and no run is waiting for the load.
      await point(({ input }) => ({ target: input }));
      expect(result.key("out").get()).toBe("out:none");
      expect(
        runtime.scheduler.pieceCurrencySnapshot(space, piece)!.slices.flatMap(
          (slice) => slice.unvouched,
        ),
      ).not.toContain("not-clean");

      await releaseInput(runtime);
      expect(result.key("out").get()).toBe("out:def");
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

  describe("a served computation whose output holds nothing yet", () => {
    /**
     * Seeds the documents with the holder linking to the input space's, and
     * has a serving runtime run the piece `source` for the first time while
     * the input space is held when `held` is set, and after loading the
     * linked document otherwise. Returns the runtime and its result cell.
     */
    const firstRun = async (source: string, held: boolean) => {
      const client = open(false);
      const compiled = await client.patternManager.compilePattern({
        main: "/main.tsx",
        files: [{ name: "/main.tsx", contents: source }],
      }, { space });
      await seed(client, true);

      const runtime = open(true);
      if (held) inputSpaceHeld = Promise.withResolvers<void>();
      else await runtime.getCell(inputSpace, "input").sync();
      const holder = runtime.getCell<Record<string, unknown>>(space, "holder");
      await holder.sync();
      const result = runtime.getCell<Record<string, unknown>>(
        space,
        "result",
        compiled.resultSchema,
      );
      const tx = runtime.edit();
      runtime.run(tx, compiled, { holder }, result);
      expect((await tx.commit().settled).error).toBeUndefined();
      return { runtime, result };
    };

    it("commits what it derives from the absence, and the document's result once it arrives", async () => {
      const { runtime, result } = await firstRun(NAME, true);
      const cancel = result.key("out").sink(() => {});
      await runtime.idle();
      expect(result.key("out").get()).toBe("out:none");

      await releaseInput(runtime);
      expect(result.key("out").get()).toBe("out:def");
      cancel();
    });

    it("leaves a labeled document it makes the label coverage a run that found the linked document loaded leaves it", async () => {
      // How many label paths the stored revisions of the rendered card carry.
      const labelPaths = async (held: boolean): Promise<number> => {
        const { runtime, result } = await firstRun(LABELED, held);
        const cancel = result.key("$UI").sink(() => {});
        await runtime.idle();
        if (held) await releaseInput(runtime);
        await runtime.storageManager.synced();
        await runtime.idle();
        cancel();
        const engine = await server.engineForSpace(space);
        const rows = engine.database.prepare(
          `SELECT data FROM revision WHERE id IN (
             SELECT id FROM revision
             WHERE data LIKE '%Labeled Card%' AND id LIKE 'computed:%'
           ) ORDER BY seq, op_index`,
        ).all() as Array<{ data: string }>;
        return rows.reduce(
          (count, row) =>
            count + [...row.data.matchAll(/"origin":"[a-z-]+","path":\[/g)]
              .length,
          0,
        );
      };
      const loaded = await labelPaths(false);
      expect(loaded).toBeGreaterThan(0);
      // A server of its own, so that the second piece starts from nothing.
      for (const { runtime, storage } of opened.splice(0)) {
        await runtime.dispose();
        await storage.close();
      }
      await server.close();
      server = newSharedServer({ subscriptionRefreshDelayMs: 0 });
      holdInputSpace();
      expect(await labelPaths(true)).toBe(loaded);
    });
  });

  describe("a fanned-out served run", () => {
    it("is not clean for the currency index, for the instance whose run kept its result, until a commit of a run of that instance lands", async () => {
      const runtime = open(true);
      const demander = runtime.scopeKeyIdentity;
      stub(runtime, "serverRunDemandersFor", () => [demander]);
      const upstream = runtime.getCell<string>(
        space,
        "fanned-out-upstream",
        undefined,
        undefined,
        "user",
      );
      const output = runtime.getCell<string>(space, "fanned-out-output");
      let does: "writes" | "keeps" | "is withdrawn" | "fails" = "writes";
      // Reads a user-scoped document, which narrows the run to one instance
      // for each demander.
      const writer = (tx: IExtendedStorageTransaction) => {
        upstream.withTx(tx).get();
        if (does === "keeps") tx.tx.keptResultInTransit = true;
        else if (does === "writes") output.withTx(tx).set("written");
        else if (does === "fails") tx.abort(new Error("the commit fails"));
        else {
          // What link resolution records for a read of an instance the
          // serving loop has not produced, which withdraws the run.
          tx.tx.unproducedScopedInstance = {
            space,
            id: upstream.getAsNormalizedFullLink().id,
            scope: "user",
          };
        }
      };
      Object.assign(writer, {
        schedulerObservationIdentity: {
          pieceId: "fanned-out-root",
          pieceRootId: "fanned-out-root",
        },
      });
      runtime.scheduler.subscribe(writer, {
        reads: [],
        shallowReads: [],
        writes: [toMemorySpaceAddress(output.getAsNormalizedFullLink())],
      });
      const cancel = output.sink(() => {});
      await runtime.scheduler.run(writer);
      await runtime.idle();
      const unvouched = () =>
        runtime.scheduler.pieceCurrencySnapshot(space, "fanned-out-root")!
          .slices.flatMap((slice) => slice.unvouched);
      expect(unvouched()).not.toContain("not-clean");

      does = "keeps";
      runtime.scheduler.invalidateAction(writer);
      await runtime.idle();
      expect(unvouched()).toContain("not-clean");

      // A withdrawn run leaves the output the kept value.
      does = "is withdrawn";
      runtime.scheduler.invalidateAction(writer);
      await runtime.idle();
      expect(unvouched()).toContain("not-clean");

      // So does a run whose commit does not land.
      does = "fails";
      runtime.scheduler.invalidateAction(writer);
      await runtime.idle();
      expect(unvouched()).toContain("not-clean");

      does = "writes";
      runtime.scheduler.invalidateAction(writer);
      await runtime.idle();
      expect(unvouched()).not.toContain("not-clean");
      cancel();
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
