/**
 * A person's own toolshed serving a piece of theirs, whose home is held by
 * another server: a deployment the person also uses. The toolshed runs under
 * the person's own key, as a person's toolshed does, and reaches every space
 * but the one it serves through its own memory, which does not hold the home.
 * A wish in the piece reads the home, so the serving runtime must read it
 * where it lives.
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
import { applyCommit } from "@commonfabric/memory/v2/engine";
import { resolveSpaceStoreUrl } from "@commonfabric/memory/v2/storage-path";
import { EmulatedStorageManager } from "../src/storage/v2-emulate.ts";
import { Runtime } from "../src/runtime.ts";
import type { MemorySpace } from "../src/storage/interface.ts";
import { ExecutorHost } from "../src/executor/host.ts";
import { LoopbackStorageManager } from "../src/executor/loopback-storage.ts";
import { servedRequestHandler } from "../src/executor/served-requests.ts";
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
/** The client whose demand activates the served space. The host takes no
 * demand from its own service identity, which here is Alice's key. */
const viewerSigner = await Identity.fromPassphrase("home elsewhere viewer");
/** Alice, and her home: a person's home is the space of their own DID. */
const alice = aliceSigner.did() as MemorySpace;
/** A space of Alice's that her own toolshed serves. */
const servedSpace = servedSigner.did() as MemorySpace;

const NOTE_ID = "of:home-elsewhere-note";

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
   * identity is Alice's key, and its route to every space but the served one
   * is its own memory (`MEMORY_URL` names the toolshed itself). */
  const newHost = (): ExecutorHost =>
    new ExecutorHost({
      server: toolshed,
      route: {
        createTransport: () =>
          MemoryClient.loopback(toolshed, { inProcess: false }),
        sessionOpenAuth: testPrincipalSessionOpenAuthFactory(aliceSigner),
      },
      serviceIdentity: alice,
      createRuntime: (space, context) => {
        const manager = LoopbackStorageManager.connect(toolshed, {
          as: aliceSigner,
          servingHomeSpace: space,
          ...(context.route === undefined ? {} : { route: context.route }),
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
      onActivationSettled: (space, outcome) => {
        if (space === servedSpace && outcome === "active") {
          activations.record(outcome);
        }
      },
    });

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
      acl: { mode: "off", delegatingDids: [alice] },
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
      homeStoreOnToolshed: await hasStore(toolshedStore, alice),
    }).toEqual({ note: "alice's note", homeStoreOnToolshed: false });
  });
});
