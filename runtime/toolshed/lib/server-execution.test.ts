import { expect } from "@std/expect";
import { stub } from "@std/testing/mock";
import { toFileUrl } from "@std/path";
import { Identity } from "@commonfabric/identity";
import * as MemoryClient from "@commonfabric/memory/v2/client";
import type { ClientInfo } from "@commonfabric/memory/v2/client-info";
import { Server as MemoryServer } from "@commonfabric/memory/v2/server";
import { authorizeLoopbackSessionOpen } from "@commonfabric/memory/v2/session-open-auth";
import {
  DEFAULT_MAX_OUTSTANDING_EFFECTS,
  DEFAULT_SERVING_COMPILE_WORKERS,
  DEFAULT_SERVING_WORKER_HEAP_LIMIT_MB,
  DEFAULT_SPARE_SERVING_WORKERS,
  ensureSpaceRootsFromEnv,
  MIN_SERVING_WORKER_HEAP_LIMIT_MB,
  ownerRoutingFromEnv,
  serverExecutionPolicyFromEnv,
  serverExecutionRoute,
  serverExecutionWorkerFromEnv,
  servingCompileFromEnv,
  servingWorkerPoolFromEnv,
  spaceHostMapFromEnv,
  spaceHostOriginsFromEnv,
  startServerExecutionHost,
  stopServerExecutionHost,
} from "@/lib/server-execution.ts";
import {
  experimentalPosture,
  publishExperimentalPosture,
} from "@/lib/experimental-posture.ts";
import { SERVER_EXECUTION_DEFAULT_ENABLED } from "@commonfabric/memory/v2/server-execution-default";
import type {
  ServedInstantiateReceipt,
  ServedRegistrationPreparation,
} from "@commonfabric/piece/ops";
import { DEFAULT_CURRENCY_EPOCH } from "@commonfabric/runner/executor/space-server";
import type { CurrencyIndexMode } from "@commonfabric/runner/executor/store-currency";
import { describe, it } from "@commonfabric/test-support/test";

const envOf = (values: Record<string, string | undefined>) => (name: string) =>
  values[name];

/** A pattern with one output and no inputs, for a served creation. */
const LABEL_PROGRAM = {
  main: "/main.tsx",
  files: [{
    name: "/main.tsx",
    contents: [
      "import { pattern } from 'commonfabric';",
      "export default pattern<{}, { label: string }>(() => ({ label: 'x' }));",
      "",
    ].join("\n"),
  }],
};

describe("serverExecutionPolicyFromEnv", () => {
  // The Phase-6 env knobs (serving-loop.md §5) are the production
  // multi-tenancy bound: a runaway fan-out must degrade only its own space,
  // so the outstanding-effect cap is ON by default and only the LITERAL `0`
  // opts out. The property worth pinning is that a typo cannot disable it:
  // garbage must fall back to the default (loudly), never read as the
  // opt-out (the Phase-6 independent review's F4 — the pre-fix parser
  // mapped "abc"/"-1" to `undefined` = unbounded, indistinguishable from
  // the explicit `0`).

  it("defaults the outstanding cap ON when the knob is unset or empty", () => {
    const warnings: string[] = [];
    expect(serverExecutionPolicyFromEnv(envOf({}), (m) => warnings.push(m)))
      .toEqual({
        maxOutstandingEffects: DEFAULT_MAX_OUTSTANDING_EFFECTS,
        storeReadThrough: true,
      });
    expect(
      serverExecutionPolicyFromEnv(
        envOf({ SERVER_EXECUTION_MAX_OUTSTANDING_EFFECTS: "" }),
        (m) => warnings.push(m),
      ),
    ).toEqual({
      maxOutstandingEffects: DEFAULT_MAX_OUTSTANDING_EFFECTS,
      storeReadThrough: true,
    });
    expect(warnings).toEqual([]);
  });

  it("honors an explicit positive cap and the literal 0 opt-out (unbounded)", () => {
    const warnings: string[] = [];
    expect(
      serverExecutionPolicyFromEnv(
        envOf({ SERVER_EXECUTION_MAX_OUTSTANDING_EFFECTS: "8" }),
        (m) => warnings.push(m),
      ),
    ).toEqual({ maxOutstandingEffects: 8, storeReadThrough: true });
    // The operator's deliberate opt-out: the key is ABSENT from the
    // policy (the outbox reads absent as unbounded).
    expect(
      serverExecutionPolicyFromEnv(
        envOf({ SERVER_EXECUTION_MAX_OUTSTANDING_EFFECTS: "0" }),
        (m) => warnings.push(m),
      ),
    ).toEqual({ storeReadThrough: true });
    expect(warnings).toEqual([]);
  });

  it("FAILS CLOSED on garbage/negative/fractional cap values: default cap, loud warning — never the unbounded opt-out", () => {
    for (const raw of ["abc", "-1", "1.5", "16abc", "0x10", " 4"]) {
      const warnings: string[] = [];
      const policy = serverExecutionPolicyFromEnv(
        envOf({ SERVER_EXECUTION_MAX_OUTSTANDING_EFFECTS: raw }),
        (m) => warnings.push(m),
      );
      expect(policy).toEqual({
        maxOutstandingEffects: DEFAULT_MAX_OUTSTANDING_EFFECTS,
        storeReadThrough: true,
      });
      expect(warnings.length).toBe(1);
      expect(warnings[0]).toContain("SERVER_EXECUTION_MAX_OUTSTANDING_EFFECTS");
      expect(warnings[0]).toContain(JSON.stringify(raw));
    }
  });

  it("threads the T_flush and egress-rate knobs; garbage there reads as unset (built-in default) with a warning", () => {
    const warnings: string[] = [];
    expect(
      serverExecutionPolicyFromEnv(
        envOf({
          SERVER_EXECUTION_FLUSH_DEADLINE_MS: "250",
          SERVER_EXECUTION_FLUSH_DEADLINE_MAX_MS: "1000",
          SERVER_EXECUTION_EGRESS_RATE_PER_S: "5",
          SERVER_EXECUTION_MAX_OUTSTANDING_EFFECTS: "0",
        }),
        (m) => warnings.push(m),
      ),
    ).toEqual({
      flushDeadlineMs: 250,
      flushDeadlineMaxMs: 1000,
      egressRatePerSecond: 5,
      storeReadThrough: true,
    });
    expect(warnings).toEqual([]);
    expect(
      serverExecutionPolicyFromEnv(
        envOf({
          SERVER_EXECUTION_FLUSH_DEADLINE_MS: "fast",
          SERVER_EXECUTION_EGRESS_RATE_PER_S: "0",
        }),
        (m) => warnings.push(m),
      ),
    ).toEqual({
      maxOutstandingEffects: DEFAULT_MAX_OUTSTANDING_EFFECTS,
      storeReadThrough: true,
    });
    expect(warnings.length).toBe(2);
    expect(warnings[0]).toContain("SERVER_EXECUTION_FLUSH_DEADLINE_MS");
    expect(warnings[1]).toContain("SERVER_EXECUTION_EGRESS_RATE_PER_S");
  });

  it("turns the store read-through off for the literal false only; garbage leaves it on with a warning", () => {
    const warnings: string[] = [];
    const policyWith = (value: string | undefined) =>
      serverExecutionPolicyFromEnv(
        envOf({
          ...(value === undefined
            ? {}
            : { SERVER_EXECUTION_STORE_READ_THROUGH: value }),
          SERVER_EXECUTION_MAX_OUTSTANDING_EFFECTS: "0",
        }),
        (m) => warnings.push(m),
      );
    expect(policyWith(undefined)).toEqual({ storeReadThrough: true });
    expect(policyWith("true")).toEqual({ storeReadThrough: true });
    expect(policyWith("false")).toEqual({});
    expect(warnings).toEqual([]);
    expect(policyWith("yes")).toEqual({ storeReadThrough: true });
    expect(warnings.length).toBe(1);
    expect(warnings[0]).toContain("SERVER_EXECUTION_STORE_READ_THROUGH");
  });

  it("turns the overlapped wave commit on for the literal true only; garbage leaves it off with a warning", () => {
    const warnings: string[] = [];
    const policyWith = (value: string) =>
      serverExecutionPolicyFromEnv(
        envOf({
          SERVER_EXECUTION_OVERLAP_COMMIT: value,
          SERVER_EXECUTION_MAX_OUTSTANDING_EFFECTS: "0",
        }),
        (m) => warnings.push(m),
      );
    expect(policyWith("true")).toEqual({
      overlapWaveCommit: true,
      storeReadThrough: true,
    });
    expect(policyWith("false")).toEqual({ storeReadThrough: true });
    expect(warnings).toEqual([]);
    expect(policyWith("on")).toEqual({ storeReadThrough: true });
    expect(warnings.length).toBe(1);
    expect(warnings[0]).toContain("SERVER_EXECUTION_OVERLAP_COMMIT");
  });

  it("returns the currency index mode for `record` and `skip`, with its epoch, and no mode for `off` or a value that names none", () => {
    const warnings: string[] = [];
    const policyWith = (env: Record<string, string>) =>
      serverExecutionPolicyFromEnv(
        envOf({ ...env, SERVER_EXECUTION_MAX_OUTSTANDING_EFFECTS: "0" }),
        (m) => warnings.push(m),
      );
    expect(policyWith({ SERVER_EXECUTION_CURRENCY_INDEX: "record" })).toEqual({
      currencyIndex: "record",
      currencyEpoch: DEFAULT_CURRENCY_EPOCH,
      storeReadThrough: true,
    });
    expect(
      policyWith({
        SERVER_EXECUTION_CURRENCY_INDEX: "skip",
        SERVER_EXECUTION_CURRENCY_EPOCH: "release-7",
      }),
    ).toEqual({
      currencyIndex: "skip",
      currencyEpoch: "release-7",
      storeReadThrough: true,
    });
    expect(
      policyWith({
        SERVER_EXECUTION_CURRENCY_INDEX: "off",
        SERVER_EXECUTION_CURRENCY_EPOCH: "release-7",
      }),
    ).toEqual({ storeReadThrough: true });
    expect(warnings).toEqual([]);
    expect(policyWith({ SERVER_EXECUTION_CURRENCY_INDEX: "true" })).toEqual({
      storeReadThrough: true,
    });
    expect(warnings.length).toBe(1);
    expect(warnings[0]).toContain("SERVER_EXECUTION_CURRENCY_INDEX");
  });

  it("returns the `start-upstream` mode for that literal, and names each value it accepts in the warning for any other", () => {
    const warnings: string[] = [];
    const policyWith = (mode: string) =>
      serverExecutionPolicyFromEnv(
        envOf({
          SERVER_EXECUTION_CURRENCY_INDEX: mode,
          SERVER_EXECUTION_MAX_OUTSTANDING_EFFECTS: "0",
        }),
        (m) => warnings.push(m),
      );

    expect(policyWith("start-upstream")).toEqual({
      currencyIndex: "start-upstream",
      currencyEpoch: DEFAULT_CURRENCY_EPOCH,
      storeReadThrough: true,
    });
    expect(warnings).toEqual([]);
    for (const unknown of ["start_upstream", "upstream", "SKIP", "skip "]) {
      expect(policyWith(unknown)).toEqual({ storeReadThrough: true });
    }
    expect(warnings).toHaveLength(4);
    expect(warnings[0]).toContain(
      'expected "record", "skip", "start-upstream" or "off"',
    );
  });

  it("returns the `skip` mode under the default epoch, with no warning, for `skip` with no epoch named", () => {
    const warnings: string[] = [];
    for (const epoch of [undefined, ""]) {
      expect(
        serverExecutionPolicyFromEnv(
          envOf({
            SERVER_EXECUTION_CURRENCY_INDEX: "skip",
            SERVER_EXECUTION_CURRENCY_EPOCH: epoch,
            SERVER_EXECUTION_MAX_OUTSTANDING_EFFECTS: "0",
          }),
          (m) => warnings.push(m),
        ),
      ).toEqual({
        currencyIndex: "skip",
        currencyEpoch: DEFAULT_CURRENCY_EPOCH,
        storeReadThrough: true,
      });
    }
    expect(warnings).toEqual([]);
  });

  it("returns one fixed default epoch for every resolution that names none, and the epoch the environment names over it", () => {
    // A record names its epoch by value, and a later build's judgment has
    // to match it to trust the record. So the value is written out here: a
    // change to it stops every deployment trusting the records it holds.

    const policyWith = (
      env: Record<string, string>,
      defaultCurrencyIndex?: CurrencyIndexMode,
    ) =>
      serverExecutionPolicyFromEnv(envOf(env), () => {}, defaultCurrencyIndex);
    expect(policyWith({}, "skip").currencyEpoch).toBe("default");
    expect(policyWith({}, "record").currencyEpoch).toBe("default");
    expect(
      policyWith({ SERVER_EXECUTION_CURRENCY_INDEX: "skip" }).currencyEpoch,
    ).toBe("default");
    expect(DEFAULT_CURRENCY_EPOCH).toBe("default");
    expect(
      policyWith({ SERVER_EXECUTION_CURRENCY_EPOCH: "release-7" }, "skip")
        .currencyEpoch,
    ).toBe("release-7");
    // With no index kept there is no epoch to name.
    expect(policyWith({})).not.toHaveProperty("currencyEpoch");
  });

  it("returns the given default mode under the default epoch where the mode is unset, and the mode and epoch the environment names over those", () => {
    const warnings: string[] = [];
    const policyWith = (env: Record<string, string>) =>
      serverExecutionPolicyFromEnv(
        envOf({ ...env, SERVER_EXECUTION_MAX_OUTSTANDING_EFFECTS: "0" }),
        (m) => warnings.push(m),
        "skip",
      );
    expect(policyWith({})).toEqual({
      currencyIndex: "skip",
      currencyEpoch: DEFAULT_CURRENCY_EPOCH,
      storeReadThrough: true,
    });
    expect(policyWith({ SERVER_EXECUTION_CURRENCY_INDEX: "record" })).toEqual({
      currencyIndex: "record",
      currencyEpoch: DEFAULT_CURRENCY_EPOCH,
      storeReadThrough: true,
    });
    expect(policyWith({ SERVER_EXECUTION_CURRENCY_INDEX: "off" })).toEqual({
      storeReadThrough: true,
    });
    expect(policyWith({ SERVER_EXECUTION_CURRENCY_EPOCH: "release-7" }))
      .toEqual({
        currencyIndex: "skip",
        currencyEpoch: "release-7",
        storeReadThrough: true,
      });
    expect(warnings).toEqual([]);
    expect(policyWith({ SERVER_EXECUTION_CURRENCY_INDEX: "true" })).toEqual({
      currencyIndex: "skip",
      currencyEpoch: DEFAULT_CURRENCY_EPOCH,
      storeReadThrough: true,
    });
    expect(warnings.length).toBe(1);
    expect(warnings[0]).toContain('stays "skip"');
  });

  it("threads the parked-runtime retention knob, the literal 0 included; garbage reads as unset with a warning", () => {
    const warnings: string[] = [];
    const cases: [string, number][] = [
      ["60000", 60_000],
      ["0", 0],
      ["2147483647", 2_147_483_647],
    ];
    for (const [raw, parkedRuntimeRetentionMs] of cases) {
      expect(
        serverExecutionPolicyFromEnv(
          envOf({
            SERVER_EXECUTION_PARKED_RUNTIME_RETENTION_MS: raw,
            SERVER_EXECUTION_MAX_OUTSTANDING_EFFECTS: "0",
          }),
          (m) => warnings.push(m),
        ),
      ).toEqual({ parkedRuntimeRetentionMs, storeReadThrough: true });
    }
    expect(warnings).toEqual([]);
    // One past the longest delay a timer honors reads as unset too.
    for (const raw of ["-1", "2147483648"]) {
      expect(
        serverExecutionPolicyFromEnv(
          envOf({
            SERVER_EXECUTION_PARKED_RUNTIME_RETENTION_MS: raw,
            SERVER_EXECUTION_MAX_OUTSTANDING_EFFECTS: "0",
          }),
          (m) => warnings.push(m),
        ),
      ).toEqual({ storeReadThrough: true });
    }
    expect(warnings.length).toBe(2);
    for (const warning of warnings) {
      expect(warning).toContain(
        "SERVER_EXECUTION_PARKED_RUNTIME_RETENTION_MS",
      );
    }
  });
});

describe("servingCompileFromEnv()", () => {
  it("returns the default worker count and the given directory when no knob is set", () => {
    const warnings: string[] = [];
    for (
      const env of [{}, {
        SERVER_EXECUTION_COMPILE_WORKERS: "",
        SERVER_EXECUTION_COMPILE_CACHE_DIR: "",
      }]
    ) {
      expect(
        servingCompileFromEnv(
          envOf(env),
          "/cache/compiled",
          (m) => warnings.push(m),
        ),
      ).toEqual({
        compileWorkers: DEFAULT_SERVING_COMPILE_WORKERS,
        compileCacheDir: "/cache/compiled",
      });
    }
    expect(warnings).toEqual([]);
  });

  it("returns each knob's value over the defaults", () => {
    const warnings: string[] = [];
    expect(
      servingCompileFromEnv(
        envOf({
          SERVER_EXECUTION_COMPILE_WORKERS: "3",
          SERVER_EXECUTION_COMPILE_CACHE_DIR: "/shared/compiled",
        }),
        "/cache/compiled",
        (m) => warnings.push(m),
      ),
    ).toEqual({ compileWorkers: 3, compileCacheDir: "/shared/compiled" });
    expect(warnings).toEqual([]);
  });

  it("names no directory where neither the knob nor the caller does", () => {
    expect(servingCompileFromEnv(envOf({}), undefined).compileCacheDir)
      .toBeUndefined();
  });

  it("warns and takes the default for a worker count that is not a positive integer", () => {
    for (const raw of ["0", "-1", "1.5", "abc", "99999999999999999999"]) {
      const warnings: string[] = [];
      expect(
        servingCompileFromEnv(
          envOf({ SERVER_EXECUTION_COMPILE_WORKERS: raw }),
          undefined,
          (m) => warnings.push(m),
        ).compileWorkers,
      ).toBe(DEFAULT_SERVING_COMPILE_WORKERS);
      expect(warnings).toHaveLength(1);
      expect(warnings[0]).toContain("SERVER_EXECUTION_COMPILE_WORKERS");
    }
  });
});

describe("servingWorkerPoolFromEnv()", () => {
  /** What the pool takes from a toolshed when no knob says otherwise. */
  const DEFAULTS = {
    // Four, so that 16 toolsheds on one host at the default heap limit come
    // to 128 GB at most, where 16 each came to 512 GB.
    maxWorkers: 4,
    spareWorkers: DEFAULT_SPARE_SERVING_WORKERS,
    heapLimitMb: DEFAULT_SERVING_WORKER_HEAP_LIMIT_MB,
  };

  it("returns no heap limit for the literal `0`, and the least limit as it is given", () => {
    const warnings: string[] = [];
    expect(
      servingWorkerPoolFromEnv(
        envOf({ SERVER_EXECUTION_WORKER_HEAP_LIMIT_MB: "0" }),
        (m) => warnings.push(m),
      ),
    ).toEqual({
      maxWorkers: DEFAULTS.maxWorkers,
      spareWorkers: DEFAULT_SPARE_SERVING_WORKERS,
    });
    expect(
      servingWorkerPoolFromEnv(
        envOf({
          SERVER_EXECUTION_WORKER_HEAP_LIMIT_MB: String(
            MIN_SERVING_WORKER_HEAP_LIMIT_MB,
          ),
        }),
        (m) => warnings.push(m),
      ),
    ).toEqual({
      maxWorkers: DEFAULTS.maxWorkers,
      spareWorkers: DEFAULT_SPARE_SERVING_WORKERS,
      heapLimitMb: MIN_SERVING_WORKER_HEAP_LIMIT_MB,
    });
    expect(warnings).toEqual([]);
  });

  it("returns the toolshed's worker cap, spare count and heap limit when no knob is set", () => {
    const warnings: string[] = [];
    for (
      const env of [{}, {
        SERVER_EXECUTION_MAX_WORKERS: "",
        SERVER_EXECUTION_SPARE_WORKERS: "",
        SERVER_EXECUTION_WORKER_HEAP_LIMIT_MB: "",
        SERVER_EXECUTION_WORKER_HEAP_BUDGET_MB: "",
        SERVER_EXECUTION_WORKER_WATCHDOG_SECONDS: "",
      }]
    ) {
      expect(servingWorkerPoolFromEnv(envOf(env), (m) => warnings.push(m)))
        .toEqual(DEFAULTS);
    }
    expect(warnings).toEqual([]);
  });

  it("returns each knob's value, the heap budget in bytes, and no spares for the literal 0", () => {
    const warnings: string[] = [];
    expect(
      servingWorkerPoolFromEnv(
        envOf({
          SERVER_EXECUTION_MAX_WORKERS: "1",
          SERVER_EXECUTION_SPARE_WORKERS: "0",
          SERVER_EXECUTION_WORKER_HEAP_LIMIT_MB: "512",
          SERVER_EXECUTION_WORKER_HEAP_BUDGET_MB: "2048",
          SERVER_EXECUTION_WORKER_WATCHDOG_SECONDS: "300",
        }),
        (m) => warnings.push(m),
      ),
    ).toEqual({
      maxWorkers: 1,
      spareWorkers: 0,
      heapLimitMb: 512,
      heapBudgetBytes: 2048 * 1024 * 1024,
      watchdogLimitMs: 300_000,
    });
    expect(warnings).toEqual([]);
  });

  it("returns the default for a value that is not a whole number in range, with a warning naming the knob", () => {
    for (
      const [name, raw] of [
        ["SERVER_EXECUTION_MAX_WORKERS", "0"],
        ["SERVER_EXECUTION_MAX_WORKERS", "many"],
        ["SERVER_EXECUTION_SPARE_WORKERS", "-1"],
        ["SERVER_EXECUTION_SPARE_WORKERS", "1.5"],
        // Below what a worker holds before it serves anything.
        ["SERVER_EXECUTION_WORKER_HEAP_LIMIT_MB", "1"],
        [
          "SERVER_EXECUTION_WORKER_HEAP_LIMIT_MB",
          String(MIN_SERVING_WORKER_HEAP_LIMIT_MB - 1),
        ],
        ["SERVER_EXECUTION_WORKER_HEAP_LIMIT_MB", "1.5"],
        ["SERVER_EXECUTION_WORKER_HEAP_BUDGET_MB", "0"],
        // Shorter than the interval a worker posts heartbeats at.
        ["SERVER_EXECUTION_WORKER_WATCHDOG_SECONDS", "9"],
        ["SERVER_EXECUTION_WORKER_WATCHDOG_SECONDS", "1.5"],
        // A safe integer whose milliseconds or bytes are not.
        [
          "SERVER_EXECUTION_WORKER_WATCHDOG_SECONDS",
          String(Math.floor(Number.MAX_SAFE_INTEGER / 1000) + 1),
        ],
        [
          "SERVER_EXECUTION_WORKER_HEAP_BUDGET_MB",
          String(Math.floor(Number.MAX_SAFE_INTEGER / (1024 * 1024)) + 1),
        ],
        ["SERVER_EXECUTION_WORKER_HEAP_BUDGET_MB", "2e3"],
        // Long enough a run of digits to parse to `Infinity`.
        ["SERVER_EXECUTION_MAX_WORKERS", "9".repeat(400)],
      ]
    ) {
      const warnings: string[] = [];
      expect(
        servingWorkerPoolFromEnv(
          envOf({ [name]: raw }),
          (m) => warnings.push(m),
        ),
      ).toEqual(DEFAULTS);
      expect(warnings).toHaveLength(1);
      expect(warnings[0]).toContain(`${name}=${JSON.stringify(raw)}`);
    }
  });
});

describe("serverExecutionWorkerFromEnv()", () => {
  it("returns whether the store is a file when the knob is unset or empty", () => {
    const warnings: string[] = [];
    for (const env of [{}, { SERVER_EXECUTION_WORKER: "" }]) {
      expect(
        serverExecutionWorkerFromEnv(envOf(env), true, (m) => warnings.push(m)),
      ).toBe(true);
      expect(
        serverExecutionWorkerFromEnv(
          envOf(env),
          false,
          (m) => warnings.push(m),
        ),
      ).toBe(false);
    }
    expect(warnings).toEqual([]);
  });

  it("returns the literal true or false whatever the store, and the default with a warning for anything else", () => {
    const warnings: string[] = [];
    const workerWith = (value: string, fileStore: boolean) =>
      serverExecutionWorkerFromEnv(
        envOf({ SERVER_EXECUTION_WORKER: value }),
        fileStore,
        (m) => warnings.push(m),
      );
    expect(workerWith("true", false)).toBe(true);
    expect(workerWith("false", true)).toBe(false);
    expect(warnings).toEqual([]);
    expect(workerWith("on", true)).toBe(true);
    expect(workerWith("on", false)).toBe(false);
    expect(warnings.length).toBe(2);
    expect(warnings[0]).toContain("SERVER_EXECUTION_WORKER");
  });
});

describe("startServerExecutionHost OFF witness", () => {
  // The OFF witness for the serving-loop bootstrap (OW45 arm-B
  // server-ensure stage 1's explicit pin; the arc's OFF byte-identity
  // bar): with the flag OFF — whether selected by the default or an
  // explicit "false" override — `startServerExecutionHost`
  // returns undefined, so NO ExecutorHost exists, NO SpaceServer is ever
  // built, and the server-side space-root ensure path added by stage 1
  // (the SpaceServer activation owed-step) structurally does not exist
  // OFF. The seat's only reachability chain is toolshed bootstrap →
  // ExecutorHost → SpaceServer.activate, and it severs at its first link.
  //
  // The options are untouchable fakes on purpose: the flag check is the
  // function's FIRST act, so the OFF arm must touch neither the server
  // nor the identity — any use throws and fails the pin. The same
  // untouchables also witness whichever direction UNSET resolves: if the
  // first-party default is ON, the gate opens and the construction's first
  // touch of the identity is the proof. The full ON construction is exercised
  // by the integration lanes and the deployed-topology gate, not here. Which
  // outcome UNSET takes is deliberately relative to the one default constant,
  // so changing that constant does not require re-tensing this test.

  const untouchable = <T extends object>(label: string): T =>
    new Proxy({} as T, {
      get(_target, property) {
        throw new Error(
          `${label}.${String(property)} touched — on the OFF arm the ` +
            "flag check must precede any use (the pin's failure); on " +
            "the unset ON arm, this touch is the gate-opened witness",
        );
      },
    });

  it("resolves the UNSET flag to the first-party default", () => {
    const start = () =>
      startServerExecutionHost({
        server: untouchable<MemoryServer>("server"),
        identity: untouchable<Identity>("identity"),
        apiUrl: new URL("http://toolshed.test"),
        envGet: () => undefined,
      });
    if (SERVER_EXECUTION_DEFAULT_ENABLED) {
      // The ON path gets past the gate and first touches the identity.
      expect(start).toThrow("identity.did touched");
    } else {
      // The OFF path returns before touching either untouchable dependency.
      expect(start()).toBeUndefined();
    }
  });

  it("is inert with the flag explicitly false", () => {
    const host = startServerExecutionHost({
      server: untouchable<MemoryServer>("server"),
      identity: untouchable<Identity>("identity"),
      apiUrl: new URL("http://toolshed.test"),
      envGet: (name) =>
        name === "EXPERIMENTAL_SERVER_EXECUTION" ? "false" : undefined,
    });
    expect(host).toBeUndefined();
  });

  describe("the posture it publishes", () => {
    // What `/api/meta` reports has to be the posture this deployment SERVES at,
    // not the generic webhook runtime's: a serving runtime forces flags of its
    // own, and a client adopting the base alone would run values the deployment
    // does not (docs/development/EXPERIMENTAL_OPTIONS.md).

    // Enough of a server for the host to register its observer on and let go
    // of again; an inert host touches nothing else.
    const observableServer = () =>
      ({ setServerExecutionObserver: () => {} }) as unknown as MemoryServer;
    const serviceIdentity = {
      did: () => "did:key:zServing",
    } as unknown as Identity;

    it("adds nothing while the serving loop is off", () => {
      publishExperimentalPosture({ modernCellRep: false });
      try {
        // Explicit "false" always selects the OFF arm.
        startServerExecutionHost({
          server: untouchable<MemoryServer>("server"),
          identity: untouchable<Identity>("identity"),
          apiUrl: new URL("http://toolshed.test"),
          envGet: (name) =>
            name === "EXPERIMENTAL_SERVER_EXECUTION" ? "false" : undefined,
        });
        expect(experimentalPosture()).toEqual({ modernCellRep: false });
      } finally {
        publishExperimentalPosture(null);
      }
    });

    it("adds the serving runtimes' own flags over the base while it serves", async () => {
      publishExperimentalPosture({
        modernCellRep: true,
        serverExecution: false,
      });
      try {
        expect(
          startServerExecutionHost({
            server: observableServer(),
            identity: serviceIdentity,
            apiUrl: new URL("http://toolshed.test"),
            envGet: (name) =>
              name === "EXPERIMENTAL_SERVER_EXECUTION" ? "true" : undefined,
          }),
        ).toBeDefined();
        // The one the serving runtime factory forces, over a base that says
        // the opposite; everything else rides the base through untouched.
        expect(experimentalPosture()).toEqual({
          modernCellRep: true,
          serverExecution: true,
        });
      } finally {
        await stopServerExecutionHost();
        publishExperimentalPosture(null);
      }
    });

    it("drops them again once the serving loop stops", async () => {
      publishExperimentalPosture({ serverExecution: false });
      try {
        startServerExecutionHost({
          server: observableServer(),
          identity: serviceIdentity,
          apiUrl: new URL("http://toolshed.test"),
          envGet: (name) =>
            name === "EXPERIMENTAL_SERVER_EXECUTION" ? "true" : undefined,
        });
        await stopServerExecutionHost();
        expect(experimentalPosture()).toEqual({ serverExecution: false });
      } finally {
        await stopServerExecutionHost();
        publishExperimentalPosture(null);
      }
    });
  });
});

describe("ensureSpaceRootsFromEnv", () => {
  // The RULED test switch's env parsing (OW45 arm-B stage 1, RULED 2026-08-24):
  // unset and "true" are the production posture (ensure ON); only the literal
  // "false" switches the space-root ensure off; garbage FAILS TO PRODUCTION
  // (ON, with a warning) — a typo must never silently strip production spaces
  // of their roots.

  const envOf2 =
    (values: Record<string, string | undefined>) => (name: string) =>
      values[name];

  it("defaults ON, honors true, and only the literal false disables", () => {
    const warnings: string[] = [];
    const warn = (m: string) => warnings.push(m);
    expect(ensureSpaceRootsFromEnv(envOf2({}), warn)).toBe(true);
    expect(
      ensureSpaceRootsFromEnv(
        envOf2({ SERVER_EXECUTION_ENSURE_SPACE_ROOTS: "true" }),
        warn,
      ),
    ).toBe(true);
    expect(
      ensureSpaceRootsFromEnv(
        envOf2({ SERVER_EXECUTION_ENSURE_SPACE_ROOTS: "false" }),
        warn,
      ),
    ).toBe(false);
    expect(warnings).toEqual([]);
  });

  it("FAILS TO PRODUCTION on garbage: ensure stays ON, loudly", () => {
    for (const raw of ["off", "0", "FALSE", " false", "no"]) {
      const warnings: string[] = [];
      expect(
        ensureSpaceRootsFromEnv(
          envOf2({ SERVER_EXECUTION_ENSURE_SPACE_ROOTS: raw }),
          (m) => warnings.push(m),
        ),
      ).toBe(true);
      expect(warnings.length).toBe(1);
      expect(warnings[0]).toContain("SERVER_EXECUTION_ENSURE_SPACE_ROOTS");
    }
  });
});

/**
 * Polls `predicate` until it holds, and throws naming `label` once the
 * deadline has passed: a backstop on a live host's activation, which exposes
 * no event to await, sized for a stuck condition rather than a slow one (the
 * runner's executor suites wait the same way).
 */
const until = async (
  predicate: () => boolean,
  label: string,
  timeoutMs = 20_000,
): Promise<void> => {
  const deadline = Date.now() + timeoutMs;
  while (!predicate()) {
    if (Date.now() > deadline) {
      throw new Error(`timed out waiting for ${label}`);
    }
    await new Promise((resolve) => setTimeout(resolve, 20));
  }
};

describe("startServerExecutionHost with the store read-through on", () => {
  // A real memory server and a client session on it: the session open
  // activates the space, the host's factory builds the serving runtime with
  // the read-through the SpaceServer handed it installed ahead of the
  // runtime, and the space serves. What the knob switches on, end to end.

  it("serves a space whose client session opens, with the read-through installed through the factory", async () => {
    const identity = await Identity.fromPassphrase(
      "store read-through service",
    );
    const client = await Identity.fromPassphrase("store read-through client");
    const space = (await Identity.fromPassphrase("store read-through space"))
      .did();
    const server = new MemoryServer({
      store: new URL("memory://store-read-through-serving"),
      subscriptionRefreshDelayMs: 0,
      // Both shapes: the serving runtime's session opens signed; the client
      // mounted below names its principal in `authorization.principal`.
      authorizeSessionOpen: authorizeLoopbackSessionOpen,
      sessionOpenAuth: { audience: "did:key:z6Mk-store-read-through" },
    });
    const knobs: Record<string, string> = {
      EXPERIMENTAL_SERVER_EXECUTION: "true",
      SERVER_EXECUTION_STORE_READ_THROUGH: "true",
      SERVER_EXECUTION_ENSURE_SPACE_ROOTS: "false",
    };
    const host = startServerExecutionHost({
      server,
      identity,
      apiUrl: new URL("http://toolshed.test"),
      envGet: (name) => knobs[name],
    });
    expect(host).toBeDefined();
    const connection = await MemoryClient.connect({
      transport: MemoryClient.loopback(server),
    });
    try {
      const session = await connection.mount(
        space,
        {},
        (_space, _descriptor, context) => ({
          invocation: {
            aud: context.audience,
            challenge: context.challenge.value,
          },
          authorization: { principal: client.did() },
        }),
      );
      await until(
        () => host!.host!.spaceServer(space)?.active === true,
        "the space to activate on the client's session",
      );
      expect(host!.stats()?.activeSpaces).toBe(1);
      // The client's watch is demand: the serving loop loads the demanded
      // root through its replica, and under the posture that read comes
      // from the engine through the installed read-through, counted as
      // such — over the session it would count nothing.
      await session.watchAddSync([{
        id: "store-read-through-demand",
        kind: "graph",
        query: {
          roots: [{
            id: "of:store-read-through-demanded",
            scope: "space",
            selector: { path: [], schema: false },
          }],
        },
      }]);
      await until(
        () => (host!.stats()?.storeReads ?? 0) > 0,
        "the demanded root to be read through the engine",
      );
    } finally {
      await connection.close();
      await stopServerExecutionHost();
      await server.close();
    }
  });
});

describe("spaceHostOriginsFromEnv()", () => {
  const memoryUrl = new URL("http://localhost:8000");

  it("returns `undefined` when the setting is unset or blank", () => {
    expect(spaceHostOriginsFromEnv(envOf({}), memoryUrl)).toBeUndefined();
    expect(
      spaceHostOriginsFromEnv(
        envOf({ SERVER_EXECUTION_SPACE_HOST_ORIGINS: " " }),
        memoryUrl,
      ),
    ).toBeUndefined();
  });

  it("returns the listed origins, allowing those and no other", () => {
    using _log = stub(console, "log");
    const origins = spaceHostOriginsFromEnv(
      envOf({
        SERVER_EXECUTION_SPACE_HOST_ORIGINS:
          "https://*.hosts.example, http://10.0.0.5:8000",
      }),
      memoryUrl,
    )!;

    expect(origins.configured).toEqual([
      "https://*.hosts.example",
      "http://10.0.0.5:8000",
    ]);
    expect(origins.allows(new URL("https://a.hosts.example"))).toBe(true);
    expect(origins.allows(new URL("http://10.0.0.5:8000"))).toBe(true);
    expect(origins.allows(new URL("http://10.0.0.6:8000"))).toBe(false);
  });

  it("throws for a value that lists something other than an origin", () => {
    expect(() =>
      spaceHostOriginsFromEnv(
        envOf({
          SERVER_EXECUTION_SPACE_HOST_ORIGINS: "alice.toolshed.example",
        }),
        memoryUrl,
      )
    ).toThrow(/SERVER_EXECUTION_SPACE_HOST_ORIGINS is refused/);
  });

  it("throws when owner routing has no memory endpoint to route through", () => {
    expect(() =>
      spaceHostOriginsFromEnv(
        envOf({
          SERVER_EXECUTION_SPACE_HOST_ORIGINS: "https://alice.toolshed.example",
        }),
        undefined,
      )
    ).toThrow(/needs owner routing/);
  });
});

describe("spaceHostMapFromEnv()", () => {
  const memoryUrl = new URL("http://localhost:8000");
  const home = "did:key:z6MkHomeOfTheToolshedsPerson";

  it("returns `undefined` when the setting is unset or blank", () => {
    expect(spaceHostMapFromEnv(envOf({}), memoryUrl)).toBeUndefined();
    expect(
      spaceHostMapFromEnv(
        envOf({ SERVER_EXECUTION_SPACE_HOSTS: " " }),
        memoryUrl,
      ),
    ).toBeUndefined();
  });

  it("takes an HTTP host on this machine", () => {
    using _log = stub(console, "log");
    expect(
      spaceHostMapFromEnv(
        envOf({
          SERVER_EXECUTION_SPACE_HOSTS: `${home}=http://127.0.0.1:8000`,
        }),
        memoryUrl,
      ),
    ).toEqual({ [home]: "http://127.0.0.1:8000" });
  });

  it("returns each named space with its host's origin", () => {
    using _log = stub(console, "log");
    expect(
      spaceHostMapFromEnv(
        envOf({
          SERVER_EXECUTION_SPACE_HOSTS: `${home}=https://estuary.example/`,
        }),
        memoryUrl,
      ),
    ).toEqual({ [home]: "https://estuary.example" });
  });

  it("throws for an entry that is not a space's DID, `=` and an origin", () => {
    for (
      const value of [
        "https://estuary.example",
        `${home}=estuary.example`,
        `${home}=https://estuary.example/api`,
        `${home}=https://a.example,${home}=https://b.example`,
        `${home}=http://estuary.example`,
        `did:=https://estuary.example`,
        `did:key:a b=https://estuary.example`,
      ]
    ) {
      expect(() =>
        spaceHostMapFromEnv(
          envOf({ SERVER_EXECUTION_SPACE_HOSTS: value }),
          memoryUrl,
        )
      ).toThrow(/SERVER_EXECUTION_SPACE_HOSTS is refused/);
    }
  });

  it("throws when owner routing has no memory endpoint to route through", () => {
    expect(() =>
      spaceHostMapFromEnv(
        envOf({
          SERVER_EXECUTION_SPACE_HOSTS: `${home}=https://estuary.example`,
        }),
        undefined,
      )
    ).toThrow(/needs owner routing/);
  });
});

describe("ownerRoutingFromEnv()", () => {
  it("is on when the knob is unset, empty or the literal true", () => {
    const warnings: string[] = [];
    for (
      const env of [{}, { SERVER_EXECUTION_OWNER_ROUTING: "" }, {
        SERVER_EXECUTION_OWNER_ROUTING: "true",
      }]
    ) {
      expect(ownerRoutingFromEnv(envOf(env), (m) => warnings.push(m))).toBe(
        true,
      );
    }
    expect(warnings).toEqual([]);
  });

  it("is off for the literal false alone, and on with a warning for anything else", () => {
    const warnings: string[] = [];
    const routingWith = (value: string) =>
      ownerRoutingFromEnv(
        envOf({ SERVER_EXECUTION_OWNER_ROUTING: value }),
        (m) => warnings.push(m),
      );
    expect(routingWith("false")).toBe(false);
    expect(warnings).toEqual([]);
    expect(routingWith("off")).toBe(true);
    expect(routingWith("0")).toBe(true);
    expect(warnings.length).toBe(2);
    expect(warnings[0]).toContain("SERVER_EXECUTION_OWNER_ROUTING");
  });
});

describe("startServerExecutionHost with owner routing", () => {
  const startWith = async (knobs: Record<string, string>) => {
    const server = new MemoryServer({
      store: new URL(`memory://owner-routing-${crypto.randomUUID()}`),
      subscriptionRefreshDelayMs: 0,
      authorizeSessionOpen: authorizeLoopbackSessionOpen,
      sessionOpenAuth: { audience: "did:key:z6Mk-owner-routing" },
    });
    const loop = startServerExecutionHost({
      server,
      identity: await Identity.fromPassphrase("owner routing service"),
      apiUrl: new URL("http://toolshed.test"),
      memoryUrl: new URL("http://memory.test"),
      envGet: (name) =>
        ({
          EXPERIMENTAL_SERVER_EXECUTION: "true",
          SERVER_EXECUTION_ENSURE_SPACE_ROOTS: "false",
          ...knobs,
        })[name],
    });
    expect(loop).toBeDefined();
    return server;
  };

  it("keeps a routed plane for the lifecycle delivery while the loop runs, on either thread, by default", async () => {
    for (const worker of ["false", "true"]) {
      const server = await startWith({ SERVER_EXECUTION_WORKER: worker });
      try {
        // Opened lazily: no session dials the route until a delivery needs
        // one, so the plane exists with no sessions.
        expect(serverExecutionRoute()?.accessForTestingOnly.sessionSpaces)
          .toEqual([]);
      } finally {
        await stopServerExecutionHost();
        await server.close();
      }
      expect(serverExecutionRoute()).toBeUndefined();
    }
  });

  it("keeps no routed plane with the knob off", async () => {
    const server = await startWith({ SERVER_EXECUTION_OWNER_ROUTING: "false" });
    try {
      expect(serverExecutionRoute()).toBeUndefined();
    } finally {
      await stopServerExecutionHost();
      await server.close();
    }
  });
});

describe("startServerExecutionHost's report of its policy knobs", () => {
  // Starts a main-thread loop under `knobs`, and returns what it logged and
  // warned while starting.
  const reportFor = async (knobs: Record<string, string>) => {
    const server = new MemoryServer({
      store: new URL(`memory://policy-report-${crypto.randomUUID()}`),
      subscriptionRefreshDelayMs: 0,
      authorizeSessionOpen: authorizeLoopbackSessionOpen,
      sessionOpenAuth: { audience: "did:key:z6Mk-policy-report" },
    });
    const identity = await Identity.fromPassphrase("policy report service");
    const logged: string[] = [];
    const warned: string[] = [];
    try {
      using _log = stub(console, "log", (...args: unknown[]) => {
        logged.push(args.map(String).join(" "));
      });
      using _warn = stub(console, "warn", (...args: unknown[]) => {
        warned.push(args.map(String).join(" "));
      });
      startServerExecutionHost({
        server,
        identity,
        apiUrl: new URL("http://toolshed.test"),
        envGet: (name) =>
          ({
            EXPERIMENTAL_SERVER_EXECUTION: "true",
            SERVER_EXECUTION_ENSURE_SPACE_ROOTS: "false",
            SERVER_EXECUTION_OWNER_ROUTING: "false",
            ...knobs,
          })[name],
      });
    } finally {
      await stopServerExecutionHost();
      await server.close();
    }
    return { logged, warned };
  };

  it("reports a flush deadline cap longer than the deadline as growing", async () => {
    const { logged, warned } = await reportFor({
      SERVER_EXECUTION_FLUSH_DEADLINE_MAX_MS: "400",
    });

    expect(logged.some((line) => line.includes("up to 400 ms"))).toBe(true);
    expect(warned).toEqual([]);
  });

  it("warns that it ignores a flush deadline cap no longer than the deadline", async () => {
    const { logged, warned } = await reportFor({
      SERVER_EXECUTION_FLUSH_DEADLINE_MS: "200",
      SERVER_EXECUTION_FLUSH_DEADLINE_MAX_MS: "200",
    });

    expect(warned).toHaveLength(1);
    expect(warned[0]).toContain(
      "ignoring SERVER_EXECUTION_FLUSH_DEADLINE_MAX_MS=200 (no longer than " +
        "the 200 ms deadline)",
    );
    expect(logged.some((line) => line.includes("flush deadline grows")))
      .toBe(false);
  });

  it("reports the currency index mode in force, for the default and for each value the variable selects", async () => {
    const reported = async (knobs: Record<string, string>) =>
      (await reportFor(knobs)).logged.filter((line) =>
        line.includes("currency index ") && !line.includes("epoch")
      );

    expect(await reported({})).toEqual([
      expect.stringContaining('currency index "skip" (the default)'),
    ]);
    expect(await reported({ SERVER_EXECUTION_CURRENCY_INDEX: "skip" }))
      .toEqual([
        expect.stringContaining('currency index "skip" (the default)'),
      ]);
    expect(
      await reported({ SERVER_EXECUTION_CURRENCY_INDEX: "start-upstream" }),
    ).toEqual([
      expect.stringContaining(
        'currency index "start-upstream" by SERVER_EXECUTION_CURRENCY_INDEX',
      ),
    ]);
    expect(await reported({ SERVER_EXECUTION_CURRENCY_INDEX: "record" }))
      .toEqual([
        expect.stringContaining(
          'currency index "record" by SERVER_EXECUTION_CURRENCY_INDEX',
        ),
      ]);
    expect(await reported({ SERVER_EXECUTION_CURRENCY_INDEX: "off" }))
      .toEqual([
        expect.stringContaining(
          "currency index OFF by SERVER_EXECUTION_CURRENCY_INDEX=off",
        ),
      ]);
  });

  it("reports the currency epoch only when the environment names one other than the default", async () => {
    const epochLines = async (knobs: Record<string, string>) =>
      (await reportFor(knobs)).logged.filter((line) =>
        line.includes("currency index trusts the records of epoch")
      );

    expect(
      await epochLines({ SERVER_EXECUTION_CURRENCY_EPOCH: "release-7" }),
    ).toEqual([
      "Server-execution v2: currency index trusts the records of epoch " +
      '"release-7" alone, by SERVER_EXECUTION_CURRENCY_EPOCH (default is ' +
      `"${DEFAULT_CURRENCY_EPOCH}")`,
    ]);
    expect(await epochLines({})).toEqual([]);
    expect(
      await epochLines({
        SERVER_EXECUTION_CURRENCY_EPOCH: DEFAULT_CURRENCY_EPOCH,
      }),
    ).toEqual([]);
  });

  it("reports the overlapped wave commit only when it is on", async () => {
    const on = await reportFor({ SERVER_EXECUTION_OVERLAP_COMMIT: "true" });
    const off = await reportFor({});

    const mentionsOverlap = (lines: string[]) =>
      lines.some((line) => line.includes("overlapped wave commit ON"));
    expect(mentionsOverlap(on.logged)).toBe(true);
    expect(mentionsOverlap(off.logged)).toBe(false);
    expect(off.logged.some((line) => line.includes("flush deadline")))
      .toBe(false);
  });
});

describe("startServerExecutionHost with the worker knob unset", () => {
  const startWith = async (store: URL) => {
    const server = new MemoryServer({
      store,
      subscriptionRefreshDelayMs: 0,
      authorizeSessionOpen: authorizeLoopbackSessionOpen,
      sessionOpenAuth: { audience: "did:key:z6Mk-serving-default" },
    });
    const knobs: Record<string, string> = {
      EXPERIMENTAL_SERVER_EXECUTION: "true",
      SERVER_EXECUTION_ENSURE_SPACE_ROOTS: "false",
    };
    const loop = startServerExecutionHost({
      server,
      identity: await Identity.fromPassphrase("serving default service"),
      apiUrl: new URL("http://toolshed.test"),
      store,
      envGet: (name) => knobs[name],
    });
    return { server, loop };
  };

  it("runs the loop in a Worker over a file store", async () => {
    const directory = await Deno.makeTempDir({ prefix: "serving-default-" });
    const { server, loop } = await startWith(toFileUrl(`${directory}/`));
    try {
      expect(loop).toBeDefined();
      expect(loop!.host).toBeUndefined();
    } finally {
      await stopServerExecutionHost();
      await server.close();
      await Deno.remove(directory, { recursive: true });
    }
  });

  it("runs the loop on the main thread over a store that is not a file", async () => {
    const { server, loop } = await startWith(
      new URL("memory://serving-default"),
    );
    try {
      expect(loop).toBeDefined();
      expect(loop!.host).toBeDefined();
    } finally {
      await stopServerExecutionHost();
      await server.close();
    }
  });
});

describe("startServerExecutionHost with the worker on", () => {
  it("serves a space from a Worker under SERVER_EXECUTION_WORKER=true, relaying the loop's counters", async () => {
    // The bootstrap starts the worker over the file store the memory server
    // owns, the client's session open crosses to it as an event, and the
    // counters it posts are what `stats()` reads.

    const identity = await Identity.fromPassphrase("serving worker service");
    const client = await Identity.fromPassphrase("serving worker client");
    const space = (await Identity.fromPassphrase("serving worker space")).did();
    const directory = await Deno.makeTempDir({ prefix: "serving-worker-" });
    const servingReport = Promise.withResolvers<ClientInfo | undefined>();
    const server = new MemoryServer({
      store: toFileUrl(`${directory}/`),
      subscriptionRefreshDelayMs: 0,
      authorizeSessionOpen: async (message, context) => {
        const principal = await authorizeLoopbackSessionOpen(message, context);
        if (principal === identity.did()) {
          servingReport.resolve(message.session.client);
        }
        return principal;
      },
      sessionOpenAuth: { audience: "did:key:z6Mk-serving-worker" },
    });
    const knobs: Record<string, string> = {
      EXPERIMENTAL_SERVER_EXECUTION: "true",
      SERVER_EXECUTION_WORKER: "true",
      SERVER_EXECUTION_ENSURE_SPACE_ROOTS: "false",
      // The attribution under test is the serving runtime's own session
      // open, which a runtime reading its home space through the store does
      // not make.
      SERVER_EXECUTION_STORE_READ_THROUGH: "false",
    };
    const loop = startServerExecutionHost({
      server,
      identity,
      apiUrl: new URL("http://toolshed.test"),
      envGet: (name) => knobs[name],
    });
    expect(loop).toBeDefined();
    expect(loop!.host).toBeUndefined();
    const connection = await MemoryClient.connect({
      transport: MemoryClient.loopback(server),
    });
    try {
      const session = await connection.mount(
        space,
        {},
        (_space, _descriptor, context) => ({
          invocation: {
            aud: context.audience,
            challenge: context.challenge.value,
          },
          authorization: { principal: client.did() },
        }),
      );
      await until(
        () => loop!.stats()?.activeSpaces === 1,
        "the worker to activate the space on the client's session",
      );
      await session.watchAddSync([{
        id: "worker-attribution-demand",
        kind: "graph",
        query: {
          roots: [{
            id: "of:worker-attribution-demanded",
            scope: "space",
            selector: { path: [], schema: false },
          }],
        },
      }]);
      expect(await servingReport.promise).toMatchObject({
        application: "toolshed",
      });
    } finally {
      await connection.close();
      await stopServerExecutionHost();
      await server.close();
      await Deno.remove(directory, { recursive: true });
    }
  });

  it("answers a registration's preparation from a Worker with the receipt the creation retained", async () => {
    // The preparation hands back the receipt it read from the creation's
    // record, and the worker posts it to this thread as a structured clone,
    // which a value read as a proxy over the store cannot be. The space has
    // no default pattern, so the preparation carries an error rather than a
    // delivery.

    const identity = await Identity.fromPassphrase("serving verb service");
    const actingUser = (await Identity.fromPassphrase("serving verb user"))
      .did();
    const space = (await Identity.fromPassphrase("serving verb space"))
      .did();
    const directory = await Deno.makeTempDir({ prefix: "serving-verb-" });
    const server = new MemoryServer({
      store: toFileUrl(`${directory}/`),
      subscriptionRefreshDelayMs: 0,
      authorizeSessionOpen: authorizeLoopbackSessionOpen,
      sessionOpenAuth: { audience: "did:key:z6Mk-serving-verb" },
    });
    const knobs: Record<string, string> = {
      EXPERIMENTAL_SERVER_EXECUTION: "true",
      SERVER_EXECUTION_WORKER: "true",
      SERVER_EXECUTION_ENSURE_SPACE_ROOTS: "false",
    };
    const loop = startServerExecutionHost({
      server,
      identity,
      apiUrl: new URL(import.meta.url),
      envGet: (name) => knobs[name],
    });
    try {
      const created = (await loop!.runLifecycleVerb(space, {
        name: "instantiate",
        request: {
          source: { program: LABEL_PROGRAM },
          register: true,
          actingUser,
          start: false,
        },
      })).receipt as ServedInstantiateReceipt;
      const prepared = (await loop!.runLifecycleVerb(space, {
        name: "registration-prepare",
        request: { receipt: created, actingUser },
      })).receipt as ServedRegistrationPreparation;

      expect(prepared).toEqual({
        receipt: {
          ...created,
          registration: { status: "pending", attempt: 0 },
        },
        error:
          "The space has no default pattern; install its root and retry this request key",
      });
    } finally {
      await stopServerExecutionHost();
      await server.close();
      await Deno.remove(directory, { recursive: true });
    }
  });
});
