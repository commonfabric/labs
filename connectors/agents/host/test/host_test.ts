import {
  AGENT_CONNECTOR_SCHEMAS,
  type AgentDriver,
  type AgentSessionCommandReceipt,
  type AgentSourceConfig,
  type CollectedSource,
  type CommandExecutionResult,
  CommandLedger,
  type NativeSessionSnapshot,
  type PromptInput,
  type PublishedSessionState,
  type SessionPage,
  type SourceCollection,
} from "@commonfabric/agents-connector";
import {
  assertEquals,
  assertExists,
  assertRejects,
  assertThrows,
} from "@std/assert";
import { expect } from "@std/expect";
import {
  AgentsHost,
  type AgentsHostTarget,
  type AgentsHostTargetDescription,
} from "../src/host.ts";
import { join } from "@std/path";
import { describeFailure } from "@commonfabric/js-values/describe-failure";
import { describe, it, test } from "@commonfabric/test-support/test";

const TARGET_DESCRIPTION: AgentsHostTargetDescription = {
  spaceDid: "did:key:test-space",
  ownerDid: "did:key:test-owner",
  debugPieceId: "debug-piece",
  cells: {
    recentIndex: "recent-cell",
    allIndex: "all-cell",
    health: "health-cell",
    commands: "command-cell",
    receipts: "receipt-cell",
  },
};

function sourceConfig(
  id: string,
  enabled = true,
): AgentSourceConfig {
  return { id, driver: "codex-app-server", enabled };
}

class FakeDriver implements AgentDriver {
  readonly source;
  readonly snapshot: NativeSessionSnapshot;
  started = false;
  stopped = false;
  failStart = false;
  stopFailures = 0;
  refreshCount = 0;
  readCount = 0;
  activeLists = 0;
  maxActiveLists = 0;
  activePrompt = false;
  stoppedWhilePromptActive = false;
  startGate?: {
    entered: PromiseWithResolvers<void>;
    release: PromiseWithResolvers<void>;
  };
  listGate?: {
    entered: PromiseWithResolvers<void>;
    release: PromiseWithResolvers<void>;
  };
  promptGate?: {
    entered: PromiseWithResolvers<void>;
    release: PromiseWithResolvers<void>;
  };

  constructor(id: string) {
    this.source = {
      id,
      driver: "codex-app-server" as const,
      capabilities: {
        inventory: true,
        read: true,
        prompt: true,
        cancel: true,
        rename: true,
        setMode: false,
        setConfigOption: false,
      },
    };
    this.snapshot = {
      summary: {
        nativeSessionId: `${id}-session`,
        title: `${id} session`,
        cwd: "/work",
        createdAt: "2026-07-20T00:00:00.000Z",
        updatedAt: "2026-07-20T00:01:00.000Z",
        archived: false,
        active: true,
        raw: { provider: id },
      },
      events: [{ type: "message", text: "hello" }],
      normalizedMessages: [{
        id: "message-1",
        role: "assistant",
        kind: "message",
        createdAt: "2026-07-20T00:01:00.000Z",
        textPreview: "hello",
        rawIndex: 0,
      }],
      complete: true,
    };
  }

  async start(): Promise<void> {
    this.startGate?.entered.resolve();
    await this.startGate?.release.promise;
    if (this.failStart) throw new Error("startup rejected");
    this.started = true;
  }

  stop(): Promise<void> {
    if (this.stopFailures > 0) {
      this.stopFailures--;
      throw new Error("stop rejected synchronously");
    }
    this.stoppedWhilePromptActive ||= this.activePrompt;
    this.stopped = true;
    return Promise.resolve();
  }

  async listSessions(): Promise<SessionPage> {
    this.activeLists++;
    this.maxActiveLists = Math.max(this.maxActiveLists, this.activeLists);
    const gate = this.listGate;
    this.listGate = undefined;
    gate?.entered.resolve();
    if (gate) await gate.release.promise;
    this.activeLists--;
    return { sessions: [this.snapshot.summary] };
  }

  readSession(): Promise<NativeSessionSnapshot> {
    this.refreshCount++;
    this.readCount++;
    return Promise.resolve(structuredClone(this.snapshot));
  }

  async prompt(
    _nativeSessionId: string,
    _input: PromptInput,
  ): Promise<CommandExecutionResult> {
    this.activePrompt = true;
    try {
      this.promptGate?.entered.resolve();
      await this.promptGate?.release.promise;
    } finally {
      this.activePrompt = false;
    }
    return {
      status: "succeeded",
      providerOperationId: "operation-1",
    };
  }

  startSession(): Promise<CommandExecutionResult> {
    return Promise.resolve({ status: "unsupported" });
  }

  cancel(): Promise<CommandExecutionResult> {
    return Promise.resolve({ status: "succeeded" });
  }

  renameSession(): Promise<CommandExecutionResult> {
    return Promise.resolve({ status: "succeeded" });
  }

  setMode(): Promise<CommandExecutionResult> {
    return Promise.resolve({ status: "unsupported" });
  }

  setConfigOption(): Promise<CommandExecutionResult> {
    return Promise.resolve({ status: "unsupported" });
  }
}

class FakeTarget implements AgentsHostTarget {
  healthValues: Record<string, unknown>[] = [];
  publications: CollectedSource[][] = [];
  published = new Map<string, PublishedSessionState>();
  failPublishedLookup = false;
  allocatedObservationSequences: number[] = [];
  observationSequences: number[] = [];
  checkoutDirectories: string[][] = [];
  receipts: AgentSessionCommandReceipt[] = [];
  commandCallback?: (commands: unknown[], producer?: string) => void;
  subscriptionCancelled = false;
  failSubscriptionCancel = false;
  failRefresh = false;
  failNextHealth = false;
  /** Health publications after this many succeed are rejected. */
  failHealthAfter = Infinity;
  refreshCount = 0;
  terminalReceiptFailures = 0;
  terminalReceipt = Promise.withResolvers<AgentSessionCommandReceipt>();
  failedTerminalAttempt = Promise.withResolvers<void>();
  commandFailureHealth = Promise.withResolvers<Record<string, unknown>>();
  afterPublish?: () => void;
  commitAfterFirstSession = false;
  consumeCollections = true;
  healthGate?: {
    entered: PromiseWithResolvers<void>;
    release: PromiseWithResolvers<void>;
  };
  subscriptionGate?: {
    entered: PromiseWithResolvers<void>;
    release: PromiseWithResolvers<void>;
  };
  #nextObservationSequence = 1;

  publishedSessions(): Promise<ReadonlyMap<string, PublishedSessionState>> {
    if (this.failPublishedLookup) {
      return Promise.reject(new Error("index unavailable"));
    }
    return Promise.resolve(this.published);
  }

  beginSessionObservation(): number {
    const sequence = this.#nextObservationSequence++;
    this.allocatedObservationSequences.push(sequence);
    return sequence;
  }

  async publish(
    collections: SourceCollection[],
    options?: {
      observationSequence?: number;
      checkoutDirectories?: string[];
      signal?: AbortSignal;
      onCommit?: () => void;
    },
  ): Promise<number> {
    const collected: CollectedSource[] = [];
    let committed = false;
    const commit = () => {
      if (committed) return;
      committed = true;
      options?.onCommit?.();
      this.afterPublish?.();
    };
    for (const source of collections) {
      if (!this.consumeCollections && "outcome" in source) continue;
      const sessions: NativeSessionSnapshot[] = [];
      for await (const snapshot of source.sessions) {
        sessions.push(snapshot);
        if (this.commitAfterFirstSession) commit();
      }
      const outcome = "outcome" in source ? source.outcome : {
        errors: source.errors,
        complete: source.complete,
      };
      collected.push({
        source: source.source,
        sessions,
        retained: source.retained,
        errors: outcome.errors,
        complete: outcome.complete,
      });
    }
    this.publications.push(structuredClone(collected));
    if (options?.observationSequence !== undefined) {
      this.observationSequences.push(options.observationSequence);
    }
    if (options?.checkoutDirectories !== undefined) {
      this.checkoutDirectories.push([...options.checkoutDirectories]);
    }
    commit();
    return collected.reduce(
      (count, source) =>
        count + source.sessions.length + (source.retained?.length ?? 0),
      0,
    );
  }

  validateCheckout(): Promise<boolean> {
    return Promise.resolve(true);
  }

  async publishHealth(value: Record<string, unknown>): Promise<void> {
    this.healthValues.push(structuredClone(value));
    const commandProcessing = value.commandProcessing as
      | { failedCommands?: number }
      | undefined;
    if ((commandProcessing?.failedCommands ?? 0) > 0) {
      this.commandFailureHealth.resolve(structuredClone(value));
    }
    const gate = this.healthGate;
    this.healthGate = undefined;
    gate?.entered.resolve();
    await gate?.release.promise;
    if (
      this.failNextHealth || this.healthValues.length > this.failHealthAfter
    ) {
      this.failNextHealth = false;
      throw new Error("health publication rejected");
    }
  }

  async subscribeCommands(
    callback: (commands: unknown[], producer?: string) => void,
  ): Promise<() => void> {
    this.commandCallback = callback;
    const gate = this.subscriptionGate;
    this.subscriptionGate = undefined;
    gate?.entered.resolve();
    await gate?.release.promise;
    return () => {
      if (this.failSubscriptionCancel) {
        throw new Error("subscription cancellation rejected");
      }
      this.subscriptionCancelled = true;
      this.commandCallback = undefined;
    };
  }

  readReceipt(
    commandId: string,
    producer?: string,
  ): Promise<AgentSessionCommandReceipt | undefined> {
    return Promise.resolve(
      structuredClone(
        [...this.receipts].reverse().find((receipt) =>
          receipt.commandId === commandId && receipt.producer === producer
        ),
      ),
    );
  }

  publishReceipt(receipt: AgentSessionCommandReceipt): Promise<void> {
    if (receipt.status === "succeeded" && this.terminalReceiptFailures > 0) {
      this.terminalReceiptFailures--;
      this.failedTerminalAttempt.resolve();
      return Promise.reject(new Error("terminal receipt publication rejected"));
    }
    this.receipts.push(structuredClone(receipt));
    if (receipt.status === "succeeded") {
      this.terminalReceipt.resolve(structuredClone(receipt));
    }
    return Promise.resolve();
  }

  refreshSession(): Promise<void> {
    this.refreshCount++;
    if (this.failRefresh) {
      return Promise.reject(new Error("refresh publication rejected"));
    }
    return Promise.resolve();
  }

  sendCommands(commands: unknown[], producer?: string): void {
    if (!this.commandCallback) {
      throw new Error("command subscription is absent");
    }
    this.commandCallback(commands, producer);
  }
}

async function openLedger(directory: string): Promise<CommandLedger> {
  return await CommandLedger.open(join(directory, "ledger.json"));
}

function clock(): () => Date {
  let tick = 0;
  return () => new Date(Date.UTC(2026, 6, 20, 0, 0, tick++));
}

test("AgentsHost validates and closes its lifecycle boundaries", async () => {
  const directory = await Deno.makeTempDir();
  try {
    const target = new FakeTarget();
    const ledger = await openLedger(directory);
    assertThrows(
      () =>
        new AgentsHost({
          sources: [],
          target,
          targetDescription: TARGET_DESCRIPTION,
          ledger,
          createDriver: () => new FakeDriver("unused"),
          activityLimit: 0,
        }),
      Error,
      "activityLimit must be a positive safe integer",
    );

    const driver = new FakeDriver("codex");
    const host = new AgentsHost({
      sources: [sourceConfig("codex")],
      target,
      targetDescription: TARGET_DESCRIPTION,
      ledger,
      createDriver: () => driver,
      clock: clock(),
      activityLimit: 1,
    });
    await assertRejects(
      () => host.start({ onHealthOwnership: () => undefined }),
      Error,
      "onHealthOwnership requires deferHealthUntilReady",
    );
    assertEquals(await host.start({ acceptCommands: false }), 1);
    assertEquals(host.health().activity.length, 1);
    await assertRejects(
      () => host.start(),
      Error,
      "agent host has already been started",
    );
    await host.stop();
    await assertRejects(
      () => host.synchronize(),
      Error,
      "agent host is not accepting sync work",
    );
  } finally {
    await Deno.remove(directory, { recursive: true });
  }
});

test("AgentsHost rejects a configuration with no enabled source", async () => {
  const directory = await Deno.makeTempDir();
  try {
    const host = new AgentsHost({
      sources: [sourceConfig("disabled", false)],
      target: new FakeTarget(),
      targetDescription: TARGET_DESCRIPTION,
      ledger: await openLedger(directory),
      createDriver: () => {
        throw new Error("disabled source must not create a driver");
      },
      clock: clock(),
    });

    await assertRejects(
      () => host.start({ acceptCommands: false }),
      Error,
      "no configured agent source started successfully",
    );
    assertEquals(host.health().status, "failed");
    await host.stop();
  } finally {
    await Deno.remove(directory, { recursive: true });
  }
});

test("AgentsHost publishes sessions, health, and lifecycle activity", async () => {
  const directory = await Deno.makeTempDir();
  try {
    const driver = new FakeDriver("codex");
    const target = new FakeTarget();
    const host = new AgentsHost({
      sources: [sourceConfig("codex")],
      target,
      targetDescription: TARGET_DESCRIPTION,
      ledger: await openLedger(directory),
      createDriver: () => driver,
      clock: clock(),
      checkoutRoots: ["/workspace/checkouts"],
      discoverCheckouts: (roots) => {
        assertEquals(roots, ["/workspace/checkouts"]);
        return Promise.resolve(["/workspace/checkouts/project"]);
      },
    });

    assertEquals(await host.start(), 1);
    assertEquals(target.publications.length, 1);
    assertEquals(target.publications[0][0].source.id, "codex");
    assertEquals(target.checkoutDirectories, [[
      "/workspace/checkouts/project",
    ]]);
    assertEquals(host.health().status, "ready");
    assertEquals(host.health().target.debugPieceId, "debug-piece");
    assertEquals(host.health().sources[0].sessionCount, 1);
    assertEquals(
      host.health().activity.some((event) => event.type === "sync-completed"),
      true,
    );
    assertEquals(
      target.healthValues.some((value) =>
        value.status === "starting" &&
        (value.sources as Array<{ status: string }>)[0].status === "starting"
      ),
      true,
    );

    await host.stop("test-complete");
    assertEquals(driver.stopped, true);
    assertEquals(target.subscriptionCancelled, true);
    assertEquals(host.health().status, "stopped");
    assertEquals(
      target.healthValues.some((value) => value.status === "stopping"),
      true,
    );
  } finally {
    await Deno.remove(directory, { recursive: true });
  }
});

test("AgentsHost preserves source health for a superseded collection", async () => {
  const directory = await Deno.makeTempDir();
  try {
    const target = new FakeTarget();
    const host = new AgentsHost({
      sources: [sourceConfig("codex")],
      target,
      targetDescription: TARGET_DESCRIPTION,
      ledger: await openLedger(directory),
      createDriver: () => new FakeDriver("codex"),
      clock: clock(),
    });

    assertEquals(await host.start({ acceptCommands: false }), 1);
    target.consumeCollections = false;
    assertEquals(await host.synchronize("superseded"), 0);
    assertEquals(host.health().status, "ready");
    assertEquals(host.health().sources[0].status, "ready");
    assertEquals(host.health().sources[0].sessionCount, 1);
    assertEquals(
      host.health().activity.some((event) =>
        event.type === "source-collection-superseded"
      ),
      true,
    );
    await host.stop();
  } finally {
    await Deno.remove(directory, { recursive: true });
  }
});

test("AgentsHost continues when one configured source fails to start", async () => {
  const directory = await Deno.makeTempDir();
  try {
    const healthy = new FakeDriver("healthy");
    const failed = new FakeDriver("failed");
    failed.failStart = true;
    const target = new FakeTarget();
    const host = new AgentsHost({
      sources: [sourceConfig("healthy"), sourceConfig("failed")],
      target,
      targetDescription: TARGET_DESCRIPTION,
      ledger: await openLedger(directory),
      createDriver: (config) => config.id === "healthy" ? healthy : failed,
      clock: clock(),
    });

    assertEquals(await host.start(), 1);
    assertEquals(host.health().status, "degraded");
    assertEquals(target.publications[0].map((source) => source.source.id), [
      "healthy",
    ]);
    assertEquals(target.checkoutDirectories, [[]]);
    const failedHealth = host.health().sources.find((source) =>
      source.id === "failed"
    );
    assertExists(failedHealth);
    assertEquals(failedHealth.status, "failed");
    assertEquals(failedHealth.lastError, "startup rejected");
    await host.stop();
  } finally {
    await Deno.remove(directory, { recursive: true });
  }
});

test("AgentsHost serializes explicit full collections", async () => {
  const directory = await Deno.makeTempDir();
  try {
    const driver = new FakeDriver("codex");
    const target = new FakeTarget();
    const host = new AgentsHost({
      sources: [sourceConfig("codex")],
      target,
      targetDescription: TARGET_DESCRIPTION,
      ledger: await openLedger(directory),
      createDriver: () => driver,
      clock: clock(),
    });
    await host.start({ acceptCommands: false });

    const entered = Promise.withResolvers<void>();
    const release = Promise.withResolvers<void>();
    driver.listGate = { entered, release };
    const first = host.synchronize("first");
    const second = host.synchronize("second");
    await entered.promise;
    assertEquals(driver.maxActiveLists, 1);
    assertEquals(target.publications.length, 1);
    assertEquals(target.allocatedObservationSequences, [1, 2]);
    release.resolve();
    await Promise.all([first, second]);
    assertEquals(driver.maxActiveLists, 1);
    assertEquals(target.publications.length, 3);
    assertEquals(target.allocatedObservationSequences, [1, 2, 3]);
    assertEquals(target.observationSequences, [1, 2, 3]);
    await host.stop();
  } finally {
    await Deno.remove(directory, { recursive: true });
  }
});

test("AgentsHost remains stopping while an admitted collection finishes", async () => {
  const directory = await Deno.makeTempDir();
  try {
    const driver = new FakeDriver("codex");
    const target = new FakeTarget();
    const host = new AgentsHost({
      sources: [sourceConfig("codex")],
      target,
      targetDescription: TARGET_DESCRIPTION,
      ledger: await openLedger(directory),
      createDriver: () => driver,
      clock: clock(),
    });
    await host.start({ acceptCommands: false });

    const entered = Promise.withResolvers<void>();
    const release = Promise.withResolvers<void>();
    driver.listGate = { entered, release };
    const collection = host.synchronize("shutdown-race");
    await entered.promise;
    const firstShutdownHealth = target.healthValues.length;
    const stopping = host.stop("test-complete");
    assertEquals(host.health().status, "stopping");

    release.resolve();
    await Promise.all([collection, stopping]);

    const shutdownStatuses = target.healthValues.slice(firstShutdownHealth)
      .map((value) => value.status);
    assertEquals(shutdownStatuses.includes("stopping"), true);
    assertEquals(
      shutdownStatuses.every((status) =>
        status === "stopping" || status === "stopped"
      ),
      true,
    );
  } finally {
    await Deno.remove(directory, { recursive: true });
  }
});

test("AgentsHost records command receipt activity without prompt contents", async () => {
  const directory = await Deno.makeTempDir();
  try {
    const driver = new FakeDriver("codex");
    const target = new FakeTarget();
    const host = new AgentsHost({
      sources: [sourceConfig("codex")],
      target,
      targetDescription: TARGET_DESCRIPTION,
      ledger: await openLedger(directory),
      createDriver: () => driver,
      clock: clock(),
    });
    await host.start();
    target.sendCommands([{
      schema: AGENT_CONNECTOR_SCHEMAS.command,
      ownerDid: "did:key:test-owner",
      id: "command-1",
      createdAt: "2026-07-20T00:05:00.000Z",
      sourceId: "codex",
      nativeSessionId: "codex-session",
      type: "prompt",
      payload: { text: "private prompt text" },
    }]);

    const receipt = await target.terminalReceipt.promise;
    assertEquals(receipt.status, "succeeded");
    assertEquals(target.receipts.map((value) => value.status), [
      "in-flight",
      "succeeded",
    ]);
    const activityText = JSON.stringify(host.health().activity);
    assertEquals(activityText.includes("private prompt text"), false);
    assertEquals(activityText.includes("command-1"), true);
    await host.stop();
  } finally {
    await Deno.remove(directory, { recursive: true });
  }
});

test("AgentsHost drains admitted commands before stopping drivers", async () => {
  const directory = await Deno.makeTempDir();
  try {
    const driver = new FakeDriver("codex");
    const target = new FakeTarget();
    const host = new AgentsHost({
      sources: [sourceConfig("codex")],
      target,
      targetDescription: TARGET_DESCRIPTION,
      ledger: await openLedger(directory),
      createDriver: () => driver,
      clock: clock(),
    });
    await host.start();

    const entered = Promise.withResolvers<void>();
    const release = Promise.withResolvers<void>();
    driver.promptGate = { entered, release };
    target.sendCommands([{
      schema: AGENT_CONNECTOR_SCHEMAS.command,
      ownerDid: "did:key:test-owner",
      id: "command-during-shutdown",
      createdAt: "2026-07-20T00:05:00.000Z",
      sourceId: "codex",
      nativeSessionId: "codex-session",
      type: "prompt",
      payload: { text: "finish before shutdown" },
    }]);

    await entered.promise;
    const stopping = host.stop("test-complete");
    release.resolve();
    await stopping;

    assertEquals(driver.stoppedWhilePromptActive, false);
    assertEquals(target.receipts.map((receipt) => receipt.status), [
      "in-flight",
      "succeeded",
    ]);
  } finally {
    await Deno.remove(directory, { recursive: true });
  }
});

test("AgentsHost stops startup before collection after cancellation", async () => {
  const directory = await Deno.makeTempDir();
  try {
    const driver = new FakeDriver("codex");
    const target = new FakeTarget();
    const host = new AgentsHost({
      sources: [sourceConfig("codex")],
      target,
      targetDescription: TARGET_DESCRIPTION,
      ledger: await openLedger(directory),
      createDriver: () => driver,
      clock: clock(),
    });
    const entered = Promise.withResolvers<void>();
    const release = Promise.withResolvers<void>();
    driver.startGate = { entered, release };
    const controller = new AbortController();

    const starting = host.start({
      signal: controller.signal,
      acceptCommands: false,
    });
    await entered.promise;
    controller.abort(new Error("startup cancelled"));
    release.resolve();

    await assertRejects(() => starting, Error, "startup cancelled");
    assertEquals(target.publications.length, 0);
    await host.stop("startup-cancelled");
    assertEquals(driver.stopped, true);
    assertEquals(host.health().sources[0].status, "stopped");
  } finally {
    await Deno.remove(directory, { recursive: true });
  }
});

test("AgentsHost defers health until startup owns the ready state", async () => {
  const directory = await Deno.makeTempDir();
  try {
    const driver = new FakeDriver("codex");
    const target = new FakeTarget();
    const healthEntered = Promise.withResolvers<void>();
    const healthRelease = Promise.withResolvers<void>();
    target.healthGate = { entered: healthEntered, release: healthRelease };
    const controller = new AbortController();
    let healthOwnership = false;
    const host = new AgentsHost({
      sources: [sourceConfig("codex")],
      target,
      targetDescription: TARGET_DESCRIPTION,
      ledger: await openLedger(directory),
      createDriver: () => driver,
      clock: clock(),
    });

    const starting = host.start({
      signal: controller.signal,
      acceptCommands: false,
      deferHealthUntilReady: true,
      onHealthOwnership: () => {
        healthOwnership = true;
      },
    });
    await healthEntered.promise;
    assertEquals(healthOwnership, true);
    assertEquals(target.healthValues.map((value) => value.status), ["ready"]);
    controller.abort(new Error("stop after ready ownership"));
    healthRelease.resolve();

    assertEquals(await starting, 1);
    await host.stop("signal-after-ready");
    assertEquals(target.healthValues.map((value) => value.status), [
      "ready",
      "stopping",
      "stopped",
    ]);
  } finally {
    await Deno.remove(directory, { recursive: true });
  }
});

test("AgentsHost cancellation publishes no deferred startup health", async () => {
  const directory = await Deno.makeTempDir();
  try {
    const driver = new FakeDriver("codex");
    const listEntered = Promise.withResolvers<void>();
    const listRelease = Promise.withResolvers<void>();
    driver.listGate = { entered: listEntered, release: listRelease };
    const target = new FakeTarget();
    const controller = new AbortController();
    const host = new AgentsHost({
      sources: [sourceConfig("codex")],
      target,
      targetDescription: TARGET_DESCRIPTION,
      ledger: await openLedger(directory),
      createDriver: () => driver,
      clock: clock(),
    });

    const starting = host.start({
      signal: controller.signal,
      acceptCommands: false,
      deferHealthUntilReady: true,
    });
    await listEntered.promise;
    assertEquals(target.healthValues, []);
    controller.abort(new Error("cancel deferred startup"));
    await assertRejects(() => starting, Error, "cancel deferred startup");

    const stopping = host.stop("startup-cancelled", {
      flushPendingReceipts: false,
      interruptInFlight: true,
      publishHealth: false,
    });
    listRelease.resolve();
    await stopping;
    assertEquals(target.healthValues, []);
  } finally {
    await Deno.remove(directory, { recursive: true });
  }
});

test("AgentsHost reports late subscription cleanup failures", async () => {
  const directory = await Deno.makeTempDir();
  try {
    const driver = new FakeDriver("codex");
    const subscriptionEntered = Promise.withResolvers<void>();
    const subscriptionRelease = Promise.withResolvers<void>();
    const target = new FakeTarget();
    target.subscriptionGate = {
      entered: subscriptionEntered,
      release: subscriptionRelease,
    };
    target.failSubscriptionCancel = true;
    const controller = new AbortController();
    const host = new AgentsHost({
      sources: [sourceConfig("codex")],
      target,
      targetDescription: TARGET_DESCRIPTION,
      ledger: await openLedger(directory),
      createDriver: () => driver,
      clock: clock(),
    });

    const starting = host.start({
      signal: controller.signal,
      deferHealthUntilReady: true,
    });
    await subscriptionEntered.promise;
    controller.abort(new Error("cancel pending subscription"));
    await assertRejects(
      () => starting,
      Error,
      "cancel pending subscription",
    );

    const stopping = host.stop("startup-cancelled", {
      flushPendingReceipts: false,
      interruptInFlight: true,
      publishHealth: false,
    });
    subscriptionRelease.resolve();
    await assertRejects(
      () => stopping,
      AggregateError,
      "subscription cancellation rejected",
    );
    assertEquals(driver.stopped, true);
    assertEquals(target.healthValues, []);
  } finally {
    await Deno.remove(directory, { recursive: true });
  }
});

test("AgentsHost reports failed post-command session refreshes", async () => {
  const directory = await Deno.makeTempDir();
  try {
    const driver = new FakeDriver("codex");
    const target = new FakeTarget();
    target.failRefresh = true;
    const host = new AgentsHost({
      sources: [sourceConfig("codex")],
      target,
      targetDescription: TARGET_DESCRIPTION,
      ledger: await openLedger(directory),
      createDriver: () => driver,
      clock: clock(),
    });
    await host.start();
    target.sendCommands([{
      schema: AGENT_CONNECTOR_SCHEMAS.command,
      ownerDid: "did:key:test-owner",
      id: "command-with-stale-refresh",
      createdAt: "2026-07-20T00:05:00.000Z",
      sourceId: "codex",
      nativeSessionId: "codex-session",
      type: "rename",
      payload: { title: "Updated title" },
    }]);

    await target.terminalReceipt.promise;
    await host.stop("test-complete");

    assertEquals(target.refreshCount, 1);
    assertEquals(
      host.health().activity.some((event) =>
        event.type === "session-refresh-failed" &&
        event.details?.error === "refresh publication rejected"
      ),
      true,
    );
    assertEquals(
      host.health().sources[0].lastError?.includes(
        "refresh publication rejected",
      ),
      true,
    );
  } finally {
    await Deno.remove(directory, { recursive: true });
  }
});

test("AgentsHost flushes unpublished receipts before stopping", async () => {
  const directory = await Deno.makeTempDir();
  try {
    const driver = new FakeDriver("codex");
    const target = new FakeTarget();
    target.terminalReceiptFailures = 1;
    const ledger = await openLedger(directory);
    const host = new AgentsHost({
      sources: [sourceConfig("codex")],
      target,
      targetDescription: TARGET_DESCRIPTION,
      ledger,
      createDriver: () => driver,
      clock: clock(),
    });
    await host.start();
    target.sendCommands([{
      schema: AGENT_CONNECTOR_SCHEMAS.command,
      ownerDid: "did:key:test-owner",
      id: "command-with-publication-failure",
      createdAt: "2026-07-20T00:05:00.000Z",
      sourceId: "codex",
      nativeSessionId: "codex-session",
      type: "rename",
      payload: { title: "Updated title" },
    }]);

    await target.failedTerminalAttempt.promise;
    const failureHealth = await target.commandFailureHealth.promise;
    assertEquals(failureHealth.commandProcessing, {
      accepting: true,
      pendingReceiptPublications: 1,
      failedCommands: 1,
      lastError: "terminal receipt publication rejected",
    });
    await host.synchronize("pending-receipt-check");
    assertEquals(host.health().status, "degraded");
    assertEquals(
      host.health().commandProcessing.pendingReceiptPublications,
      1,
    );
    await assertRejects(
      () => host.stop("test-complete"),
      AggregateError,
      "command worker operations failed",
    );

    assertEquals(target.receipts.map((receipt) => receipt.status), [
      "in-flight",
      "succeeded",
    ]);
    assertEquals(await ledger.recoverUnpublishedReceipts(), []);
    assertEquals(
      host.health().activity.some((event) =>
        event.type === "receipt-flush-completed"
      ),
      true,
    );
    assertEquals(driver.stopped, true);
    assertEquals(target.refreshCount, 1);
    assertEquals(
      host.health().activity.some((event) =>
        event.type === "receipt-publication-failed" &&
        event.details?.commandId === "command-with-publication-failure"
      ),
      true,
    );
  } finally {
    await Deno.remove(directory, { recursive: true });
  }
});

test("AgentsHost names the producer queue on a failed receipt publication", async () => {
  const directory = await Deno.makeTempDir();
  try {
    const driver = new FakeDriver("codex");
    const target = new FakeTarget();
    target.terminalReceiptFailures = 1;
    const host = new AgentsHost({
      sources: [sourceConfig("codex")],
      target,
      targetDescription: TARGET_DESCRIPTION,
      ledger: await openLedger(directory),
      createDriver: () => driver,
      clock: clock(),
    });
    await host.start();
    target.sendCommands([{
      schema: AGENT_CONNECTOR_SCHEMAS.command,
      ownerDid: "did:key:test-owner",
      id: "workbench-rename",
      createdAt: "2026-07-20T00:05:00.000Z",
      sourceId: "codex",
      nativeSessionId: "codex-session",
      type: "rename",
      payload: { title: "Updated title" },
    }], "workbench");

    await target.failedTerminalAttempt.promise;
    await target.commandFailureHealth.promise;
    await host.synchronize("pending-receipt-check");
    await assertRejects(
      () => host.stop("test-complete"),
      AggregateError,
      "command worker operations failed",
    );

    const failure = host.health().activity.find((event) =>
      event.type === "receipt-publication-failed"
    );
    assertEquals(failure?.details?.commandId, "workbench-rename");
    assertEquals(failure?.details?.producer, "workbench");
    assertEquals(
      target.receipts.map((receipt) => [receipt.status, receipt.producer]),
      [["in-flight", "workbench"], ["succeeded", "workbench"]],
    );
  } finally {
    await Deno.remove(directory, { recursive: true });
  }
});

test("AgentsHost names the producer queue on a failed command", async () => {
  const directory = await Deno.makeTempDir();
  try {
    const driver = new FakeDriver("codex");
    const target = new FakeTarget();
    // A receipt already published on the producer's queue binds the command
    // ID to another session, so the same ID for this session is refused.
    target.receipts.push({
      schema: AGENT_CONNECTOR_SCHEMAS.commandReceipt,
      ownerDid: "did:key:test-owner",
      commandId: "workbench-reused",
      sourceId: "codex",
      nativeSessionId: "another-session",
      producer: "workbench",
      status: "succeeded",
      completedAt: "2026-07-20T00:04:00.000Z",
    });
    const host = new AgentsHost({
      sources: [sourceConfig("codex")],
      target,
      targetDescription: TARGET_DESCRIPTION,
      ledger: await openLedger(directory),
      createDriver: () => driver,
      clock: clock(),
    });
    await host.start();
    target.sendCommands([{
      schema: AGENT_CONNECTOR_SCHEMAS.command,
      ownerDid: "did:key:test-owner",
      id: "workbench-reused",
      createdAt: "2026-07-20T00:05:00.000Z",
      sourceId: "codex",
      nativeSessionId: "codex-session",
      type: "rename",
      payload: { title: "Updated title" },
    }], "workbench");

    const failureHealth = await target.commandFailureHealth.promise;
    assertEquals(failureHealth.commandProcessing, {
      accepting: true,
      pendingReceiptPublications: 0,
      failedCommands: 1,
      lastError: "command ID belongs to another session: workbench-reused",
    });

    // The same ID on the owner's queue is another command; its success does
    // not clear the producer's failure.
    target.sendCommands([{
      schema: AGENT_CONNECTOR_SCHEMAS.command,
      ownerDid: "did:key:test-owner",
      id: "workbench-reused",
      createdAt: "2026-07-20T00:06:00.000Z",
      sourceId: "codex",
      nativeSessionId: "codex-session",
      type: "rename",
      payload: { title: "Updated title" },
    }]);
    const owners = await target.terminalReceipt.promise;
    assertEquals(owners.producer, undefined);
    assertEquals(host.health().commandProcessing.failedCommands, 1);
    await assertRejects(
      () => host.stop("test-complete"),
      AggregateError,
      "command worker operations failed",
    );

    const failure = host.health().activity.find((event) =>
      event.type === "command-task-failed"
    );
    assertEquals(failure?.details?.commandId, "workbench-reused");
    assertEquals(failure?.details?.producer, "workbench");
    assertEquals(failure?.details?.nativeSessionId, "codex-session");
    assertEquals(
      target.receipts.map((receipt) => [receipt.status, receipt.producer]),
      [
        ["succeeded", "workbench"],
        ["in-flight", undefined],
        ["succeeded", undefined],
      ],
    );
  } finally {
    await Deno.remove(directory, { recursive: true });
  }
});

test("AgentsHost checks startup cancellation after initial collection", async () => {
  const directory = await Deno.makeTempDir();
  try {
    const driver = new FakeDriver("codex");
    const target = new FakeTarget();
    const controller = new AbortController();
    target.afterPublish = () => {
      controller.abort(new Error("cancelled during initial publication"));
    };
    const host = new AgentsHost({
      sources: [sourceConfig("codex")],
      target,
      targetDescription: TARGET_DESCRIPTION,
      ledger: await openLedger(directory),
      createDriver: () => driver,
      clock: clock(),
    });

    await assertRejects(
      () =>
        host.start({
          signal: controller.signal,
          acceptCommands: false,
        }),
      Error,
      "cancelled during initial publication",
    );
    assertEquals(
      host.health().activity.some((event) => event.type === "host-started"),
      false,
    );
    await host.stop("startup-cancelled");
    assertEquals(driver.stopped, true);
  } finally {
    await Deno.remove(directory, { recursive: true });
  }
});

test("AgentsHost completes a sync committed before cancellation", async () => {
  const directory = await Deno.makeTempDir();
  try {
    const driver = new FakeDriver("codex");
    const secondSnapshot = structuredClone(driver.snapshot);
    secondSnapshot.summary.nativeSessionId = "codex-session-2";
    driver.listSessions = (cursor?: string) =>
      Promise.resolve(
        cursor
          ? { sessions: [secondSnapshot.summary] }
          : { sessions: [driver.snapshot.summary], nextCursor: "next" },
      );
    driver.readSession = (nativeSessionId?: string) =>
      Promise.resolve(
        nativeSessionId === secondSnapshot.summary.nativeSessionId
          ? secondSnapshot
          : driver.snapshot,
      );
    const target = new FakeTarget();
    target.commitAfterFirstSession = true;
    const host = new AgentsHost({
      sources: [sourceConfig("codex")],
      target,
      targetDescription: TARGET_DESCRIPTION,
      ledger: await openLedger(directory),
      createDriver: () => driver,
      clock: clock(),
    });
    await host.start({ acceptCommands: false });

    const controller = new AbortController();
    target.afterPublish = () => {
      controller.abort(new Error("cancelled after publication commit"));
    };
    assertEquals(
      await host.synchronize("committed", controller.signal),
      2,
    );
    assertEquals(host.health().sync?.status, "complete");
    assertEquals(host.health().sync?.reason, "committed");
    assertEquals(
      host.health().activity.some((event) => event.type === "sync-cancelled"),
      false,
    );
    await host.stop();
  } finally {
    await Deno.remove(directory, { recursive: true });
  }
});

test("AgentsHost reports post-commit health failure", async () => {
  const directory = await Deno.makeTempDir();
  try {
    const driver = new FakeDriver("codex");
    const target = new FakeTarget();
    const host = new AgentsHost({
      sources: [sourceConfig("codex")],
      target,
      targetDescription: TARGET_DESCRIPTION,
      ledger: await openLedger(directory),
      createDriver: () => driver,
      clock: clock(),
    });
    await host.start({ acceptCommands: false });

    const controller = new AbortController();
    target.afterPublish = () => {
      target.failNextHealth = true;
      controller.abort(new Error("cancelled after publication commit"));
    };
    await assertRejects(
      () => host.synchronize("health-failure", controller.signal),
      Error,
      "health publication rejected",
    );
    assertEquals(host.health().sync?.status, "failed");
    assertEquals(
      host.health().activity.at(-1)?.type,
      "sync-failed",
    );
    await host.stop();
  } finally {
    await Deno.remove(directory, { recursive: true });
  }
});

test("AgentsHost cancels a pending initial provider collection", async () => {
  const directory = await Deno.makeTempDir();
  try {
    const driver = new FakeDriver("codex");
    const entered = Promise.withResolvers<void>();
    const release = Promise.withResolvers<void>();
    driver.listGate = { entered, release };
    const target = new FakeTarget();
    const controller = new AbortController();
    const host = new AgentsHost({
      sources: [sourceConfig("codex")],
      target,
      targetDescription: TARGET_DESCRIPTION,
      ledger: await openLedger(directory),
      createDriver: () => driver,
      clock: clock(),
    });

    const starting = host.start({
      signal: controller.signal,
      acceptCommands: false,
    });
    await entered.promise;
    controller.abort(new Error("cancelled pending collection"));
    await assertRejects(
      () => starting,
      Error,
      "cancelled pending collection",
    );
    let stopped = false;
    const stopping = host.stop("startup-cancelled", {
      flushPendingReceipts: false,
    }).then(() => {
      stopped = true;
    });
    await Promise.resolve();
    assertEquals(stopped, false);
    release.resolve();
    await stopping;
    assertEquals(driver.stopped, true);
  } finally {
    await Deno.remove(directory, { recursive: true });
  }
});

test("a canceled collection remains serialized until provider work stops", async () => {
  const directory = await Deno.makeTempDir();
  try {
    const driver = new FakeDriver("codex");
    const target = new FakeTarget();
    const host = new AgentsHost({
      sources: [sourceConfig("codex")],
      target,
      targetDescription: TARGET_DESCRIPTION,
      ledger: await openLedger(directory),
      createDriver: () => driver,
      clock: clock(),
    });
    await host.start({ acceptCommands: false });

    const entered = Promise.withResolvers<void>();
    const release = Promise.withResolvers<void>();
    driver.listGate = { entered, release };
    const controller = new AbortController();
    const canceled = host.synchronize("cancelled", controller.signal);
    await entered.promise;
    controller.abort(new Error("cancel collection"));
    await assertRejects(() => canceled, Error, "cancel collection");

    const next = host.synchronize("after-cancellation");
    await Promise.resolve();
    assertEquals(driver.activeLists, 1);
    assertEquals(driver.maxActiveLists, 1);
    release.resolve();
    await next;

    assertEquals(driver.maxActiveLists, 1);
    assertEquals(host.health().status, "ready");
    assertEquals(host.health().sync?.reason, "after-cancellation");
    await host.stop();
  } finally {
    await Deno.remove(directory, { recursive: true });
  }
});

test("AgentsHost completes shutdown when subscription cancellation fails", async () => {
  const directory = await Deno.makeTempDir();
  try {
    const driver = new FakeDriver("codex");
    const target = new FakeTarget();
    target.failSubscriptionCancel = true;
    const host = new AgentsHost({
      sources: [sourceConfig("codex")],
      target,
      targetDescription: TARGET_DESCRIPTION,
      ledger: await openLedger(directory),
      createDriver: () => driver,
      clock: clock(),
    });
    await host.start();

    await assertRejects(
      () => host.stop("test-complete"),
      AggregateError,
      "subscription cancellation rejected",
    );
    assertEquals(driver.stopped, true);
    assertEquals(host.health().status, "stopped");
    assertEquals(
      host.health().activity.some((event) =>
        event.type === "command-subscription-stop-failed"
      ),
      true,
    );
    const receiptCount = target.receipts.length;
    target.sendCommands([{
      schema: AGENT_CONNECTOR_SCHEMAS.command,
      ownerDid: "did:key:test-owner",
      id: "command-after-stop",
      createdAt: "2026-07-20T00:06:00.000Z",
      sourceId: "codex",
      nativeSessionId: "codex-session",
      type: "rename",
      payload: { title: "Must not run" },
    }]);
    await Promise.resolve();
    assertEquals(target.receipts.length, receiptCount);
  } finally {
    await Deno.remove(directory, { recursive: true });
  }
});

test("AgentsHost rejects startup when failed-source cleanup fails", async () => {
  const directory = await Deno.makeTempDir();
  try {
    const healthy = new FakeDriver("healthy");
    const failed = new FakeDriver("failed");
    failed.failStart = true;
    failed.stopFailures = 1;
    const target = new FakeTarget();
    const host = new AgentsHost({
      sources: [sourceConfig("healthy"), sourceConfig("failed")],
      target,
      targetDescription: TARGET_DESCRIPTION,
      ledger: await openLedger(directory),
      createDriver: (config) => config.id === "healthy" ? healthy : failed,
      clock: clock(),
    });

    await assertRejects(
      () => host.start({ acceptCommands: false }),
      AggregateError,
      "one or more sources did not complete startup safely",
    );
    assertEquals(
      host.health().activity.some((event) =>
        event.type === "source-start-cleanup-failed"
      ),
      true,
    );
    await host.stop();
    assertEquals(healthy.stopped, true);
    assertEquals(failed.stopped, true);
  } finally {
    await Deno.remove(directory, { recursive: true });
  }
});

test("AgentsHost continues stopping after a synchronous driver failure", async () => {
  const directory = await Deno.makeTempDir();
  try {
    const first = new FakeDriver("first");
    const second = new FakeDriver("second");
    first.stopFailures = 1;
    const target = new FakeTarget();
    const host = new AgentsHost({
      sources: [sourceConfig("first"), sourceConfig("second")],
      target,
      targetDescription: TARGET_DESCRIPTION,
      ledger: await openLedger(directory),
      createDriver: (config) => config.id === "first" ? first : second,
      clock: clock(),
    });
    await host.start({ acceptCommands: false });

    await assertRejects(
      () => host.stop(),
      AggregateError,
      "stop rejected synchronously",
    );
    assertEquals(second.stopped, true);
    assertEquals(host.health().status, "stopped");
  } finally {
    await Deno.remove(directory, { recursive: true });
  }
});

test("AgentsHost retains a session whose published copy matches its inventory", async () => {
  const directory = await Deno.makeTempDir();
  try {
    const target = new FakeTarget();
    const driver = new FakeDriver("codex");
    const summary = driver.snapshot.summary;
    const key = "codex/codex-session";
    const published = (updatedAt: string | null): PublishedSessionState => ({
      driver: "codex-app-server",
      updatedAt,
      archived: summary.archived,
      active: summary.active,
      syncStatus: "complete",
    });
    target.published.set(key, published(summary.updatedAt));
    const host = new AgentsHost({
      sources: [sourceConfig("codex")],
      target,
      targetDescription: TARGET_DESCRIPTION,
      ledger: await openLedger(directory),
      createDriver: () => driver,
      clock: clock(),
    });

    // The first collection after a start reads every listed session, a
    // matching published copy or not: the driver learns a session's controls
    // when it reads it. The next collection retains the session it has read.
    await host.start({ acceptCommands: false });
    assertEquals(driver.readCount, 1);
    assertEquals(target.publications[0][0].retained, []);
    assertEquals(target.publications[0][0].sessions.length, 1);
    await host.synchronize("read-once");
    assertEquals(driver.readCount, 1);
    assertEquals(target.publications[1][0].sessions, []);
    assertEquals(
      target.publications[1][0].retained?.map((retained) =>
        retained.nativeSessionId
      ),
      ["codex-session"],
    );
    assertEquals(
      host.health().activity.findLast((entry) =>
        entry.type === "source-collection-completed"
      )?.details,
      { complete: true, errorCount: 0, sessionCount: 0, retainedCount: 1 },
    );

    // A different update time means the copy is behind, so it is read.
    target.published.set(key, published("2026-07-20T00:00:30.000Z"));
    await host.synchronize("changed");
    assertEquals(driver.readCount, 2);
    assertEquals(target.publications[2][0].retained, []);
    assertEquals(target.publications[2][0].sessions.length, 1);

    // Without the index, nothing can be retained and everything is read.
    target.published.set(key, published(summary.updatedAt));
    target.failPublishedLookup = true;
    await host.synchronize("unreadable-index");
    assertEquals(driver.readCount, 3);
    assertEquals(target.publications[3][0].retained, []);
    assertEquals(
      host.health().activity.some((entry) =>
        entry.type === "published-sessions-unavailable"
      ),
      true,
    );
    await host.stop();
  } finally {
    await Deno.remove(directory, { recursive: true });
  }
});

describe("AgentsHost", () => {
  describe("instance members", () => {
    describe("synchronize()", () => {
      it("publishes a new pairing without a transcript change and retains it when the driver forgets it", async () => {
        const directory = await Deno.makeTempDir();
        const target = new FakeTarget();
        const driver = new FakeDriver("claude");
        const summary = driver.snapshot.summary;
        const key = "claude/claude-session";
        const published: PublishedSessionState = {
          driver: driver.source.driver,
          updatedAt: summary.updatedAt,
          archived: summary.archived,
          active: summary.active,
          syncStatus: "complete",
        };
        target.published.set(key, published);
        const host = new AgentsHost({
          sources: [sourceConfig("claude")],
          target,
          targetDescription: TARGET_DESCRIPTION,
          ledger: await openLedger(directory),
          createDriver: () => driver,
          clock: clock(),
        });
        try {
          await host.start({ acceptCommands: false });
          await host.synchronize("unchanged");
          expect(driver.readCount).toBe(1);

          summary.startedAs = "desktop-start";
          await host.synchronize("paired");
          expect(target.publications.at(-1)?.[0].sessions[0]?.summary.startedAs)
            .toBe("desktop-start");
          expect(driver.readCount).toBe(2);

          target.published.set(key, {
            ...published,
            startedAs: "desktop-start",
          });
          await host.synchronize("pairing-published");
          expect(driver.readCount).toBe(2);

          // A restarted driver cannot remember the pairing the index preserves.
          delete summary.startedAs;
          await host.synchronize("pairing-preserved");
          expect(driver.readCount).toBe(2);
          expect(target.publications.at(-1)?.[0].retained).toHaveLength(1);
        } finally {
          await host.stop();
          await Deno.remove(directory, { recursive: true });
        }
      });

      it("reports a source whose driver lists only what it started as degraded and its collection as incomplete, and publishes the sessions the driver listed", async () => {
        const directory = await Deno.makeTempDir();
        const target = new FakeTarget();
        const driver = new FakeDriver("acp");
        driver.source.capabilities.inventory = false;
        const host = new AgentsHost({
          sources: [sourceConfig("acp")],
          target,
          targetDescription: TARGET_DESCRIPTION,
          ledger: await openLedger(directory),
          createDriver: () => driver,
          clock: clock(),
        });
        try {
          await host.start({ acceptCommands: false });
          await host.synchronize("no-inventory");
          const published = target.publications.at(-1)![0];
          expect(published.complete).toBe(false);
          expect(published.errors).toEqual([]);
          expect(
            published.sessions.map((session) =>
              session.summary.nativeSessionId
            ),
          ).toEqual(["acp-session"]);
          const health = host.health().sources[0];
          expect(health.status).toBe("degraded");
          expect(health.complete).toBe(false);
          expect(health.sessionCount).toBe(1);
        } finally {
          await host.stop();
          await Deno.remove(directory, { recursive: true });
        }
      });

      it("publishes a session the driver returns without its events as incomplete, and reads it again at the next synchronization", async () => {
        const directory = await Deno.makeTempDir();
        const target = new FakeTarget();
        const driver = new FakeDriver("acp");
        driver.snapshot.events = [];
        driver.snapshot.normalizedMessages = [];
        driver.snapshot.complete = false;
        target.published.set("acp/acp-session", {
          driver: driver.source.driver,
          updatedAt: driver.snapshot.summary.updatedAt,
          archived: driver.snapshot.summary.archived,
          active: driver.snapshot.summary.active,
          syncStatus: "partial",
        });
        const host = new AgentsHost({
          sources: [sourceConfig("acp")],
          target,
          targetDescription: TARGET_DESCRIPTION,
          ledger: await openLedger(directory),
          createDriver: () => driver,
          clock: clock(),
        });
        try {
          await host.start({ acceptCommands: false });
          const reads = driver.readCount;
          await host.synchronize("no-load");
          const published = target.publications.at(-1)![0];
          expect(published.sessions.map((session) => session.complete))
            .toEqual([false]);
          expect(published.retained ?? []).toEqual([]);
          expect(driver.readCount).toBe(reads + 1);
          expect(host.health().sources[0].status).toBe("degraded");
        } finally {
          await host.stop();
          await Deno.remove(directory, { recursive: true });
        }
      });
    });
  });

  describe("instance members, when health publication fails", () => {
    function renameCommand(id: string): Record<string, unknown> {
      return {
        schema: AGENT_CONNECTOR_SCHEMAS.command,
        ownerDid: "did:key:test-owner",
        id,
        createdAt: "2026-07-20T00:05:00.000Z",
        sourceId: "codex",
        nativeSessionId: "codex-session",
        type: "rename",
        payload: { title: "Updated title" },
      };
    }

    async function startedHost(
      directory: string,
      configure: (target: FakeTarget, driver: FakeDriver) => void = () => {},
    ) {
      const driver = new FakeDriver("codex");
      const target = new FakeTarget();
      configure(target, driver);
      const errors: string[] = [];
      const waiting: Array<[string, () => void]> = [];
      const host = new AgentsHost({
        sources: [sourceConfig("codex")],
        target,
        targetDescription: TARGET_DESCRIPTION,
        ledger: await openLedger(directory),
        createDriver: () => driver,
        clock: clock(),
        logger: {
          error: (...values) => {
            const line = values.join(" ");
            errors.push(line);
            for (const [expected, resolve] of waiting) {
              if (expected === line) resolve();
            }
          },
          info: () => {},
        },
      });
      await host.start();
      /** Resolves once the host has logged `line`. */
      const logged = (line: string): Promise<void> =>
        errors.includes(line)
          ? Promise.resolve()
          : new Promise((resolve) => waiting.push([line, resolve]));
      return { driver, target, host, errors, logged };
    }

    it("logs each failed publication and still reports what caused it", async () => {
      const directory = await Deno.makeTempDir();
      try {
        const { target, host, errors } = await startedHost(directory);
        target.failHealthAfter = 0;
        target.sendCommands([renameCommand("command-1")]);
        await target.terminalReceipt.promise;

        await expect(host.synchronize("manual")).rejects.toThrow(
          "health publication rejected",
        );
        expect(host.health().status).toBe("failed");
        const stopFailure = await host.stop("test-complete").then(
          () => undefined,
          (error: unknown) => error,
        );

        expect(stopFailure).toBeInstanceOf(AggregateError);
        if (!(stopFailure instanceof AggregateError)) throw stopFailure;
        expect(stopFailure.errors.map(describeFailure)).toEqual([
          "health publication rejected",
          "health publication rejected",
        ]);
        for (
          const occasion of [
            "refresh",
            "receipt",
            "sync failure",
            "stopping",
            "stopped",
          ]
        ) {
          expect(errors).toContain(
            `${occasion} health publication failed: health publication rejected`,
          );
        }
      } finally {
        await Deno.remove(directory, { recursive: true });
      }
    });

    it("degrades a ready host when a session refresh fails", async () => {
      const directory = await Deno.makeTempDir();
      try {
        const { target, host, logged } = await startedHost(directory);
        expect(host.health().status).toBe("ready");
        target.failRefresh = true;
        target.failHealthAfter = 0;
        target.sendCommands([renameCommand("command-1")]);
        await logged(
          "refresh health publication failed: health publication rejected",
        );

        expect(host.health().status).toBe("degraded");
        expect(host.health().sources[0].status).toBe("degraded");
        await host.stop("test-complete", { publishHealth: false });
      } finally {
        await Deno.remove(directory, { recursive: true });
      }
    });

    it("logs a failed publication after a receipt or command failure", async () => {
      const directory = await Deno.makeTempDir();
      try {
        const { target, host, errors } = await startedHost(
          directory,
          (target) => {
            target.terminalReceiptFailures = 1;
            target.receipts.push({
              schema: AGENT_CONNECTOR_SCHEMAS.commandReceipt,
              ownerDid: "did:key:test-owner",
              commandId: "reused",
              sourceId: "codex",
              nativeSessionId: "another-session",
              status: "succeeded",
              completedAt: "2026-07-20T00:04:00.000Z",
            });
          },
        );
        target.failHealthAfter = 0;
        target.sendCommands([renameCommand("reused")]);
        target.sendCommands([renameCommand("unpublished")]);
        await target.failedTerminalAttempt.promise;
        await target.commandFailureHealth.promise;
        await expect(
          host.stop("test-complete", { publishHealth: false }),
        ).rejects.toThrow("command worker operations failed");

        expect(errors).toContain(
          "receipt failure health publication failed: health publication rejected",
        );
        expect(errors).toContain(
          "command failure health publication failed: health publication rejected",
        );
      } finally {
        await Deno.remove(directory, { recursive: true });
      }
    });

    it("logs a failed publication after a cancelled collection", async () => {
      const directory = await Deno.makeTempDir();
      try {
        const { driver, target, host, errors } = await startedHost(directory);
        const entered = Promise.withResolvers<void>();
        const release = Promise.withResolvers<void>();
        driver.listGate = { entered, release };
        target.failHealthAfter = target.healthValues.length + 1;
        const controller = new AbortController();
        const sync = host.synchronize("manual", controller.signal);
        await entered.promise;
        controller.abort(new Error("collection cancelled"));
        await expect(sync).rejects.toThrow("collection cancelled");
        release.resolve();
        await expect(host.stop("test-complete")).rejects.toThrow(
          "health publication rejected",
        );

        expect(errors).toContain(
          "cancellation health publication failed: health publication rejected",
        );
      } finally {
        await Deno.remove(directory, { recursive: true });
      }
    });

    it("reports a source whose startup, cleanup, and health all failed", async () => {
      const directory = await Deno.makeTempDir();
      try {
        const driver = new FakeDriver("codex");
        driver.failStart = true;
        driver.stopFailures = 1;
        const target = new FakeTarget();
        target.failHealthAfter = 1;
        const host = new AgentsHost({
          sources: [sourceConfig("codex")],
          target,
          targetDescription: TARGET_DESCRIPTION,
          ledger: await openLedger(directory),
          createDriver: () => driver,
          clock: clock(),
        });

        const failure = await host.start({ acceptCommands: false }).then(
          () => undefined,
          (error: unknown) => error,
        );
        expect(failure).toBeInstanceOf(AggregateError);
        if (!(failure instanceof AggregateError)) throw failure;
        expect(failure.message).toBe(
          "one or more sources did not complete startup safely",
        );
        const [source, health] = failure.errors;
        expect(failure.errors.length).toBe(2);
        expect(source).toBeInstanceOf(AggregateError);
        expect(source.message).toBe("source startup and cleanup failed: codex");
        expect(source.errors.map(describeFailure)).toEqual([
          "startup rejected",
          "stop rejected synchronously",
          "health publication rejected",
        ]);
        expect(describeFailure(health)).toBe("health publication rejected");
        await host.stop("test-complete", { publishHealth: false });
      } finally {
        await Deno.remove(directory, { recursive: true });
      }
    });
  });

  describe("instance members, when stopping", () => {
    it("stops a driver interrupted while starting once", async () => {
      const directory = await Deno.makeTempDir();
      try {
        const driver = new FakeDriver("codex");
        const entered = Promise.withResolvers<void>();
        const release = Promise.withResolvers<void>();
        driver.startGate = { entered, release };
        driver.failStart = true;
        let stops = 0;
        const stop = driver.stop.bind(driver);
        driver.stop = () => {
          stops++;
          return stop();
        };
        const host = new AgentsHost({
          sources: [sourceConfig("codex")],
          target: new FakeTarget(),
          targetDescription: TARGET_DESCRIPTION,
          ledger: await openLedger(directory),
          createDriver: () => driver,
          clock: clock(),
        });
        const starting = host.start({ acceptCommands: false });
        await entered.promise;
        const stopping = host.stop("interrupted", {
          interruptInFlight: true,
          publishHealth: false,
        });
        release.resolve();

        await expect(starting).rejects.toThrow(
          "no configured agent source started successfully",
        );
        await stopping;
        expect(stops).toBe(1);
        expect(host.health().sources[0].status).toBe("stopped");
      } finally {
        await Deno.remove(directory, { recursive: true });
      }
    });

    it("cancels a subscription that resolves after stopping began", async () => {
      const directory = await Deno.makeTempDir();
      try {
        const subscriptionEntered = Promise.withResolvers<void>();
        const subscriptionRelease = Promise.withResolvers<void>();
        const target = new FakeTarget();
        target.subscriptionGate = {
          entered: subscriptionEntered,
          release: subscriptionRelease,
        };
        const controller = new AbortController();
        const host = new AgentsHost({
          sources: [sourceConfig("codex")],
          target,
          targetDescription: TARGET_DESCRIPTION,
          ledger: await openLedger(directory),
          createDriver: () => new FakeDriver("codex"),
          clock: clock(),
        });
        const starting = host.start({ signal: controller.signal });
        await subscriptionEntered.promise;
        controller.abort(new Error("cancel pending subscription"));
        await expect(starting).rejects.toThrow("cancel pending subscription");

        const stopping = host.stop("startup-cancelled", {
          publishHealth: false,
        });
        subscriptionRelease.resolve();
        await stopping;
        expect(target.subscriptionCancelled).toBe(true);
        expect(target.commandCallback).toBe(undefined);
      } finally {
        await Deno.remove(directory, { recursive: true });
      }
    });

    it("reports receipts it could recover neither at startup nor at shutdown", async () => {
      const directory = await Deno.makeTempDir();
      try {
        const ledger = await openLedger(directory);
        await ledger.put({
          schema: AGENT_CONNECTOR_SCHEMAS.commandReceipt,
          ownerDid: "did:key:test-owner",
          commandId: "left-over",
          sourceId: "codex",
          nativeSessionId: "codex-session",
          status: "succeeded",
          completedAt: "2026-07-20T00:04:00.000Z",
        });
        const target = new FakeTarget();
        target.terminalReceiptFailures = 2;
        const host = new AgentsHost({
          sources: [sourceConfig("codex")],
          target,
          targetDescription: TARGET_DESCRIPTION,
          ledger,
          createDriver: () => new FakeDriver("codex"),
          clock: clock(),
        });

        await expect(host.start({ acceptCommands: false })).rejects.toThrow(
          "could not publish recovered command receipts",
        );
        const stopFailure = await host.stop("test-complete").then(
          () => undefined,
          (error: unknown) => error,
        );

        expect(stopFailure).toBeInstanceOf(AggregateError);
        if (!(stopFailure instanceof AggregateError)) throw stopFailure;
        expect(stopFailure.errors.map(describeFailure)).toEqual([
          "could not publish recovered command receipts",
          "could not publish recovered command receipts",
        ]);
        expect(
          host.health().activity.map((event) => event.type),
        ).toContain("receipt-flush-failed");
        expect(
          host.health().activity.map((event) => event.type),
        ).not.toContain("receipt-flush-completed");
        expect(target.receipts).toEqual([]);
        expect(await ledger.recoverUnpublishedReceipts()).toHaveLength(1);
      } finally {
        await Deno.remove(directory, { recursive: true });
      }
    });

    it("logs a command batch it could not admit", async () => {
      const directory = await Deno.makeTempDir();
      try {
        const ledger = await openLedger(directory);
        const errors: string[] = [];
        const logged = Promise.withResolvers<void>();
        const target = new FakeTarget();
        const host = new AgentsHost({
          sources: [sourceConfig("codex")],
          target,
          targetDescription: TARGET_DESCRIPTION,
          ledger,
          createDriver: () => new FakeDriver("codex"),
          clock: clock(),
          logger: {
            error: (...values) => {
              errors.push(values.join(" "));
              logged.resolve();
            },
            info: () => {},
          },
        });
        await host.start();
        ledger.get = () => {
          throw new Error("ledger unavailable");
        };
        target.sendCommands([renameCommandForAdmission()]);
        await logged.promise;

        expect(errors).toEqual([
          "command admission failed: ledger unavailable",
        ]);
        expect(target.receipts).toEqual([]);
        await host.stop("test-complete");
      } finally {
        await Deno.remove(directory, { recursive: true });
      }
    });
  });
});

function renameCommandForAdmission(): Record<string, unknown> {
  return {
    schema: AGENT_CONNECTOR_SCHEMAS.command,
    ownerDid: "did:key:test-owner",
    id: "admission",
    createdAt: "2026-07-20T00:05:00.000Z",
    sourceId: "codex",
    nativeSessionId: "codex-session",
    type: "rename",
    payload: { title: "Updated title" },
  };
}
