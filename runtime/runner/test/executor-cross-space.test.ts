// Server-execution v2 Phase 5 — cross-space serving
// (docs/specs/server-side-execution/serving-loop.md §3b's cross-space
// bullet; protocol.md §2, §2b; builtins.md §5's per-demanding-identity
// wish resolution):
//
// - a home derivation reads a FOREIGN doc through the serving runtime's
//   ordinary storage plane, and a foreign commit WAKES the home loop
//   (the server-internal wake — never home input: W stays put, the
//   derived value still updates);
// - home-space resolution on a serving runtime targets the RUN's
//   demanding identity, never the service identity (the lunch-wall
//   trap), and refuses loudly with no identity;
// - the producer-side fail-closed refusal: a serving manager's FOREIGN
//   providers refuse scoped reads (protocol.md §2's grant-scoped read
//   design — delegated scoped reads are fail-closed until grant
//   resolution lands).

import { expect } from "@std/expect";
import { Identity } from "@commonfabric/identity";
import * as MemoryV2Server from "@commonfabric/memory/v2/server";
import { namesInstancesByDefault } from "../src/builder/instance-name.ts";
import { EmulatedStorageManager } from "../src/storage/v2-emulate.ts";
import type { Options, SpaceReplica } from "../src/storage/v2.ts";
import {
  Runtime,
  type ServerRunInfo,
  spaceCellSchema,
} from "../src/runtime.ts";
import { type Cell, sendEvent } from "../src/cell.ts";
import type {
  DID,
  IExtendedStorageTransaction,
  ISpaceReplica,
  MemorySpace,
  URI,
} from "../src/storage/interface.ts";
import { ExecutorHost } from "../src/executor/host.ts";
import {
  ArrivalLog,
  awaitAdmitted,
  awaitReplica,
} from "./support/serving-waits.ts";
import { waitForCellValue } from "@commonfabric/integration/wait-for-cell-value";
import { selectForeignStaleInstances } from "../src/executor/space-server.ts";
import {
  stampWaveRunContext,
  type WaveCommitSink,
} from "../src/executor/wave.ts";
import { ACLManager } from "../src/acl-manager.ts";
import { wish as wishBuiltin } from "../src/builtins/wish.ts";
import {
  replaceSchedulerBasisRows,
  selectForeignBasisRows,
} from "@commonfabric/memory/v2/scheduler-basis";
import {
  applyCommit,
  read as readDoc,
  selectDocHead,
  serverSeq,
} from "@commonfabric/memory/v2/engine";
import {
  resolveScopeKey,
  streamEntriesDocId,
  type StreamEventsDocValue,
} from "@commonfabric/memory/v2";
import { authorizeLoopbackSessionOpen } from "@commonfabric/memory/v2/session-open-auth";
import { type Frame, UI } from "../src/builder/types.ts";
import { resolveEntryIdentity } from "../src/index.ts";
import { resolveSpaceRootPattern } from "../src/ensure-space-root.ts";
import { inSpaceRootCause } from "../src/in-space-root-cause.ts";
import { readGenesisRoot } from "@commonfabric/memory/v2/genesis-root";
import { parseLink } from "../src/link-utils.ts";
import { toURI } from "../src/uri-utils.ts";
import { isObjectNotArray } from "@commonfabric/js-values/types";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";
import { useRealClock } from "@commonfabric/test-support/fake-clock";
import {
  newSharedServer,
  TEST_MEMORY_SERVER_AUTH,
  writeDeletionTombstone,
} from "./memory-v2-test-utils.ts";
import {
  SEED_ENVELOPE_SCHEMA_HASH,
  seedStoredEnvelope,
  writeSeedEnvelopeDoc,
} from "./cfc-seed-envelope.ts";

// This file runs on the real clock because it drives a live ExecutorHost whose
// consequence-flush deadline and idle park are real-time policies; auto-advance
// would fire those timers as fast as they arm, which changes what the test
// observes rather than speeding it up. Auto-advance turns its reactivation
// backoff into a runaway.
useRealClock();

// The route the toolshed serves the profile-create surface from, which is what
// the surface's `system:` origin resolves against.
const SIDECAR_ROUTE = "/api/patterns/system/profile-create/profile-create.tsx";

// The route the toolshed serves the system default root from.
const DEFAULT_APP_ROUTE = "/api/patterns/system/default-app/default-app.tsx";

class SharedServerStorageManager extends EmulatedStorageManager {
  static override connectTo(
    server: MemoryV2Server.Server,
    options: Omit<Options, "memoryHost" | "spaceHostMap">,
  ): SharedServerStorageManager {
    return super.connectTo(server, options) as SharedServerStorageManager;
  }
}

// The entries `replica` holds in the stream sidecar `sidecarId`.
const sidecarEntries = (
  replica: Pick<ISpaceReplica, "getDocument">,
  sidecarId: string,
): readonly unknown[] => {
  const sidecar = replica.getDocument?.(toURI(sidecarId), "space")?.value;
  const entries = isObjectNotArray(sidecar) ? sidecar.entries : undefined;
  return Array.isArray(entries) ? entries : [];
};

const homeSigner = await Identity.fromPassphrase("cross-space home");
const homeSpace = homeSigner.did() as MemorySpace;
const foreignSigner = await Identity.fromPassphrase("cross-space foreign");
const foreignSpace = foreignSigner.did() as MemorySpace;
const roomSigner = await Identity.fromPassphrase("cross-space room");
const roomSpace = roomSigner.did() as MemorySpace;
const serviceSigner = await Identity.fromPassphrase("cross-space service");
const aliceSigner = await Identity.fromPassphrase("cross-space alice");
const bobSigner = await Identity.fromPassphrase("cross-space bob");

describe("Phase 5 cross-space serving", () => {
  let server: MemoryV2Server.Server;
  let host: ExecutorHost | undefined;
  let clientManager: SharedServerStorageManager;
  let clientRuntime: Runtime;
  let activations: ArrivalLog<{ space: string; outcome: string }>;
  let servingRuntime: Runtime | undefined;
  let onServingRuntime: ((runtime: Runtime) => Promise<void>) | undefined;

  const newHost = (
    decorateWaveCommitSink?: (sink: WaveCommitSink) => WaveCommitSink,
  ): ExecutorHost =>
    new ExecutorHost({
      ...(decorateWaveCommitSink === undefined
        ? {}
        : { decorateWaveCommitSink }),
      server,
      serviceIdentity: serviceSigner.did(),
      createRuntime: async (space) => {
        const manager = SharedServerStorageManager.connectTo(server, {
          as: serviceSigner,
          // Phase 5: the serving manager declares its home space so
          // its FOREIGN providers refuse scoped reads (the producer
          // half of the delegated-scoped-read fail-closed rule).
          servingHomeSpace: space,
        });
        const runtime = new Runtime({
          apiUrl: new URL(import.meta.url),
          storageManager: manager,
          servingPosture: true,
          experimental: { serverExecution: true },
        });
        servingRuntime = runtime;
        await onServingRuntime?.(runtime);
        return {
          runtime,
          dispose: async () => {
            await runtime.dispose();
            await manager.close();
          },
        };
      },
      policy: { flushDeadlineMs: 5_000, idleParkMs: 600_000 },
      onActivationSettled: (activatedSpace, outcome) =>
        activations.record({ space: activatedSpace, outcome }),
    });

  /** Resolves once `activatedSpace` has an ACTIVE tenure — activation
   * finishes on no admission or session edge of its own. */
  const activated = (activatedSpace: MemorySpace): Promise<unknown> =>
    activations.matching((entry) =>
      entry.space === activatedSpace && entry.outcome === "active"
    );

  beforeEach(() => {
    server = newSharedServer({
      subscriptionRefreshDelayMs: 0,
      // The serving sessions' foreign named reads are admitted by the
      // service identity's class (protocol.md §2's read row).
      delegatingDids: [serviceSigner.did()],
    });
    servingRuntime = undefined;
    onServingRuntime = undefined;
    activations = new ArrivalLog();
  });

  afterEach(async () => {
    await host?.close();
    host = undefined;
    await clientRuntime?.dispose();
    await clientManager?.close();
    await server.close();
  });

  it("a foreign commit WAKES the home loop: the home derivation over a foreign doc re-derives without home input (serving-loop.md §3b's server-internal wake)", async () => {
    host = newHost();

    // Seed the FOREIGN input doc (bob's space) before the home loop
    // activates, so the first derivation reads a real value.
    const bobManager = SharedServerStorageManager.connectTo(server, {
      as: bobSigner,
    });
    const bobRuntime = new Runtime({
      apiUrl: new URL(import.meta.url),
      storageManager: bobManager,
    });
    const bobInput = bobRuntime.getCell<{ n: number }>(
      foreignSpace,
      "x-space-input",
      undefined,
    );
    {
      const tx = bobRuntime.edit();
      bobInput.withTx(tx).set({ n: 1 });
      const committed = await tx.commit().settled;
      expect(committed.error).toBeUndefined();
    }
    await bobRuntime.storageManager.synced();

    // The serving graph: a HOME pattern whose argument is the FOREIGN
    // doc — the home derivation reads across the space boundary
    // (serving-loop.md §3b: reads cross freely; the result commits
    // HOME, protocol.md §2b's derive-from-foreign row).
    onServingRuntime = async (runtime) => {
      const compiled = await runtime.patternManager.compilePattern({
        main: "/main.tsx",
        files: [{
          name: "/main.tsx",
          contents: [
            "import { computed, pattern } from 'commonfabric';",
            "export default pattern<{ n: number }, { total: number }>(",
            "  ({ n }) => ({ total: computed(() => n + 100) }),",
            ");",
          ].join("\n"),
        }],
      }, { space: homeSpace });
      const foreignArgument = runtime.getCell<{ n: number }>(
        foreignSpace,
        "x-space-input",
        undefined,
      );
      const result = runtime.getCell<{ total: number }>(
        homeSpace,
        "x-space-result",
        compiled.resultSchema,
      );
      await foreignArgument.sync();
      await result.sync();
      // Flushed before the run commits, so the replica the commit reads
      // against is current and the commit has nothing to conflict with.
      await runtime.storageManager.synced();
      const tx = runtime.edit();
      runtime.run(tx, compiled, foreignArgument, result);
      const committed = await tx.commit().settled;
      if (committed.error !== undefined) {
        throw new Error(
          `serving pattern run failed: ${committed.error.message}`,
        );
      }
      await runtime.idle();
    };

    // The client's DEMAND on the HOME result activates the home space.
    clientManager = SharedServerStorageManager.connectTo(server, {
      as: aliceSigner,
    });
    clientRuntime = new Runtime({
      apiUrl: new URL(import.meta.url),
      storageManager: clientManager,
    });
    const clientResult = clientRuntime.getCell<{ total: number }>(
      homeSpace,
      "x-space-result",
      undefined,
    );
    const cancel = clientResult.sink(() => {});
    try {
      await waitForCellValue(
        clientRuntime,
        clientResult.key("total"),
        (total: number | undefined) => total === 101,
        { stuckLabel: "the client's total to reach 101" },
      );
      expect(host.spaceServer(homeSpace)?.active).toBe(true);

      // The FOREIGN commit: bob updates his own space. No home input
      // follows — the wake chain (foreign session frames → autonomous
      // scheduler re-run → seal-wake) must start the re-derivation
      // well before the idle window (10 minutes here) expires.
      {
        const tx = bobRuntime.edit();
        bobInput.withTx(tx).set({ n: 2 });
        const committed = await tx.commit().settled;
        expect(committed.error).toBeUndefined();
      }
      await waitForCellValue(
        clientRuntime,
        clientResult.key("total"),
        (total: number | undefined) => total === 102,
        { stuckLabel: "the client's total to reach 102" },
      );
    } finally {
      cancel();
      await bobRuntime.dispose();
      await bobManager.close();
    }
  });

  it("home-space resolution on a serving runtime targets the RUN's demanding identity, never the service identity (builtins.md §5, RULED 2026-08-14)", async () => {
    const manager = SharedServerStorageManager.connectTo(server, {
      as: serviceSigner,
      servingHomeSpace: homeSpace,
    });
    const serving = new Runtime({
      apiUrl: new URL(import.meta.url),
      storageManager: manager,
      servingPosture: true,
      experimental: { serverExecution: true },
    });
    try {
      // A stamped run acting for alice: home space = ALICE's DID space.
      const stamped = serving.edit();
      stampWaveRunContext(stamped, {
        actionId: "wish/test",
        kind: "derivation",
        scopeKeyIdentity: {
          principal: aliceSigner.did(),
          sessionId: "sess-1",
        },
      });
      expect(serving.homeSpacePrincipalFor(stamped)).toBe(aliceSigner.did());
      expect(serving.getHomeSpaceCell(stamped).space).toBe(aliceSigner.did());
      stamped.abort(new Error("test-only"));

      // A handler run's stamped ACTOR resolves the same way.
      const handler = serving.edit();
      stampWaveRunContext(handler, {
        actionId: "handler/test",
        kind: "event-handler",
        eventId: "e-1",
        acting: { user: bobSigner.did(), session: "sess-2" },
      });
      expect(serving.homeSpacePrincipalFor(handler)).toBe(bobSigner.did());
      handler.abort(new Error("test-only"));

      // MIXED carriage (the F6 pin): a handler run on user B's
      // INSTANCE fired by actor A carries both — the instance owner's
      // scopeKeyIdentity wins over the acting pair (builtins.md §5:
      // the run resolves the instance it runs AS, scopes.md §5).
      const mixed = serving.edit();
      stampWaveRunContext(mixed, {
        actionId: "handler/mixed",
        kind: "event-handler",
        eventId: "e-2",
        scopeKeyIdentity: {
          principal: bobSigner.did(),
          sessionId: "sess-b",
        },
        acting: { user: aliceSigner.did(), session: "sess-a" },
      });
      expect(serving.homeSpacePrincipalFor(mixed)).toBe(bobSigner.did());
      mixed.abort(new Error("test-only"));

      // NO demanding identity: undefined, and the cell resolution
      // REFUSES — never the service DID (the lunch-wall trap).
      const unstamped = serving.edit();
      expect(serving.homeSpacePrincipalFor(unstamped)).toBeUndefined();
      expect(() => serving.getHomeSpaceCell(unstamped)).toThrow(
        "per-demanding-identity",
      );
      unstamped.abort(new Error("test-only"));

      // A CLIENT runtime keeps today's behavior: its own user, tx or
      // not.
      const client = new Runtime({
        apiUrl: new URL(import.meta.url),
        storageManager: SharedServerStorageManager.connectTo(server, {
          as: aliceSigner,
        }),
      });
      try {
        expect(client.homeSpacePrincipalFor(undefined)).toBe(
          aliceSigner.did(),
        );
        expect(client.getHomeSpaceCell().space).toBe(aliceSigner.did());
      } finally {
        await client.storageManager.close();
        await client.dispose();
      }
    } finally {
      await serving.dispose();
      await manager.close();
    }
  });

  it("a serving runtime creates an `inSpace` target only for an acting identity, which owns it alone; a client creates one owned by its user (OW31, RULED 2026-08-18)", async () => {
    const manager = SharedServerStorageManager.connectTo(server, {
      as: serviceSigner,
      servingHomeSpace: homeSpace,
    });
    const serving = new Runtime({
      apiUrl: new URL(import.meta.url),
      storageManager: manager,
      servingPosture: true,
      experimental: { serverExecution: true },
    });
    const aclOf = async (space: MemorySpace) =>
      (await server.readDocument(space, `of:${space}`))?.value;
    /**
     * What `name` resolves to in `homeSpace` without suspending, in a run
     * acting for `acting` when that is given.
     */
    const resolvedSync = (runtime: Runtime, name: string, acting?: DID) => {
      const tx = runtime.edit();
      if (acting !== undefined) {
        stampWaveRunContext(tx, {
          actionId: "ow31-resolved-sync",
          kind: "event-handler",
          eventId: "e-ow31-resolved-sync",
          acting: { user: acting, session: "sess-ow31" },
          capabilityRef: "event-consequence:e-ow31-resolved-sync",
        });
      }
      try {
        return runtime.resolveInSpaceNameSync(homeSpace, name, tx);
      } finally {
        tx.abort(new Error("test-only"));
      }
    };
    try {
      // No acting identity: the serving runtime creates no space — a
      // served `.inSpace()` with no actor must never create a
      // service-owned space.
      await expect(serving.createSpace()).rejects.toThrow(
        "no owner was supplied",
      );
      await expect(serving.resolveInSpaceName(homeSpace, "ow31-refusal-probe"))
        .rejects.toThrow("no owner was supplied");
      expect(resolvedSync(serving, "ow31-refusal-probe")).toBeUndefined();

      // With the acting user supplied, the created space is owned by that
      // user and nobody else — the service appears nowhere in its ACL —
      // and the name resolves synchronously from then on (no repeated
      // refusal on the re-run path).
      const did = await serving.resolveInSpaceName(
        homeSpace,
        "ow31-granted-probe",
        { owner: aliceSigner.did() },
      );
      expect(await aclOf(did)).toEqual({ [aliceSigner.did()]: "OWNER" });
      expect(resolvedSync(serving, "ow31-granted-probe", aliceSigner.did()))
        .toBe(did);
      // A run acting for nobody asked for that space, and is not given it.
      expect(resolvedSync(serving, "ow31-granted-probe")).toBeUndefined();

      // A CLIENT runtime with server execution off supplies no owner: the
      // space it creates is owned by its own user. With server execution on
      // a client creates no space; a test below covers that.
      const client = new Runtime({
        apiUrl: new URL(import.meta.url),
        storageManager: SharedServerStorageManager.connectTo(server, {
          as: aliceSigner,
        }),
        experimental: { serverExecution: false },
      });
      try {
        const clientDid = await client.resolveInSpaceName(
          aliceSigner.did(),
          "ow31-client-probe",
        );
        expect(await aclOf(clientDid)).toEqual({
          [aliceSigner.did()]: "OWNER",
        });
      } finally {
        await client.storageManager.close();
        await client.dispose();
      }

      // The RUNNER's owner derivation (review F1 on #6156): the owner comes
      // from the run context's ACTING user ONLY. A context carrying just a
      // demand-supplied scopeKeyIdentity — the resolution scaffolding of a
      // scope-attributed derivation whose acting settles (possibly to
      // none) at the seal — must NOT make that principal the owner: the
      // resolution creates nothing, since a provisioning crossing without
      // acting would be refused carriage-less anyway.
      const resolvePending =
        serving.runner.accessForTestingOnly.resolvePendingSpaceNamesAndRetry;
      const pendingFrame = (name: string) =>
        ({
          space: homeSpace,
          pendingSpaceNames: new Map([[name, undefined]]),
        }) as Frame;
      const scaffolding = serving.edit();
      stampWaveRunContext(scaffolding, {
        actionId: "f1/scaffolding-only",
        kind: "derivation",
        scopeKeyIdentity: {
          principal: aliceSigner.did(),
          sessionId: "sess-f1",
        },
      });
      await expect(
        resolvePending(pendingFrame("ow31-f1-scaffolding"), scaffolding),
      ).rejects.toThrow("this run has none");
      scaffolding.abort(new Error("test-only"));
      expect(resolvedSync(serving, "ow31-f1-scaffolding")).toBeUndefined();

      // With a real ACTING user the same seam resolves and retries, and
      // the space it creates is that user's.
      const actingTx = serving.edit();
      stampWaveRunContext(actingTx, {
        actionId: "f1/acting",
        kind: "event-handler",
        eventId: "e-f1",
        acting: { user: aliceSigner.did(), session: "sess-f1" },
        capabilityRef: "event-consequence:e-f1",
      });
      await expect(
        resolvePending(pendingFrame("ow31-f1-acting"), actingTx),
      ).rejects.toThrow("Resolving in-space target spaces");
      actingTx.abort(new Error("test-only"));
      const actingDid = resolvedSync(
        serving,
        "ow31-f1-acting",
        aliceSigner.did(),
      );
      expect(actingDid === undefined ? undefined : await aclOf(actingDid))
        .toEqual({ [aliceSigner.did()]: "OWNER" });
    } finally {
      await serving.dispose();
      await manager.close();
    }
  });

  it("a serving runtime creates an `inSpace` target with the grants the run names, the acting identity an OWNER whatever they name it", async () => {
    const manager = SharedServerStorageManager.connectTo(server, {
      as: serviceSigner,
      servingHomeSpace: homeSpace,
    });
    const serving = new Runtime({
      apiUrl: new URL(import.meta.url),
      storageManager: manager,
      servingPosture: true,
      experimental: { serverExecution: true },
    });
    const name = "co-owned-probe";
    const grants = {
      [aliceSigner.did()]: "READ",
      [bobSigner.did()]: "OWNER",
    } as const;
    try {
      const actingTx = serving.edit();
      stampWaveRunContext(actingTx, {
        actionId: "co-owned/acting",
        kind: "event-handler",
        eventId: "e-co-owned",
        acting: { user: aliceSigner.did(), session: "sess-co-owned" },
        capabilityRef: "event-consequence:e-co-owned",
      });
      await expect(
        serving.runner.accessForTestingOnly.resolvePendingSpaceNamesAndRetry(
          {
            space: homeSpace,
            pendingSpaceNames: new Map([[name, { grants }]]),
          } as Frame,
          actingTx,
        ),
      ).rejects.toThrow("Resolving in-space target spaces");
      const did = serving.resolveInSpaceNameSync(homeSpace, name, actingTx, {
        grants,
      });
      actingTx.abort(new Error("test-only"));

      expect(did).toBeDefined();
      expect((await server.readDocument(did!, `of:${did}`))?.value).toEqual({
        [aliceSigner.did()]: "OWNER",
        [bobSigner.did()]: "OWNER",
      });
    } finally {
      await serving.dispose();
      await manager.close();
    }
  });

  it("OW31 B4: a provisioning write into a DID nobody created is refused at the accept gate — counted, nothing lands, and the home space keeps serving", async () => {
    // No space has the DID, so no ACL grants the carried actor anything:
    // the crossing refuses action-scoped at accumulation, and the wave
    // carrying the home space's writes is not disturbed.
    host = newHost();
    clientManager = SharedServerStorageManager.connectTo(server, {
      as: aliceSigner,
    });
    clientRuntime = new Runtime({
      apiUrl: new URL(import.meta.url),
      storageManager: clientManager,
    });
    const demandCell = clientRuntime.getCell<{ ping: number }>(
      homeSpace,
      "b4-fail-demand",
      undefined,
    );
    const cancel = demandCell.sink(() => {});
    try {
      await activated(homeSpace);
      expect(servingRuntime).toBeDefined();
      const serving = servingRuntime!;

      const pSigner = await Identity.fromPassphrase("b4 uncreated space");
      const pSpace = pSigner.did() as MemorySpace;
      const uncreated = {
        granted: false,
        reason: `no space has the DID ${pSpace} — a space exists once its ` +
          "genesis ACL commit lands (protocol.md §2b)",
      };
      expect(await server.foreignWriteAuthorityFor(pSpace, aliceSigner.did()))
        .toEqual(uncreated);
      const foreignCell = serving.getCell<{ value: number }>(
        pSpace,
        "b4-fail-provisioned",
        undefined,
      );
      const refusalsBefore = host!.stats().foreignWriteRefusals;
      const tx = serving.edit();
      stampWaveRunContext(tx, {
        actionId: "b4-fail-provision",
        kind: "event-handler",
        eventId: "e-b4-fail",
        acting: { user: aliceSigner.did(), session: "sess-b4f" },
        capabilityRef: "event-consequence:e-b4-fail",
      });
      tx.enableMultiSpaceWrites?.([pSpace, homeSpace]);
      foreignCell.withTx(tx).set({ value: 41 });
      expect((await tx.commit().settled).error?.message ?? "").toContain(
        "holds no structural write grant",
      );
      expect(host!.stats().foreignWriteRefusals).toBe(refusalsBefore + 1);

      // A plain home-space write still commits.
      const homeProbe = serving.getCell<{ value: number }>(
        homeSpace,
        "b4-fail-home-probe",
        undefined,
      );
      const probeTx = serving.edit();
      stampWaveRunContext(probeTx, {
        actionId: "b4-fail-home-probe",
        kind: "bookkeeping",
      });
      homeProbe.withTx(probeTx).set({ value: 7 });
      expect((await probeTx.commit().settled).error).toBeUndefined();
      const homeEngine = await server.engineForSpace(homeSpace);
      const probeId = homeProbe.getAsNormalizedFullLink().id;
      await awaitAdmitted(
        server,
        () => selectDocHead(homeEngine, { id: probeId, scopeKey: "space" }) > 0,
      );

      // Read past that admission, so the refusal is settled: nothing
      // landed in the space, neither a genesis nor data.
      expect(host!.spaceServer(homeSpace)?.active ?? false).toBe(true);
      expect(serverSeq(await server.engineForSpace(pSpace))).toBe(0);
    } finally {
      cancel();
    }
  });

  it("OW31 B4 end-to-end: the SpaceServer's OWN commit step lands a provisioning write into a space the serving runtime created for the acting user (review F6 on #6156)", async () => {
    // Drives the REAL SpaceServer loop (not a hand-built wave): the
    // serving runtime creates the target for the acting user, as a served
    // `.inSpace()` does before its handler re-runs, and a
    // provisioning-shaped tx then seals into the LIVE wave. Its crossing
    // is granted by the space's ACL through the acting user's OWNER, and the
    // data lands behind the genesis the creation wrote.
    host = newHost();
    clientManager = SharedServerStorageManager.connectTo(server, {
      as: aliceSigner,
    });
    clientRuntime = new Runtime({
      apiUrl: new URL(import.meta.url),
      storageManager: clientManager,
    });
    const demandCell = clientRuntime.getCell<{ ping: number }>(
      homeSpace,
      "b4-loop-demand",
      undefined,
    );
    const cancel = demandCell.sink(() => {});
    try {
      await activated(homeSpace);
      expect(servingRuntime).toBeDefined();
      const serving = servingRuntime!;

      const pSpace = await serving.createSpace({ owner: aliceSigner.did() });
      expect(await server.foreignWriteAuthorityFor(pSpace, aliceSigner.did()))
        .toEqual({ granted: true });

      // The provisioning-shaped crossing, sealed into the LIVE wave
      // (the SpaceServer installed the seal destination at activation):
      // acting user + capabilityRef, foreign + home writes — the W3/W4
      // shape of a served `.inSpace()` create.
      const foreignCell = serving.getCell<{ value: number }>(
        pSpace,
        "b4-loop-provisioned",
        undefined,
      );
      const homeCell = serving.getCell<{ value: number }>(
        homeSpace,
        "b4-loop-home-link",
        undefined,
      );
      const tx = serving.edit();
      stampWaveRunContext(tx, {
        actionId: "b4-loop-provision",
        kind: "event-handler",
        eventId: "e-b4-loop",
        acting: { user: aliceSigner.did(), session: "sess-b4" },
        capabilityRef: "event-consequence:e-b4-loop",
      });
      tx.enableMultiSpaceWrites?.([pSpace, homeSpace]);
      foreignCell.withTx(tx).set({ value: 31 });
      homeCell.withTx(tx).set({ value: 32 });
      expect((await tx.commit().settled).error).toBeUndefined();

      const pEngine = await server.engineForSpace(pSpace);
      const provisionedId = foreignCell.getAsNormalizedFullLink().id;
      const provisionedSeq = () =>
        selectDocHead(pEngine, { id: provisionedId, scopeKey: "space" });
      await awaitAdmitted(server, () => provisionedSeq() > 0);
      // Commit #1 IS the ACL, owner = the acting user alone, service
      // nowhere.
      expect(
        selectDocHead(pEngine, { id: `of:${pSpace}`, scopeKey: "space" }),
      ).toBe(1);
      const acl = await server.readDocument(pSpace, `of:${pSpace}`);
      expect(acl?.value).toEqual({ [aliceSigner.did()]: "OWNER" });
      // The data batch rode the delegated admission under the actor. It is
      // read by the commit that wrote the provisioned document, since the
      // serving loop may commit to the new space on its own account first.
      const meta = pEngine.database.prepare(
        `SELECT class, acting_principal FROM "commit" WHERE seq = ?`,
      ).get(provisionedSeq()) as Record<string, string>;
      expect(meta.class).toBe("authored");
      expect(meta.acting_principal).toBe(aliceSigner.did());
    } finally {
      cancel();
    }
  });

  it("OW31 seat S-A: a cross-space compile-cache writeback rides the triggering run's delegated carriage — carriage-less it stays refused (protocol.md §2b; the render-stall §1 class)", async () => {
    host = newHost();

    // Activate the HOME space through a client demand (the ordinary
    // activation path — the wave and the REAL run stamper are then
    // live on the serving runtime).
    clientManager = SharedServerStorageManager.connectTo(server, {
      as: aliceSigner,
    });
    clientRuntime = new Runtime({
      apiUrl: new URL(import.meta.url),
      storageManager: clientManager,
    });
    const demandCell = clientRuntime.getCell<{ ping: number }>(
      homeSpace,
      "sa-demand",
      undefined,
    );
    const cancel = demandCell.sink(() => {});
    try {
      await activated(homeSpace);
      expect(servingRuntime).toBeDefined();
      const serving = servingRuntime!;
      const compiled = await serving.patternManager.compilePattern({
        main: "/sa.tsx",
        files: [{
          name: "/sa.tsx",
          contents: [
            "import { computed, pattern } from 'commonfabric';",
            "export default pattern<{ n: number }, { out: number }>(",
            "  ({ n }) => ({ out: computed(() => n + 1) }),",
            ");",
          ].join("\n"),
        }],
      }, { space: homeSpace });
      await serving.patternManager.flushCompileCacheWrites();

      // The provisioned target: its GENESIS already landed (the B4
      // ordering — a served `.inSpace()` creates it before its handler
      // re-runs), naming the acting user OWNER, with a wildcard WRITE
      // grant its owner added.
      const pSigner = await Identity.fromPassphrase("sa provisioned space");
      const pSpace = pSigner.did() as MemorySpace;
      const pEngine = await server.engineForSpace(pSpace);
      applyCommit(pEngine, {
        sessionId: "sa-genesis",
        space: pSpace,
        principal: pSpace,
        commit: {
          localSeq: 1,
          reads: { confirmed: [], pending: [] },
          operations: [{
            op: "set",
            id: `of:${pSpace}`,
            value: {
              value: { [aliceSigner.did()]: "OWNER", "*": "WRITE" },
            },
          }],
        },
      });

      // CARRIAGE-LESS replication (the pre-fix shape, kept as the
      // fail-closed pin): every writeback into P is refused at the
      // wave's accept gate — the render-stall §1 refusals — and P's
      // store stays at its genesis.
      const refusalsBefore = host!.stats().foreignWriteRefusals;
      serving.patternManager.replicatePatternToSpace(
        compiled,
        pSpace,
        homeSpace,
      );
      await serving.patternManager.flushCompileCacheWrites().catch(() => {});
      await awaitAdmitted(
        server,
        () => host!.stats().foreignWriteRefusals > refusalsBefore,
      );
      expect(selectDocHead(pEngine, { id: `of:${pSpace}`, scopeKey: "space" }))
        .toBe(1);

      // WITH the triggering run's §2b carriage (OW31 seat S-A): the
      // writebacks seal with the acting user + capabilityRef, the
      // accept gate grants via P's ACL, and the program docs land in
      // P's OWN store — the served mirror of the client committing
      // the program under the user's session.
      serving.patternManager.replicatePatternToSpace(
        compiled,
        pSpace,
        homeSpace,
        {
          acting: { user: aliceSigner.did(), session: "sess-sa" },
          capabilityRef: "event-consequence:e-sa",
        },
      );
      await serving.patternManager.flushCompileCacheWrites();
      await awaitAdmitted(server, () => serverSeq(pEngine) > 1);
      const meta = pEngine.database.prepare(
        `SELECT class, acting_principal, capability_ref
         FROM "commit" WHERE seq > 1 ORDER BY seq LIMIT 1`,
      ).get() as Record<string, string>;
      expect(meta.class).toBe("authored");
      expect(meta.acting_principal).toBe(aliceSigner.did());
      expect(meta.capability_ref).toBe("event-consequence:e-sa");
    } finally {
      cancel();
    }
  });

  it("the ruled 3b close carries the §2b delegation across the heal: a delegated replication that failed for SUPPLY parks, and the re-issue a later matching persist record triggers lands in the provisioned space through the accept gate's delegated admission — long after the triggering wave committed (late-carriage admission, the OW45 3b close)", async () => {
    host = newHost();

    // Home space active through a client demand (the S-A shape above).
    clientManager = SharedServerStorageManager.connectTo(server, {
      as: aliceSigner,
    });
    clientRuntime = new Runtime({
      apiUrl: new URL(import.meta.url),
      storageManager: clientManager,
    });
    const demandCell = clientRuntime.getCell<{ ping: number }>(
      homeSpace,
      "lc-demand",
      undefined,
    );
    const cancel = demandCell.sink(() => {});
    try {
      await activated(homeSpace);
      expect(servingRuntime).toBeDefined();
      const serving = servingRuntime!;

      // The pattern OBJECT reaches the serving manager with NO persist it
      // can reach: the CLIENT compiles it into alice's own space (the
      // entry ref rides the module-level side table; the serving
      // manager's fallback map records only ITS OWN persists, so it
      // stays dry for this entry).
      const program = {
        main: "/lc.tsx",
        files: [{
          name: "/lc.tsx",
          contents: [
            "import { computed, pattern } from 'commonfabric';",
            "export default pattern<{ n: number }, { out: number }>(",
            "  ({ n }) => ({ out: computed(() => n + 2) }),",
            ");",
          ].join("\n"),
        }],
      };
      const aliceSpace = aliceSigner.did() as MemorySpace;
      const compiled = await clientRuntime.patternManager.compilePattern(
        program,
        { space: aliceSpace },
      );
      await clientRuntime.patternManager.flushCompileCacheWrites();

      // The provisioned target, genesis already landed (the B4 ordering),
      // with a wildcard WRITE grant its owner added.
      const pSigner = await Identity.fromPassphrase("lc provisioned space");
      const pSpace = pSigner.did() as MemorySpace;
      const pEngine = await server.engineForSpace(pSpace);
      applyCommit(pEngine, {
        sessionId: "lc-genesis",
        space: pSpace,
        principal: pSpace,
        commit: {
          localSeq: 1,
          reads: { confirmed: [], pending: [] },
          operations: [{
            op: "set",
            id: `of:${pSpace}`,
            value: {
              value: { [aliceSigner.did()]: "OWNER", "*": "WRITE" },
            },
          }],
        },
      });

      // The DELEGATED replication out of the DRY home space — the lunch
      // shape (the child replication's origin is the wave's home, and no
      // supplier has persisted there yet). It fails loudly for SUPPLY and
      // PARKS, carrying the §2b delegation with it; nothing lands in P.
      serving.patternManager.replicatePatternToSpace(
        compiled,
        pSpace,
        homeSpace,
        {
          acting: { user: aliceSigner.did(), session: "sess-lc" },
          capabilityRef: "event-consequence:e-lc",
        },
      );
      await serving.patternManager.flushCompileCacheWrites();
      expect(serverSeq(pEngine)).toBe(1);

      // THE SUPPLIER ARRIVES — the serving runtime's own compile into the
      // HOME space (the sidecar/home-env supplier's shape, which records
      // into the parked replication's ORIGIN: a wake filter that skipped
      // fromSpace records would sleep through exactly the observed lunch
      // supplier). The record wakes the park; the re-issue reads the
      // now-supplied home space and writes into P under the ORIGINAL
      // delegated carriage — minutes-later in production, the same
      // admission shape: the accept gate validates completeness, not
      // freshness (engine-wave-sink's §2b row).
      await serving.patternManager.compilePattern(program, {
        space: homeSpace,
      });
      await serving.patternManager.flushCompileCacheWrites();
      await serving.patternManager.flushCompileCacheWrites();
      await awaitAdmitted(server, () => serverSeq(pEngine) > 1);
      const meta = pEngine.database.prepare(
        `SELECT class, acting_principal, capability_ref
         FROM "commit" WHERE seq > 1 ORDER BY seq LIMIT 1`,
      ).get() as Record<string, string>;
      expect(meta.class).toBe("authored");
      expect(meta.acting_principal).toBe(aliceSigner.did());
      expect(meta.capability_ref).toBe("event-consequence:e-lc");
    } finally {
      cancel();
    }
  });

  it("a served run's send to a FOREIGN stream cell crosses via the outbox: LT1's same-space axis is the WAVE's home space, never the sending cell's space (LT1/LT5; events.md §2; protocol.md §2b)", async () => {
    host = newHost();

    // Alice's client demands a home doc so the HOME space activates.
    // The client never touches the FOREIGN space: the foreign stream
    // doc is created ENGINE-DIRECT below, so no session and no
    // admission notice ever reaches the host for that space — it is
    // genuinely INACTIVE until the delivered append, and the
    // activation assertion at the end binds the carries-events
    // admission arm (host.ts #onCommitAdmitted), not a leftover
    // session-open activation. (Probe-verified: with a client session
    // creating the stream doc instead, the pre-send inactive probe
    // below fails — the space is already active before the send.)
    clientManager = SharedServerStorageManager.connectTo(server, {
      as: aliceSigner,
    });
    clientRuntime = new Runtime({
      apiUrl: new URL(import.meta.url),
      storageManager: clientManager,
    });
    const streamDocId = clientRuntime.getCell<unknown>(
      foreignSpace,
      "xspace-send-stream",
      undefined,
    ).getAsNormalizedFullLink().id;
    {
      const fEngine = await server.engineForSpace(foreignSpace);
      applyCommit(fEngine, {
        sessionId: "xspace-setup",
        space: foreignSpace,
        principal: aliceSigner.did(),
        commit: {
          localSeq: 1,
          reads: { confirmed: [], pending: [] },
          operations: [{
            op: "set",
            id: streamDocId,
            value: { schema: { asCell: ["stream"] } } as never,
          }],
        },
      });
    }
    const demandCell = clientRuntime.getCell<{ ping: number }>(
      homeSpace,
      "xspace-send-demand",
      undefined,
    );
    const cancel = demandCell.sink(() => {});
    try {
      await activated(homeSpace);
      expect(servingRuntime).toBeDefined();
      const serving = servingRuntime!;

      // The DIRECT FOREIGN HANDLE shape (a wish-result export's
      // `setName` stream): the sending cell's OWN space IS the foreign
      // target space, so cell.space === resolved.space === FOREIGN.
      // The serving runtime's own foreign read session is
      // service-principal and never activates the space.
      const servingStream = serving.getCell<unknown>(
        foreignSpace,
        "xspace-send-stream",
        { asCell: ["stream"] },
      );
      await servingStream.sync();
      const homeAnchor = serving.getCell<{ n: number }>(
        homeSpace,
        "xspace-send-anchor",
        undefined,
      );

      // The pre-send inactive probe: the foreign space has no
      // SpaceServer yet — what activates it below must therefore be
      // the DELIVERED APPEND, nothing earlier.
      expect(host!.spaceServer(foreignSpace)?.active ?? false).toBe(false);

      // A served event-handler run, HOME-anchored: the run's tx holds
      // the home writer before the handler body sends (the consequenced
      // mark's shape on a real dispatch).
      const tx = serving.edit();
      stampWaveRunContext(tx, {
        actionId: "xspace-send-handler",
        kind: "event-handler",
        eventId: "e-xspace-send",
        acting: { user: aliceSigner.did(), session: "sess-xspace" },
        capabilityRef: "event-consequence:e-xspace-send",
      });
      homeAnchor.withTx(tx).set({ n: 1 });
      // The routing axis under test: the emission's target space is
      // judged against the WAVE's home space, so this foreign-handle
      // send stages the outbox's cross-space append (events.md §2) —
      // never a raw entries write into a second space's writer, which
      // the one-tx-one-space rule refuses (protocol.md §2b).
      servingStream.withTx(tx).send({ hello: "across" });
      expect((await tx.commit().settled).error).toBeUndefined();

      // The outbox delivers the append into the FOREIGN stream's
      // sidecar, firedAt stamped from the CARRIED actor (LT5: the
      // envelope is the producing server's service identity;
      // admissibility and attribution from the validated carriage).
      const fEngine = await server.engineForSpace(foreignSpace);
      const sidecarId = streamEntriesDocId({
        id: servingStream.getAsNormalizedFullLink().id,
        path: [],
      });
      const deliveredEntries = () => {
        const value = readDoc(fEngine, { id: sidecarId })?.value as
          | StreamEventsDocValue
          | undefined;
        return (value?.entries ?? []).filter((entry) =>
          entry.firedAt?.user === aliceSigner.did()
        );
      };
      await awaitAdmitted(server, () => deliveredEntries().length > 0);
      // EXACTLY ONE delivery (the eventId dedupe holds), carrying the
      // full LT5/LT6 identity: the acting session travels with the
      // acting user.
      expect(deliveredEntries().length).toBe(1);
      expect(deliveredEntries()[0].firedAt?.session).toBe("sess-xspace");
      // The delivered append is an AUTHORED admission carrying an
      // event: the arrival activates the target space's own serving
      // loop (serving-loop.md §1's event-append criterion; the
      // carries-events arm activates even with no client session) —
      // the single deriver that consequences it (protocol.md §2b's
      // derived-into-foreign FORBIDDEN row stays intact).
      await activated(foreignSpace);
      // A later observation point (post-activation): the delivery is
      // STILL exactly one entry — no duplicate landed behind the first
      // probe.
      expect(deliveredEntries().length).toBe(1);
    } finally {
      cancel();
    }
  });

  it("OW31 read posture under enforce: a serving manager reads an OWNER-ONLY home space through the acting-as-owner binding; a non-serving manager as the same identity is denied", async () => {
    const enforceServer = new MemoryV2Server.Server({
      namesInstances: namesInstancesByDefault,
      subscriptionRefreshDelayMs: 0,
      authorizeSessionOpen: authorizeLoopbackSessionOpen,
      sessionOpenAuth: TEST_MEMORY_SERVER_AUTH.sessionOpenAuth,
      acl: {
        mode: "enforce",
        // The OW31 posture: the process identity is DELEGATING, never
        // OWNER-class.
        delegatingDids: [serviceSigner.did()],
      },
    });
    const aliceHome = aliceSigner.did() as MemorySpace;
    // Alice's own client claims her home space privately (the home-arm
    // genesis: principal === space, owner-only ACL — no wildcard).
    const aliceManager = SharedServerStorageManager.connectTo(enforceServer, {
      as: aliceSigner,
    });
    const aliceRuntime = new Runtime({
      apiUrl: new URL(import.meta.url),
      storageManager: aliceManager,
    });
    try {
      const acl = new ACLManager(aliceRuntime, aliceHome);
      await acl.set(aliceSigner.did(), "OWNER");
      await aliceRuntime.storageManager.synced();

      // The SERVING manager (the loopback plane): its mounts carry the
      // acting-as-owner binding, so its session on alice's OWNER-ONLY
      // home space opens and reads AS ALICE — the R2 shape that failed
      // `lacks READ` under the removed blanket.
      const servingManager = SharedServerStorageManager.connectTo(
        enforceServer,
        {
          as: serviceSigner,
          servingHomeSpace: homeSpace,
        },
      );
      try {
        const sync = await servingManager.open(aliceHome).sync(
          `of:${aliceHome}` as URI,
        );
        expect(sync.error).toBeUndefined();
      } finally {
        await servingManager.close();
      }

      // The same identity WITHOUT the serving marker (the toolshed's own
      // non-serving runtimes): no binding, envelope-only — denied. The
      // retired blanket stays retired.
      const plainManager = SharedServerStorageManager.connectTo(
        enforceServer,
        { as: serviceSigner },
      );
      try {
        const denied = await plainManager.open(aliceHome).sync(
          `of:${aliceHome}` as URI,
        );
        expect(denied.error).toBeDefined();
      } finally {
        await plainManager.close();
      }
    } finally {
      await aliceRuntime.dispose();
      await aliceManager.close();
      await enforceServer.close();
    }
  });

  it("the activation foreign re-mark judges recorded foreign inputs against their OWN space's head (serving-loop.md §6 step 2; the F5 pin)", async () => {
    // The re-mark's activation arm fail-degrades to a warn by design
    // (recovery correctness rides recompute-on-demand), so a breakage
    // is invisible there — the decision helper carries the test
    // surface: rows behind their foreign head re-mark, rows AT head do
    // not, home-scan findings are not double-added, and only foreign
    // rows are selected at all.
    const homeEngine = await server.engineForSpace(homeSpace);

    // A real foreign doc with a real head: bob writes it twice.
    const bobManager = SharedServerStorageManager.connectTo(server, {
      as: bobSigner,
    });
    const bobRuntime = new Runtime({
      apiUrl: new URL(import.meta.url),
      storageManager: bobManager,
    });
    try {
      const doc = bobRuntime.getCell<{ n: number }>(
        foreignSpace,
        "f5-foreign-input",
        undefined,
      );
      {
        const tx = bobRuntime.edit();
        doc.withTx(tx).set({ n: 1 });
        expect((await tx.commit().settled).error).toBeUndefined();
      }
      await bobRuntime.storageManager.synced();
      const docId = doc.getAsNormalizedFullLink().id;
      const foreignEngine = await server.engineForSpace(foreignSpace);
      const headAtRead = selectDocHead(foreignEngine, {
        id: docId,
        scopeKey: "space",
      });
      expect(headAtRead).toBeGreaterThan(0);

      // Recorded basis rows on the HOME engine: action-current read the
      // doc at its current head; action-behind at head-1; action-covered
      // is already in the home scan's stale set; action-home reads only
      // a home entity (never selected as foreign).
      const scope = { branch: "", space: homeSpace };
      replaceSchedulerBasisRows(homeEngine, {
        ...scope,
        action: "action-current",
        actionScopeKey: "space",
        rows: [{
          entitySpace: foreignSpace,
          entity: docId,
          entityScopeKey: "space",
          seq: headAtRead,
        }],
      });
      replaceSchedulerBasisRows(homeEngine, {
        ...scope,
        action: "action-behind",
        actionScopeKey: "space",
        rows: [{
          entitySpace: foreignSpace,
          entity: docId,
          entityScopeKey: "space",
          seq: headAtRead - 1,
        }],
      });
      replaceSchedulerBasisRows(homeEngine, {
        ...scope,
        action: "action-covered",
        actionScopeKey: "space",
        rows: [{
          entitySpace: foreignSpace,
          entity: docId,
          entityScopeKey: "space",
          seq: headAtRead - 1,
        }],
      });
      replaceSchedulerBasisRows(homeEngine, {
        ...scope,
        action: "action-home",
        actionScopeKey: "space",
        rows: [{
          entitySpace: homeSpace,
          entity: "of:f5-home-entity",
          entityScopeKey: "space",
          seq: 1,
        }],
      });

      // Only foreign rows are selected, all of them.
      const foreignRows = selectForeignBasisRows(homeEngine, scope);
      expect(foreignRows.map((row) => row.action).sort()).toEqual([
        "action-behind",
        "action-covered",
        "action-current",
      ]);

      const engineFor = (s: MemorySpace) => server.engineForSpace(s);

      // At-head rows do NOT re-mark; behind rows DO; home-scan-covered
      // rows are not double-added.
      expect(
        await selectForeignStaleInstances(homeEngine, scope, engineFor, [
          { action: "action-covered", actionScopeKey: "space" },
        ]),
      ).toEqual([{ action: "action-behind", actionScopeKey: "space" }]);

      // A foreign space another server holds (serving-loop.md §2, "A space
      // at a host the launch names") is judged without opening an engine of
      // it here: every instance that read it, and is not already stale, is.
      expect(
        await selectForeignStaleInstances(
          homeEngine,
          scope,
          (s) => Promise.reject(new Error(`opened an engine of ${s}`)),
          [{ action: "action-covered", actionScopeKey: "space" }],
          (s) => s === foreignSpace,
        ),
      ).toEqual([
        { action: "action-behind", actionScopeKey: "space" },
        { action: "action-current", actionScopeKey: "space" },
      ]);

      // The foreign head MOVES (bob writes again): the at-head row is
      // now behind and re-marks — the park → foreign-move → reactivate
      // schedule's decision, judged against the foreign engine.
      {
        const tx = bobRuntime.edit();
        doc.withTx(tx).set({ n: 2 });
        expect((await tx.commit().settled).error).toBeUndefined();
      }
      await bobRuntime.storageManager.synced();
      expect(
        selectDocHead(foreignEngine, { id: docId, scopeKey: "space" }),
      ).toBeGreaterThan(headAtRead);
      expect(
        await selectForeignStaleInstances(homeEngine, scope, engineFor, [
          { action: "action-covered", actionScopeKey: "space" },
        ]),
      ).toEqual([
        { action: "action-behind", actionScopeKey: "space" },
        { action: "action-current", actionScopeKey: "space" },
      ]);
    } finally {
      await bobRuntime.dispose();
      await bobManager.close();
    }
  });

  it("a foreign space whose engine cannot resolve fails ONLY its contributions — the home space keeps serving instead of parking (protocol.md §2b; the F1b fix)", async () => {
    // Pre-fix, #resolveForeignEngines was awaited un-caught in the
    // commit step: ONE unresolvable foreign target threw out of the
    // cycle — loop-failed → park + backoff for the whole HOME space,
    // the exact outage class the RULED accumulation refusal exists to
    // prevent. The failure must be action-scoped: the crossing's own
    // contribution withdraws (counted), everything else commits.
    const badSigner = await Identity.fromPassphrase("x-space bad engine");
    const badSpace = badSigner.did() as MemorySpace;
    const proxiedServer = new Proxy(server, {
      get(target, prop) {
        if (prop === "engineForSpace") {
          return (s: string) =>
            s === badSpace
              ? Promise.reject(new Error("engine open failed (test)"))
              : target.engineForSpace(s);
        }
        const value = Reflect.get(target, prop);
        return typeof value === "function" ? value.bind(target) : value;
      },
    }) as MemoryV2Server.Server;

    host = new ExecutorHost({
      server: proxiedServer,
      serviceIdentity: serviceSigner.did(),
      createRuntime: async (space) => {
        const manager = SharedServerStorageManager.connectTo(server, {
          as: serviceSigner,
          servingHomeSpace: space,
        });
        const runtime = new Runtime({
          apiUrl: new URL(import.meta.url),
          storageManager: manager,
          servingPosture: true,
          experimental: { serverExecution: true },
        });
        servingRuntime = runtime;
        await onServingRuntime?.(runtime);
        return {
          runtime,
          dispose: async () => {
            await runtime.dispose();
            await manager.close();
          },
        };
      },
      policy: { flushDeadlineMs: 2_000, idleParkMs: 600_000 },
    });

    // A served home derivation whose input the client can move — the
    // "everything else" that must keep committing.
    onServingRuntime = async (runtime) => {
      const compiled = await runtime.patternManager.compilePattern({
        main: "/main.tsx",
        files: [{
          name: "/main.tsx",
          contents: [
            "import { computed, pattern } from 'commonfabric';",
            "export default pattern<{ n: number }, { total: number }>(",
            "  ({ n }) => ({ total: computed(() => n + 500) }),",
            ");",
          ].join("\n"),
        }],
      }, { space: homeSpace });
      const argument = runtime.getCell<{ n: number }>(
        homeSpace,
        "f1b-arg",
        undefined,
      );
      const result = runtime.getCell<{ total: number }>(
        homeSpace,
        "f1b-result",
        compiled.resultSchema,
      );
      await argument.sync();
      await result.sync();
      // Flushed before the run commits, so the replica the commit reads
      // against is current and the commit has nothing to conflict with.
      await runtime.storageManager.synced();
      const tx = runtime.edit();
      runtime.run(tx, compiled, argument, result);
      const committed = await tx.commit().settled;
      if (committed.error !== undefined) {
        throw new Error(
          `serving pattern run failed: ${committed.error.message}`,
        );
      }
      await runtime.idle();
    };

    clientManager = SharedServerStorageManager.connectTo(server, {
      as: aliceSigner,
    });
    clientRuntime = new Runtime({
      apiUrl: new URL(import.meta.url),
      storageManager: clientManager,
    });
    {
      const tx = clientRuntime.edit();
      clientRuntime.getCell<{ n: number }>(homeSpace, "f1b-arg", undefined, tx)
        .set({ n: 1 });
      const committed = await tx.commit().settled;
      expect(committed.error).toBeUndefined();
    }
    const clientResult = clientRuntime.getCell<{ total: number }>(
      homeSpace,
      "f1b-result",
      undefined,
    );
    const cancel = clientResult.sink(() => {});
    try {
      await waitForCellValue(
        clientRuntime,
        clientResult.key("total"),
        (total: number | undefined) => total === 501,
        { stuckLabel: "the client's total to reach 501" },
      );
      expect(host.spaceServer(homeSpace)?.active).toBe(true);

      // The misdirected crossing: full §2b carriage and a grant from the
      // target's own ACL, which the accept gate reads from the server
      // directly — and the target's engine cannot open at the commit step.
      applyCommit(await server.engineForSpace(badSpace), {
        sessionId: "f1b-genesis",
        space: badSpace,
        principal: badSpace,
        commit: {
          localSeq: 1,
          reads: { confirmed: [], pending: [] },
          operations: [{
            op: "set",
            id: `of:${badSpace}`,
            value: { value: { [aliceSigner.did()]: "OWNER" } },
          }],
        },
      });
      const serving = servingRuntime!;
      const badTx = serving.edit();
      stampWaveRunContext(badTx, {
        actionId: "provision-into-bad-space",
        kind: "event-handler",
        eventId: "e-bad-space",
        acting: { user: aliceSigner.did(), session: "sess-bad" },
        capabilityRef: "cap:test-grant",
      });
      serving.getCell<{ value: number }>(
        badSpace,
        "f1b-bad-doc",
        undefined,
        badTx,
      ).set({ value: 1 });
      const badCommit = await badTx.commit().settled;
      // Accepted into the wave (the gate admits it) — the failure is
      // decided at the commit step's engine resolution.
      expect(badCommit.error).toBeUndefined();

      // The home space must KEEP SERVING: the client moves the input
      // and the served derivation lands in a wave that also had to
      // resolve (and isolate) the bad foreign target.
      {
        const tx = clientRuntime.edit();
        clientRuntime.getCell<{ n: number }>(
          homeSpace,
          "f1b-arg",
          undefined,
          tx,
        ).set({ n: 2 });
        const committed = await tx.commit().settled;
        expect(committed.error).toBeUndefined();
      }
      await waitForCellValue(
        clientRuntime,
        clientResult.key("total"),
        (total: number | undefined) => total === 502,
        { stuckLabel: "the client's total to reach 502" },
      );
      expect(host.spaceServer(homeSpace)?.active).toBe(true);
      await awaitAdmitted(
        server,
        () => host!.stats().foreignEngineFailures >= 1,
      );
    } finally {
      cancel();
    }
  });

  it("foreignWriteAuthorityFor: the structural grant supply — the target's own ACL, fail-closed otherwise, a space with no store (non-creating probe) included, and nothing for being the space's DID (protocol.md §2b; the F1 fix)", async () => {
    const aliceDid = aliceSigner.did();
    const bobDid = bobSigner.did();

    // A well-formed DID no store holds is a space nobody created...
    const freshSigner = await Identity.fromPassphrase(
      "x-space fresh provision target",
    );
    const fresh = freshSigner.did();
    const uncreated = {
      granted: false,
      reason: `no space has the DID ${fresh} — a space exists once its ` +
        "genesis ACL commit lands (protocol.md §2b)",
    };
    expect(await server.foreignWriteAuthorityFor(fresh, aliceDid)).toEqual(
      uncreated,
    );
    // ...and the probe itself must NOT create the store: a second probe
    // still finds none (had the first probe materialized it, this would
    // now be exists-with-no-ACL).
    expect(await server.foreignWriteAuthorityFor(fresh, bobDid)).toEqual(
      uncreated,
    );

    // A malformed space name never resolves (or provisions) a store —
    // the F1c arbitrary-store-creation arm.
    const garbage = await server.foreignWriteAuthorityFor(
      "junk-not-a-space",
      aliceDid,
    );
    expect(garbage.granted).toBe(false);
    // No acting principal: refused outright.
    expect(
      (await server.foreignWriteAuthorityFor(fresh, undefined)).granted,
    ).toBe(false);

    // An EXISTING space with no ACL document fails closed on the
    // serving plane (the client path's populated-legacy compat arm is
    // a rollout accommodation, not a grant).
    await server.engineForSpace(foreignSpace);
    const noAcl = await server.foreignWriteAuthorityFor(
      foreignSpace,
      aliceDid,
    );
    expect(noAcl.granted).toBe(false);
    // ...for the space's own DID too: being the space's identity grants
    // nothing by itself.
    expect(
      (await server.foreignWriteAuthorityFor(foreignSpace, foreignSpace))
        .granted,
    ).toBe(false);

    // The target's OWN ACL document is a real grant: bob grants alice
    // WRITE on bob's space; carol (no row, no wildcard) stays refused.
    const bobManager = SharedServerStorageManager.connectTo(server, {
      as: bobSigner,
    });
    const bobRuntime = new Runtime({
      apiUrl: new URL(import.meta.url),
      storageManager: bobManager,
    });
    try {
      const acl = new ACLManager(bobRuntime, bobDid);
      await acl.set(bobDid, "OWNER");
      await acl.set(aliceDid, "WRITE");
      await bobRuntime.storageManager.synced();
      expect(await server.foreignWriteAuthorityFor(bobDid, aliceDid)).toEqual(
        { granted: true },
      );
      // Bob's own home space grants bob through the OWNER entry its ACL
      // names, like any other grant.
      expect(await server.foreignWriteAuthorityFor(bobDid, bobDid)).toEqual(
        { granted: true },
      );
      const carolSigner = await Identity.fromPassphrase("x-space carol");
      const carol = await server.foreignWriteAuthorityFor(
        bobDid,
        carolSigner.did(),
      );
      expect(carol.granted).toBe(false);
    } finally {
      await bobRuntime.dispose();
      await bobManager.close();
    }
  });

  it("two demanders on one wish node get their OWN sidecar surfaces — no cross-user mixing (builtins.md §5; the F2 fix)", async () => {
    // The mixed-demand schedule the phase exists to serve: the scheduler
    // runs demanded instances over ONE singular wish node (same Action
    // closure, per-instance stamped txs — scheduler/run.ts), so the
    // builtin's per-node sidecar caches MUST key per demanding identity.
    // Pre-fix, demander #2 reused demander #1's create-surface result
    // cell and clobbered the shared pending input — cross-user mixing in
    // both directions.
    const manager = SharedServerStorageManager.connectTo(server, {
      as: serviceSigner,
      servingHomeSpace: homeSpace,
    });
    const serving = new Runtime({
      apiUrl: new URL(import.meta.url),
      storageManager: manager,
      servingPosture: true,
      experimental: { serverExecution: true },
    });

    // Seed BOTH users' home spaces: a defaultPattern link with no
    // profiles, so a #profile wish falls to the create surface.
    const seedHome = async (signer: Identity) => {
      const did = signer.did() as MemorySpace;
      const m = SharedServerStorageManager.connectTo(server, { as: signer });
      const r = new Runtime({
        apiUrl: new URL(import.meta.url),
        storageManager: m,
      });
      const tx = r.edit();
      const homeCell = r.getCell(did, did, spaceCellSchema, tx);
      const defaultCell = r.getCell(
        did,
        "x-space-home-default",
        undefined,
        tx,
      );
      defaultCell.set({ profiles: [] });
      (homeCell as Cell<Record<string, unknown>>).key("defaultPattern").set(
        defaultCell as never,
      );
      const committed = await tx.commit().settled;
      expect(committed.error).toBeUndefined();
      await r.storageManager.synced();
      await r.dispose();
      await m.close();
      return did;
    };
    const aliceDid = await seedHome(aliceSigner);
    const bobDid = await seedHome(bobSigner);

    // Serve the profile-create surface through a gated fetch stub: the test
    // controls when its source resolves, so both demanders run while the open
    // is pending — the exact schedule that clobbered the shared input holder.
    const sidecarSource = [
      "import { pattern } from 'commonfabric';",
      "export default pattern<{ profiles: unknown }, { echo: unknown }>(",
      "  ({ profiles }) => ({ echo: profiles }),",
      ");",
    ].join("\n");
    const sidecarIdentity = await resolveEntryIdentity(
      SIDECAR_ROUTE,
      () => Promise.resolve(sidecarSource),
    );
    const gate = Promise.withResolvers<void>();
    const originalFetch = globalThis.fetch;
    globalThis.fetch = (async (input: Request | URL | string) => {
      const url = new URL(input instanceof Request ? input.url : String(input));
      if (url.pathname === SIDECAR_ROUTE) {
        if (url.searchParams.has("identity")) {
          return new Response(sidecarIdentity, { status: 200 });
        }
        await gate.promise;
        return new Response(sidecarSource, { status: 200 });
      }
      return new Response("not found", { status: 404 });
    }) as typeof fetch;

    const cancels: (() => void)[] = [];
    try {
      // Preload the foreign home docs into the serving runtime (wish
      // reads are synchronous; the scheduler's re-trigger is not driven
      // in this direct-drive test).
      for (const did of [aliceDid, bobDid]) {
        const home = serving.getCell(did, did, spaceCellSchema);
        await home.sync();
        await (home as Cell<Record<string, unknown>>).key("defaultPattern")
          .resolveAsCell().sync();
      }

      // The wish node: ONE inputs cell, ONE parent, ONE cause — the
      // singular node — driven directly with per-demander stamped txs.
      const seedTx = serving.edit();
      const inputsCell = serving.getCell<{ query: string }>(
        homeSpace,
        "x-space-wish-inputs",
        undefined,
        seedTx,
      );
      inputsCell.set({ query: "#profile" });
      const parentCell = serving.getCell<Record<string, unknown>>(
        homeSpace,
        "x-space-wish-parent",
        undefined,
        seedTx,
      );
      const causeCell = serving.getCell<Record<string, unknown>>(
        homeSpace,
        "x-space-wish-cause",
        undefined,
        seedTx,
      );
      const seedCommitted = await seedTx.commit().settled;
      expect(seedCommitted.error).toBeUndefined();

      const sent: {
        user: string;
        tx: IExtendedStorageTransaction;
        state: Cell<unknown>;
      }[] = [];
      const action = wishBuiltin(
        inputsCell as never,
        (tx, result) => {
          sent.push({
            user: "pending",
            tx,
            state: result as Cell<unknown>,
          });
        },
        (cancel) => cancels.push(cancel),
        [causeCell as never],
        parentCell as never,
        serving,
      );

      const runAs = async (
        principal: string,
        sessionId: string,
        actionId: string,
      ): Promise<Cell<unknown>> => {
        const tx = serving.edit();
        stampWaveRunContext(tx, {
          actionId,
          kind: "derivation",
          scopeKeyIdentity: { principal, sessionId },
          acting: { user: principal, session: sessionId },
        });
        sent.length = 0;
        action.action(tx);
        expect(sent.length).toBe(1);
        const state = sent[0].state;
        const sidecar = state.key(UI as never).key("props").key("$cell")
          .resolveAsCell();
        const committed = await tx.commit().settled;
        expect(committed.error).toBeUndefined();
        return sidecar;
      };

      // Alice's instance runs first (fetch pending), then bob's.
      const aliceSidecar = await runAs(aliceDid, "sess-a", "wish/x-a");
      const bobSidecar = await runAs(bobDid, "sess-b", "wish/x-b");

      // Demander #2 must get their OWN create surface, not demander
      // #1's cell (pre-fix: the closure cache short-circuited on the
      // first demander's cell — bob typed into alice's surface).
      expect(bobSidecar.sourceURI).not.toBe(aliceSidecar.sourceURI);

      // Release the pattern fetch: each pending launch must run ITS OWN
      // demander's input into ITS OWN cell (pre-fix: the shared input
      // holder was clobbered with bob's home link, and alice's pending
      // launch ran bob's input into alice's cell).
      gate.resolve();
      // The landed echo resolves through the run's input `profiles`
      // link into the DEMANDER's home space; before the run lands the
      // key is unset and resolves within the served space.
      const echoSpaceOf = (sidecar: Cell<unknown>): string | undefined => {
        try {
          const echo = (sidecar as Cell<Record<string, unknown>>)
            .key("echo").resolveAsCell();
          const link = echo.getAsNormalizedFullLink();
          return link.space === homeSpace ? undefined : link.space;
        } catch {
          return undefined;
        }
      };
      await awaitAdmitted(
        server,
        () =>
          echoSpaceOf(aliceSidecar) !== undefined &&
          echoSpaceOf(bobSidecar) !== undefined,
      );
      expect(echoSpaceOf(aliceSidecar)).toBe(aliceDid);
      expect(echoSpaceOf(bobSidecar)).toBe(bobDid);
    } finally {
      gate.resolve();
      globalThis.fetch = originalFetch;
      for (const cancel of cancels) cancel();
      await serving.idle();
      await serving.dispose();
      await manager.close();
    }
  });

  it("a wish sidecar's OWN actions are demanded through the wish's OWNING piece root (fan-out stage B, design §B4 / the panel's Lens 5): the served per-user wish child runs as the outer root's demanders, never as the service identity", async () => {
    // The sidecar demand-root chain (`builtins/wish.ts` `sidecarRunOptions`
    // → `RunnerRunOptions.parentPieceRootId`, the map/filter/flatMap
    // shape): a sidecar piece is instantiated by the wish's run with its
    // OWN result doc as piece root, which no client watches — chained to
    // the wish's owning piece, its actions are demanded through the OUTER
    // root and run as that root's demanders. Cut the chain (mutation
    // MWISH: `sidecarRunOptions = {}`) and the sidecar's actions resolve
    // NO demanders and fall to the wave-level (service) identity — the
    // scoped state of a served `#profile` create surface keyed under the
    // service, unread by anyone.
    //
    // Harness: the F2 test's direct drive above (a serving runtime, the
    // wish node run per demander with stamped txs) plus the run-supply
    // seam `executor-run-supply.test.ts` pins the nested / list-builtin
    // chains with — a pass-through seal destination whose stamper records
    // every scheduler run's demanded identity and whose demander resolver
    // knows ONLY the outer (wish parent) root. Real clock: the sidecar's
    // fetch → compile → run continuation must actually land. Derivations
    // are pull-based (serving-loop.md §1: the sink is the demand), so the
    // test PULLS each sidecar's result — the client's read-through of the
    // served surface — to run them.
    //
    // NOT pinned (flagged in the register, OW29's row): whether a
    // per-demander sidecar's instance SET is exactly its own demander or
    // every demander of the outer root — the assertions hold under either.
    const manager = SharedServerStorageManager.connectTo(server, {
      as: serviceSigner,
      servingHomeSpace: homeSpace,
    });
    const serving = new Runtime({
      apiUrl: new URL(import.meta.url),
      storageManager: manager,
      servingPosture: true,
      experimental: { serverExecution: true },
    });

    // Both users' home spaces: a defaultPattern link with no profiles, so
    // a #profile wish falls to the create surface (the sidecar).
    const seedHome = async (signer: Identity) => {
      const did = signer.did() as MemorySpace;
      const m = SharedServerStorageManager.connectTo(server, { as: signer });
      const r = new Runtime({
        apiUrl: new URL(import.meta.url),
        storageManager: m,
      });
      const tx = r.edit();
      const homeCell = r.getCell(did, did, spaceCellSchema, tx);
      const defaultCell = r.getCell(
        did,
        "x-space-chain-home-default",
        undefined,
        tx,
      );
      defaultCell.set({ profiles: [] });
      (homeCell as Cell<Record<string, unknown>>).key("defaultPattern").set(
        defaultCell as never,
      );
      const committed = await tx.commit().settled;
      expect(committed.error).toBeUndefined();
      await r.storageManager.synced();
      await r.dispose();
      await m.close();
      return did;
    };
    const aliceDid = await seedHome(aliceSigner);
    const bobDid = await seedHome(bobSigner);
    const alice = { principal: aliceDid, sessionId: "sess-a" as never };
    const bob = { principal: bobDid, sessionId: "sess-b" as never };

    // The sidecar SOURCE: a derivation that reads a per-user slot of the
    // sidecar's own argument (the ordinary PerUser shape — reading it is
    // what narrows the node to user scope, D11: learned by running).
    const sidecarSource = [
      "import { computed, pattern, PerUser, Writable } from 'commonfabric';",
      "type Mine = Writable<number | undefined>;",
      "export default pattern<{ profiles: unknown; mine?: PerUser<Mine> }, { echo: unknown; probe: number }>(",
      "  ({ profiles, mine }) => ({ echo: profiles, probe: computed(() => 1 + ((mine!.get() as number | undefined) ?? 0)) }),",
      ");",
    ].join("\n");
    const sidecarIdentity = await resolveEntryIdentity(
      SIDECAR_ROUTE,
      () => Promise.resolve(sidecarSource),
    );
    const originalFetch = globalThis.fetch;
    globalThis.fetch = ((input: Request | URL | string) => {
      const url = new URL(input instanceof Request ? input.url : String(input));
      if (url.pathname === SIDECAR_ROUTE) {
        return Promise.resolve(
          new Response(
            url.searchParams.has("identity") ? sidecarIdentity : sidecarSource,
            { status: 200 },
          ),
        );
      }
      return Promise.resolve(new Response("not found", { status: 404 }));
    }) as typeof fetch;

    const cancels: (() => void)[] = [];
    try {
      for (const did of [aliceDid, bobDid]) {
        const home = serving.getCell(did, did, spaceCellSchema);
        await home.sync();
        await (home as Cell<Record<string, unknown>>).key("defaultPattern")
          .resolveAsCell().sync();
      }

      const seedTx = serving.edit();
      const inputsCell = serving.getCell<{ query: string }>(
        homeSpace,
        "x-space-chain-wish-inputs",
        undefined,
        seedTx,
      );
      inputsCell.set({ query: "#profile" });
      // The wish's OWNING piece root — what a client watches, and the
      // root `sidecarRunOptions` chains the sidecar to.
      const parentCell = serving.getCell<Record<string, unknown>>(
        homeSpace,
        "x-space-chain-wish-parent",
        undefined,
        seedTx,
      );
      const parentRootId = parentCell.getAsNormalizedFullLink().id;
      const causeCell = serving.getCell<Record<string, unknown>>(
        homeSpace,
        "x-space-chain-wish-cause",
        undefined,
        seedTx,
      );
      const seedCommitted = await seedTx.commit().settled;
      expect(seedCommitted.error).toBeUndefined();

      // The run-supply seam: every scheduler run's stamp (its demanded
      // identity; undefined = the wave-level service fallback) and every
      // demander query. The registry knows ONLY the outer root.
      const stamped: ServerRunInfo[] = [];
      const resolverQueries: string[][] = [];
      serving.installSealDestination(
        { seal: (tx: IExtendedStorageTransaction) => tx.tx.commit().settled },
        {
          runStamper: (tx, info) => {
            stamped.push(info);
            stampWaveRunContext(tx, {
              actionId: info.actionId,
              kind: info.kind,
              ...(info.scopeKeyIdentity !== undefined
                ? { scopeKeyIdentity: info.scopeKeyIdentity }
                : {}),
              ...(info.actionScopeKey !== undefined
                ? { actionScopeKey: info.actionScopeKey }
                : {}),
            });
          },
          runDemanderResolver: (pieceRootIds) => {
            resolverQueries.push([...pieceRootIds]);
            return pieceRootIds.includes(parentRootId) ? [alice, bob] : [];
          },
        },
      );

      const sent: { tx: IExtendedStorageTransaction; state: Cell<unknown> }[] =
        [];
      const action = wishBuiltin(
        inputsCell as never,
        (tx, result) => {
          sent.push({ tx, state: result as Cell<unknown> });
        },
        (cancel) => cancels.push(cancel),
        [causeCell as never],
        parentCell as never,
        serving,
      );
      const runAs = async (
        principal: string,
        sessionId: string,
        actionId: string,
      ): Promise<Cell<unknown>> => {
        const tx = serving.edit();
        stampWaveRunContext(tx, {
          actionId,
          kind: "derivation",
          scopeKeyIdentity: { principal, sessionId },
          acting: { user: principal, session: sessionId },
        });
        sent.length = 0;
        action.action(tx);
        expect(sent.length).toBe(1);
        const sidecar = sent[0].state.key(UI as never).key("props").key("$cell")
          .resolveAsCell();
        const committed = await tx.commit().settled;
        expect(committed.error).toBeUndefined();
        return sidecar;
      };
      // Each demander's wish run launches THAT demander's create surface
      // (the F2 slots): two sidecar pieces, each chained to the outer root.
      const aliceSidecar = await runAs(aliceDid, "sess-a", "wish/x-chain-a");
      const bobSidecar = await runAs(bobDid, "sess-b", "wish/x-chain-b");

      // The sidecar's derivation (`computed` lifts to a `__cfLift_*`
      // derivation) — the runs the stamper saw, with each run's demanded
      // principal.
      const sidecarDerivations = () =>
        stamped.filter((info) =>
          info.kind === "derivation" &&
          (info.actionId.includes("__cfLift") ||
            info.actionId.includes("computed"))
        );
      const sidecarPrincipals = () =>
        sidecarDerivations().map((info) => info.scopeKeyIdentity?.principal);
      // Both sidecar pieces instantiated (the fetch → compile → run
      // continuation landed): the piece's setup-time `echo` link resolves
      // through the run's input `profiles` into the DEMANDER's home space;
      // before the run lands the key is unset and resolves within the
      // served space (the F2 test's idiom).
      const landed = (sidecar: Cell<unknown>): boolean => {
        try {
          const echo = (sidecar as Cell<Record<string, unknown>>)
            .key("echo").resolveAsCell();
          return echo.getAsNormalizedFullLink().space !== homeSpace;
        } catch {
          return false;
        }
      };
      await awaitAdmitted(
        server,
        () => landed(aliceSidecar) && landed(bobSidecar),
      );
      // The DEMAND (serving-loop.md §1's pull-based laziness): the
      // client's read-through of each served surface. The pull runs the
      // sidecar's derivation through the scheduler — the run supply
      // resolves its instances from the demand roots.
      await Promise.all([aliceSidecar.pull(), bobSidecar.pull()]);
      await awaitAdmitted(server, () => {
        const principals = new Set(sidecarPrincipals());
        return sidecarDerivations().length >= 2 &&
          (principals.has(undefined) ||
            (principals.has(aliceDid) && principals.has(bobDid)));
      });
      await serving.idle();
      const runs = sidecarDerivations();
      const principals = sidecarPrincipals();

      // 1. The chain: the sidecar's actions were resolved THROUGH the
      //    outer root — a demander query carrying the wish parent's root
      //    beside another (the sidecar's own) root. Chain cut → every
      //    query is the sidecar's own root alone.
      expect(
        resolverQueries.some((ids) =>
          ids.includes(parentRootId) && ids.length > 1
        ),
      ).toBe(true);
      // 2. Never the service identity: every sidecar derivation run is
      //    stamped with a demanded identity of the outer root. Chain cut
      //    → no demanders → the stamps carry no identity (the fallback).
      expect(runs.length).toBeGreaterThanOrEqual(2);
      expect(principals.every((p) => p !== undefined)).toBe(true);
      expect(
        principals.every((p) => p === aliceDid || p === bobDid),
      ).toBe(true);
      // 3. Per demander: both demanding principals of the outer root ran
      //    the per-user wish child (the union across the sidecar pieces —
      //    true whether a per-demander sidecar's instance set is its own
      //    demander only or every demander of the outer root).
      expect(principals).toContain(aliceDid);
      expect(principals).toContain(bobDid);
    } finally {
      globalThis.fetch = originalFetch;
      for (const cancel of cancels) cancel();
      await serving.idle();
      serving.clearSealDestination();
      await serving.dispose();
      await manager.close();
    }
  });

  it("a serving manager's FOREIGN provider admits a scoped read naming an actor's own instance the space grants READ, refuses every other, and asks again after the list changes (protocol.md §2's grant-scoped read)", async () => {
    const aliceDid = aliceSigner.did();
    const bobDid = bobSigner.did();
    // Alice owns the foreign space; bob holds nothing there yet.
    await server.writeDocument(foreignSpace, `of:${foreignSpace}`, {
      [aliceDid]: "OWNER",
    });
    const probed: string[] = [];
    const manager = SharedServerStorageManager.connectTo(server, {
      as: serviceSigner,
      servingHomeSpace: homeSpace,
      foreignScopedReadGrant: (space, principal) => {
        probed.push(`${space}\0${principal}`);
        return server.foreignReadAuthorityFor(space, principal);
      },
    });
    const foreignUser = { space: foreignSpace, scope: "user" as const };
    try {
      // UNNAMED: refused before any pull, and at the pull — the unnamed
      // scoped root would resolve against the delegating service envelope,
      // a silently empty instance.
      expect(manager.scopedReadStanding(foreignUser, undefined)).toBe(
        "refused",
      );
      const unnamed = await manager.open(foreignSpace).sync(
        "of:x-scoped" as never,
        { path: [], schema: false },
        "user",
      );
      expect(unnamed.error?.name).toBe("ForeignScopedReadRefusedError");
      expect(unnamed.error?.message ?? "").toContain(
        "names no actor's instance",
      );

      // Alice's own instance: unresolved until her grant is asked for,
      // admitted once the probe answers, and asked for once per actor —
      // and once more for every actor asked about when the list itself
      // first lands in the replica, which watches it from the first ask on,
      // since a verdict asked before the list reached it may have been
      // decided on an older one.
      const alice = { principal: aliceDid };
      expect(manager.scopedReadStanding(foreignUser, alice)).toBe(
        "unresolved",
      );
      await manager.syncInstance(
        { space: foreignSpace, id: "of:x-scoped" as never, scope: "user" },
        alice,
      );
      expect(manager.scopedReadStanding(foreignUser, alice)).toBe("admitted");
      expect(probed[0]).toBe(`${foreignSpace}\0${aliceDid}`);
      /** Resolves once the replica's copy of the list grants `principal`. */
      const listGrants = (principal: string): Promise<void> => {
        const held = manager.open(foreignSpace).replica as SpaceReplica;
        const id = `of:${foreignSpace}` as never;
        const grants = (doc: { value?: unknown } | undefined): boolean =>
          (doc?.value as Record<string, unknown> | undefined)?.[principal] !==
            undefined;
        if (grants(held.getDocument(id))) return Promise.resolve();
        return new Promise((resolve) => {
          const cancel = held.sinkDocument(id, (doc) => {
            if (!grants(doc)) return;
            cancel();
            resolve();
          });
        });
      };
      await listGrants(aliceDid);
      expect(probed).toEqual([
        `${foreignSpace}\0${aliceDid}`,
        `${foreignSpace}\0${aliceDid}`,
      ]);
      await manager.syncInstance(
        { space: foreignSpace, id: "of:x-other" as never, scope: "session" },
        { principal: aliceDid, sessionId: "alice-session" as never },
      );
      expect(probed).toHaveLength(2);

      // Bob's instance: refused on the list, typed, with the list's reason.
      const bob = { principal: bobDid };
      const refused = await manager.open(foreignSpace).sync(
        "of:x-scoped" as never,
        { path: [], schema: false },
        "user",
        resolveScopeKey("user", bob),
      );
      expect(refused.error?.name).toBe("ForeignScopedReadRefusedError");
      expect(refused.error?.message ?? "").toContain(
        `grants ${bobDid} nothing (READ required)`,
      );
      expect(manager.scopedReadStanding(foreignUser, bob)).toBe("refused");

      // Word of an access-list change, the list's new version landing in
      // the replica over the session its reads go through, asks about every
      // actor again at once, each last verdict standing meanwhile: alice's
      // instances, already loaded and never pulled again, stay admitted
      // throughout. Once alice grants bob READ, his standing turns admitted
      // on the probe's answer alone, and the read refused earlier is pulled
      // again for him, since nothing else would load it.
      const replica = manager.open(foreignSpace).replica as SpaceReplica;
      const repulled: string[] = [];
      const originalSync = replica.sync.bind(replica);
      replica.sync = (id, selector, scope, instance) => {
        repulled.push(`${id}|${instance}`);
        return originalSync(id, selector, scope, instance);
      };
      await server.writeDocument(foreignSpace, `of:${foreignSpace}`, {
        [aliceDid]: "OWNER",
        [bobDid]: "READ",
      });
      await listGrants(bobDid);
      expect(manager.scopedReadStanding(foreignUser, alice)).toBe("admitted");
      await manager.syncInstance(
        { space: foreignSpace, id: "of:x-other" as never, scope: "user" },
        bob,
      );
      expect(manager.scopedReadStanding(foreignUser, bob)).toBe("admitted");
      expect(manager.scopedReadStanding(foreignUser, alice)).toBe("admitted");
      expect(probed).toEqual([
        `${foreignSpace}\0${aliceDid}`,
        `${foreignSpace}\0${aliceDid}`,
        `${foreignSpace}\0${bobDid}`,
        `${foreignSpace}\0${aliceDid}`,
        `${foreignSpace}\0${bobDid}`,
      ]);
      expect(repulled).toContain(
        `of:x-scoped|${resolveScopeKey("user", bob)}`,
      );

      // Space-scope foreign reads stay free (§2b's free-read row), and
      // the F3 fix holds: a refused scoped read and an innocent SPACE-scope
      // read issued together coalesce into one watch-refresh batch, and
      // only the offender's pull fails.
      const provider = manager.open(foreignSpace);
      const [poisoner, innocent] = await Promise.all([
        provider.sync(
          "of:x-batch-scoped" as never,
          { path: [], schema: false },
          "user",
        ),
        provider.sync(
          "of:x-batch-plain" as never,
          { path: [], schema: false },
        ),
      ]);
      expect(poisoner.error?.name).toBe("ForeignScopedReadRefusedError");
      expect(innocent.error).toBeUndefined();

      // HOME scoped reads keep today's behavior (the OW17 tolerated
      // collapsed view).
      const homeScoped = await manager.open(homeSpace).sync(
        "of:x-home-scoped" as never,
        { path: [], schema: false },
        "user",
      );
      expect(homeScoped.error).toBeUndefined();
      expect(
        manager.scopedReadStanding({ space: homeSpace, scope: "user" }, bob),
      ).toBe("admitted");
    } finally {
      await manager.close();
    }
  });

  it("a tenure's serving runtime resolves a foreign scoped read's grant through the co-hosted server, whatever its factory handed the manager (protocol.md §2's grant-scoped read)", async () => {
    // The factory above builds its manager with no probe; the SpaceServer
    // installs the server's on the runtime it is handed, so a tenure admits
    // the actor's own instance on the foreign space's list and refuses a
    // stranger's.
    const aliceDid = aliceSigner.did();
    const bobDid = bobSigner.did();
    await server.writeDocument(foreignSpace, `of:${foreignSpace}`, {
      [aliceDid]: "OWNER",
    });
    host = newHost();
    clientManager = SharedServerStorageManager.connectTo(server, {
      as: aliceSigner,
    });
    clientRuntime = new Runtime({
      apiUrl: new URL(import.meta.url),
      storageManager: clientManager,
    });
    const demandCell = clientRuntime.getCell<{ ping: number }>(
      homeSpace,
      "grant-wiring-demand",
      undefined,
    );
    const cancel = demandCell.sink(() => {});
    try {
      await activated(homeSpace);
      const manager = servingRuntime!.storageManager;
      const foreignUser = { space: foreignSpace, scope: "user" as const };
      const alice = { principal: aliceDid };
      const bob = { principal: bobDid };
      // Unresolved rather than refused: a probe is installed and not yet asked.
      expect(manager.scopedReadStanding!(foreignUser, alice)).toBe(
        "unresolved",
      );
      await manager.syncInstance!(
        { space: foreignSpace, id: "of:x-wired" as never, scope: "user" },
        alice,
      );
      expect(manager.scopedReadStanding!(foreignUser, alice)).toBe("admitted");
      await manager.syncInstance!(
        { space: foreignSpace, id: "of:x-wired" as never, scope: "user" },
        bob,
      );
      expect(manager.scopedReadStanding!(foreignUser, bob)).toBe("refused");
    } finally {
      cancel();
    }
  });

  it("a serving manager with no read authority probe refuses every foreign scoped read, named or not, and a non-serving manager gates nothing", async () => {
    const aliceDid = aliceSigner.did();
    await server.writeDocument(foreignSpace, `of:${foreignSpace}`, {
      [aliceDid]: "OWNER",
    });
    const manager = SharedServerStorageManager.connectTo(server, {
      as: serviceSigner,
      servingHomeSpace: homeSpace,
    });
    try {
      const alice = { principal: aliceDid };
      expect(
        manager.scopedReadStanding(
          { space: foreignSpace, scope: "user" },
          alice,
        ),
      ).toBe("refused");
      const named = await manager.open(foreignSpace).sync(
        "of:x-scoped" as never,
        { path: [], schema: false },
        "user",
        resolveScopeKey("user", alice),
      );
      expect(named.error?.name).toBe("ForeignScopedReadRefusedError");
      expect(named.error?.message ?? "").toContain(
        "no read authority probe",
      );

      const plain = SharedServerStorageManager.connectTo(server, {
        as: aliceSigner,
      });
      try {
        expect(
          plain.scopedReadStanding(
            { space: foreignSpace, scope: "user" },
            alice,
          ),
        ).toBe("admitted");
        const clientScoped = await plain.open(foreignSpace).sync(
          "of:x-scoped" as never,
          { path: [], schema: false },
          "user",
        );
        expect(clientScoped.error).toBeUndefined();
      } finally {
        await plain.close();
      }
    } finally {
      await manager.close();
    }
  });

  it("a serving manager registers no pending load for a foreign scoped read its provider refuses, so nothing parks on the refusal", async () => {
    // A served event's preflight parks on the closure documents with a load
    // in flight. A refused read returns no data however long it is waited
    // for, so a park on one would decide the event by whether the refusal
    // had landed yet. Each load registers before the first `await` of the
    // call making it, so the ledger read right after the calls holds exactly
    // the loads that registered.
    const manager = SharedServerStorageManager.connectTo(server, {
      as: serviceSigner,
      servingHomeSpace: homeSpace,
    });
    try {
      const identity = { principal: aliceSigner.did() };
      const loads = [
        manager.syncInstance({
          space: foreignSpace,
          id: "of:x-pending-scoped" as never,
          scope: "user",
        }, identity),
        manager.syncInstance({
          space: foreignSpace,
          id: "of:x-pending-plain" as never,
        }, identity),
        manager.syncInstance({
          space: homeSpace,
          id: "of:x-pending-home-scoped" as never,
          scope: "user",
        }, identity),
      ];
      const pending = manager.pendingLoadAddresses().map((address) =>
        `${address.space} ${address.id}`
      );
      await Promise.all(loads);

      expect(pending).not.toContain(`${foreignSpace} of:x-pending-scoped`);
      expect(pending).toContain(`${foreignSpace} of:x-pending-plain`);
      expect(pending).toContain(`${homeSpace} of:x-pending-home-scoped`);
    } finally {
      await manager.close();
    }
  });

  it("passes foreign scoped cell handles through served events without reading their targets", async () => {
    clientManager = SharedServerStorageManager.connectTo(server, {
      as: aliceSigner,
    });
    clientRuntime = new Runtime({
      apiUrl: new URL(import.meta.url),
      storageManager: clientManager,
      experimental: { serverExecution: true },
    });
    const compiled = await clientRuntime.patternManager.compilePattern({
      main: "/main.tsx",
      files: [{
        name: "/main.tsx",
        contents: `
import { action, computed, pattern, type Writable, type Stream } from "commonfabric";
export default pattern<
  { links: Writable<Writable<unknown>[]> },
  { add: Stream<{ piece: Writable<unknown> }>; registry: Writable<unknown>[] }
>(({ links }) => ({
  registry: computed(() => links.get().map((piece) => piece)),
  add: action(({ piece }: { piece: Writable<unknown> }) => {
    links.push(piece);
  }),
}));`,
      }],
    }, { space: homeSpace });
    const argument = clientRuntime.getCell<{ links: unknown[] }>(
      homeSpace,
      "foreign-handle-argument",
    );
    const result = clientRuntime.getCell<{ add: unknown; registry: unknown[] }>(
      homeSpace,
      "foreign-handle-result",
      compiled.resultSchema,
    );
    await Promise.all([argument.sync(), result.sync()]);
    const seed = clientRuntime.edit();
    argument.withTx(seed).set({ links: [] });
    clientRuntime.run(seed, compiled, argument, result);
    expect((await seed.commit().settled).error).toBeUndefined();
    await clientManager.synced();
    host = newHost();

    const target = clientRuntime.getCell(
      foreignSpace,
      "foreign-handle-target",
      undefined,
      undefined,
      "user",
    ).key("nested");
    result.key("add").send({ piece: target });
    await clientManager.synced();
    const engine = await server.engineForSpace(homeSpace);
    const entries = (): NonNullable<StreamEventsDocValue["entries"]> =>
      (engine.database.prepare(
        "SELECT id FROM head WHERE id LIKE 'of:stream-events:%' AND op != 'delete'",
      ).all() as { id: string }[]).flatMap(({ id }) =>
        (readDoc(engine, { id })?.value as StreamEventsDocValue)?.entries ?? []
      );
    await awaitAdmitted(
      server,
      () =>
        entries().some((entry) =>
          entry.consequenced || entry.deliveryDeferral !== undefined
        ),
    );
    expect(entries().map((entry) => entry.deliveryDeferral)).toEqual([
      undefined,
    ]);
    expect(entries().map((entry) => entry.consequenced)).toEqual([true]);
    expect(entries().map((entry) => entry.status)).toEqual([undefined]);
    const stored = readDoc(engine, {
      id: argument.getAsNormalizedFullLink().id,
    })?.value as { links: unknown[] };
    expect(stored.links).toHaveLength(1);
    const { space, scope, id, path } = target.getAsNormalizedFullLink();
    expect(parseLink(stored.links[0])).toMatchObject({
      space,
      scope,
      id,
      path,
    });
    result.key("add").send({ piece: target });
    await clientManager.synced();
    await awaitAdmitted(
      server,
      () =>
        entries().length === 2 &&
        entries().every((entry) =>
          entry.consequenced || entry.deliveryDeferral !== undefined
        ),
    );
    expect(entries().map((entry) => entry.consequenced)).toEqual([true, true]);
    expect(entries().map((entry) => entry.deliveryDeferral)).toEqual([
      undefined,
      undefined,
    ]);
    const repeated = readDoc(engine, {
      id: argument.getAsNormalizedFullLink().id,
    })?.value as { links: unknown[] };
    expect(repeated.links).toHaveLength(2);
    for (const link of repeated.links) {
      expect(parseLink(link)).toMatchObject({ space, scope, id, path });
    }
    const registry = await result.key("registry").asSchema({
      type: "array",
      items: { type: "unknown", asCell: ["cell"] },
    }).pull();
    expect(registry).toHaveLength(2);
    for (const link of registry) {
      expect(parseLink(link)).toMatchObject({
        space,
        scope,
        id,
        path,
      });
    }
    const third = clientRuntime.getCell(homeSpace, "later-local-reference");
    result.key("add").send({ piece: third });
    await clientManager.synced();
    await awaitAdmitted(
      server,
      () =>
        entries().length === 3 &&
        entries().every((entry) => entry.consequenced),
    );
    await servingRuntime!.idle();
    const updatedRegistry = await result.key("registry").asSchema({
      type: "array",
      items: { type: "unknown", asCell: ["cell"] },
    }).pull();
    expect(updatedRegistry).toHaveLength(3);
    const servingManager = SharedServerStorageManager.connectTo(server, {
      as: serviceSigner,
      servingHomeSpace: homeSpace,
    });
    try {
      const denied = await servingManager.open(foreignSpace).sync(
        target.getAsNormalizedFullLink().id,
        { path: [], schema: false },
        "user",
      );
      expect(denied.error?.message).toContain("foreign scoped read refused");
    } finally {
      await servingManager.close();
    }
  });

  /**
   * Stands up `source` in the home space for Alice's client runtime, with
   * `argument` as its argument, starts the serving host, and returns the
   * pattern's result cell, its argument cell, and a reader of the home
   * space's stored stream entries.
   */
  const standUpServed = async (
    label: string,
    source: string,
    argument: (
      client: Runtime,
    ) => Promise<Record<string, unknown>> | Record<string, unknown>,
  ) => {
    clientManager = SharedServerStorageManager.connectTo(server, {
      as: aliceSigner,
    });
    clientRuntime = new Runtime({
      apiUrl: new URL(import.meta.url),
      storageManager: clientManager,
      experimental: { serverExecution: true },
    });
    const compiled = await clientRuntime.patternManager.compilePattern({
      main: "/main.tsx",
      files: [{ name: "/main.tsx", contents: source }],
    }, { space: homeSpace });
    const argumentCell = clientRuntime.getCell<Record<string, unknown>>(
      homeSpace,
      `${label}-argument`,
    );
    const result = clientRuntime.getCell<Record<string, unknown>>(
      homeSpace,
      `${label}-result`,
      compiled.resultSchema,
    );
    await Promise.all([argumentCell.sync(), result.sync()]);
    const value = await argument(clientRuntime);
    const seed = clientRuntime.edit();
    argumentCell.withTx(seed).set(value);
    clientRuntime.run(seed, compiled, argumentCell, result);
    expect((await seed.commit().settled).error).toBeUndefined();
    await clientManager.synced();
    host = newHost();
    const engine = await server.engineForSpace(homeSpace);
    const entries = (): NonNullable<StreamEventsDocValue["entries"]> =>
      (engine.database.prepare(
        "SELECT id FROM head WHERE id LIKE 'of:stream-events:%' AND op != 'delete'",
      ).all() as { id: string }[]).flatMap(({ id }) =>
        (readDoc(engine, { id })?.value as StreamEventsDocValue)?.entries ?? []
      );
    const stored = (): Record<string, unknown> | undefined =>
      readDoc(engine, { id: argumentCell.getAsNormalizedFullLink().id })
        ?.value as Record<string, unknown> | undefined;
    return { result, entries, stored };
  };

  /**
   * Writes `value` as Alice into a document named `name` in the foreign
   * space, at `scope`, and returns the cell.
   */
  const foreignDocument = async (
    client: Runtime,
    name: string,
    scope: "space" | "user",
    value: unknown,
  ) => {
    const target = client.getCell(
      foreignSpace,
      name,
      undefined,
      undefined,
      scope,
    );
    const tx = client.edit();
    target.withTx(tx).set(value);
    expect((await tx.commit().settled).error).toBeUndefined();
    await client.storageManager.synced();
    return target;
  };

  /** A pattern whose `add` takes a piece by value and records its count. */
  const VALUE_EVENT_PATTERN = `
import { action, pattern, type Writable, type Stream } from "commonfabric";
type Piece = { count: number; items: string[] };
export default pattern<
  { counts: Writable<number[]> },
  { add: Stream<{ piece: Piece }> }
>(({ counts }) => ({
  add: action(({ piece }: { piece: Piece }) => {
    counts.push(piece.count);
  }),
}));`;

  it("seals a permanent dispatch-load failure for a served event whose declared value is a foreign scoped document, and runs nothing", async () => {
    let target: Cell<unknown> | undefined;
    const { result, entries, stored } = await standUpServed(
      "declared-value-foreign-scoped",
      VALUE_EVENT_PATTERN,
      async (client) => {
        target = await foreignDocument(
          client,
          "declared-value-foreign-scoped-target",
          "user",
          { count: 5, items: ["keep"] },
        );
        return { counts: [] };
      },
    );

    result.key("add").send({ piece: target });
    await clientManager.synced();
    await awaitAdmitted(server, () => entries()[0]?.consequenced === true);

    expect(entries()[0]).toMatchObject({
      status: "needs-attention",
      attention: {
        phase: "dispatch-load",
        failureClass: "protocol",
        code: "permanent-delivery-failure",
      },
    });
    expect(stored()?.counts).toEqual([]);
  });

  /**
   * A pattern whose `name` handler records the principal the label on its
   * event's `target.name` attests, read in a helper the handler hands its
   * event to. The read is of the cell's label and never its value, and the
   * capability analysis does not follow it into the helper, so the event
   * schema declares the position opaque and nothing reads the cell's document
   * ahead of the run.
   */
  const PRINCIPAL_EVENT_PATTERN = `
import { handler, pattern, principalOf, type Writable, type Stream } from "commonfabric";
type Profile = { name?: string };
type NameEvent = { target?: { name?: Writable<Profile> } };
const ownerOf = (event: NameEvent | undefined): string =>
  principalOf(event?.target?.name, "represents-principal") ?? "none";
const name = handler<NameEvent, { owners: Writable<string[]> }>(
  (event, { owners }) => {
    owners.push(ownerOf(event));
  },
);
export default pattern<
  { owners: Writable<string[]> },
  { name: Stream<NameEvent> }
>(({ owners }) => ({ name: name({ owners }) }));`;

  /**
   * Writes, as Alice, a document named `name` in the foreign space whose
   * label says it represents Bob, as a profile's does, and a document in the
   * room space that links to it, and returns the room document's link field:
   * a two-hop chain whose second document the serving runtime has not read.
   */
  const labeledChain = async (client: Runtime, name: string) => {
    const profile = client.getCell(foreignSpace, name);
    const seed = client.edit();
    writeSeedEnvelopeDoc(seed, foreignSpace);
    seedStoredEnvelope(
      seed,
      {
        space: foreignSpace,
        scope: "space",
        id: profile.getAsNormalizedFullLink().id,
        path: [],
      },
      {
        value: { name: "Bob" },
        cfc: {
          version: 1,
          schemaHash: SEED_ENVELOPE_SCHEMA_HASH,
          labelMap: {
            version: 1,
            entries: [{
              path: [],
              label: {
                integrity: [{
                  kind: "represents-principal",
                  subject: bobSigner.did(),
                }],
              },
              origin: "declared",
            }],
          },
        },
      } as never,
    );
    expect((await seed.commit().settled).error).toBeUndefined();
    const holder = client.getCell<{ name: unknown }>(
      roomSpace,
      `${name}-holder`,
    );
    const tx = client.edit();
    holder.withTx(tx).set({ name: profile });
    expect((await tx.commit().settled).error).toBeUndefined();
    await client.storageManager.synced();
    return holder.key("name");
  };

  it("records the principal a served handler reads off a foreign document's label through a link chain in its event", async () => {
    let name: Cell<unknown> | undefined;
    const { result, entries, stored } = await standUpServed(
      "principal-chain",
      PRINCIPAL_EVENT_PATTERN,
      async (client) => {
        name = await labeledChain(client, "principal-chain-profile");
        return { owners: [] };
      },
    );

    result.key("name").send({ target: { name } });
    await clientManager.synced();
    await awaitAdmitted(server, () => entries()[0]?.consequenced === true);

    expect(entries()[0].status).toBeUndefined();
    expect(stored()?.owners).toEqual([bobSigner.did()]);
  });

  it("records no principal for a served handler whose event links through a chain to a foreign document that does not exist, and completes", async () => {
    let name: Cell<unknown> | undefined;
    const { result, entries, stored } = await standUpServed(
      "principal-chain-missing",
      PRINCIPAL_EVENT_PATTERN,
      async (client) => {
        const missing = client.getCell(
          foreignSpace,
          "principal-chain-missing-profile",
        );
        const holder = client.getCell<{ name: unknown }>(
          roomSpace,
          "principal-chain-missing-holder",
        );
        const tx = client.edit();
        holder.withTx(tx).set({ name: missing });
        expect((await tx.commit().settled).error).toBeUndefined();
        await client.storageManager.synced();
        name = holder.key("name");
        return { owners: [] };
      },
    );

    result.key("name").send({ target: { name } });
    await clientManager.synced();
    await awaitAdmitted(server, () => entries()[0]?.consequenced === true);

    expect(entries()[0].status).toBeUndefined();
    expect(stored()?.owners).toEqual(["none"]);
  });

  /**
   * A pattern whose `point` handler keeps the cell its holder's `piece`
   * resolves to, as a profile's inbox pointer is set from an inbox holder.
   * The holder names the piece by a stored link, so the handle the handler
   * reads is minted at that link's target and resolving it walks on from
   * there.
   */
  const RESOLVING_HANDLER_PATTERN = `
import { type Cell, handler, pattern, type Writable, type Stream } from "commonfabric";
type Piece = { name?: string };
type Holder = { piece?: Cell<Piece> };
const point = handler<void, { holder: Holder; kept: Writable<Holder> }>(
  (_event, { holder, kept }) => {
    kept.set({ piece: holder.piece!.resolveAsCell() });
  },
);
export default pattern<
  { holder: Holder; kept: Writable<Holder> },
  { point: Stream<void> }
>(({ holder, kept }) => ({ point: point({ holder, kept }) }));`;

  it("keeps the document a served handler resolves a foreign cell to, through a document the serving runtime has not loaded", async () => {
    let piece: Cell<unknown> | undefined;
    const { result, entries, stored } = await standUpServed(
      "resolve-unloaded-hop",
      RESOLVING_HANDLER_PATTERN,
      async (client) => {
        piece = await foreignDocument(
          client,
          "resolve-unloaded-hop-piece",
          "space",
          { name: "inbox" },
        );
        // A document whose whole value is a link to the piece, which is what
        // the holder names.
        const alias = await foreignDocument(
          client,
          "resolve-unloaded-hop-alias",
          "space",
          piece,
        );
        return { holder: { piece: alias }, kept: {} };
      },
    );

    result.key("point").send(undefined);
    await clientManager.synced();
    await awaitAdmitted(server, () => entries()[0]?.consequenced === true);

    expect(entries()[0].status).toBeUndefined();
    const kept = stored()?.kept as { piece?: unknown } | undefined;
    expect(parseLink(kept?.piece)).toMatchObject({
      space: foreignSpace,
      id: piece!.getAsNormalizedFullLink().id,
    });
  });

  /**
   * A pattern whose `offer` handler sends to the `receive` stream of an inbox
   * its holder links to, through a cell that carries no stream schema, as
   * FabriChat's offers reach a profile's inbox.
   */
  const OFFERING_HANDLER_PATTERN = `
import { type Cell, handler, pattern, type Stream } from "commonfabric";
type Inbox = { receive: Stream<{ title: string }> };
type Holder = { inbox?: Cell<unknown> };
function inboxOf(link: unknown): Cell<Inbox>;
function inboxOf(link: unknown): unknown {
  return link;
}
const offer = handler<{ title: string }, { holder: Holder }>(
  (event, { holder }) => {
    inboxOf(holder.inbox!.resolveAsCell()).key("receive").send({
      title: event.title,
    });
  },
);
export default pattern<{ holder: Holder }, { offer: Stream<{ title: string }> }>(
  ({ holder }) => ({ offer: offer({ holder }) }),
);`;

  it("delivers a served handler's send to a foreign stream, through a link to a document the serving runtime has not loaded", async () => {
    // Read without a stream schema, the target's stream marker is what tells
    // a send from a write, and on a document the replica has not loaded it is
    // unknowable. The run is withdrawn and runs again once the load lands,
    // rather than writing into the foreign space and losing the event.
    let inbox: Cell<unknown> | undefined;
    const { result, entries } = await standUpServed(
      "send-unloaded-stream",
      OFFERING_HANDLER_PATTERN,
      async (client) => {
        inbox = await foreignDocument(
          client,
          "send-unloaded-stream-inbox",
          "space",
          { receive: { $stream: true } },
        );
        return { holder: { inbox } };
      },
    );

    result.key("offer").send({ title: "hello" });
    await clientManager.synced();
    await awaitAdmitted(server, () => entries()[0]?.consequenced === true);

    expect(entries()[0].status).toBeUndefined();
    const foreign = await server.engineForSpace(foreignSpace);
    const sidecarId = streamEntriesDocId({
      id: inbox!.getAsNormalizedFullLink().id,
      path: ["receive"],
    });
    const delivered = () =>
      (readDoc(foreign, { id: sidecarId })?.value as
        | StreamEventsDocValue
        | undefined)?.entries ?? [];
    await awaitAdmitted(server, () => delivered().length > 0);
    expect(delivered().map((entry) => entry.payload)).toEqual([
      { title: "hello" },
    ]);
  });

  it("ends a served handler's send to a foreign target confirmed absent, rather than waiting on it", async () => {
    // The run waits only while the target's load is in flight: once the load
    // confirms there is no document, the send writes as before, which the
    // transaction refuses, and the event ends there, delivering nothing.
    let inbox: Cell<unknown> | undefined;
    const { result, entries } = await standUpServed(
      "send-absent-stream",
      OFFERING_HANDLER_PATTERN,
      (client) => {
        inbox = client.getCell(
          foreignSpace,
          "send-absent-stream-inbox",
          undefined,
        );
        return { holder: { inbox } };
      },
    );

    result.key("offer").send({ title: "hello" });
    await clientManager.synced();
    await awaitAdmitted(server, () => entries()[0]?.consequenced === true);

    const foreign = await server.engineForSpace(foreignSpace);
    const sidecarId = streamEntriesDocId({
      id: inbox!.getAsNormalizedFullLink().id,
      path: ["receive"],
    });
    expect(readDoc(foreign, { id: sidecarId })).toBeNull();
    // The handler ran and failed on its write, once; it was not withdrawn
    // dispatch after dispatch until the drain gave up on it.
    expect(entries()[0].error).toContain("Can not open transaction writer");
    expect(entries()[0].reason).toBeUndefined();
  });

  it("runs a served event whose declared value is a foreign space-scope document", async () => {
    let target: Cell<unknown> | undefined;
    const { result, entries, stored } = await standUpServed(
      "declared-value-foreign-space",
      VALUE_EVENT_PATTERN,
      async (client) => {
        target = await foreignDocument(
          client,
          "declared-value-foreign-space-target",
          "space",
          { count: 5, items: ["keep"] },
        );
        return { counts: [] };
      },
    );

    result.key("add").send({ piece: target });
    await clientManager.synced();
    await awaitAdmitted(server, () => entries()[0]?.consequenced === true);

    expect(entries()[0].status).toBeUndefined();
    expect(stored()?.counts).toEqual([5]);
  });

  describe("a served event whose dispatch load reaches a deleted space", () => {
    /**
     * A pattern whose `add` handler records what it reads of the piece its
     * event links to: whether the piece's space is deleted, and its count.
     */
    const DELETED_SPACE_EVENT_PATTERN = `
import { action, pattern, spaceDeleted, type Writable, type Stream } from "commonfabric";
type Piece = { count?: number };
export default pattern<
  { answers: Writable<string[]> },
  { add: Stream<{ piece: Writable<Piece> }> }
>(({ answers }) => ({
  add: action(({ piece }: { piece: Writable<Piece> }) => {
    answers.push(\`deleted \${spaceDeleted(piece)}, count \${piece.get()?.count}\`);
  }),
}));`;

    /**
     * Stands up {@link DELETED_SPACE_EVENT_PATTERN} with two documents Alice
     * writes in the foreign space, and returns them beside what
     * `standUpServed()` returns.
     */
    const standUpDeletedSpaceEvents = async (label: string) => {
      const pieces: Cell<unknown>[] = [];
      const served = await standUpServed(
        label,
        DELETED_SPACE_EVENT_PATTERN,
        async (client) => {
          for (const [name, count] of [["first", 1], ["second", 2]] as const) {
            pieces.push(
              await foreignDocument(client, `${label}-${name}`, "space", {
                count,
              }),
            );
          }
          return { answers: [] };
        },
      );
      return { ...served, first: pieces[0], second: pieces[1] };
    };

    /** Deletes the foreign space, as Alice, and revokes its open sessions. */
    const deleteForeignSpace = async () => {
      writeDeletionTombstone(
        await server.engineForSpace(foreignSpace),
        foreignSpace,
        aliceSigner.did(),
      );
      server.noticeDeletedSpace(foreignSpace);
    };

    it("runs the handler, which reads the document as absent and the space as deleted, when the deletion revokes the serving runtime's open session on the space", async () => {
      // The first event opens the serving runtime's session on the foreign
      // space, so the deletion reaches the runtime as that session's
      // `deleted` revocation. The second event links to a document of that
      // space the runtime has not loaded, so its run loads it after the
      // revocation.

      const revoked = Promise.withResolvers<void>();
      onServingRuntime = (runtime) => {
        runtime.storageManager.subscribeSpaceAccessLoss?.((space) => {
          if (space === foreignSpace) revoked.resolve();
        });
        return Promise.resolve();
      };
      const { result, entries, stored, first, second } =
        await standUpDeletedSpaceEvents("deleted-space-revoked");
      result.key("add").send({ piece: first });
      await clientManager.synced();
      await awaitAdmitted(server, () => entries()[0]?.consequenced === true);
      expect(stored()?.answers).toEqual(["deleted false, count 1"]);

      await deleteForeignSpace();
      await revoked.promise;
      result.key("add").send({ piece: second });
      await clientManager.synced();
      await awaitAdmitted(
        server,
        () =>
          entries()[1]?.consequenced === true ||
          entries()[1]?.deliveryDeferral !== undefined,
      );

      expect(entries()[1].deliveryDeferral).toBeUndefined();
      expect(entries()[1].status).toBeUndefined();
      expect(stored()?.answers).toEqual([
        "deleted false, count 1",
        "deleted true, count undefined",
      ]);
    });

    describe("a space reached through a bound list", () => {
      // The preflight loads the list but not the piece it holds, so the
      // handler's own resolution is what reaches the piece's space.

      const standUpBoundList = (suffix: string, body: string) =>
        standUpServed(
          `bound-list-${suffix}`,
          `
import { action, pattern, spaceDeleted, type Writable } from "commonfabric";
export default pattern<
  { pieces: Writable<{ count?: number }[]>; answers: Writable<string[]> }
>(({ pieces, answers }) => ({
  check: action(() => { ${body} }),
}));`,
          async (client) => ({
            pieces: [
              await foreignDocument(
                client,
                `bound-list-${suffix}-piece`,
                "space",
                { count: 1 },
              ),
            ],
            answers: [],
          }),
        );

      it("reports the space deleted in a fresh runtime once it is", async () => {
        const { result, entries, stored } = await standUpBoundList(
          "deleted",
          "answers.push(String(spaceDeleted(pieces.key(0))));",
        );
        await deleteForeignSpace();
        result.key("check").send(undefined);
        await clientManager.synced();
        await host!.whenQuiescent();

        expect(entries()[0].status).toBeUndefined();
        expect(stored()?.answers).toEqual(["true"]);
      });

      it("reports the space live while it is", async () => {
        const { result, stored } = await standUpBoundList(
          "live",
          "answers.push(String(spaceDeleted(pieces.key(0))));",
        );
        result.key("check").send(undefined);
        await clientManager.synced();
        await host!.whenQuiescent();

        expect(stored()?.answers).toEqual(["false"]);
      });
    });

    it("runs the handler, which reads the document as absent and the space as deleted, when the memory server refuses the serving runtime's open of the space", async () => {
      // The space is deleted before the serving runtime reads anything there,
      // so its open is refused with the deleted space's permanent refusal.

      const { result, entries, stored, second } =
        await standUpDeletedSpaceEvents("deleted-space-refused");
      await deleteForeignSpace();
      result.key("add").send({ piece: second });
      await clientManager.synced();
      await awaitAdmitted(
        server,
        () =>
          entries()[0]?.consequenced === true ||
          entries()[0]?.deliveryDeferral !== undefined,
      );

      expect(entries()[0].deliveryDeferral).toBeUndefined();
      expect(entries()[0].status).toBeUndefined();
      expect(stored()?.answers).toEqual(["deleted true, count undefined"]);
    });
  });

  it("seals a permanent dispatch-load failure for a served handler whose bound state is a foreign scoped document, and runs nothing", async () => {
    // The shape of a handler that cancels a run record another space keeps
    // per user: its state names the record as a value.
    const { result, entries, stored } = await standUpServed(
      "bound-state-foreign-scoped",
      `
import { handler, pattern, type Writable, type Stream } from "commonfabric";
type Run = { status?: string };
const cancel = handler<void, { run: Run; log: Writable<string[]> }>(
  (_event, { run, log }) => {
    log.push(run?.status ?? "none");
  },
);
export default pattern<
  { run: Run; log: Writable<string[]> },
  { cancel: Stream<void> }
>(({ run, log }) => ({ cancel: cancel({ run, log }) }));`,
      async (client) => ({
        run: await foreignDocument(
          client,
          "bound-state-foreign-scoped-run",
          "user",
          { status: "running" },
        ),
        log: [],
      }),
    );

    result.key("cancel").send(undefined);
    await clientManager.synced();
    await awaitAdmitted(server, () => entries()[0]?.consequenced === true);

    expect(entries()[0]).toMatchObject({
      status: "needs-attention",
      attention: { phase: "dispatch-load", failureClass: "protocol" },
    });
    expect(stored()?.log).toEqual([]);
  });

  it("settles a served event whose declared argument reaches a foreign scoped document without a budgeted connection deferral, and runs the later event behind it", async () => {
    clientManager = SharedServerStorageManager.connectTo(server, {
      as: aliceSigner,
    });
    clientRuntime = new Runtime({
      apiUrl: new URL(import.meta.url),
      storageManager: clientManager,
      experimental: { serverExecution: true },
    });
    // The sibling of the pass-through test above, with one difference: the
    // handle's declared schema has a shape, so the dependency preflight
    // follows the link into the target. The handler body never reads it.
    // The serving runtime refuses every foreign scoped read, and a refused
    // read is no load in flight, so the preflight has nothing to park on and
    // the event runs, as the pass-through event does.
    const compiled = await clientRuntime.patternManager.compilePattern({
      main: "/main.tsx",
      files: [{
        name: "/main.tsx",
        contents: `
import { action, pattern, type Writable, type Stream } from "commonfabric";
export default pattern<
  { links: Writable<Writable<{ label?: string }>[]> },
  { add: Stream<{ piece: Writable<{ label?: string }> }> }
>(({ links }) => ({
  add: action(({ piece }: { piece: Writable<{ label?: string }> }) => {
    links.push(piece);
  }),
}));`,
      }],
    }, { space: homeSpace });
    const argument = clientRuntime.getCell<{ links: unknown[] }>(
      homeSpace,
      "declared-foreign-scoped-argument",
    );
    const result = clientRuntime.getCell<{ add: unknown }>(
      homeSpace,
      "declared-foreign-scoped-result",
      compiled.resultSchema,
    );
    await Promise.all([argument.sync(), result.sync()]);
    const seed = clientRuntime.edit();
    argument.withTx(seed).set({ links: [] });
    clientRuntime.run(seed, compiled, argument, result);
    expect((await seed.commit().settled).error).toBeUndefined();
    await clientManager.synced();
    host = newHost();

    const engine = await server.engineForSpace(homeSpace);
    const entries = (): NonNullable<StreamEventsDocValue["entries"]> =>
      (engine.database.prepare(
        "SELECT id FROM head WHERE id LIKE 'of:stream-events:%' AND op != 'delete'",
      ).all() as { id: string }[]).flatMap(({ id }) =>
        (readDoc(engine, { id })?.value as StreamEventsDocValue)?.entries ?? []
      );
    const target = clientRuntime.getCell(
      foreignSpace,
      "declared-foreign-scoped-target",
      undefined,
      undefined,
      "user",
    );
    result.key("add").send({ piece: target });
    await clientManager.synced();
    await awaitAdmitted(
      server,
      () =>
        entries().some((entry) =>
          entry.consequenced || entry.deliveryDeferral !== undefined
        ),
    );
    // A deferral would wait out the whole delivery-failure budget, and hold
    // the space's later events with it.
    const [first] = entries();
    expect(first.deliveryDeferral).toBeUndefined();
    expect(first.consequenced).toBe(true);

    const later = clientRuntime.getCell(homeSpace, "declared-local-reference");
    result.key("add").send({ piece: later });
    await clientManager.synced();
    await awaitAdmitted(
      server,
      () =>
        entries().length === 2 &&
        entries().every((entry) => entry.consequenced),
    );
    expect(entries()[0].status).toBeUndefined();
    const stored = readDoc(engine, {
      id: argument.getAsNormalizedFullLink().id,
    })?.value as { links: unknown[] };
    expect(stored.links).toHaveLength(2);
    expect(parseLink(stored.links[0])).toMatchObject({
      id: target.getAsNormalizedFullLink().id,
      space: foreignSpace,
    });
    expect(parseLink(stored.links[1])).toMatchObject({
      id: later.getAsNormalizedFullLink().id,
    });
  });

  /**
   * Stands up, for Alice's client runtime with server execution on, a home
   * pattern whose `create` handler places a child in the space it names
   * `lobby`, which no record names yet, and starts the serving host. Returns
   * the pattern's result and argument cells, and the count of spaces the
   * client has created.
   */
  const standUpUnrecordedInSpace = async (label: string) => {
    clientManager = SharedServerStorageManager.connectTo(server, {
      as: aliceSigner,
    });
    let clientCreatedSpaces = 0;
    const createSpace = clientManager.createSpace.bind(clientManager);
    clientManager.createSpace = (...args) => {
      clientCreatedSpaces++;
      return createSpace(...args);
    };
    clientRuntime = new Runtime({
      apiUrl: new URL(import.meta.url),
      storageManager: clientManager,
      experimental: { serverExecution: true },
    });
    const compiled = await clientRuntime.patternManager.compilePattern({
      main: "/main.tsx",
      files: [{
        name: "/main.tsx",
        contents: `
import { action, pattern, type Stream, type Writable } from "commonfabric";
const Room = pattern<{ title: string }, { title: string }>(
  ({ title }) => ({ title }),
);
export default pattern<
  { rooms: Writable<unknown[]> },
  { create: Stream<{ title: string }> }
>(({ rooms }) => ({
  create: action(({ title }: { title: string }) => {
    rooms.push(Room.inSpace("lobby")({ title }));
  }),
}));`,
      }],
    }, { space: homeSpace });
    const argument = clientRuntime.getCell<{ rooms: unknown[] }>(
      homeSpace,
      `${label}-argument`,
    );
    const result = clientRuntime.getCell<{ create: unknown }>(
      homeSpace,
      `${label}-result`,
      compiled.resultSchema,
    );
    await Promise.all([argument.sync(), result.sync()]);
    const seed = clientRuntime.edit();
    argument.withTx(seed).set({ rooms: [] });
    clientRuntime.run(seed, compiled, argument, result);
    expect((await seed.commit().settled).error).toBeUndefined();
    await clientManager.synced();
    host = newHost();
    return { argument, result, createdSpaces: () => clientCreatedSpaces };
  };

  it("a client creates no space for a served handler's unrecorded `inSpace(name)`, and its sender's callback settles done once the served handling consequenced", async () => {
    // The client's speculative echo of the handler finds no record for the
    // name. It creates no space of its own and withdraws; the serving run
    // creates the space its record names. The sender's callbacks read the
    // served outcome, not the withdrawn echo's aborted transaction: the
    // append report as a clean append, the commit callback as done.
    const { argument, result, createdSpaces } = await standUpUnrecordedInSpace(
      "in-space-echo",
    );

    const appended = Promise.withResolvers<string>();
    const acked = Promise.withResolvers<IExtendedStorageTransaction>();
    sendEvent(result.key("create"), { title: "lobby" }, acked.resolve, {
      onAppended: (_delivery, appendedTx) =>
        appended.resolve(appendedTx.status().status),
    });
    const ackTx = await acked.promise;

    expect(await appended.promise).toBe("done");
    expect(ackTx.status().status).toBe("done");
    expect(ackTx.handlingReceiptLink).toBeDefined();
    const engine = await server.engineForSpace(homeSpace);
    const rooms = (readDoc(engine, {
      id: argument.getAsNormalizedFullLink().id,
    })?.value as { rooms?: unknown[] } | undefined)?.rooms ?? [];
    expect(rooms).toHaveLength(1);
    expect(parseLink(rooms[0])!.space).not.toBe(homeSpace);
    expect(createdSpaces()).toBe(0);
  });

  it("hands a sender's commit callback the withdrawn echo's own failure when no overlay observed the served handling", async () => {
    // Without an overlay nothing observes the served consequence, so the
    // callback is handed what the echo itself saw.
    const { result } = await standUpUnrecordedInSpace("in-space-echo-bare");
    Object.defineProperty(clientRuntime, "speculationOverlay", {
      get: () => undefined,
    });

    const acked = Promise.withResolvers<IExtendedStorageTransaction>();
    sendEvent(result.key("create"), { title: "lobby" }, acked.resolve);

    expect((await acked.promise).status().status).toBe("error");
  });

  it("leaves a served `inSpace(name)` child's derivations to the loop of the space it is placed in, while a home derivation reads them", async () => {
    // protocol.md §2b: a space's own loop is its only deriver. The home
    // runtime instantiates the child in the handler's provisioning batch and
    // stops it there; the room space's loop, warmed by that batch, derives
    // the child. Were the child's graph still running on the home runtime,
    // the home `spelled` derivation would pull the child's `map` there, and
    // the home wave would refuse its writes into the room space.
    const servingRuntimes = new Map<MemorySpace, Runtime>();
    onServingRuntime = (runtime) => {
      servingRuntimes.set(runtime.storageManager.servingHomeSpace!, runtime);
      return Promise.resolve();
    };
    clientManager = SharedServerStorageManager.connectTo(server, {
      as: aliceSigner,
    });
    clientRuntime = new Runtime({
      apiUrl: new URL(import.meta.url),
      storageManager: clientManager,
      experimental: { serverExecution: true },
    });
    const compiled = await clientRuntime.patternManager.compilePattern({
      main: "/main.tsx",
      files: [{
        name: "/main.tsx",
        contents: `
import {
  action,
  computed,
  pattern,
  type Stream,
  type Writable,
} from "commonfabric";
const Room = pattern<{ title: string }, { title: string; letters: string[] }>(
  ({ title }) => {
    const chars = computed(() => title.split(""));
    return { title, letters: chars.map((char) => char.toUpperCase()) };
  },
);
export default pattern<
  { rooms: Writable<{ letters: string[] }[]> },
  { create: Stream<{ title: string }>; spelled: string }
>(({ rooms }) => ({
  create: action(({ title }: { title: string }) => {
    rooms.push(Room.inSpace("lobby")({ title }));
  }),
  spelled: computed(() =>
    rooms.get().map((room) => (room.letters ?? []).join("")).join(",")
  ),
}));`,
      }],
    }, { space: homeSpace });
    const argument = clientRuntime.getCell<{ rooms: unknown[] }>(
      homeSpace,
      "in-space-derivation-argument",
    );
    const result = clientRuntime.getCell<{ create: unknown; spelled: string }>(
      homeSpace,
      "in-space-derivation-result",
      compiled.resultSchema,
    );
    await Promise.all([argument.sync(), result.sync()]);
    const seed = clientRuntime.edit();
    argument.withTx(seed).set({ rooms: [] });
    clientRuntime.run(seed, compiled, argument, result);
    expect((await seed.commit().settled).error).toBeUndefined();
    await clientManager.synced();
    host = newHost();

    result.key("create").send({ title: "lobby" });
    await waitForCellValue<string>(
      clientRuntime,
      result.key("spelled"),
      (spelled) => spelled === "LOBBY",
      { stuckLabel: "the home derivation to read the room's letters" },
    );
    await servingRuntimes.get(homeSpace)!.idle();
    const engine = await server.engineForSpace(homeSpace);
    const rooms = (readDoc(engine, {
      id: argument.getAsNormalizedFullLink().id,
    })?.value as { rooms?: unknown[] } | undefined)?.rooms ?? [];

    const homeRuntime = servingRuntimes.get(homeSpace)!;

    expect(rooms).toHaveLength(1);
    expect(servingRuntimes.has(parseLink(rooms[0])!.space!)).toBe(true);
    expect(
      homeRuntime.runner.isRunning(
        homeRuntime.getCellFromLink(parseLink(rooms[0])!),
      ),
    ).toBe(false);
    expect(host!.stats().foreignWriteRefusals).toBe(0);
  });

  it("leaves a served `inSpace(name)` child's nested streams addressable once the child is provisioned, before the space it is placed in serves it", async () => {
    // The child's `add` is a stream of a pattern nested in it, which exists
    // once the child's graph is instantiated. The creating handler queues a
    // home event that sends to it, and the room space's serving runtime is
    // held back until that event has run, so the send finds only what the
    // provisioning batch stored. A send that does not find a stream there
    // writes into the room space instead of appending an event to it.
    const roomRuntimeHeld = Promise.withResolvers<void>();
    onServingRuntime = (runtime) =>
      runtime.storageManager.servingHomeSpace === homeSpace
        ? Promise.resolve()
        : roomRuntimeHeld.promise;
    try {
      clientManager = SharedServerStorageManager.connectTo(server, {
        as: aliceSigner,
      });
      clientRuntime = new Runtime({
        apiUrl: new URL(import.meta.url),
        storageManager: clientManager,
        experimental: { serverExecution: true },
      });
      const compiled = await clientRuntime.patternManager.compilePattern({
        main: "/main.tsx",
        files: [{
          name: "/main.tsx",
          contents: `
import {
  type Cell,
  handler,
  pattern,
  type Stream,
  type Writable,
} from "commonfabric";
type RoomLink = { names: string[] };
const addName = handler<{ name: string }, { names: Writable<string[]> }>(
  ({ name }, { names }) => {
    names.push(name);
  },
);
const Core = pattern<
  { names: Writable<string[]> },
  { add: Stream<{ name: string }> }
>(({ names }) => ({ add: addName({ names }) }));
const Room = pattern<
  { names: Writable<string[]> },
  { names: string[]; add: Stream<{ name: string }> }
>(({ names }) => {
  const core = Core({ names });
  return { names, add: core.add };
});
function roomLinkOf(room: unknown): Cell<RoomLink>;
function roomLinkOf(room: unknown): unknown {
  return room;
}
function addStreamOf(
  room: Cell<RoomLink>,
): Cell<{ add: Stream<{ name: string }> }>;
function addStreamOf(room: Cell<RoomLink>): unknown {
  return room;
}
const joinRoom = handler<{ room: Cell<RoomLink> }, Record<PropertyKey, never>>(
  (event) => {
    addStreamOf(event.room).key("add").send({ name: "ada" });
  },
);
const create = handler<
  { title: string },
  {
    rooms: Writable<Cell<RoomLink>[]>;
    joining: Stream<{ room: Cell<RoomLink> }>;
  }
>((_, { rooms, joining }) => {
  const room = roomLinkOf(Room.inSpace("lobby")({ names: [] }));
  rooms.push(room);
  joining.send({ room });
});
export default pattern<
  { rooms: Writable<Cell<RoomLink>[]> },
  {
    create: Stream<{ title: string }>;
    joining: Stream<{ room: Cell<RoomLink> }>;
  }
>(({ rooms }) => {
  const joining = joinRoom({});
  return { create: create({ rooms, joining }), joining };
});`,
        }],
      }, { space: homeSpace });
      const argument = clientRuntime.getCell<{ rooms: unknown[] }>(
        homeSpace,
        "in-space-nested-stream-argument",
      );
      const result = clientRuntime.getCell<{ create: unknown }>(
        homeSpace,
        "in-space-nested-stream-result",
        compiled.resultSchema,
      );
      await Promise.all([argument.sync(), result.sync()]);
      const seed = clientRuntime.edit();
      argument.withTx(seed).set({ rooms: [] });
      clientRuntime.run(seed, compiled, argument, result);
      expect((await seed.commit().settled).error).toBeUndefined();
      await clientManager.synced();
      host = newHost();
      const engine = await server.engineForSpace(homeSpace);
      const entries = (): NonNullable<StreamEventsDocValue["entries"]> =>
        (engine.database.prepare(
          "SELECT id FROM head WHERE id LIKE 'of:stream-events:%' AND op != 'delete'",
        ).all() as { id: string }[]).flatMap(({ id }) =>
          (readDoc(engine, { id })?.value as StreamEventsDocValue)?.entries ??
            []
        );

      result.key("create").send({ title: "lobby" });
      await clientManager.synced();
      await awaitAdmitted(
        server,
        () =>
          entries().length === 2 &&
          entries().every((entry) => entry.consequenced),
      );
      const failures = entries().map((entry) => entry.status);
      roomRuntimeHeld.resolve();
      const rooms = (readDoc(engine, {
        id: argument.getAsNormalizedFullLink().id,
      })?.value as { rooms?: unknown[] } | undefined)?.rooms ?? [];
      const room = clientRuntime.getCellFromLink<{ names: string[] }>(
        parseLink(rooms[0])!,
        {
          type: "object",
          properties: { names: { type: "array", items: { type: "string" } } },
        },
      );
      const names = await waitForCellValue<string[]>(
        clientRuntime,
        room.key("names"),
        (names) => names !== undefined && names.length > 0,
        { stuckLabel: "the room space's loop to run the queued add" },
      );

      expect(failures).toEqual([undefined, undefined]);
      expect(names).toEqual(["ada"]);
    } finally {
      roomRuntimeHeld.resolve();
    }
  });

  it("a served `inSpace(..., { root: true })` places its child as the root of the space it creates, whose genesis seals the reservation", async () => {
    // The default root is servable, so the room space's own serving ensure
    // can create one there if it reaches the space before the child.
    const defaultAppSource = [
      "import { pattern } from 'commonfabric';",
      "export default pattern<Record<string, never>, { marker: string }>(",
      "  () => ({ marker: 'default-app' }),",
      ");",
    ].join("\n");
    const defaultAppIdentity = await resolveEntryIdentity(
      DEFAULT_APP_ROUTE,
      () => Promise.resolve(defaultAppSource),
    );
    const originalFetch = globalThis.fetch;
    globalThis.fetch = ((input: Request | URL | string) => {
      const url = new URL(input instanceof Request ? input.url : String(input));
      return Promise.resolve(
        url.pathname !== DEFAULT_APP_ROUTE
          ? new Response("not found", { status: 404 })
          : url.searchParams.has("identity")
          ? new Response(defaultAppIdentity, { status: 200 })
          : new Response(defaultAppSource, { status: 200 }),
      );
    }) as typeof fetch;
    try {
      clientManager = SharedServerStorageManager.connectTo(server, {
        as: aliceSigner,
      });
      clientRuntime = new Runtime({
        apiUrl: new URL(import.meta.url),
        storageManager: clientManager,
        experimental: { serverExecution: true },
      });
      const compiled = await clientRuntime.patternManager.compilePattern({
        main: "/main.tsx",
        files: [{
          name: "/main.tsx",
          contents: `
import { action, pattern, type Stream, type Writable } from "commonfabric";
const Room = pattern<{ title: string }, { title: string }>(
  ({ title }) => ({ title }),
);
export default pattern<
  { rooms: Writable<unknown[]> },
  { create: Stream<{ title: string }> }
>(({ rooms }) => ({
  create: action(({ title }: { title: string }) => {
    rooms.push(Room.inSpace(undefined, { root: true })({ title }));
  }),
}));`,
        }],
      }, { space: homeSpace });
      const argument = clientRuntime.getCell<{ rooms: unknown[] }>(
        homeSpace,
        "in-space-root-argument",
      );
      const result = clientRuntime.getCell<{ create: unknown }>(
        homeSpace,
        "in-space-root-result",
        compiled.resultSchema,
      );
      await Promise.all([argument.sync(), result.sync()]);
      const seed = clientRuntime.edit();
      argument.withTx(seed).set({ rooms: [] });
      clientRuntime.run(seed, compiled, argument, result);
      expect((await seed.commit().settled).error).toBeUndefined();
      await clientManager.synced();
      host = newHost();

      result.key("create").send({ title: "lobby" });
      await clientManager.synced();
      const engine = await server.engineForSpace(homeSpace);
      const rooms = (): unknown[] =>
        (readDoc(engine, { id: argument.getAsNormalizedFullLink().id })
          ?.value as { rooms?: unknown[] } | undefined)?.rooms ?? [];
      await awaitAdmitted(server, () => rooms().length > 0);
      const roomSpace = parseLink(rooms()[0])!.space! as MemorySpace;
      expect(roomSpace).not.toBe(homeSpace);
      expect(readGenesisRoot(await server.engineForSpace(roomSpace))).toEqual({
        cause: inSpaceRootCause(roomSpace),
      });
      const root = await resolveSpaceRootPattern(clientRuntime, roomSpace);
      expect(
        root?.equals(
          clientRuntime.getCell(roomSpace, inSpaceRootCause(roomSpace)),
        ),
      ).toBe(true);
      expect(
        await root!.key("title").asSchema({ type: "string" }).pull(),
      ).toBe("lobby");
    } finally {
      globalThis.fetch = originalFetch;
    }
  });

  it("commits a served `.inSpace()` create on its first attempt when the next event on its stream arrives while its new space closes", async () => {
    // A served `.inSpace()` create closes the new space first and the home
    // space after, and checks the home space's documents again once the new
    // space's close returns. Among them is the create stream's sidecar,
    // where the delivery marks the entry it handles. The client fires the
    // second create in that window, which appends to the sidecar: an entry
    // added after the last, every earlier one as it was. Refused for it, the
    // first create's commit failed with its new space already written, and
    // the event ran again later, behind the second when the drain had
    // queued that one already: the Home profile picker then listed two
    // profiles in the opposite order from their creation.
    const servingRuntimes = new Map<MemorySpace, Runtime>();
    // The error of every event handler commit a serving runtime reports.
    const commitErrors: string[] = [];
    onServingRuntime = (runtime) => {
      servingRuntimes.set(runtime.storageManager.servingHomeSpace!, runtime);
      runtime.telemetry.addEventListener("telemetry", (event) => {
        if (!(event instanceof CustomEvent)) return;
        const detail: unknown = event.detail;
        const marker = isObjectNotArray(detail) ? detail.marker : undefined;
        if (
          isObjectNotArray(marker) &&
          marker.type === "scheduler.event.commit" &&
          typeof marker.error === "string"
        ) {
          commitErrors.push(marker.error);
        }
      });
      return Promise.resolve();
    };
    clientManager = SharedServerStorageManager.connectTo(server, {
      as: aliceSigner,
    });
    clientRuntime = new Runtime({
      apiUrl: new URL(import.meta.url),
      storageManager: clientManager,
      experimental: { serverExecution: true },
    });
    const compiled = await clientRuntime.patternManager.compilePattern({
      main: "/main.tsx",
      files: [{
        name: "/main.tsx",
        contents: `
import { action, pattern, type Stream, type Writable } from "commonfabric";
const Room = pattern<{ title: string }, { title: string }>(
  ({ title }) => ({ title }),
);
export default pattern<
  { rooms: Writable<unknown[]> },
  { create: Stream<{ title: string }> }
>(({ rooms }) => ({
  create: action(({ title }: { title: string }) => {
    rooms.push(Room.inSpace(undefined)({ title }));
  }),
}));`,
      }],
    }, { space: homeSpace });
    const argument = clientRuntime.getCell<{ rooms: unknown[] }>(
      homeSpace,
      "in-space-order-argument",
    );
    const result = clientRuntime.getCell<{ create: unknown }>(
      homeSpace,
      "in-space-order-result",
      compiled.resultSchema,
    );
    await Promise.all([argument.sync(), result.sync()]);
    const seed = clientRuntime.edit();
    argument.withTx(seed).set({ rooms: [] });
    clientRuntime.run(seed, compiled, argument, result);
    expect((await seed.commit().settled).error).toBeUndefined();
    await clientManager.synced();
    const create = result.key("create").resolveAsCell();
    const stream = create.getAsNormalizedFullLink();
    const sidecarId = streamEntriesDocId({
      id: stream.id,
      path: [...stream.path],
      scope: stream.scope,
    });

    // The new space's close asks the memory server whether the acting user
    // may write it, and the home space's check waits on the answer. The
    // second create fires there, and the answer comes once the serving
    // runtime's replica holds its entry.
    const probe = server.foreignWriteAuthorityFor.bind(server);
    let firstRoomSpace: string | undefined;
    server.foreignWriteAuthorityFor = async (space, principal) => {
      if (firstRoomSpace === undefined && space !== homeSpace) {
        firstRoomSpace = space;
        create.send({ title: "second" });
        await clientManager.synced();
        const serving = servingRuntimes.get(homeSpace)!;
        const replica = serving.storageManager.open(homeSpace).replica;
        await awaitReplica(
          serving.storageManager,
          () => sidecarEntries(replica, sidecarId).length === 2,
        );
      }
      return await probe(space, principal);
    };
    host = newHost();

    create.send({ title: "first" });
    const engine = await server.engineForSpace(homeSpace);
    const rooms = (): unknown[] =>
      (readDoc(engine, { id: argument.getAsNormalizedFullLink().id })
        ?.value as { rooms?: unknown[] } | undefined)?.rooms ?? [];
    await awaitAdmitted(server, () => rooms().length === 2);
    // The first create's home writes landed with the space its close made,
    // on its first attempt.
    expect(firstRoomSpace).toBeDefined();
    expect(parseLink(rooms()[0])!.space).toBe(firstRoomSpace);
    expect(commitErrors).toEqual([]);
    const titles = await Promise.all(
      rooms().map((room) =>
        clientRuntime.getCellFromLink(parseLink(room)!).key("title").asSchema({
          type: "string",
        }).pull()
      ),
    );
    expect(titles).toEqual(["first", "second"]);
  });

  it("refuses a transaction that read a stream's whole entries log once an event is appended to it, and commits one that read only an entry it held", async () => {
    // No serving loop runs, so nothing but the client's own appends changes
    // the stream's sidecar.
    clientManager = SharedServerStorageManager.connectTo(server, {
      as: aliceSigner,
    });
    clientRuntime = new Runtime({
      apiUrl: new URL(import.meta.url),
      storageManager: clientManager,
      experimental: { serverExecution: true },
    });
    const compiled = await clientRuntime.patternManager.compilePattern({
      main: "/main.tsx",
      files: [{
        name: "/main.tsx",
        contents: `
import { action, pattern, type Stream } from "commonfabric";
export default pattern<Record<string, never>, { fire: Stream<{ n: number }> }>(
  () => ({ fire: action((_: { n: number }) => {}) }),
);`,
      }],
    }, { space: homeSpace });
    const argument = clientRuntime.getCell<Record<string, never>>(
      homeSpace,
      "sidecar-reads-argument",
    );
    const result = clientRuntime.getCell<{ fire: unknown }>(
      homeSpace,
      "sidecar-reads-result",
      compiled.resultSchema,
    );
    await Promise.all([argument.sync(), result.sync()]);
    const seed = clientRuntime.edit();
    argument.withTx(seed).set({});
    clientRuntime.run(seed, compiled, argument, result);
    expect((await seed.commit().settled).error).toBeUndefined();
    const fire = result.key("fire").resolveAsCell();
    const stream = fire.getAsNormalizedFullLink();
    const sidecarId = toURI(streamEntriesDocId({
      id: stream.id,
      path: [...stream.path],
      scope: stream.scope,
    }));
    const replica = clientManager.open(homeSpace).replica;
    fire.send({ n: 1 });
    await clientManager.synced();
    await awaitReplica(
      clientManager,
      () => sidecarEntries(replica, sidecarId).length === 1,
    );

    const log = { space: homeSpace, scope: "space" as const, id: sidecarId };
    const wholeLog = clientRuntime.edit();
    wholeLog.readValueOrThrow({ ...log, path: ["entries"] });
    wholeLog.writeValueOrThrow({
      ...log,
      id: "of:sidecar-reads-whole",
      path: [],
    }, { v: 1 });
    const heldEntry = clientRuntime.edit();
    heldEntry.readValueOrThrow({ ...log, path: ["entries", "0"] });
    heldEntry.writeValueOrThrow({
      ...log,
      id: "of:sidecar-reads-held",
      path: [],
    }, { v: 1 });

    fire.send({ n: 2 });
    await clientManager.synced();
    await awaitReplica(
      clientManager,
      () => sidecarEntries(replica, sidecarId).length === 2,
    );

    expect((await wholeLog.commit().settled).error?.name).toBe(
      "StorageTransactionInconsistent",
    );
    expect((await heldEntry.commit().settled).error).toBeUndefined();
  });
});
