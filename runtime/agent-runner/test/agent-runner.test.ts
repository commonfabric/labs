/**
 * The agent runner over two in-process toolsheds, each one memory server.
 *
 * The "cloud" toolshed serves the requester's home space and, in most cases,
 * the requesting space; the "local" toolshed is the one the runner sits
 * beside. A pattern-side runtime stages requests through the real `agent`
 * builtin, and each runner under test connects to both toolsheds with
 * runtimes of its own, the way a runner process does. No model runs: a case
 * either scripts the executor outright, or runs the real harness executor
 * over a scripted prompt loop.
 */

import { expect } from "@std/expect";
import { join } from "@std/path";

import { CFC_ATOM_TYPE } from "@commonfabric/api/cfc";
import {
  type CfcConfClause,
  CfcReadCeilingError,
} from "@commonfabric/runner/cfc";
import type { CfHarnessEngine } from "@commonfabric/cf-harness/engine";
import type { HarnessPromptLoopResult } from "@commonfabric/cf-harness/prompt-loop";
import { getBuiltinTool } from "@commonfabric/cf-harness/tools";
import { createToolOutputId } from "@commonfabric/cf-harness/contracts/tool-result";
import { hashStringOf } from "@commonfabric/data-model";
import {
  createHarnessHandleTable,
  mintAddressHandle,
} from "@commonfabric/cf-harness/handle-table";
import {
  createSession,
  Identity,
  type PrincipalDID,
} from "@commonfabric/identity";
import { waitForCellValue } from "@commonfabric/integration/wait-for-cell-value";
import { PiecesController } from "@commonfabric/piece/ops";
import { type Cell, Runtime } from "@commonfabric/runner";
import {
  agentQueueIndexCell,
  type AgentRunRecord,
  AgentRunRecordSchema,
} from "@commonfabric/runner/agent-run";
import { addressKey, renderCellReference } from "@commonfabric/runner/shared";
import {
  EmulatedStorageManager,
  newLoopbackServer,
} from "@commonfabric/runner/storage/cache.deno";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

import { seedHomeAgentQueue } from "../../runner/test/support/agent-queue.ts";
import { createTrustedBuilder } from "../../runner/test/support/trusted-builder.ts";
import { createHarnessAgentRunExecutor } from "../src/agent-run-harness.ts";
import {
  type AgentRunExecution,
  AgentRunner,
  type AgentRunnerOptions,
  type ClaimedAgentRun,
} from "../src/agent-runner.ts";
import { createTransactionCommitReceipt } from "../../runner/src/storage/commit-receipt.ts";
import type { IStorageNotification } from "../../runner/src/storage/interface.ts";

const CLOUD = "https://cloud.example";
const LOCAL = "https://local.example";
const LEASE_MS = 60_000;

const RESULT_SCHEMA = {
  type: "object",
  properties: { answer: { type: "string" } },
  required: ["answer"],
} as const;

type Server = ReturnType<typeof newLoopbackServer>;

/** A promise and its resolver, for a run a case holds open. */
const defer = <T>() => {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((r) => resolve = r);
  return { promise, resolve };
};

describe("agent runner", () => {
  let signer: Identity;
  let home: PrincipalDID;
  let servers: Record<string, Server>;
  let runtimes: Runtime[];
  let managers: EmulatedStorageManager[];
  let runners: AgentRunner[];
  let clock: Date;
  let patternSide: Runtime;
  let requests: number;

  /** A runtime of its own on the toolshed at `host`, as the requester. */
  const connect = (
    host: string,
    options: {
      agentBuiltin?: boolean;
      readCeiling?: readonly CfcConfClause[];
    } = {},
  ) => {
    const storageManager = EmulatedStorageManager.connectTo(servers[host], {
      as: signer,
    });
    const runtime = new Runtime({
      apiUrl: new URL(host),
      storageManager,
      ...(options.agentBuiltin ? { experimental: { agentBuiltin: true } } : {}),
      ...(options.readCeiling !== undefined
        ? {
          cfcReadMaxConfidentiality: options.readCeiling,
          cfcEnforcementMode: "enforce-strict" as const,
        }
        : {}),
    });
    managers.push(storageManager);
    runtimes.push(runtime);
    return runtime;
  };

  beforeEach(async () => {
    signer = await Identity.fromPassphrase(
      `agent runner ${crypto.randomUUID()}`,
    );
    home = signer.did();
    servers = {
      [CLOUD]: newLoopbackServer({ subscriptionRefreshDelayMs: 0 }),
      [LOCAL]: newLoopbackServer({ subscriptionRefreshDelayMs: 0 }),
    };
    runtimes = [];
    managers = [];
    runners = [];
    requests = 0;
    clock = new Date("2026-09-18T12:00:00.000Z");
    patternSide = connect(CLOUD, { agentBuiltin: true });
    const tx = patternSide.edit();
    seedHomeAgentQueue(patternSide, home, tx);
    await tx.commit().settled;
    await patternSide.idle();
  });

  afterEach(async () => {
    for (const runner of runners) await runner.stop();
    for (const runtime of runtimes) {
      await runtime.idle();
      await runtime.dispose();
    }
    for (const manager of managers) await manager.close();
    for (const server of Object.values(servers)) await server.close();
  });

  /**
   * Stages one request through the `agent` builtin on `runtime`, in the
   * requester's own space on that runtime's toolshed, and returns the
   * builtin's result cell once its record exists.
   */
  const submit = async (
    params: Record<string, unknown> = {},
    runtime: Runtime = patternSide,
    inputIfc?: { confidentiality: CfcConfClause[] },
  ) => {
    const id = `request-${++requests}`;
    const { commonfabric } = createTrustedBuilder(runtime);
    const { pattern, agent, Cell: BuilderCell } = commonfabric;
    const testPattern = pattern<Record<string, never>>(() => {
      const finished = BuilderCell.of(["Dune", "Solaris"], {
        type: "array",
        items: { type: "string" },
        ...(inputIfc !== undefined ? { ifc: inputIfc } : {}),
      });
      return agent({
        task: `recommend a book (${id})`,
        inputs: { finished },
        resultSchema: RESULT_SCHEMA,
        ...params,
        // deno-lint-ignore no-explicit-any
      } as any);
    });
    const tx = runtime.edit();
    const resultCell = runtime.getCell(home, id, testPattern.resultSchema, tx);
    const result = runtime.run(tx, testPattern, {}, resultCell);
    runtime.prepareTxForCommit(tx);
    await tx.commit().settled;
    await waitForCellValue<{ state?: string }>(
      runtime,
      result.key("run"),
      (value) => value?.state !== undefined,
    );
    return result as Cell<{
      pending?: boolean;
      error?: string;
      result?: { answer?: string };
      run?: AgentRunRecord;
    }>;
  };

  /** The record behind a builtin result cell, read on `runtime`. */
  const recordOf = (
    result: Cell<{ run?: AgentRunRecord }>,
    runtime: Runtime = patternSide,
  ) =>
    runtime.getCellFromLink(
      result.key("run").resolveAsCell().getAsNormalizedFullLink(),
      AgentRunRecordSchema,
    ) as unknown as Cell<AgentRunRecord>;

  /** Resolves once `result`'s record reads `state` on the pattern side. */
  const waitForState = (
    result: Cell<{ run?: AgentRunRecord }>,
    state: AgentRunRecord["state"],
  ) =>
    waitForCellValue<AgentRunRecord>(
      patternSide,
      recordOf(result),
      (value) => value?.state === state,
    );

  /** Starts a runner with runtimes of its own on both toolsheds. */
  const startRunner = async (
    execute: AgentRunnerOptions["execute"],
    options: Partial<AgentRunnerOptions> = {},
  ) => {
    const own: Record<string, Runtime> = {
      [CLOUD]: connect(CLOUD),
      [LOCAL]: connect(LOCAL),
    };
    const runner = new AgentRunner({
      homeSpace: home,
      homeHost: CLOUD,
      runnerHost: LOCAL,
      runnerId: `${home}#${crypto.randomUUID()}`,
      tools: ["loom_search"],
      maxConcurrent: 1,
      leaseMs: LEASE_MS,
      runtimeForHost: (host) => Promise.resolve(own[host]),
      // The queue under test is seeded data with no owner-protected writer,
      // so the registration is written straight into it.
      registerRunner: async (entry, expectedRegistrationId) => {
        await own[CLOUD].editWithRetry((tx) => {
          const registered = agentQueueIndexCell(own[CLOUD], home, tx)
            .key("agentRunner");
          if (
            entry === undefined && expectedRegistrationId !== undefined &&
            registered.get()?.registrationId !== expectedRegistrationId
          ) return;
          registered.set(entry);
        });
      },
      execute,
      now: () => clock,
      report: (m) => Deno.env.get("AGENT_TEST_DEBUG") && console.log(m),
      ...options,
    });
    runners.push(runner);
    await runner.start();
    return runner;
  };

  /** An executor that completes every run with a result document it writes. */
  const completing =
    (runtimeFor: () => Runtime) =>
    async (run: ClaimedAgentRun): Promise<AgentRunExecution> => {
      const runtime = runtimeFor();
      const answer = runtime.getCell<{ answer: string }>(
        run.link.space,
        `answer-${run.record.requestHash}`,
      );
      await runtime.editWithRetry((tx) => {
        answer.withTx(tx).set({ answer: "Hyperion" });
      });
      return {
        outcome: "completed",
        result: answer.getAsNormalizedFullLink(),
        report: {
          usage: { inputTokens: 10, outputTokens: 4, totalTokens: 14 },
          usageCoverage: "including-descendants",
          modelTurns: 2,
          toolCalls: 1,
          runRef: "/runs/1",
        },
      };
    };

  it("moves a record from `queued` through `claimed` and `running` to `completed`", async () => {
    const result = await submit();
    // The runner writes the record through `runtime`, which reports each write
    // as a commit holding the record as it stood before and after, so every
    // state the record passes through is reported, back-to-back writes
    // included.
    const runtime = connect(CLOUD);
    const { id } = recordOf(result, runtime).getAsNormalizedFullLink();
    const states: string[] = [];
    const commits: IStorageNotification = {
      next(notification) {
        if (notification.type !== "commit") return { done: false };
        const change = [...notification.changes].find((change) =>
          change.address.id === id
        );
        for (const side of change ? [change.before, change.after] : []) {
          const state = (side as { value?: { state?: string } } | undefined)
            ?.value?.state;
          if (state !== undefined && states.at(-1) !== state) {
            states.push(state);
          }
        }
        return { done: false };
      },
    };
    runtime.storageManager.subscribe(commits);
    await startRunner(completing(() => runtime), {
      runtimeForHost: () => Promise.resolve(runtime),
    });

    const record = await waitForState(result, "completed");
    runtime.storageManager.unsubscribe?.(commits);

    expect(states).toEqual(["queued", "claimed", "running", "completed"]);
    expect(record.outcome).toBe("completed");
    expect(record.attempts).toBe(1);
    expect(record.claim).toBeUndefined();
    expect(record.usage).toEqual({
      inputTokens: 10,
      outputTokens: 4,
      totalTokens: 14,
    });
    expect(record.usageCoverage).toBe("including-descendants");
    expect(record.modelTurns).toBe(2);
    expect(record.toolCalls).toBe(1);
    expect(record.runRef).toBe("/runs/1");
    const settled = await waitForCellValue<{ pending?: boolean }>(
      patternSide,
      result,
      (value) => value?.pending === false,
    );
    expect(settled.pending).toBe(false);
    expect(result.key("result").get()).toEqual({ answer: "Hyperion" });
  });

  for (const complete of [true, false, undefined]) {
    it(`retains observed model attribution with completeness ${complete} across a new runtime`, async () => {
      const result = await submit();
      const runtime = connect(CLOUD);
      const attribution = complete === undefined ? {} : {
        actualModels: ["provider-served-model"],
        modelAttributionComplete: complete,
        modelResponses: [
          { modelTurn: 1, model: "provider-served-model" },
          { modelTurn: 2, model: complete ? "provider-served-model" : null },
        ],
      };
      await startRunner(async (run) => {
        const execution = await completing(() => runtime)(run);
        return {
          ...execution,
          report: { ...execution.report, ...attribution },
        };
      }, { runtimeForHost: () => Promise.resolve(runtime) });
      await waitForState(result, "completed");

      const fresh = connect(CLOUD);
      const record = await waitForCellValue<AgentRunRecord>(
        fresh,
        recordOf(result, fresh),
        (value) => value?.state === "completed",
      );
      expect(record.actualModels).toEqual(attribution.actualModels);
      expect(record.modelResponses).toEqual(attribution.modelResponses);
      expect(record.modelAttributionComplete).toBe(complete);
      expect(record.modelTurns).toBe(2);
    });
  }

  it("ends a record `failed` with the executor's error code", async () => {
    const result = await submit();
    await startRunner(() =>
      Promise.resolve({ outcome: "failed", errorCode: "LIMIT_REACHED" })
    );

    const record = await waitForState(result, "failed");

    expect(record.errorCode).toBe("LIMIT_REACHED");
    expect(record.outcome).toBe("failed");
  });

  it("ends a record `failed` as `PROVIDER_FAILURE` when the executor throws", async () => {
    const result = await submit();
    await startRunner(() => Promise.reject(new Error("the model is down")));

    const record = await waitForState(result, "failed");

    expect(record.errorCode).toBe("PROVIDER_FAILURE");
  });

  it("ends a record `refused`, distinct from `failed`, on a writer refusal", async () => {
    const result = await submit();
    await startRunner(() => Promise.resolve({ outcome: "refused" }));

    const record = await waitForState(result, "refused");

    expect(record.outcome).toBe("refused");
    expect(record.errorCode).toBe("REFUSED");
  });

  it("creates no second record, and runs nothing twice, on a memo hit", async () => {
    let runs = 0;
    const runtime = connect(CLOUD);
    const complete = completing(() => runtime);
    const runner = await startRunner((run) => {
      runs += 1;
      return complete(run);
    });
    const first = await submit({ task: "the same request" });
    await waitForState(first, "completed");

    // The same request in the same instance: the node re-runs and finds its
    // record.
    const tx = patternSide.edit();
    first.withTx(tx).key("pending").get();
    await tx.commit().settled;
    await patternSide.idle();
    await runner.idle();

    const entries = agentQueueIndexCell(patternSide, home).key("entries")
      .get() ?? [];
    expect(entries.length).toBe(1);
    expect(runs).toBe(1);
  });

  it("claims once when two runners race for one record", async () => {
    const held = defer<AgentRunExecution>();
    const claims: string[] = [];
    const started = defer<void>();
    const execute = (name: string) => (_run: ClaimedAgentRun) => {
      claims.push(name);
      started.resolve();
      return held.promise;
    };
    // Both runners follow the queue before the request exists, so both see
    // the new entry and race for it.
    const [a, b] = await Promise.all([
      startRunner(execute("a")),
      startRunner(execute("b")),
    ]);

    const result = await submit();
    try {
      await started.promise;
      await waitForState(result, "running");
      await patternSide.idle();

      expect(claims.length).toBe(1);
      expect(a.activeRuns + b.activeRuns).toBe(1);
      expect(recordOf(result).get()?.attempts).toBe(1);
    } finally {
      held.resolve({ outcome: "failed", errorCode: "PROVIDER_FAILURE" });
    }
    await waitForState(result, "failed");
  });

  it("holds a second record `queued` under the concurrency cap, then claims it", async () => {
    const held = defer<AgentRunExecution>();
    let runs = 0;
    await startRunner(() => {
      runs += 1;
      return runs === 1
        ? held.promise
        : Promise.resolve({ outcome: "refused" as const });
    });
    const first = await submit();
    await waitForState(first, "running");
    const second = await submit();
    await patternSide.idle();

    expect(recordOf(second).get()?.state).toBe("queued");

    held.resolve({ outcome: "refused" });
    await waitForState(second, "refused");
    expect(runs).toBe(2);
  });

  it("leaves queued requests unclaimed when stopping an active run", async () => {
    const started = defer<void>();
    const stopped = defer<void>();
    const release = defer<AgentRunExecution>();
    const runnerSide = connect(CLOUD);
    let runs = 0;
    const runner = await startRunner((run) => {
      runs += 1;
      if (runs > 1) return Promise.resolve({ outcome: "refused" });
      started.resolve();
      run.signal.addEventListener("abort", () => stopped.resolve(), {
        once: true,
      });
      return release.promise;
    }, { runtimeForHost: () => Promise.resolve(runnerSide) });
    const first = await submit();
    await started.promise;
    const second = await submit();
    await waitForCellValue<unknown[]>(
      runnerSide,
      agentQueueIndexCell(runnerSide, home).key("entries"),
      (entries) => entries?.length === 2,
    );

    const stopping = runner.stop();
    await stopped.promise;
    release.resolve({ outcome: "cancelled" });
    await stopping;
    await waitForState(first, "cancelled");
    await patternSide.idle();

    expect(runs).toBe(1);
    expect(recordOf(second).get()?.state).toBe("queued");
  });

  for (const left of ["claimed", "running"] as const) {
    it(`re-queues a killed runner's record left \`${left}\` once, then fails it`, async () => {
      const result = await submit();
      // A runner that died after its claim committed: the record holds a
      // claim whose lease is behind the clock and no process holds it.
      const kill = async (attempts: number) => {
        await patternSide.editWithRetry((tx) => {
          const record = recordOf(result).withTx(tx);
          record.key("state").set(left);
          record.key("attempts").set(attempts);
          record.key("outcome").set(undefined);
          record.key("errorCode").set(undefined);
          record.key("finishedAt").set(undefined);
          record.key("claim").set({
            runner: "did:key:dead#1",
            leaseUntil: "2026-09-18T11:00:00.000Z",
          });
        });
      };
      await kill(1);
      const claimed: number[] = [];
      const started = defer<void>();
      await startRunner((run) => {
        claimed.push(run.record.attempts ?? 0);
        started.resolve();
        return new Promise<AgentRunExecution>((resolve) => {
          run.signal.addEventListener(
            "abort",
            () => resolve({ outcome: "cancelled" }),
          );
        });
      });

      // Re-queued once, and claimed again as the second attempt.
      await waitForCellValue<AgentRunRecord>(
        patternSide,
        recordOf(result),
        (value) => value?.state === "running" && value.attempts === 2,
      );
      // The committed state can arrive before the runner starts its executor.
      await started.promise;
      expect(claimed).toEqual([2]);

      // The second runner dies too. Stopping it is as close as a test gets,
      // so what its stop wrote is put back to what a dead process leaves. A
      // new runner then finds the lease passed and `attempts` at two, and
      // fails the record instead of queueing it again.
      await runners.pop()!.stop();
      await kill(2);
      let ran = false;
      await startRunner(() => {
        ran = true;
        return Promise.resolve({ outcome: "refused" });
      });

      const record = await waitForState(result, "failed");
      expect(record.errorCode).toBe("RUNNER_LOST");
      expect(record.claim).toBeUndefined();
      expect(ran).toBe(false);
    });
  }

  for (const state of ["claimed", "running"] as const) {
    for (const expired of [false, true]) {
      it(`${expired ? "cancels" : "preserves"} a cancellation-requested \`${state}\` record with ${expired ? "an expired" : "a live"} remote lease`, async () => {
        const result = await submit();
        await patternSide.editWithRetry((tx) => {
          const record = recordOf(result).withTx(tx);
          record.key("state").set(state);
          record.key("attempts").set(2);
          record.key("cancelRequestedAt").set("2026-09-18T11:59:00.000Z");
          record.key("claim").set({
            runner: "did:key:remote#1",
            leaseUntil: expired
              ? "2026-09-18T11:00:00.000Z"
              : "2026-09-18T13:00:00.000Z",
          });
        });
        const runnerSide = connect(CLOUD);
        let executions = 0;
        const runner = await startRunner(() => {
          executions++;
          return Promise.resolve({ outcome: "refused" });
        }, { runtimeForHost: () => Promise.resolve(runnerSide) });
        await runner.idle();

        const record = recordOf(result, runnerSide).get();
        expect(record?.state).toBe(expired ? "cancelled" : state);
        expect(record?.attempts).toBe(2);
        expect(executions).toBe(0);
        if (expired) {
          expect(record?.errorCode).toBe("CANCELLED");
          expect(record?.outcome).toBe("cancelled");
          expect(record?.claim).toBeUndefined();
          expect(record?.finishedAt).toBe(clock.toISOString());
        } else {
          expect(record?.claim?.runner).toBe("did:key:remote#1");
          expect(record?.finishedAt).toBeUndefined();
        }
      });
    }
  }

  it("leaves a claimed record alone while its lease reaches past now", async () => {
    const result = await submit();
    await patternSide.editWithRetry((tx) => {
      const record = recordOf(result).withTx(tx);
      record.key("state").set("running");
      record.key("attempts").set(1);
      record.key("claim").set({
        runner: "did:key:alive#1",
        leaseUntil: "2026-09-18T12:30:00.000Z",
      });
    });
    const runner = await startRunner(() =>
      Promise.resolve({ outcome: "refused" })
    );
    await runner.idle();

    expect(recordOf(result).get()?.state).toBe("running");
    expect(recordOf(result).get()?.claim?.runner).toBe("did:key:alive#1");
  });

  it("wakes at a foreign lease deadline and recovers the record", async () => {
    const result = await submit();
    await patternSide.editWithRetry((tx) => {
      const record = recordOf(result).withTx(tx);
      record.key("state").set("running");
      record.key("attempts").set(2);
      record.key("claim").set({
        runner: "did:key:alive#1",
        leaseUntil: "2026-09-18T12:30:00.000Z",
      });
    });
    const runnerSide = connect(CLOUD);
    const runnerRecord = recordOf(result, runnerSide);
    await runnerRecord.sync();
    await waitForCellValue<AgentRunRecord>(
      runnerSide,
      runnerRecord,
      (value) =>
        value?.state === "running" &&
        value.claim?.leaseUntil === "2026-09-18T12:30:00.000Z",
    );
    let wake: (() => void) | undefined;
    let deadline: Date | undefined;
    const runner = await startRunner(
      () => Promise.resolve({ outcome: "refused" }),
      {
        scheduleAt: (at, scheduled) => {
          deadline = at;
          wake = scheduled;
          return () => {};
        },
        runtimeForHost: () => Promise.resolve(runnerSide),
      },
    );
    await runner.idle();
    expect(deadline?.toISOString()).toBe("2026-09-18T12:30:00.000Z");

    clock = new Date("2026-09-18T12:30:00.000Z");
    wake!();
    const recovered = await waitForState(result, "failed");
    expect(recovered.errorCode).toBe("RUNNER_LOST");
  });

  it("expires and retries an active run whose executor becomes silent", async () => {
    const firstAborted = defer<void>();
    const wakeScheduled = defer<void>();
    let wake: (() => void) | undefined;
    let executions = 0;
    await startRunner((run) => {
      executions += 1;
      if (executions > 1) {
        return Promise.resolve({ outcome: "refused" });
      }
      run.signal.addEventListener("abort", () => firstAborted.resolve(), {
        once: true,
      });
      return new Promise<AgentRunExecution>(() => {});
    }, {
      scheduleAt: (at, scheduled) => {
        if (at.toISOString() === "2026-09-18T12:01:00.000Z") {
          wake = scheduled;
          wakeScheduled.resolve();
        }
        return () => {};
      },
    });
    const result = await submit();
    await waitForState(result, "running");
    await wakeScheduled.promise;

    clock = new Date("2026-09-18T12:01:00.000Z");
    wake!();

    await firstAborted.promise;
    const ended = await waitForState(result, "refused");
    expect(ended.attempts).toBe(2);
    expect(executions).toBe(2);
  });

  it("keeps an active run when renewal wins a race with expiry recovery", async () => {
    const result = await submit();
    const runnerSide = connect(CLOUD);
    const renewalReady = defer<void>();
    const renewalCommitted = defer<void>();
    const recoveryReady = defer<void>();
    const releaseRenewal = defer<void>();
    const executionStarted = defer<ClaimedAgentRun>();
    const wakeScheduled = defer<void>();
    const held = defer<AgentRunExecution>();
    const original = runnerSide.editWithRetry.bind(runnerSide);
    let delayedRenewal = false;
    let delayedRecovery = false;
    runnerSide.editWithRetry = ((fn, ...rest) =>
      original((tx) => {
        const value = fn(tx);
        if (
          !delayedRenewal && value === true &&
          clock.toISOString() === "2026-09-18T12:00:30.000Z"
        ) {
          delayedRenewal = true;
          const commit = tx.commit.bind(tx);
          tx.commit = (...args) =>
            createTransactionCommitReceipt((async () => {
              renewalReady.resolve();
              await releaseRenewal.promise;
              const result = await commit(...args).settled;
              renewalCommitted.resolve();
              return result;
            })());
        } else if (!delayedRecovery && value === "re-queued") {
          delayedRecovery = true;
          const commit = tx.commit.bind(tx);
          tx.commit = (...args) =>
            createTransactionCommitReceipt((async () => {
              recoveryReady.resolve();
              await renewalCommitted.promise;
              return await commit(...args).settled;
            })());
        }
        return value;
      }, ...rest)) as typeof runnerSide.editWithRetry;
    let wake: (() => void) | undefined;
    const runner = await startRunner((run) => {
      executionStarted.resolve(run);
      // The run ends when it is aborted, so that stopping the runner in
      // teardown returns even when the case fails before it resolves `held`.
      run.signal.addEventListener(
        "abort",
        () => held.resolve({ outcome: "cancelled" }),
        { once: true },
      );
      return held.promise;
    }, {
      runtimeForHost: () => Promise.resolve(runnerSide),
      // The scan that claims the record schedules the lease's expiry wake
      // only after the claim's registration completes, and the run starts
      // without waiting for either. Holding the registration until the
      // renewal is in flight makes the wake always come after the run has
      // started. This case does not test registration, so nothing is written.
      registerRunner: async (entry) => {
        if (entry?.lastClaimAt !== undefined) await renewalReady.promise;
      },
      scheduleAt: (at, scheduled) => {
        if (at.toISOString() === "2026-09-18T12:01:00.000Z") {
          wake = scheduled;
          wakeScheduled.resolve();
        }
        return () => {};
      },
    });
    await waitForState(result, "running");
    const active = await executionStarted.promise;

    clock = new Date("2026-09-18T12:00:30.000Z");
    const renewal = active.renewLease();
    await renewalReady.promise;
    await wakeScheduled.promise;
    clock = new Date("2026-09-18T12:01:00.000Z");
    wake!();
    await recoveryReady.promise;
    releaseRenewal.resolve();
    await renewal;
    await waitForCellValue<AgentRunRecord>(
      patternSide,
      recordOf(result),
      (value) => value?.claim?.leaseUntil === "2026-09-18T12:01:30.000Z",
    );

    expect(active.signal.aborted).toBe(false);
    expect(runner.activeRuns).toBe(1);
    held.resolve({ outcome: "refused" });
    await waitForState(result, "refused");
  });

  it("keeps an expiry wake after aborting a cancelled active run", async () => {
    const aborted = defer<void>();
    const scheduled: { at: Date; wake: () => void; cancelled: boolean }[] = [];
    const runner = await startRunner((run) => {
      run.signal.addEventListener("abort", () => aborted.resolve(), {
        once: true,
      });
      return new Promise<AgentRunExecution>(() => {});
    }, {
      scheduleAt: (at, wake) => {
        const entry = { at, wake, cancelled: false };
        scheduled.push(entry);
        return () => entry.cancelled = true;
      },
    });
    const result = await submit();
    await waitForState(result, "running");
    const scheduledBeforeCancel = scheduled.length;
    await patternSide.editWithRetry((tx) => {
      recordOf(result).withTx(tx).key("cancelRequestedAt")
        .set("2026-09-18T12:00:30.000Z");
    });
    await aborted.promise;

    expect(scheduled.length).toBeGreaterThan(scheduledBeforeCancel);
    expect(scheduled.slice(0, -1).some((entry) => entry.cancelled)).toBe(true);
    const expiry = scheduled.at(-1)!;
    expect(expiry.cancelled).toBe(false);
    expect(expiry.at.toISOString()).toBe("2026-09-18T12:01:00.000Z");

    clock = expiry.at;
    expiry.wake();
    // The wake's scan is in flight and the run's execution never settles,
    // so `idle()` resolves only once the scan has dropped the run.
    await runner.idle();
    expect(runner.activeRuns).toBe(0);
    const record = await waitForState(result, "cancelled");
    expect(record.errorCode).toBe("CANCELLED");
  });

  it("stops following a record removed from the queue", async () => {
    const result = await submit();
    await patternSide.editWithRetry((tx) => {
      const record = recordOf(result).withTx(tx);
      record.key("state").set("running");
      record.key("attempts").set(2);
      record.key("claim").set({
        runner: "did:key:removed#1",
        leaseUntil: "2026-09-18T12:30:00.000Z",
      });
    });
    let wake: (() => void) | undefined;
    let executions = 0;
    const runner = await startRunner(
      () => {
        executions++;
        return Promise.resolve({ outcome: "refused" });
      },
      {
        scheduleAt: (_at, scheduled) => {
          wake = scheduled;
          return () => {};
        },
      },
    );
    await runner.idle();
    await patternSide.editWithRetry((tx) => {
      agentQueueIndexCell(patternSide, home, tx).key("entries").set([]);
    });
    await runner.idle();

    clock = new Date("2026-09-18T12:30:00.000Z");
    wake?.();
    await runner.idle();
    expect(recordOf(result).get()?.state).toBe("running");
    expect(executions).toBe(0);
  });

  it("renews the lease when the run reports a durable write", async () => {
    const renewed = defer<void>();
    const wakeScheduled = defer<void>();
    const held = defer<AgentRunExecution>();
    await startRunner(async (run) => {
      clock = new Date("2026-09-18T12:10:00.000Z");
      await run.renewLease();
      renewed.resolve();
      return held.promise;
    }, {
      scheduleAt: (at) => {
        if (at.toISOString() === "2026-09-18T12:11:00.000Z") {
          wakeScheduled.resolve();
        }
        return () => {};
      },
    });
    const result = await submit();
    await renewed.promise;

    const record = await waitForCellValue<AgentRunRecord>(
      patternSide,
      recordOf(result),
      (value) => value?.claim?.leaseUntil === "2026-09-18T12:11:00.000Z",
    );
    await wakeScheduled.promise;
    expect(record.state).toBe("running");

    held.resolve({ outcome: "refused" });
    await waitForState(result, "refused");
  });

  it("aborts a run through its signal on `cancel` and ends it `cancelled`", async () => {
    const started = defer<void>();
    await startRunner((run) => {
      started.resolve();
      return new Promise<AgentRunExecution>((resolve) => {
        run.signal.addEventListener("abort", () =>
          // Even a late success cannot outrun cancellation.
          resolve({ outcome: "completed", result: run.link }));
      });
    });
    const result = await submit();
    await started.promise;
    await waitForState(result, "running");

    await patternSide.editWithRetry((tx) => {
      recordOf(result).withTx(tx).key("cancelRequestedAt")
        .set("2026-09-18T12:01:00.000Z");
    });

    const record = await waitForState(result, "cancelled");
    expect(record.errorCode).toBe("CANCELLED");
    const settled = await waitForCellValue<{ error?: string }>(
      patternSide,
      result,
      (value) => value?.error !== undefined,
    );
    expect(settled.error).toBe("CANCELLED");
  });

  it("ends a queued record `cancelled` without running it", async () => {
    const result = await submit();
    await patternSide.editWithRetry((tx) => {
      recordOf(result).withTx(tx).key("cancelRequestedAt")
        .set("2026-09-18T12:01:00.000Z");
    });
    let ran = false;
    await startRunner(() => {
      ran = true;
      return Promise.resolve({ outcome: "refused" });
    });

    await waitForState(result, "cancelled");
    expect(ran).toBe(false);
  });

  it("writes nothing over a record another runner took while its run was out", async () => {
    const runnerSide = connect(CLOUD);
    const held = defer<AgentRunExecution>();
    const started = defer<ClaimedAgentRun>();
    const reports: string[] = [];
    await startRunner((run) => {
      started.resolve(run);
      return held.promise;
    }, {
      report: (message) => reports.push(message),
      runtimeForHost: () => Promise.resolve(runnerSide),
    });
    const result = await submit();
    await waitForState(result, "running");
    const oldRun = await started.promise;

    // The lease passed and another runner recovered and claimed the record.
    await patternSide.editWithRetry((tx) => {
      const record = recordOf(result).withTx(tx);
      record.key("attempts").set(2);
      record.key("claim").set({
        runner: "did:key:other#1",
        leaseUntil: "2026-09-18T13:00:00.000Z",
      });
    });
    await waitForCellValue<AgentRunRecord>(
      patternSide,
      recordOf(result),
      (value) => value?.claim?.runner === "did:key:other#1",
    );
    held.resolve({ outcome: "refused" });
    await runners[0].idle();

    expect(recordOf(result).get()?.state).toBe("running");
    expect(recordOf(result).get()?.claim?.runner).toBe("did:key:other#1");
    expect(reports.some((line) => line.includes("was no longer held"))).toBe(
      true,
    );
    const beforeLateRenewal = [...reports];
    const editWithRetry = runnerSide.editWithRetry;
    runnerSide.editWithRetry = () => {
      throw new Error("a retired executor must not open a lease transaction");
    };
    try {
      await oldRun.renewLease();
    } finally {
      runnerSide.editWithRetry = editWithRetry;
    }
    await runners[0].idle();
    expect(reports).toEqual(beforeLateRenewal);
    expect(recordOf(result).get()?.claim?.leaseUntil).toBe(
      "2026-09-18T13:00:00.000Z",
    );
  });

  it("reports a terminal write failure and recovers the held run", async () => {
    const result = await submit();
    const runnerSide = connect(CLOUD);
    const original = runnerSide.editWithRetry.bind(runnerSide);
    let failedTerminal = false;
    runnerSide.editWithRetry = (async (fn, ...rest) => {
      if (
        !failedTerminal &&
        recordOf(result, runnerSide).get()?.state === "running"
      ) {
        failedTerminal = true;
        throw new Error("terminal write unavailable");
      }
      return await original(fn, ...rest);
    }) as typeof runnerSide.editWithRetry;
    const reports: string[] = [];
    let executions = 0;
    const runner = await startRunner(() => {
      executions++;
      return Promise.resolve({ outcome: "refused" });
    }, {
      runtimeForHost: () => Promise.resolve(runnerSide),
      report: (message) => reports.push(message),
    });
    await runner.idle();

    expect(recordOf(result, runnerSide).get()?.state).toBe("running");
    expect(reports).toContain(
      "agent runner: terminal write failed: terminal write unavailable",
    );

    clock = new Date("2026-09-18T12:02:00.000Z");
    await patternSide.editWithRetry((tx) => {
      recordOf(result).withTx(tx).key("stateSince").set(clock.toISOString());
    });
    await waitForState(result, "refused");
    expect(executions).toBe(2);
  });

  it("lets a durable cancellation beat a completion already being written", async () => {
    const result = await submit();
    const runnerSide = connect(CLOUD);
    const original = runnerSide.editWithRetry.bind(runnerSide);
    let interceptedCompletion = false;
    runnerSide.editWithRetry = ((fn, ...rest) =>
      original((tx) => {
        const value = fn(tx);
        if (
          !interceptedCompletion &&
          recordOf(result, runnerSide).withTx(tx).key("state").get() ===
            "completed"
        ) {
          interceptedCompletion = true;
          const commit = tx.commit.bind(tx);
          tx.commit = (...args) =>
            createTransactionCommitReceipt((async () => {
              await patternSide.editWithRetry((competing) => {
                recordOf(result).withTx(competing).key("cancelRequestedAt")
                  .set(clock.toISOString());
              });
              return await commit(...args).settled;
            })());
        }
        return value;
      }, ...rest)) as typeof runnerSide.editWithRetry;
    await startRunner(
      (run) => Promise.resolve({ outcome: "completed", result: run.link }),
      { runtimeForHost: () => Promise.resolve(runnerSide) },
    );

    const record = await waitForState(result, "cancelled");
    expect(interceptedCompletion).toBe(true);
    expect(record.outcome).toBe("cancelled");
    expect(record.errorCode).toBe("CANCELLED");
    expect(record.result).toBeUndefined();
  });

  for (
    const conflict of [
      "recovered",
      "renewed",
      "cancelled",
      "cancel requested",
      "finished",
    ] as const
  ) {
    it(`rechecks a record ${conflict} by another client before its write commits`, async () => {
      const result = await submit();
      const recovering = conflict === "recovered" || conflict === "renewed";
      await patternSide.editWithRetry((tx) => {
        const record = recordOf(result).withTx(tx);
        if (recovering) {
          record.key("state").set("running");
          record.key("attempts").set(1);
          record.key("claim").set({
            runner: "did:key:remote#1",
            leaseUntil: "2026-09-18T11:00:00.000Z",
          });
        }
        if (conflict === "cancelled") {
          record.key("cancelRequestedAt").set(clock.toISOString());
        }
      });
      const runnerSide = connect(CLOUD);
      const original = runnerSide.editWithRetry.bind(runnerSide);
      let callbacks = 0;
      const interleaveAt = conflict === "finished" ? 2 : 1;
      runnerSide.editWithRetry = ((fn, ...rest) =>
        original((tx) => {
          const value = fn(tx);
          if (++callbacks === interleaveAt) {
            const commit = tx.commit.bind(tx);
            tx.commit = (...args) =>
              createTransactionCommitReceipt((async () => {
                await patternSide.editWithRetry((competing) => {
                  const record = recordOf(result).withTx(competing);
                  if (conflict === "renewed") {
                    record.key("claim").key("leaseUntil").set(
                      "2026-09-18T13:00:00.000Z",
                    );
                  } else if (conflict === "cancel requested") {
                    record.key("cancelRequestedAt").set(clock.toISOString());
                  } else {
                    record.key("state").set("cancelled");
                    record.key("outcome").set("cancelled");
                    record.key("errorCode").set("CANCELLED");
                    record.key("finishedAt").set(clock.toISOString());
                    record.key("claim").set(undefined);
                  }
                });
                return commit(...args).settled;
              })());
          }
          return value;
        }, ...rest)) as typeof runnerSide.editWithRetry;
      let executed = false;
      const runner = await startRunner(() => {
        executed = true;
        return Promise.resolve({ outcome: "refused" });
      }, { runtimeForHost: () => Promise.resolve(runnerSide) });
      await runner.idle();

      const record = recordOf(result, runnerSide).get();
      expect(callbacks).toBeGreaterThan(interleaveAt);
      expect(executed).toBe(false);
      expect(record?.state).toBe(
        conflict === "renewed" ? "running" : "cancelled",
      );
      if (conflict === "renewed") {
        expect(record?.claim?.leaseUntil).toBe("2026-09-18T13:00:00.000Z");
      }
      if (conflict === "cancel requested") {
        expect(record?.attempts).toBeUndefined();
      }
    });
  }

  it("does not execute a record deleted after its running-state write commits", async () => {
    const result = await submit();
    const runnerSide = connect(CLOUD);
    const original = runnerSide.editWithRetry.bind(runnerSide);
    let writes = 0;
    runnerSide.editWithRetry = (async (fn, ...rest) => {
      const sequence = ++writes;
      const committed = await original(fn, ...rest);
      if (sequence === 2) {
        await patternSide.editWithRetry((tx) => {
          recordOf(result).withTx(tx).setRaw(undefined);
        });
        await waitForCellValue(
          runnerSide,
          recordOf(result, runnerSide),
          (value) => value === undefined,
        );
      }
      return committed;
    }) as typeof runnerSide.editWithRetry;
    const reports: string[] = [];
    let executed = false;
    const runner = await startRunner(() => {
      executed = true;
      return Promise.resolve({ outcome: "refused" });
    }, {
      runtimeForHost: () => Promise.resolve(runnerSide),
      report: (message) => reports.push(message),
    });
    await runner.idle();

    expect(executed).toBe(false);
    expect(reports).toContain(
      "agent runner: a run failed: the claimed record does not read",
    );
    expect(recordOf(result, runnerSide).get()).toBeUndefined();
  });

  it("reports a scan that fails, and goes on following the queue", async () => {
    const reports: string[] = [];
    await patternSide.editWithRetry((tx) => {
      agentQueueIndexCell(patternSide, home, tx).key("entries").push({
        run: patternSide.getCell(home, "a record on a host nobody serves"),
        host: "https://unknown.example",
      });
    });
    const own = connect(CLOUD);
    await startRunner(() => Promise.resolve({ outcome: "refused" }), {
      report: (message) => reports.push(message),
      runtimeForHost: (host) =>
        host === CLOUD
          ? Promise.resolve(own)
          : Promise.reject(new Error(`no toolshed at ${host}`)),
    });
    await runners[0].idle();

    expect(reports.some((message) =>
      message.includes("could not follow") &&
      message.includes("no toolshed at https://unknown.example")
    )).toBe(true);
  });

  it("continues past a bad queue entry and runs a later valid one", async () => {
    await patternSide.editWithRetry((tx) => {
      agentQueueIndexCell(patternSide, home, tx).key("entries").push({
        run: patternSide.getCell(home, "bad record"),
        host: "https://unknown.example",
      });
    });
    const result = await submit();
    const own = connect(CLOUD);
    await startRunner(() => Promise.resolve({ outcome: "refused" }), {
      runtimeForHost: (host) =>
        host === CLOUD
          ? Promise.resolve(own)
          : Promise.reject(new Error(`no toolshed at ${host}`)),
    });

    await waitForState(result, "refused");
  });

  it("retries a failed scan through the scheduler without a queue write", async () => {
    const result = await submit();
    const own = connect(CLOUD);
    const readiness: { state: string; reason: string | null }[] = [];
    let calls = 0;
    let wake: (() => void) | undefined;
    const runner = await startRunner(
      () => Promise.resolve({ outcome: "refused" }),
      {
        readiness: (next) => readiness.push(next),
        runtimeForHost: () => {
          calls++;
          return calls === 2
            ? Promise.reject(new Error("transient queue read"))
            : Promise.resolve(own);
        },
        scheduleAt: (_at, scheduled) => {
          wake = scheduled;
          return () => {};
        },
      },
    );
    await runner.idle();
    expect(recordOf(result).get()?.state).toBe("queued");
    expect(readiness).toContainEqual({
      state: "down",
      reason: "transient queue read",
    });
    wake!();
    await waitForState(result, "refused");
    await runner.idle();
    expect(readiness[readiness.length - 1]).toEqual({
      state: "up",
      reason: null,
    });
  });

  it("reports a non-Error queue failure as readiness down, then recovers", async () => {
    const result = await submit();
    const own = connect(CLOUD);
    const readiness: { state: string; reason: string | null }[] = [];
    let calls = 0;
    let wake: (() => void) | undefined;
    const runner = await startRunner(
      () => Promise.resolve({ outcome: "refused" }),
      {
        readiness: (next) => readiness.push(next),
        runtimeForHost: () =>
          ++calls === 2
            ? Promise.reject("queue read refused")
            : Promise.resolve(own),
        scheduleAt: (_at, scheduled) => {
          wake = scheduled;
          return () => {};
        },
      },
    );
    await runner.idle();
    expect(readiness).toContainEqual({
      state: "down",
      reason: "queue read refused",
    });
    expect(recordOf(result).get()?.state).toBe("queued");
    wake!();
    await waitForState(result, "refused");
    await runner.idle();
    expect(readiness[readiness.length - 1]).toEqual({
      state: "up",
      reason: null,
    });
  });

  it("claims the older of two queued records first under a cap of one", async () => {
    const first = await submit();
    clock = new Date("2026-09-18T12:00:05.000Z");
    const second = await submit();
    const order: string[] = [];
    await startRunner((run) => {
      order.push(run.record.task);
      return Promise.resolve({ outcome: "refused" });
    });

    await waitForState(first, "refused");
    await waitForState(second, "refused");

    expect(order).toEqual([
      recordOf(first).get()!.task,
      recordOf(second).get()!.task,
    ]);
  });

  it("leaves a request naming a tool it does not offer `queued`", async () => {
    const result = await submit({ tools: ["loom_profile"] });
    const runner = await startRunner(() =>
      Promise.resolve({ outcome: "refused" })
    );
    await runner.idle();

    expect(recordOf(result).get()?.state).toBe("queued");
  });

  it("reports unsupported progress once while leaving the request queued", async () => {
    const result = await submit({ progress: true });
    const reports: string[] = [];
    const runner = await startRunner(
      () => Promise.resolve({ outcome: "refused" }),
      {
        report: (message) => reports.push(message),
      },
    );
    await runner.idle();
    expect(recordOf(result).get()?.state).toBe("queued");
    const other = await submit();
    await waitForState(other, "refused");
    await runner.idle();
    expect(recordOf(result).get()?.state).toBe("queued");
    expect(
      reports.filter((message) =>
        message.includes("does not support progress")
      ),
    ).toHaveLength(1);
  });

  it("leaves a research request queued on the default runner surface", async () => {
    const result = await submit({ tools: ["research"] });
    const runner = await startRunner(
      () => Promise.resolve({ outcome: "refused" }),
      { tools: ["describe_handle", "web_fetch"] },
    );
    await runner.idle();

    expect(recordOf(result).get()?.state).toBe("queued");
  });

  it("writes the `agentRunner` entry on start and refreshes it on claim", async () => {
    const runner = await startRunner(() =>
      Promise.resolve({ outcome: "refused" })
    );
    const registered = await waitForCellValue<
      { host: string; tools: string[]; lastClaimAt?: string }
    >(
      patternSide,
      agentQueueIndexCell(patternSide, home).key("agentRunner"),
      (value) => value !== undefined,
    );
    expect(registered).toEqual({
      host: LOCAL,
      tools: ["loom_search"],
      registrationId: expect.any(String),
      registeredAt: "2026-09-18T12:00:00.000Z",
    });

    clock = new Date("2026-09-18T12:05:00.000Z");
    const result = await submit();
    await waitForState(result, "refused");
    await runner.idle();

    const refreshed = await waitForCellValue<{ lastClaimAt?: string }>(
      patternSide,
      agentQueueIndexCell(patternSide, home).key("agentRunner"),
      (value) => value?.lastClaimAt !== undefined,
    );
    expect(refreshed).toEqual({
      host: LOCAL,
      tools: ["loom_search"],
      registrationId: expect.any(String),
      registeredAt: "2026-09-18T12:00:00.000Z",
      lastClaimAt: "2026-09-18T12:05:00.000Z",
    });

    await runner.stop();
    runners.splice(runners.indexOf(runner), 1);
    const cleared = await waitForCellValue(
      patternSide,
      agentQueueIndexCell(patternSide, home).key("agentRunner"),
      (value) => value === undefined,
    );
    expect(cleared).toBeUndefined();
  });

  it("does not let a stopped runner clear its replacement's registration", async () => {
    const first = await startRunner(() =>
      Promise.resolve({ outcome: "refused" })
    );
    const firstRegistration = agentQueueIndexCell(patternSide, home)
      .key("agentRunner").get();
    const second = await startRunner(() =>
      Promise.resolve({ outcome: "refused" })
    );
    const secondRegistration = await waitForCellValue<
      { registrationId?: string }
    >(
      patternSide,
      agentQueueIndexCell(patternSide, home).key("agentRunner"),
      (value) =>
        value?.registrationId !== undefined &&
        value.registrationId !== firstRegistration?.registrationId,
    );

    await first.stop();
    runners.splice(runners.indexOf(first), 1);

    expect(
      agentQueueIndexCell(patternSide, home).key("agentRunner").get()
        ?.registrationId,
    ).toBe(secondRegistration.registrationId);
    await second.stop();
    runners.splice(runners.indexOf(second), 1);
  });

  it("finds a record on another toolshed through its `{run, host}` entry", async () => {
    // The requesting space is served by the local toolshed; the home space,
    // and so the queue, by the cloud one. The entry's `host` is the only
    // thing that says where the record is.
    const localPatternSide = connect(LOCAL, { agentBuiltin: true });
    const localSpace = (await Identity.fromPassphrase("a local space")).did();
    const id = "cross-host-request";
    const record = localPatternSide.getCell(
      localSpace,
      id,
      AgentRunRecordSchema,
    ) as unknown as Cell<AgentRunRecord>;
    const stamp = clock.toISOString();
    await localPatternSide.editWithRetry((tx) => {
      const self = localPatternSide.getCell(localSpace, `${id}-request`);
      record.withTx(tx).set({
        requestHash: id,
        request: self,
        piece: self,
        space: self,
        task: "a request from a locally served space",
        inputs: {},
        resultSchema: RESULT_SCHEMA,
        submittedAt: stamp,
        state: "queued",
        stateSince: stamp,
        // deno-lint-ignore no-explicit-any
      } as any);
    });
    // The cloud toolshed holds no such space: only the entry's host leads to
    // the record.
    expect(
      patternSide.getCellFromLink(record.getAsNormalizedFullLink()).get(),
    ).toBeUndefined();
    await patternSide.editWithRetry((tx) => {
      agentQueueIndexCell(patternSide, home, tx).key("entries").push({
        run: patternSide.getCellFromLink(record.getAsNormalizedFullLink()),
        host: LOCAL,
      });
    });

    const hosts: string[] = [];
    await startRunner((run) => {
      hosts.push(run.host);
      return Promise.resolve({ outcome: "refused" });
    });

    const ended = await waitForCellValue<AgentRunRecord>(
      localPatternSide,
      record,
      (value) => value?.state === "refused",
    );
    expect(hosts).toEqual([LOCAL]);
    expect(ended.attempts).toBe(1);
  });

  it("preserves a subscription failure when registration cleanup also fails", async () => {
    const subscriptionFailure = new Error("queue subscription failed");
    const queue = {
      key: () => queue,
      resolveAsCell: () => queue,
      asSchema: () => queue,
      sync: () => Promise.resolve(),
      sink: () => {
        throw subscriptionFailure;
      },
    };

    for (
      const [cleanupFailure, described] of [
        [new Error("cleanup error"), "cleanup error"],
        ["cleanup string", "cleanup string"],
      ] as const
    ) {
      const registrations: unknown[] = [];
      const reports: string[] = [];
      const runner = new AgentRunner({
        homeSpace: home,
        homeHost: CLOUD,
        runnerHost: LOCAL,
        runnerId: `${home}#cleanup-failure`,
        tools: [],
        maxConcurrent: 1,
        leaseMs: LEASE_MS,
        runtimeForHost: () =>
          Promise.resolve({ getCell: () => queue } as unknown as Runtime),
        registerRunner: (entry) => {
          registrations.push(entry);
          return entry === undefined
            ? Promise.reject(cleanupFailure)
            : Promise.resolve();
        },
        execute: () => Promise.resolve({ outcome: "cancelled" }),
        report: (message) => reports.push(message),
        now: () => clock,
      });

      await expect(runner.start()).rejects.toBe(subscriptionFailure);
      expect(registrations).toHaveLength(2);
      expect(registrations[0]).not.toBeUndefined();
      expect(registrations[1]).toBeUndefined();
      expect(reports).toContain(
        `agent runner: could not clear a failed registration: ${described}`,
      );
    }
  });

  it("follows a queue entry again when its serving host changes", async () => {
    const localSide = connect(LOCAL);
    const id = "moved-host-request";
    const cloudRecord = patternSide.getCell(
      home,
      id,
      AgentRunRecordSchema,
    ) as unknown as Cell<AgentRunRecord>;
    const localRecord = localSide.getCell(
      home,
      id,
      AgentRunRecordSchema,
    ) as unknown as Cell<AgentRunRecord>;
    const seed = async (
      runtime: Runtime,
      record: Cell<AgentRunRecord>,
      tools: AgentRunRecord["tools"],
    ) => {
      await runtime.editWithRetry((tx) => {
        const self = runtime.getCell(home, `${id}-request`, undefined, tx);
        record.withTx(tx).set({
          requestHash: id,
          request: self,
          piece: self,
          space: self,
          task: "a request whose serving host moves",
          inputs: {},
          resultSchema: RESULT_SCHEMA,
          ...(tools === undefined ? {} : { tools }),
          submittedAt: clock.toISOString(),
          state: "queued",
          stateSince: clock.toISOString(),
        });
      });
    };
    await seed(patternSide, cloudRecord, ["loom_profile"]);
    await seed(localSide, localRecord, undefined);
    await patternSide.editWithRetry((tx) => {
      agentQueueIndexCell(patternSide, home, tx).key("entries").set([{
        run: cloudRecord,
        host: CLOUD,
      }]);
    });
    const runner = await startRunner(() =>
      Promise.resolve({ outcome: "refused" })
    );
    await runner.idle();
    expect(cloudRecord.get()?.state).toBe("queued");

    await patternSide.editWithRetry((tx) => {
      agentQueueIndexCell(patternSide, home, tx).key("entries").set([{
        run: cloudRecord,
        host: LOCAL,
      }]);
    });

    const ended = await waitForCellValue<AgentRunRecord>(
      localSide,
      localRecord,
      (value) => value?.state === "refused",
    );
    expect(ended.attempts).toBe(1);
    expect(cloudRecord.get()?.state).toBe("queued");
  });

  it("reads later progress within its ceiling after intermediate reports were hidden", async () => {
    const admitted = { type: CFC_ATOM_TYPE.User, subject: home };
    const hidden = {
      type: CFC_ATOM_TYPE.User,
      subject: (await Identity.generate()).did(),
    };
    const started = defer<ClaimedAgentRun>();
    const finished = defer<AgentRunExecution>();
    await startRunner((run) => {
      started.resolve(run);
      return finished.promise;
    }, { progress: true });
    const result = await submit({ progress: true });
    const run = await started.promise;
    const reader = connect(CLOUD, { readCeiling: [admitted] });
    const visible = reader.getCellFromLink(result.getAsNormalizedFullLink());
    const message = visible.key("progress").key("message");
    const reports: [Cell<unknown>, string, boolean][] = [];
    try {
      for (
        const [sequence, clauses, text, readable] of [
          [1, [admitted], "Started", true],
          [2, [admitted, hidden], "Private intermediate result", false],
          [3, [hidden], "Another private intermediate result", false],
          [4, [admitted], "Finished checking", true],
          [5, [], "Done", true],
        ] as const
      ) {
        // Each report is independently labeled; replacing the current link
        // must not carry a hidden predecessor's label into its successor.
        const milestone = patternSide.getCell(
          home,
          `ceiling-progress-${sequence}`,
          {
            type: "object",
            properties: {
              message: { type: "string" },
              sequence: { type: "integer" },
            },
            ifc: { confidentiality: [...clauses] },
          },
        );
        await patternSide.editWithRetry((tx) => {
          milestone.withTx(tx).set({ message: text, sequence });
        });
        reports.push([milestone, text, readable]);
        expect(await run.publishProgress!(milestone.getAsNormalizedFullLink()))
          .toBe(true);
        await waitForCellValue<{ sequence?: number }>(
          patternSide,
          result.key("progress"),
          (value) => value?.sequence === sequence,
        );
        await visible.sync();
        // The reader is a client of its own, so the record's new pointer
        // reaches it on its own schedule. Wait until its copy points at this
        // report, reading the pointer alone: the report's content is what
        // the ceiling may withhold, and a read of it would throw here.
        const milestoneId = milestone.getAsNormalizedFullLink().id;
        await waitForCellValue<{ progress?: Cell<unknown> }>(
          reader,
          visible.asSchema({
            type: "object",
            properties: { progress: { asCell: ["cell"] } },
          }),
          (record) =>
            record?.progress?.resolveAsCell().getAsNormalizedFullLink().id ===
              milestoneId,
        );
        if (readable) {
          expect(await message.pull()).toBe(text);
          expect(message.get()).toBe(text);
        } else {
          await expect(message.pull()).rejects.toThrow(/read ceiling/);
          expect(() => message.get()).toThrow(/read ceiling/);
        }
      }
    } finally {
      finished.resolve({ outcome: "refused" });
    }
    await waitForState(result, "refused");
    await visible.sync();
    expect(message.get()).toBe("Done");
    for (const [report, text, readable] of reports) {
      expect((await report.pull() as { message: string }).message).toBe(text);
      const original = reader.getCellFromLink(report.getAsNormalizedFullLink())
        .key("message");
      if (readable) {
        expect(await original.pull()).toBe(text);
      } else {
        await expect(original.pull()).rejects.toThrow(/read ceiling/);
      }
    }
  });

  it("rejects a progress callback after the record moves to a later attempt", async () => {
    const started = defer<ClaimedAgentRun>();
    const finished = defer<AgentRunExecution>();
    await startRunner((run) => {
      started.resolve(run);
      return finished.promise;
    }, { progress: true });
    const result = await submit({ progress: true });
    const run = await started.promise;
    const milestone = patternSide.getCell(home, "stale-attempt-progress", {
      type: "string",
    });
    await patternSide.editWithRetry((tx) => {
      milestone.withTx(tx).set("Stale");
      recordOf(result).withTx(tx).key("attempts").set(2);
    });
    try {
      expect(await run.publishProgress!(milestone.getAsNormalizedFullLink()))
        .toBe(false);
      expect(recordOf(result).key("progress").getRaw()).toBeUndefined();
    } finally {
      finished.resolve({ outcome: "refused" });
    }
    await waitForState(result, "refused");
  });

  it("rejects progress after cancellation and after a terminal outcome", async () => {
    const started = defer<ClaimedAgentRun>();
    const finished = defer<AgentRunExecution>();
    await startRunner((run) => {
      started.resolve(run);
      return finished.promise;
    }, { progress: true });
    const result = await submit({ progress: true });
    const run = await started.promise;
    const milestone = patternSide.getCell(home, "late-progress", {
      type: "string",
    });
    await patternSide.editWithRetry((tx) => {
      milestone.withTx(tx).set("Working");
      recordOf(result).withTx(tx).key("cancelRequestedAt").set(
        clock.toISOString(),
      );
    });
    try {
      expect(await run.publishProgress!(milestone.getAsNormalizedFullLink()))
        .toBe(false);
    } finally {
      finished.resolve({ outcome: "refused" });
    }
    await waitForState(result, "cancelled");
    expect(await run.publishProgress!(milestone.getAsNormalizedFullLink()))
      .toBe(false);
    expect(recordOf(result).key("progress").getRaw()).toBeUndefined();
  });

  describe("with the harness executor over a scripted prompt loop", () => {
    let workRoot: string;

    beforeEach(async () => {
      workRoot = await Deno.makeTempDir({ prefix: "agent-runner-test-" });
    });

    afterEach(async () => {
      await Deno.remove(workRoot, { recursive: true });
    });

    /** The loop result a scripted run hands back. */
    const loopResult = (runId: string): HarnessPromptLoopResult => ({
      model: "scripted",
      finalAssistantText: "Done.",
      transcript: [],
      modelTurns: 3,
      totalUsage: { inputTokens: 100, outputTokens: 20, totalTokens: 120 },
      runState: {
        runId,
        status: "completed",
        createdAt: "2026-09-18T12:00:00.000Z",
        updatedAt: "2026-09-18T12:00:01.000Z",
        cfcEnforcementMode: "disabled",
        currentDir: "/workspace",
        policyEvents: [],
        toolOutputs: [],
        artifactRoot: join(workRoot, "artifacts"),
      } as unknown as HarnessPromptLoopResult["runState"],
    });

    /** A runner whose runs go through `runCfHarnessCli` and the writer. */
    const startHarnessRunner = async (
      script: (context: {
        resultPath: string;
        engine: CfHarnessEngine;
        signal?: AbortSignal;
        emit: () => Promise<void>;
        loomCommands?: unknown;
      }) => Promise<HarnessPromptLoopResult>,
      options: {
        report?: (message: string) => void;
        omitHarnessArgs?: boolean;
        failFirstProgressSession?: boolean;

        /** The command endpoint the runner hands its runs, and the tools it offers. */
        commands?: { url: string; actor: string };
        runnerTools?: string[];

        /**
         * The platform the harness runs as and the home it finds, for a run
         * that names no sandbox runtime. Absent, the run names `runsc`, with a
         * binary and a rootfs nothing runs.
         */
        unnamedSandbox?: { platform: typeof Deno.build.os; home: string };
      } = {},
    ) => {
      const sessionRuntime = connect(CLOUD);
      const pieces = new PiecesController(
        await createSession({ identity: signer, spaceDid: home }),
        sessionRuntime,
      );
      let seen: {
        argv?: unknown;
        prompt?: string;
        slotRole?: string;
        model?: string;
        allowedTools?: readonly string[];
        observationCeiling?: unknown;
        workspaces: string[];
      } = { workspaces: [] };
      let sessionRequests = 0;
      const execute = createHarnessAgentRunExecutor({
        identityKeyPath: join(workRoot, "unused.key"),
        requester: home,
        workRoot,
        allowedTools: ["describe_handle"],
        readSpaceAcl: () =>
          Promise.reject(new Error("The fixture identity key does not exist.")),
        report: options.report ??
          ((m) => Deno.env.get("AGENT_TEST_DEBUG") && console.log(m)),
        ...(options.omitHarnessArgs ? {} : { model: "scripted" }),
        ...(options.commands !== undefined
          ? { commands: options.commands }
          : {}),
        harnessDeps: {
          env: {
            CF_HARNESS_MODEL_PROVIDER: "openai-compatible-gateway",
            CF_HARNESS_GATEWAY_AUTH_MODE: "none",
            // Named, so the run does not take the default of the machine the
            // suite runs on, which on macOS and Linux is that machine's native
            // runtime.
            ...(options.unnamedSandbox !== undefined
              ? { HOME: options.unnamedSandbox.home }
              : {
                CF_HARNESS_RUNSC_CFC_POLICY:
                  "/nonexistent/agent-runner-test/policy.json",
                CF_HARNESS_SANDBOX_RUNTIME: "runsc",
                CF_HARNESS_RUNSC_BINARY: "/nonexistent/agent-runner-test/runsc",
                CF_HARNESS_SANDBOX_ROOTFS:
                  "/nonexistent/agent-runner-test/rootfs",
              }),
          },
          ...(options.unnamedSandbox !== undefined
            ? { platform: options.unnamedSandbox.platform, arch: "aarch64" }
            : {}),
          fabricSessionFactory: () => {
            sessionRequests++;
            if (options.failFirstProgressSession && sessionRequests === 2) {
              return Promise.reject(new Error("progress storage unavailable"));
            }
            return Promise.resolve({ pieces });
          },
          createPromptLoop: (options) => ({
            runPrompt: (prompt) => {
              seen = {
                workspaces: [
                  ...seen.workspaces,
                  options.workspaceHostPath!,
                ],
                prompt: prompt.prompt,
                slotRole: prompt.promptSlotBinding?.role,
                model: options.model,
                argv: options.inputCells,
                allowedTools: options.allowedToolIds,
                observationCeiling: options.fabricSession
                  ?.cfcReadMaxConfidentiality,
              };
              return script({
                engine: options.engine!,
                resultPath:
                  options.engine!.getRunState().structuredResult!.path,
                signal: prompt.signal,
                ...(options.loomCommands !== undefined
                  ? { loomCommands: options.loomCommands }
                  : {}),
                emit: async () => {
                  const message = {
                    role: "assistant" as const,
                    content: "Working.",
                  };
                  await prompt.onTranscriptEvent?.({
                    message,
                    transcript: [message],
                  });
                },
              });
            },
            runTranscript: () => Promise.reject(new Error("not a resume")),
          }),
        },
      });
      await startRunner(execute, {
        tools: options.runnerTools ?? ["describe_handle", "web_fetch"],
        progress: true,
      });
      return () => seen;
    };

    it("completes after an interim publication fails and accepts later progress", async () => {
      const reports: string[] = [];
      await startHarnessRunner(async ({ engine, resultPath }) => {
        await engine.invokeBuiltinTool("report_progress", {
          message: "First milestone",
        });
        await engine.invokeBuiltinTool("report_progress", {
          message: "Recovered milestone",
        });
        await Deno.writeTextFile(
          resultPath,
          JSON.stringify({ answer: "Hyperion" }),
        );
        return loopResult("recovered-progress");
      }, {
        failFirstProgressSession: true,
        report: (message) => reports.push(message),
      });
      const result = await submit({ progress: true });
      await waitForState(result, "completed");
      expect(
        reports.some((message) =>
          message.includes("progress storage unavailable")
        ),
      ).toBe(true);
      const settled = await waitForCellValue<
        { progress?: { message: string; sequence: number } }
      >(
        patternSide,
        result,
        (value) => value?.progress?.sequence === 2,
      );
      expect(settled.progress?.message).toBe("Recovered milestone");
    });

    it("ends a milestone with an error, and publishes none, once the record moves to a later attempt", async () => {
      const moved = defer<void>();
      const reported = defer<unknown>();
      const reports: string[] = [];
      await startHarnessRunner(async ({ engine, resultPath }) => {
        await moved.promise;
        reported.resolve(
          await engine.invokeBuiltinTool("report_progress", {
            message: "Stale milestone",
          }).then(() => undefined, (error: unknown) => error),
        );
        await Deno.writeTextFile(
          resultPath,
          JSON.stringify({ answer: "Hyperion" }),
        );
        return loopResult("lost-progress");
      }, { report: (message) => reports.push(message) });
      const result = await submit({ progress: true });
      await waitForState(result, "running");
      await patternSide.editWithRetry((tx) => {
        recordOf(result).withTx(tx).key("attempts").set(2);
      });
      moved.resolve();

      const error = await reported.promise;
      expect(error).toBeInstanceOf(Error);
      expect(error).toMatchObject({
        message: expect.stringContaining(
          "Progress publication is no longer available",
        ),
      });
      expect(reports).toContain(
        "agent runner: progress publication failed: Progress publication is no longer available",
      );
      // The run goes on to write its result under `workRoot`, which the
      // hook removes, so the case returns only once the run has ended.
      await waitForState(result, "completed");
      expect(recordOf(result).key("progress").getRaw()).toBeUndefined();
    });

    it("delivers successive labeled progress links while the result is pending", async () => {
      const start = defer<void>();
      const advance = defer<void>();
      const finish = defer<void>();
      await startHarnessRunner(async ({ engine, resultPath }) => {
        await start.promise;
        await engine.invokeBuiltinTool("report_progress", {
          message: "Found candidates",
        });
        await advance.promise;
        await engine.invokeBuiltinTool("report_progress", {
          message: "Checked candidates",
        });
        await finish.promise;
        await Deno.writeTextFile(
          resultPath,
          JSON.stringify({ answer: "Hyperion" }),
        );
        return loopResult("progress-run");
      });
      try {
        const result = await submit({ progress: true });
        start.resolve();
        const first = await waitForCellValue<
          {
            progress?: { message: string; sequence: number };
            pending?: boolean;
          }
        >(
          patternSide,
          result,
          (value) =>
            value?.progress?.sequence === 1 || value?.pending === false,
        );
        expect(first.progress?.message).toBe("Found candidates");
        expect(first.pending).toBe(true);
        const firstLink = recordOf(result).key("progress").resolveAsCell()
          .getAsNormalizedFullLink();
        advance.resolve();
        const second = await waitForCellValue<
          {
            progress?: { message: string; sequence: number };
            pending?: boolean;
          }
        >(
          patternSide,
          result,
          (value) =>
            value?.progress?.sequence === 2 || value?.pending === false,
        );
        expect(second.progress?.message).toBe("Checked candidates");
        expect(second.pending).toBe(true);
        expect(
          recordOf(result).key("progress").resolveAsCell()
            .getAsNormalizedFullLink(),
        ).not.toEqual(firstLink);
        finish.resolve();
        await waitForState(result, "completed");
        expect(result.key("progress").get()).toMatchObject({ sequence: 2 });
      } finally {
        start.resolve();
        advance.resolve();
        finish.resolve();
      }
    });

    it("writes the structured result and the run's usage, turns, and artifact reference", async () => {
      const seen = await startHarnessRunner(async ({ resultPath, emit }) => {
        await emit();
        await Deno.writeTextFile(
          resultPath,
          JSON.stringify({ answer: "Hyperion" }),
        );
        return loopResult("run-completed");
      });
      const result = await submit();

      const record = await waitForState(result, "completed");

      expect(record.usage).toEqual({
        inputTokens: 100,
        outputTokens: 20,
        totalTokens: 120,
      });
      expect(record.usageCoverage).toBe("including-descendants");
      expect(record.modelTurns).toBe(3);
      expect(record.toolCalls).toBe(0);
      expect(record.runRef).toBe(join(workRoot, "artifacts"));
      const settled = await waitForCellValue<{ result?: { answer?: string } }>(
        patternSide,
        result,
        (value) => value?.result?.answer !== undefined,
      );
      expect(settled.result?.answer).toBe("Hyperion");
      // The task is a pattern's text, bound as context, and the request's
      // input reached the run as an input cell named as the request names it.
      expect(seen().slotRole).toBe("context");
      expect(seen().model).toBe("scripted");
      expect(
        (seen().argv as { name: string }[]).map((cell) => cell.name),
      ).toEqual(["finished"]);
    });

    it("hands a run the command endpoint, with an id of its own, so its list_commands reads the host's commands", async () => {
      const received: (string | null)[] = [];
      await using host = (() => {
        const server = Deno.serve(
          { hostname: "127.0.0.1", port: 0, onListen: () => {} },
          (request) => {
            received.push(request.headers.get("X-Loom-Agent-Run-Id"));
            return Response.json({
              commands: [{ id: "wants.recent", inputs: { type: "object" } }],
            });
          },
        );
        return {
          url: `http://127.0.0.1:${server.addr.port}`,
          [Symbol.asyncDispose]: () => server.shutdown(),
        };
      })();
      let listing: unknown;
      const seen = await startHarnessRunner(
        async ({ resultPath, loomCommands }) => {
          let outputs = 0;
          listing = await getBuiltinTool("list_commands")!.invoke(
            {
              nextOutputId: (toolId: string) =>
                createToolOutputId("fabric-commands", toolId, ++outputs),
              loomCommands,
            } as never,
            {},
          );
          await Deno.writeTextFile(
            resultPath,
            JSON.stringify({ answer: "Listed." }),
          );
          return loopResult("run-commands");
        },
        {
          commands: { url: host.url, actor: "agent:agent-runner" },
          runnerTools: ["describe_handle", "list_commands", "run_command"],
        },
      );
      const result = await submit({ tools: ["list_commands"] });

      await waitForState(result, "completed");

      expect(seen().slotRole).toBe("context");
      expect(seen().allowedTools).toContain("list_commands");
      expect(listing).toMatchObject({
        status: "ok",
        entries: [{ name: "wants.recent" }],
      });
      expect(received).toHaveLength(1);
      expect(received[0]).toMatch(/^agent-run-/);
    });

    it("reports the harness's refusal, naming the variable alone, for a run on macOS with no native runtime", async () => {
      const messages: string[] = [];
      let looped = false;
      // By the path the file system has for it: a home reached through a
      // link is refused for that before its store is looked at.
      const home = await Deno.realPath(workRoot);
      await startHarnessRunner(() => {
        looped = true;
        return Promise.resolve(loopResult("run-unreached"));
      }, {
        report: (message) => messages.push(message),
        unnamedSandbox: { platform: "darwin", home },
      });
      const result = await submit();

      const record = await waitForState(result, "failed");

      expect(record.errorCode).toBe("PROVIDER_FAILURE");
      expect(looped).toBe(false);
      const refusal = messages.find((message) =>
        message.includes("No sandbox runtime is named")
      );
      // The runner writes the harness's arguments itself, so the way to a
      // CFC policy it is told is the variable, and no flag.
      expect(refusal).toContain(
        `it is not set up at \`${
          join(home, "Library", "Application Support", "cfc-vm")
        }\``,
      );
      expect(refusal).toContain(
        "(name one with `CF_HARNESS_RUNSC_CFC_POLICY`)",
      );
      expect(refusal).not.toContain("--sandbox");
    });

    for (const explicitCeiling of [false, true]) {
      it(`bounds observations by ${explicitCeiling ? "the request within host authority" : "the requester by default"}`, async () => {
        const seen = await startHarnessRunner(async ({ resultPath }) => {
          await Deno.writeTextFile(
            resultPath,
            JSON.stringify({ answer: "Solaris" }),
          );
          return loopResult("run-observation-ceiling");
        });
        const result = await submit(
          explicitCeiling
            ? { maxConfidentiality: ["https://cfc.test/atom/reading"] }
            : {},
        );
        const record = await waitForCellValue<AgentRunRecord>(
          patternSide,
          recordOf(result),
          (value) => value?.outcome !== undefined,
        );

        expect(record.state).toBe("completed");
        if (explicitCeiling) {
          const ceiling = seen().observationCeiling as Array<{
            anyOf: unknown[];
          }>;
          expect(ceiling).toHaveLength(1);
          expect(ceiling[0].anyOf).toHaveLength(2);
          expect(ceiling[0].anyOf).toContainEqual(
            "https://cfc.test/atom/reading",
          );
          expect(ceiling[0].anyOf).toContainEqual({
            type: CFC_ATOM_TYPE.User,
            subject: home,
          });
        } else {
          expect(seen().observationCeiling).toEqual([{
            type: CFC_ATOM_TYPE.User,
            subject: home,
          }]);
        }
      });
    }

    for (const schema of [true, false]) {
      it(`preserves a boolean result schema of \`${schema}\``, async () => {
        await startHarnessRunner(async ({ resultPath }) => {
          await Deno.writeTextFile(
            resultPath,
            JSON.stringify({ answer: "Hyperion" }),
          );
          return loopResult(`run-boolean-schema-${schema}`);
        });
        const result = await submit({ resultSchema: schema });

        const record = await waitForCellValue<AgentRunRecord>(
          patternSide,
          recordOf(result),
          (value) => value?.outcome !== undefined,
        );

        expect(record.state).toBe(schema ? "completed" : "failed");
        expect(record.errorCode).toBe(schema ? undefined : "INVALID_RESULT");
      });
    }

    it("writes a submitted result into the space as the model gave it, a number shaped like a payment card number included, and leaves no result file in the workspace", async () => {
      // An IMEI passes the Luhn check a payment card number does, and the
      // schema's `pattern` holds only for its digits as written.
      const imei = "490154203237518";
      const seen = await startHarnessRunner(async ({ engine }) => {
        await engine.invokeBuiltinTool("submit_result", { result: { imei } });
        return loopResult("run-card-shaped-result");
      });
      const result = await submit({
        resultSchema: {
          type: "object",
          properties: { imei: { type: "string", pattern: "^[0-9]{15}$" } },
          required: ["imei"],
        },
      });

      const record = await waitForState(result, "completed");

      expect(record.errorCode).toBeUndefined();
      const written = recordOf(result).key("result").resolveAsCell();
      await written.sync();
      expect(written.get()).toEqual({ imei });
      expect(
        Array.from(
          Deno.readDirSync(join(seen().workspaces[0], ".job-results")),
        ),
      ).toEqual([]);
    });

    it("hands the run a task starting with `-` as its prompt", async () => {
      // An argument after a flag that starts with `-` reads as a flag of its
      // own, so the task has to reach the harness in the `=` spelling.
      const seen = await startHarnessRunner(async ({ resultPath }) => {
        await Deno.writeTextFile(
          resultPath,
          JSON.stringify({ answer: "Hyperion" }),
        );
        return loopResult("run-dash-task");
      });
      const result = await submit({ task: "- recommend a book" });

      const record = await waitForCellValue<AgentRunRecord>(
        patternSide,
        recordOf(result),
        (value) => value?.outcome !== undefined,
      );

      expect(record.errorCode).toBeUndefined();
      expect(record.state).toBe("completed");
      expect(seen().prompt).toBe("- recommend a book");
    });

    it("adds the tools that read the request's inputs to an explicit request tool list", async () => {
      const seen = await startHarnessRunner(async ({ resultPath }) => {
        await Deno.writeTextFile(
          resultPath,
          JSON.stringify({ answer: "Hyperion" }),
        );
        return loopResult("run-explicit-tools");
      });
      const result = await submit({ tools: ["web_fetch"] });

      const record = await waitForCellValue<AgentRunRecord>(
        patternSide,
        recordOf(result),
        (value) => value?.outcome !== undefined,
      );

      expect(record.state).toBe("completed");
      expect(seen().allowedTools).toEqual([
        "web_fetch",
        "describe_handle",
        "read_value",
        "submit_result",
      ]);
    });

    it("uses the runner's allowlist when the request omits `tools`", async () => {
      const seen = await startHarnessRunner(async ({ resultPath }) => {
        await Deno.writeTextFile(
          resultPath,
          JSON.stringify({ answer: "Hyperion" }),
        );
        return loopResult("run-default-tools");
      });
      const result = await submit();

      await waitForState(result, "completed");
      expect(seen().allowedTools).toEqual([
        "describe_handle",
        "read_value",
        "submit_result",
      ]);
    });

    it("keeps the tools that read the request's inputs for an explicitly empty tool list", async () => {
      const seen = await startHarnessRunner(async ({ resultPath }) => {
        await Deno.writeTextFile(
          resultPath,
          JSON.stringify({ answer: "Hyperion" }),
        );
        return loopResult("run-empty-tools");
      });
      const result = await submit({ tools: [] });

      await waitForState(result, "completed");
      expect(seen().allowedTools).toEqual([
        "describe_handle",
        "read_value",
        "submit_result",
      ]);
    });

    it("accepts a handle token at an `asCell` position and writes a link there", async () => {
      // The position declares the referent's shape, which a token is not: the
      // run's validation has to leave `asCell` positions to the writer.
      const schema = {
        type: "object",
        properties: {
          answer: { type: "string" },
          basedOn: {
            type: "array",
            items: { type: "string" },
            asCell: ["cell"],
          },
        },
        required: ["answer", "basedOn"],
      };
      const input: { finished?: Cell<unknown> } = {};
      const execute = async ({ resultPath }: { resultPath: string }) => {
        const minted = await mintAddressHandle(
          createHarnessHandleTable("run-token"),
          renderCellReference(input.finished!.getAsNormalizedFullLink()),
        );
        await Deno.writeTextFile(
          resultPath,
          JSON.stringify({ answer: "Hyperion", basedOn: minted.token }),
        );
        const result = loopResult("run-token");
        return {
          ...result,
          runState: { ...result.runState, handleTable: minted.table },
        };
      };
      // The input document is labeled for the requester so this case tests
      // the asCell link shape. The separate observation-ceiling case tests
      // how an explicit non-default request clause is folded into the run.
      const READING = { type: CFC_ATOM_TYPE.User, subject: home };
      const result = await submit(
        { resultSchema: schema, maxConfidentiality: [READING] },
        patternSide,
        { confidentiality: [READING] },
      );
      input.finished =
        (recordOf(result).key("inputs").get() as unknown as Record<
          string,
          Cell<unknown>
        >).finished;
      await startHarnessRunner(execute);

      const record = await waitForState(result, "completed");

      expect(record.outcome).toBe("completed");
      const written = recordOf(result).key("result").resolveAsCell();
      await written.sync();
      expect(
        (written.get() as { basedOn?: string[] }).basedOn,
      ).toEqual(["Dune", "Solaris"]);
    });

    it("ends `refused` a result the space's policy will not commit", async () => {
      // The run observed a cell labeled outside the request's ceiling, so the
      // join the result would carry does not fit the ceiling declared on it.
      const READING = "https://cfc.test/atom/reading";
      const SECRET = "https://cfc.test/atom/secret";
      const secret = patternSide.getCell(home, "a secret the run observed", {
        type: "string",
        ifc: { confidentiality: [SECRET] },
      });
      await patternSide.editWithRetry((tx) => {
        secret.withTx(tx).set("the butler did it");
      });
      await startHarnessRunner(async ({ resultPath }) => {
        const minted = await mintAddressHandle(
          createHarnessHandleTable("run-refused"),
          renderCellReference(secret.getAsNormalizedFullLink()),
        );
        await Deno.writeTextFile(
          resultPath,
          JSON.stringify({ answer: "Hyperion" }),
        );
        const result = loopResult("run-refused");
        return {
          ...result,
          runState: { ...result.runState, handleTable: minted.table },
        };
      });
      const result = await submit(
        { maxConfidentiality: [READING] },
        patternSide,
        { confidentiality: [READING] },
      );

      const record = await waitForState(result, "refused");

      expect(record.errorCode).toBe("REFUSED");
      expect(record.result).toBeUndefined();
    });

    it("fails as `PROVIDER_FAILURE` a result naming a handle the run does not hold", async () => {
      await startHarnessRunner(async ({ resultPath }) => {
        await Deno.writeTextFile(
          resultPath,
          JSON.stringify({ answer: "cfh:a:zzzzz" }),
        );
        // A run that reports direct usage alone, and no artifact root.
        const { totalUsage, ...result } = loopResult("run-unheld");
        const { artifactRoot: _root, ...runState } = result
          .runState as unknown as Record<string, unknown>;
        return {
          ...result,
          usage: totalUsage,
          runState: runState as unknown as HarnessPromptLoopResult["runState"],
        };
      });
      const result = await submit();

      const record = await waitForState(result, "failed");

      expect(record.errorCode).toBe("PROVIDER_FAILURE");
      expect(record.usageCoverage).toBe("direct");
      expect(record.runRef).toBeUndefined();
    });

    it("fails as `INVALID_RESULT` a run that wrote no result", async () => {
      await startHarnessRunner(() =>
        Promise.resolve(loopResult("run-no-result"))
      );
      const result = await submit();

      const record = await waitForState(result, "failed");

      expect(record.errorCode).toBe("INVALID_RESULT");
      expect(record.modelTurns).toBe(3);
    });

    it("does not reuse a result file left by an earlier attempt", async () => {
      const result = await submit();
      const jobId = hashStringOf([
        CLOUD,
        addressKey(recordOf(result).getAsNormalizedFullLink()),
      ]);
      const workspace = join(workRoot, jobId, "workspace");
      await Deno.mkdir(workspace, { recursive: true });
      await Deno.mkdir(join(workspace, ".job-results"), { recursive: true });
      await Deno.writeTextFile(
        join(workspace, ".job-results", `${jobId}.json`),
        JSON.stringify({ answer: "stale" }),
      );
      await startHarnessRunner(() =>
        Promise.resolve(loopResult("run-stale-result"))
      );

      const ended = await waitForState(result, "failed");
      expect(ended.errorCode).toBe("INVALID_RESULT");
      expect(ended.result).toBeUndefined();
    });

    it("fails before invoking the provider when the stale result path cannot be removed", async () => {
      const result = await submit();
      const jobId = hashStringOf([
        CLOUD,
        addressKey(recordOf(result).getAsNormalizedFullLink()),
      ]);
      const staleResult = join(
        workRoot,
        jobId,
        "workspace",
        ".job-results",
        `${jobId}.json`,
      );
      await Deno.mkdir(staleResult, { recursive: true });
      await Deno.writeTextFile(join(staleResult, "kept"), "not removable");
      let invoked = false;
      await startHarnessRunner(() => {
        invoked = true;
        return Promise.resolve(loopResult("run-stale-result-directory"));
      });

      const ended = await waitForState(result, "failed");

      expect(invoked).toBe(false);
      expect(ended.errorCode).toBe("PROVIDER_FAILURE");
      expect(ended.result).toBeUndefined();
    });

    it("isolates workspaces and progress for distinct records with one request hash", async () => {
      const first = await submit({ task: "the same task", progress: true });
      const second = await submit({ task: "the same task", progress: true });
      const requestHash = recordOf(first).get()!.requestHash;
      await patternSide.editWithRetry((tx) => {
        recordOf(second).withTx(tx).key("requestHash").set(requestHash);
      });
      const seen = await startHarnessRunner(async ({ resultPath, engine }) => {
        await engine.invokeBuiltinTool("report_progress", {
          message: resultPath,
        });
        await Deno.writeTextFile(
          resultPath,
          JSON.stringify({ answer: "Hyperion" }),
        );
        return loopResult(`run-workspace-${crypto.randomUUID()}`);
      });

      await waitForState(first, "completed");
      await waitForState(second, "completed");

      expect(recordOf(first).get()?.requestHash).toBe(
        recordOf(second).get()?.requestHash,
      );
      expect(new Set(seen().workspaces).size).toBe(2);
      const firstProgress = recordOf(first).key("progress").resolveAsCell();
      const secondProgress = recordOf(second).key("progress").resolveAsCell();
      expect(firstProgress.getAsNormalizedFullLink()).not.toEqual(
        secondProgress.getAsNormalizedFullLink(),
      );
      expect(firstProgress.get()).not.toEqual(secondProgress.get());
    });

    it("fails when the validated result file disappears before the writer reads it", async () => {
      let file: string | undefined;
      let removed = false;
      await startHarnessRunner(async ({ resultPath }) => {
        file = resultPath;
        await Deno.writeTextFile(
          resultPath,
          JSON.stringify({ answer: "Solaris" }),
        );
        return loopResult("run-disappearing-result");
      }, {
        omitHarnessArgs: true,
        report: (message) => {
          if (message.includes("Done.") && file !== undefined) {
            Deno.removeSync(file);
            removed = true;
          }
        },
      });
      const result = await submit();
      const record = await waitForState(result, "failed");

      expect(removed).toBe(true);
      expect(record.errorCode).toBe("PROVIDER_FAILURE");
      expect(record.result).toBeUndefined();
    });

    it("reports a prompt-loop provider error as `PROVIDER_FAILURE`", async () => {
      await startHarnessRunner(() =>
        Promise.reject(new Error("provider disconnected"))
      );
      const result = await submit();
      const record = await waitForState(result, "failed");

      expect(record.errorCode).toBe("PROVIDER_FAILURE");
    });

    it("fails as `CFC_REFUSED` a run a read above the session's read ceiling ended, saying why in the operator log", async () => {
      const messages: string[] = [];
      await startHarnessRunner(
        () => Promise.reject(new CfcReadCeilingError()),
        { report: (message) => messages.push(message) },
      );
      const result = await submit();
      const record = await waitForState(result, "failed");

      expect(record.errorCode).toBe("CFC_REFUSED");
      expect(messages).toContainEqual(
        expect.stringContaining(
          "the runtime read ceiling withholds this value",
        ),
      );
    });

    it("fails as `INVALID_RESULT` a result that does not fit the schema", async () => {
      await startHarnessRunner(async ({ resultPath }) => {
        await Deno.writeTextFile(resultPath, JSON.stringify({ answer: 7 }));
        return loopResult("run-bad-result");
      });
      const result = await submit();

      const record = await waitForState(result, "failed");

      expect(record.errorCode).toBe("INVALID_RESULT");
      expect(record.modelTurns).toBe(3);
      expect(record.result).toBeUndefined();
    });

    it("fails as `INVALID_RESULT` a malformed JSON result after a completed loop", async () => {
      const messages: string[] = [];
      await startHarnessRunner(async ({ resultPath }) => {
        await Deno.writeTextFile(resultPath, "{broken");
        return loopResult("run-malformed-result");
      }, { report: (message) => messages.push(message) });
      const result = await submit();

      const record = await waitForState(result, "failed");

      expect(record.errorCode).toBe("INVALID_RESULT");
      expect(record.modelTurns).toBe(3);
      expect(record.result).toBeUndefined();
      expect(messages).toContain(
        "structured result validation failed: structured result file was not valid JSON",
      );
    });

    it("fails as `LIMIT_REACHED` a run the model-turn limit ended", async () => {
      await startHarnessRunner(() =>
        Promise.reject(
          new Error(
            "prompt loop exceeded max model turns (8) without a final assistant response",
          ),
        )
      );
      const result = await submit();

      const record = await waitForState(result, "failed");

      expect(record.errorCode).toBe("LIMIT_REACHED");
    });

    it("ends `cancelled` a run whose loop the cancel aborted", async () => {
      const started = defer<void>();
      await startHarnessRunner(({ signal }) => {
        started.resolve();
        return new Promise((_resolve, reject) => {
          signal?.addEventListener(
            "abort",
            () => reject(new Error("aborted")),
          );
        });
      });
      const result = await submit();
      await started.promise;
      await waitForState(result, "running");

      await patternSide.editWithRetry((tx) => {
        recordOf(result).withTx(tx).key("cancelRequestedAt")
          .set("2026-09-18T12:01:00.000Z");
      });

      const record = await waitForState(result, "cancelled");
      expect(record.errorCode).toBe("CANCELLED");
    });
  });
});
