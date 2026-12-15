/**
 * A person's own toolshed serving a piece of theirs, whose home is held by
 * another server: a deployment the person also uses (serving-loop.md §2, "A
 * space at a host the launch names"). The toolshed runs under the person's
 * own key, as a person's toolshed does, and reaches every space but the one
 * it serves through its own memory, which does not hold the home. Its launch
 * names the deployment as the home's host, so the serving runtime reads the
 * home there, in an ordinary session signed by the person's key.
 *
 * The two servers have store directories of their own.
 */

import { expect } from "@std/expect";
import { toFileUrl } from "@std/path";
import { Identity } from "@commonfabric/identity";
import * as MemoryV2Server from "@commonfabric/memory/v2/server";
import * as MemoryClient from "@commonfabric/memory/v2/client";
import { authorizeLoopbackSessionOpen } from "@commonfabric/memory/v2/session-open-auth";
import { acquireServerExecutionEnabler } from "@commonfabric/memory/v2";
import { applyCommit, read as readDoc } from "@commonfabric/memory/v2/engine";
import { resolveSpaceStoreUrl } from "@commonfabric/memory/v2/storage-path";
import { EmulatedStorageManager } from "../src/storage/v2-emulate.ts";
import { Runtime } from "../src/runtime.ts";
import { DocumentLoadError, loadDocument } from "../src/document-readiness.ts";
import {
  storageAddressForHost,
  toSpaceWebSocketAddress,
  WebSocketTransport,
} from "../src/storage/v2-remote-session.ts";
import type { MemorySpace } from "../src/storage/interface.ts";
import {
  ExecutorHost,
  type ExecutorHostOptions,
} from "../src/executor/host.ts";
import { LoopbackStorageManager } from "../src/executor/loopback-storage.ts";
import { servedRequestHandler } from "../src/executor/served-requests.ts";
import { stampWaveRunContext } from "../src/executor/wave.ts";
import { namesInstancesByDefault } from "../src/builder/instance-name.ts";
import { ArrivalLog } from "./support/serving-waits.ts";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";
import { useRealClock } from "@commonfabric/test-support/fake-clock";
import {
  TEST_SESSION_OPEN_AUDIENCE,
  testPrincipalSessionOpenAuthFactory,
} from "./memory-v2-test-utils.ts";

// Two live servers: closing the host parks its space under the dispose
// deadline, which auto-advance would fire at once.
useRealClock();

const aliceSigner = await Identity.fromPassphrase("home elsewhere alice");
const deploymentSigner = await Identity.fromPassphrase(
  "home elsewhere deployment",
);
const servedSigner = await Identity.fromPassphrase("home elsewhere served");
/** Someone whose toolshed's launch names Alice's home: its key is not hers. */
const bobSigner = await Identity.fromPassphrase("home elsewhere bob");
/** The client whose demand activates the served space. The host takes no
 * demand from its own service identity, which here is Alice's key. */
const viewerSigner = await Identity.fromPassphrase("home elsewhere viewer");
/** Alice, and her home: a person's home is the space of their own DID. */
const alice = aliceSigner.did() as MemorySpace;
/** A space of Alice's that her own toolshed serves. */
const servedSpace = servedSigner.did() as MemorySpace;

const NOTE_ID = "of:home-elsewhere-note";

/** Where the deployment is, as the toolshed's launch names it. */
const DEPLOYMENT_ORIGIN = "https://deployment.example";

describe("a person's own toolshed whose home another server holds", () => {
  let roots: string[];
  let toolshedStore: URL;
  /** Alice's own toolshed, which runs under her key. */
  let toolshed: MemoryV2Server.Server;
  /** The deployment that holds Alice's home. */
  let deployment: MemoryV2Server.Server;
  let host: ExecutorHost | undefined;
  let managers: EmulatedStorageManager[];
  let runtimes: Runtime[];
  let cleanups: (() => void)[];
  let servingRuntime: Runtime | undefined;
  let activations: ArrivalLog<string>;
  let waveCycles: ArrivalLog<void>;
  /** Each origin a serving runtime dialed for a space at a named host. */
  let dialed: string[];
  /** Whether the deployment cannot be reached. */
  let unreachable: boolean;
  let releaseServerExecution: () => void;

  const commitDirect = async (
    server: MemoryV2Server.Server,
    space: MemorySpace,
    principal: string,
    operations: { op: "set"; id: string; value: unknown }[],
  ): Promise<void> => {
    applyCommit(await server.engineForSpace(space), {
      sessionId: crypto.randomUUID(),
      space,
      principal,
      commit: {
        localSeq: 1,
        reads: { confirmed: [], pending: [] },
        operations: operations as never,
      },
    });
  };

  const hasStore = async (store: URL, space: string): Promise<boolean> => {
    try {
      await Deno.stat(
        resolveSpaceStoreUrl(store, space as `did:key:${string}`),
      );
      return true;
    } catch (error) {
      if (error instanceof Deno.errors.NotFound) return false;
      throw error;
    }
  };

  /** The toolshed's host, set up as a person's toolshed is: its service
   * identity is its person's key, Alice's unless `signer` says otherwise, its
   * route to every space but the served one is its own memory (`MEMORY_URL`
   * names the toolshed itself), and its launch names the deployment as
   * Alice's home's host. */
  const hostOptions = (
    signer: Identity = aliceSigner,
  ): ExecutorHostOptions => ({
    server: toolshed,
    route: {
      createTransport: () =>
        MemoryClient.loopback(toolshed, { inProcess: false }),
      sessionOpenAuth: testPrincipalSessionOpenAuthFactory(signer),
    },
    serviceIdentity: signer.did(),
    createRuntime: (space, context) => {
      const manager = LoopbackStorageManager.connect(toolshed, {
        as: signer,
        servingHomeSpace: space,
        spaceHostTransport: (address, hosted) => {
          dialed.push(address.origin);
          // Port 9 on the loopback address has no listener.
          return unreachable
            ? new WebSocketTransport(
              toSpaceWebSocketAddress(
                storageAddressForHost(new URL("http://127.0.0.1:9")),
                hosted,
              ),
            )
            : MemoryClient.loopback(deployment, { inProcess: false });
        },
        ...(context.route === undefined ? {} : { route: context.route }),
        spaceHostMap: { [alice]: DEPLOYMENT_ORIGIN },
      });
      const runtime = new Runtime({
        apiUrl: new URL(import.meta.url),
        storageManager: manager,
        servingPosture: true,
        experimental: { serverExecution: true },
      });
      servingRuntime = runtime;
      return Promise.resolve({
        runtime,
        dispose: async () => {
          await runtime.dispose();
          await manager.close();
        },
      });
    },
    policy: { flushDeadlineMs: 5_000, idleParkMs: 600_000 },
    onWaveCycle: (space) => {
      if (space === servedSpace) waveCycles.record();
    },
    onActivationSettled: (space, outcome) => {
      if (space === servedSpace) activations.record(outcome);
    },
  });

  const newHost = (signer: Identity = aliceSigner): ExecutorHost =>
    new ExecutorHost(hostOptions(signer));

  /** Activates the served space through a client demanding a document in
   * it, and returns its serving runtime once active. */
  const activateServed = async (): Promise<Runtime> => {
    const manager = EmulatedStorageManager.connectTo(toolshed, {
      as: viewerSigner,
    });
    managers.push(manager);
    const runtime = new Runtime({
      apiUrl: new URL(import.meta.url),
      storageManager: manager,
    });
    runtimes.push(runtime);
    const demand = runtime.getCell<{ n: number }>(
      servedSpace,
      "home-elsewhere-demand",
      undefined,
    );
    cleanups.push(demand.sink(() => {}));
    await activations.reached(1);
    expect(activations.entries[0]).toBe("active");
    return servingRuntime!;
  };

  beforeEach(async () => {
    releaseServerExecution = acquireServerExecutionEnabler();
    roots = [
      await Deno.makeTempDir({ prefix: "home-elsewhere-toolshed-" }),
      await Deno.makeTempDir({ prefix: "home-elsewhere-deployment-" }),
    ];
    toolshedStore = toFileUrl(`${roots[0]}/`);
    toolshed = new MemoryV2Server.Server({
      authorizeSessionOpen: authorizeLoopbackSessionOpen,
      sessionOpenAuth: { audience: TEST_SESSION_OPEN_AUDIENCE },
      subscriptionRefreshDelayMs: 0,
      store: toolshedStore,
      acl: { mode: "off", delegatingDids: [alice, bobSigner.did()] },
      namesInstances: namesInstancesByDefault,
    });
    toolshed.setServedRequestHandler(
      servedRequestHandler({ server: toolshed }),
    );
    deployment = new MemoryV2Server.Server({
      authorizeSessionOpen: authorizeLoopbackSessionOpen,
      sessionOpenAuth: { audience: TEST_SESSION_OPEN_AUDIENCE },
      subscriptionRefreshDelayMs: 0,
      store: toFileUrl(`${roots[1]}/`),
      acl: { mode: "enforce", delegatingDids: [deploymentSigner.did()] },
      namesInstances: namesInstancesByDefault,
    });
    managers = [];
    runtimes = [];
    cleanups = [];
    host = undefined;
    servingRuntime = undefined;
    activations = new ArrivalLog();
    waveCycles = new ArrivalLog();
    dialed = [];
    unreachable = false;

    // Alice's home, on the deployment alone, with a note in it.
    await commitDirect(deployment, alice, alice, [
      { op: "set", id: `of:${alice}`, value: { value: { [alice]: "OWNER" } } },
      { op: "set", id: NOTE_ID, value: { value: "alice's note" } },
    ]);
    // The served space, on her toolshed.
    await commitDirect(toolshed, servedSpace, servedSpace, [{
      op: "set",
      id: `of:${servedSpace}`,
      value: { value: { [alice]: "OWNER" } },
    }]);
  });

  afterEach(async () => {
    for (const cleanup of cleanups) cleanup();
    await host?.close();
    for (const runtime of runtimes) await runtime.dispose();
    for (const manager of managers) await manager.close();
    await toolshed.close();
    await deployment.close();
    for (const root of roots) await Deno.remove(root, { recursive: true });
    releaseServerExecution();
  });

  it("reads the person's home where it lives, and keeps no copy of it on the toolshed", async () => {
    host = newHost();
    const serving = await activateServed();

    const note = serving.getCellFromEntityId<string>(alice, NOTE_ID);
    await note.sync();
    await serving.storageManager.synced();

    expect({
      note: note.get(),
      dialed: [...new Set(dialed)],
      homeStoreOnToolshed: await hasStore(toolshedStore, alice),
    }).toEqual({
      note: "alice's note",
      dialed: [DEPLOYMENT_ORIGIN],
      homeStoreOnToolshed: false,
    });
  });

  it("fails a load from the home where its host refuses the toolshed's key, with the reason, rather than reading an empty home", async () => {
    // Bob's toolshed, whose launch names Alice's home, which grants Bob
    // nothing.
    host = newHost(bobSigner);
    const serving = await activateServed();

    const failure = await loadDocument(
      serving,
      serving.getCellFromEntityId<string>(alice, NOTE_ID),
    ).then(() => "loaded", (error: unknown) => error);

    expect(failure).toBeInstanceOf(DocumentLoadError);
    expect(String(failure instanceof Error ? failure.cause : "")).toContain(
      "lacks READ",
    );
    expect(await hasStore(toolshedStore, alice)).toBe(false);
  });

  it("fails a load from the home where its host cannot be reached, and still serves the space", async () => {
    unreachable = true;
    host = newHost();
    const serving = await activateServed();

    const failure = await loadDocument(
      serving,
      serving.getCellFromEntityId<string>(alice, NOTE_ID),
    ).then(() => "loaded", (error: unknown) => error);

    expect(failure).toBeInstanceOf(DocumentLoadError);
    expect(await hasStore(toolshedStore, alice)).toBe(false);
  });

  it("reads a document the reached home does not hold as absent", async () => {
    host = newHost();
    const serving = await activateServed();

    expect(
      await loadDocument(
        serving,
        serving.getCellFromEntityId<string>(alice, "of:home-elsewhere-none"),
      ),
    ).toBe(false);
  });

  it("refuses a served write into the home, which changes nothing at the deployment and makes no copy on the toolshed", async () => {
    host = newHost();
    const serving = await activateServed();
    const note = serving.getCellFromEntityId<string>(alice, NOTE_ID);
    await note.sync();

    const tx = serving.edit();
    stampWaveRunContext(tx, {
      actionId: "home-elsewhere-handler",
      kind: "event-handler",
      eventId: "e-home-elsewhere",
      acting: { user: alice, session: "sess-home-elsewhere" },
      capabilityRef: "event-consequence:e-home-elsewhere",
    });
    note.withTx(tx).set("overwritten");
    await tx.commit().settled;
    // The wave the write joined commits, or fails its foreign part, as the
    // cycle it closed in ends.
    await waveCycles.reached(waveCycles.entries.length + 1);

    expect({
      atDeployment: readDoc(await deployment.engineForSpace(alice), {
        id: NOTE_ID,
      })?.value,
      homeStoreOnToolshed: await hasStore(toolshedStore, alice),
    }).toEqual({ atDeployment: "alice's note", homeStoreOnToolshed: false });
  });

  it("refuses a served write into the home where the toolshed keeps a stale copy of the home that grants it", async () => {
    // A copy of Alice's home on her toolshed, as one that read the home
    // through its own memory made, granting her what the wave's own grant
    // check admits a write on.
    await commitDirect(toolshed, alice, alice, [
      { op: "set", id: `of:${alice}`, value: { value: { [alice]: "OWNER" } } },
      { op: "set", id: NOTE_ID, value: { value: "a stale note" } },
    ]);
    host = newHost();
    const serving = await activateServed();
    const note = serving.getCellFromEntityId<string>(alice, NOTE_ID);
    await note.sync();

    const tx = serving.edit();
    stampWaveRunContext(tx, {
      actionId: "home-elsewhere-stale-handler",
      kind: "event-handler",
      eventId: "e-home-elsewhere-stale",
      acting: { user: alice, session: "sess-home-elsewhere" },
      capabilityRef: "event-consequence:e-home-elsewhere-stale",
    });
    note.withTx(tx).set("overwritten");
    await tx.commit().settled;
    await waveCycles.reached(waveCycles.entries.length + 1);

    // Refused as the run's own write, once: a refusal left to the route
    // would fail the wave's commit as a foreign one and replay the event.
    expect({
      read: note.get(),
      atDeployment: readDoc(await deployment.engineForSpace(alice), {
        id: NOTE_ID,
      })?.value,
      onToolshed: readDoc(await toolshed.engineForSpace(alice), {
        id: NOTE_ID,
      })?.value,
      refusedAtSeal: host.stats().foreignWriteRefusals,
    }).toEqual({
      read: "alice's note",
      atDeployment: "alice's note",
      onToolshed: "a stale note",
      refusedAtSeal: 1,
    });
  });

  it("does not serve the home itself from a copy of the toolshed's own", async () => {
    const homeActivations = new ArrivalLog<string>();
    host = new ExecutorHost({
      ...hostOptions(),
      onActivationSettled: (space, outcome) => {
        if (space === alice) homeActivations.record(outcome);
      },
    });
    const manager = EmulatedStorageManager.connectTo(toolshed, {
      as: viewerSigner,
    });
    managers.push(manager);
    const runtime = new Runtime({
      apiUrl: new URL(import.meta.url),
      storageManager: manager,
    });
    runtimes.push(runtime);
    cleanups.push(
      runtime.getCell<{ n: number }>(alice, "home-elsewhere-demand", undefined)
        .sink(() => {}),
    );
    await homeActivations.reached(1);

    expect(homeActivations.entries[0]).toBe("failed");
  });
});
