import { expect } from "@std/expect";

import { Identity } from "@commonfabric/identity";
import type { MemorySpace, Signer } from "@commonfabric/memory/interface";
import * as MemoryV2Client from "@commonfabric/memory/v2/client";
import * as MemoryV2Server from "@commonfabric/memory/v2/server";
import { authorizeLoopbackSessionOpen } from "@commonfabric/memory/v2/session-open-auth";
import { deepEqual } from "@commonfabric/js-values/deep-equal";
import { defer } from "@commonfabric/async/defer";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

import { ACLManager } from "../src/acl-manager.ts";
import { namesInstancesByDefault } from "../src/builder/instance-name.ts";
import { readConfirmed } from "../src/confirmed-read.ts";
import { type ExperimentalOptions, Runtime } from "../src/runtime.ts";
import type { Action } from "../src/scheduler.ts";
import { MAX_RETRIES_FOR_REACTIVE } from "../src/scheduler/constants.ts";
import {
  type Options,
  type SessionFactory,
  StorageManager,
} from "../src/storage/v2.ts";
import { RuntimeTelemetryEvent } from "../src/telemetry.ts";

const AUDIENCE = "did:key:z6Mk-runner-refused-derived-write-audience";

/**
 * Opens each session on the one in-process server, as `signer`. A commit
 * waits for `beforeTransact`, when one is set, before it reaches the server.
 */
class LoopbackSessionFactory implements SessionFactory {
  readonly supportsAclBootstrap = true;
  beforeTransact: (() => Promise<void>) | undefined;
  readonly #server: MemoryV2Server.Server;

  constructor(server: MemoryV2Server.Server) {
    this.#server = server;
  }

  async create(
    space: MemorySpace,
    signer?: Signer,
    requested: MemoryV2Client.MountOptions = {},
  ) {
    const client = await MemoryV2Client.connect({
      instanceNames: namesInstancesByDefault(),
      transport: MemoryV2Client.loopback(this.#server),
    });
    const session = await client.mount(
      space,
      requested,
      (_space, _session, context) => ({
        invocation: {
          aud: context.audience,
          challenge: context.challenge.value,
        },
        authorization: { principal: signer?.did() },
      }),
    );
    const transact = session.transact.bind(session);
    session.transact = async (...args: Parameters<typeof transact>) => {
      await this.beforeTransact?.();
      return transact(...args);
    };
    return { client, session };
  }
}

class TestStorageManager extends StorageManager {
  static overServer(
    options: Omit<Options, "memoryHost">,
    factory: SessionFactory,
  ): TestStorageManager {
    return new TestStorageManager(
      { ...options, memoryHost: new URL("memory://") },
      factory,
    );
  }
}

describe("refused derived write", () => {
  let server: MemoryV2Server.Server;
  let runtimes: Runtime[];

  let factories: Map<Runtime, LoopbackSessionFactory>;

  const open = (
    identity: Identity,
    experimental?: ExperimentalOptions,
  ): Runtime => {
    const factory = new LoopbackSessionFactory(server);
    const runtime = new Runtime({
      apiUrl: new URL(import.meta.url),
      storageManager: TestStorageManager.overServer({ as: identity }, factory),
      experimental,
    });
    runtimes.push(runtime);
    factories.set(runtime, factory);
    return runtime;
  };

  beforeEach(() => {
    server = new MemoryV2Server.Server({
      namesInstances: namesInstancesByDefault,
      store: new URL(`memory://refused-derived-write-${crypto.randomUUID()}`),
      authorizeSessionOpen: authorizeLoopbackSessionOpen,
      sessionOpenAuth: { audience: AUDIENCE },
      acl: { mode: "enforce" },
      subscriptionRefreshDelayMs: 0,
    });
    runtimes = [];
    factories = new Map();
  });

  afterEach(async () => {
    for (const runtime of runtimes) await runtime.dispose();
    await server.close();
  });

  /**
   * Opens `space`, holding `source` and, when given, `stored` as `derived`,
   * as the owner and as a READ principal whose runtime takes `experimental`,
   * and subscribes an action in the reader's runtime that writes
   * `derive(source)` to `derived`. The action reads the cell it writes, as a
   * computation reads its own output to leave an unchanged one alone. The
   * returned `settled` resolves once the reader is idle, or once the action
   * has run more often than any retry could account for, so a run that never
   * stops fails its case rather than hanging it.
   */
  const readerDerives = async <S, D>(
    source: S,
    derive: (s: S) => D,
    { stored, experimental }: {
      stored?: D;
      experimental?: ExperimentalOptions;
    } = {},
  ) => {
    const owner = await Identity.fromPassphrase("refused write owner");
    const reader = await Identity.fromPassphrase("refused write reader");
    const ownerRuntime = open(owner);
    const space = await ownerRuntime.createSpace({
      grants: { [reader.did()]: "READ" },
    });
    await ownerRuntime.editWithRetry((tx) => {
      ownerRuntime.getCell<S>(space, "source", undefined, tx).set(source);
      if (stored !== undefined) {
        ownerRuntime.getCell<D>(space, "derived", undefined, tx).set(stored);
      }
    });
    await ownerRuntime.storageManager.synced();

    const readerRuntime = open(reader, experimental);
    const sourceCell = readerRuntime.getCell<S>(space, "source");
    const derived = readerRuntime.getCell<D>(space, "derived");
    await sourceCell.sync();
    await derived.sync();

    const counts = { runs: 0, refusals: 0 };
    readerRuntime.telemetry.addEventListener("telemetry", (event) => {
      const { marker } = event as RuntimeTelemetryEvent;
      if (
        marker.type === "storage.push.error" &&
        marker.error === "AuthorizationError"
      ) {
        counts.refusals++;
      }
    });
    let overBudget = defer();
    const action: Action = (tx) => {
      counts.runs++;
      if (counts.runs > MAX_RETRIES_FOR_REACTIVE) overBudget.resolve();
      const value = derive(sourceCell.withTx(tx).get());
      if (!deepEqual(derived.withTx(tx).get(), value)) {
        derived.withTx(tx).set(value);
      }
    };
    readerRuntime.scheduler.subscribe(
      action,
      { reads: [], shallowReads: [], writes: [] },
      { isEffect: true },
    );
    const settled = async () => {
      await Promise.race([
        readerRuntime.scheduler.idleWithPendingCommits(),
        overBudget.promise,
      ]);
      overBudget = defer();
    };
    await settled();
    return {
      ownerRuntime,
      readerRuntime,
      space,
      reader,
      derived,
      counts,
      settled,
    };
  };

  it("keeps the value a READ principal computes but cannot store, after one refused commit", async () => {
    const { ownerRuntime, space, derived, counts } = await readerDerives(
      2,
      (n: number) => n * 2,
      { experimental: { localFold: true } },
    );

    expect(counts.refusals).toBe(1);
    expect(derived.get()).toBe(4);
    // The second run reads the kept value and has nothing to write.
    expect(counts.runs).toBe(2);
    const stored = ownerRuntime.getCell<number>(space, "derived");
    await stored.sync();
    expect(stored.get()).toBeUndefined();
  });

  it("reverts the write after one refused commit and runs no further, when `localFold` is off", async () => {
    const { ownerRuntime, space, derived, counts } = await readerDerives(
      2,
      (n: number) => n * 2,
      { experimental: { localFold: false } },
    );

    // The refusal names a grant no re-run can supply, so the run takes no
    // retry, and the revert of its own write does not run it again.
    expect(counts.refusals).toBe(1);
    expect(counts.runs).toBe(1);
    expect(derived.get()).toBeUndefined();
    const stored = ownerRuntime.getCell<number>(space, "derived");
    await stored.sync();
    expect(stored.get()).toBeUndefined();
  });

  it("runs again, and is refused again, when an input changes while `localFold` is off", async () => {
    const { ownerRuntime, readerRuntime, space, counts, settled } =
      await readerDerives(
        2,
        (n: number) => n * 2,
        { experimental: { localFold: false } },
      );
    expect(counts.runs).toBe(1);

    await ownerRuntime.editWithRetry((tx) => {
      ownerRuntime.getCell<number>(space, "source", undefined, tx).set(3);
    });
    await ownerRuntime.storageManager.synced();
    await readerRuntime.storageManager.pullOpenSpacesToHead();
    await settled();

    expect(counts.runs).toBe(2);
    expect(counts.refusals).toBe(2);
  });

  it("reads a kept value as unconfirmed, beside the source it was computed from read as confirmed", async () => {
    const { readerRuntime, space, derived } = await readerDerives(
      2,
      (n: number) => n * 2,
      { experimental: { localFold: true } },
    );
    const source = readerRuntime.getCell<number>(space, "source");
    await source.sync();

    expect(
      readConfirmed(readerRuntime, space, (tx) => derived.withTx(tx).get()),
    )
      .toEqual({ value: 4, confirmed: false });
    expect(readConfirmed(readerRuntime, space, (tx) => source.withTx(tx).get()))
      .toMatchObject({ value: 2, confirmed: true });
  });

  it("reports a kept value as one the store never held, beside the source it was computed from as one it held", async () => {
    const { readerRuntime, space, derived } = await readerDerives(
      2,
      (n: number) => n * 2,
      { experimental: { localFold: true } },
    );
    const source = readerRuntime.getCell<number>(space, "source");
    await source.sync();
    const { replica } = readerRuntime.storageManager.open(space);

    expect(derived.get()).toBe(4);
    expect(
      replica.holdsStoredValue?.(derived.getAsNormalizedFullLink().id),
    ).toBe(false);
    expect(
      replica.holdsStoredValue?.(source.getAsNormalizedFullLink().id),
    ).toBe(true);
  });

  it("stores the whole document written over a kept value once the principal may write", async () => {
    // The second write is a change to one field of the kept value, and the
    // store holds no value to apply such a patch to.

    const { ownerRuntime, readerRuntime, space, reader, counts, settled } =
      await readerDerives(
        { n: 2 },
        ({ n }: { n: number }) => ({ doubled: n * 2, from: "reader" }),
        { experimental: { localFold: true } },
      );
    expect(counts.refusals).toBe(1);

    await new ACLManager(ownerRuntime, space).grant(reader.did(), "WRITE");
    await ownerRuntime.editWithRetry((tx) => {
      ownerRuntime.getCell<{ n: number }>(space, "source", undefined, tx)
        .set({ n: 3 });
    });
    await ownerRuntime.storageManager.synced();
    await readerRuntime.storageManager.pullOpenSpacesToHead();
    await settled();
    await readerRuntime.storageManager.synced();

    expect(counts.refusals).toBe(1);
    const stored = ownerRuntime.getCell<unknown>(space, "derived");
    await ownerRuntime.storageManager.pullOpenSpacesToHead();
    await stored.sync();
    expect(stored.get()).toEqual({ doubled: 6, from: "reader" });
  });

  it("refuses a write over a kept value when the store changed the document since", async () => {
    // The reader's change is to `doubled` alone, and the owner's concurrent
    // one to `from` alone, so only a read of the whole document can conflict.

    const { ownerRuntime, readerRuntime, space, reader, derived, counts } =
      await readerDerives(
        { n: 2 },
        ({ n }: { n: number }) => ({ doubled: n * 2, from: "reader" }),
        {
          stored: { doubled: 0, from: "owner" },
          experimental: { localFold: true },
        },
      );
    expect(counts.refusals).toBe(1);
    expect(derived.get()).toEqual({ doubled: 4, from: "reader" });

    await new ACLManager(ownerRuntime, space).grant(reader.did(), "WRITE");
    factories.get(readerRuntime)!.beforeTransact = async () => {
      factories.get(readerRuntime)!.beforeTransact = undefined;
      await ownerRuntime.editWithRetry((tx) => {
        ownerRuntime.getCell<{ from: string }>(space, "derived", undefined, tx)
          .key("from").set("concurrent");
      });
      await ownerRuntime.storageManager.synced();
    };
    const tx = readerRuntime.edit();
    derived.withTx(tx).key("doubled").set(6);
    const result = await tx.commit().settled;

    expect(result.error?.name).toBe("ConflictError");
    const stored = ownerRuntime.getCell<unknown>(space, "derived");
    await ownerRuntime.storageManager.pullOpenSpacesToHead();
    await stored.sync();
    expect(stored.get()).toEqual({ doubled: 0, from: "concurrent" });
  });
});
