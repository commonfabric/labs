/**
 * Spaces held by an owner's own toolshed (serving-loop.md §2, "A space held
 * by the owner's own toolshed"). The deployment and the owner's toolshed are
 * two memory servers over store directories of their own. The owner's
 * toolshed counts the deployment's service identity as a peer that only
 * reads. The deployment serves a space of Alice's, whose serving runtime
 * reads the record in Alice's home and reads her recorded space at its
 * holder.
 */

import { expect } from "@std/expect";
import { toFileUrl } from "@std/path";
import { Identity } from "@commonfabric/identity";
import * as MemoryV2Server from "@commonfabric/memory/v2/server";
import * as MemoryClient from "@commonfabric/memory/v2/client";
import { authorizeLoopbackSessionOpen } from "@commonfabric/memory/v2/session-open-auth";
import {
  acquireServerExecutionEnabler,
  type SqliteDbRef,
} from "@commonfabric/memory/v2";
import { applyCommit, read as readDoc } from "@commonfabric/memory/v2/engine";
import { resolveSpaceStoreUrl } from "@commonfabric/memory/v2/storage-path";
import { cfLink, table } from "@commonfabric/memory/sqlite/schema";
import { EmulatedStorageManager } from "../src/storage/v2-emulate.ts";
import { Runtime } from "../src/runtime.ts";
import type { MemorySpace } from "../src/storage/interface.ts";
import {
  storageAddressForHost,
  toSpaceWebSocketAddress,
  WebSocketTransport,
} from "../src/storage/v2-remote-session.ts";
import { ExecutorHost } from "../src/executor/host.ts";
import { LoopbackStorageManager } from "../src/executor/loopback-storage.ts";
import {
  isServedRefusal,
  type RoutedScope,
} from "../src/executor/routed-plane.ts";
import { servedRequestHandler } from "../src/executor/served-requests.ts";
import {
  heldSpaceWriteRefusal,
  type HolderOrigins,
  parseHolderOrigins,
  refusingHeldSpaces,
  spaceHoldersFromRecord,
} from "../src/executor/space-holders.ts";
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
  mountOver,
  TEST_SESSION_OPEN_AUDIENCE,
  testPrincipalSessionOpenAuthFactory,
} from "./memory-v2-test-utils.ts";

// Two live servers, a host and a toolshed reached over transports: closing the
// host parks its space under the dispose deadline, which auto-advance would
// fire at once.
useRealClock();

const serviceSigner = await Identity.fromPassphrase("space holders service");
const holderSigner = await Identity.fromPassphrase("space holders holder");
const aliceSigner = await Identity.fromPassphrase("space holders alice");
const bobSigner = await Identity.fromPassphrase("space holders bob");
const servedSigner = await Identity.fromPassphrase("space holders served");
const heldSigner = await Identity.fromPassphrase("space holders held");
const alice = aliceSigner.did() as MemorySpace;
const bob = bobSigner.did() as MemorySpace;
/** Alice's space the deployment serves. */
const servedSpace = servedSigner.did() as MemorySpace;
/** Alice's space her own toolshed holds. */
const heldSpace = heldSigner.did() as MemorySpace;

/** Where the tests' holder is, as a record names it. */
const HOLDER_ORIGIN = "https://holder.example:8443";

/** An allowed origin whose server relays to Bob's own toolshed. */
const RELAY_ORIGIN = "https://relay.example:8443";

const NOTE_ID = "of:space-holders-note";

const DB: SqliteDbRef = {
  id: "of:space-holders-db",
  tables: {
    notes: table({
      id: "integer primary key",
      author_cf_link: cfLink(),
      body: "text",
    }),
  },
};

/** The origins `value` lists, which the test expects it to. */
const originsOf = (value: string): HolderOrigins => {
  const parsed = parseHolderOrigins(value);
  if (parsed === undefined || "refused" in parsed) {
    throw new Error(`expected origins in ${value}`);
  }
  return parsed.origins;
};

describe("space-holders", () => {
  //
  // The allowed origins
  //

  describe("parseHolderOrigins()", () => {
    it("returns `undefined` for an absent or blank value", () => {
      expect(parseHolderOrigins(undefined)).toBeUndefined();
      expect(parseHolderOrigins(" , ")).toBeUndefined();
    });

    it("returns the reason for an entry that is not an HTTP or HTTPS origin", () => {
      expect(parseHolderOrigins("https://ok.example, wss://x.example"))
        .toEqual({
          refused: expect.stringContaining("wss://x.example"),
        });
      expect(parseHolderOrigins("https://x.example/path")).toEqual({
        refused: expect.stringContaining("path"),
      });
    });

    it("returns the reason for a `*` that is not a whole first label", () => {
      expect(parseHolderOrigins("https://a.*.example")).toEqual({
        refused: expect.stringContaining("first label"),
      });
      expect(parseHolderOrigins("https://x*.example")).toEqual({
        refused: expect.stringContaining("first label"),
      });
    });

    it("allows an exact origin, and no other scheme, host or port", () => {
      const origins = originsOf("https://holder.example:8443");

      expect(origins.allows(new URL("https://holder.example:8443"))).toBe(
        true,
      );
      expect(origins.allows(new URL("http://holder.example:8443"))).toBe(
        false,
      );
      expect(origins.allows(new URL("https://holder.example"))).toBe(false);
      expect(origins.allows(new URL("https://other.example:8443"))).toBe(
        false,
      );
      expect(origins.allows(new URL("https://a.holder.example:8443"))).toBe(
        false,
      );
    });

    it("allows every host under a `*.` suffix, and not the suffix itself or a lookalike", () => {
      const origins = originsOf("https://*.hosts.example");

      expect(origins.allows(new URL("https://a.hosts.example"))).toBe(true);
      expect(origins.allows(new URL("https://a.b.hosts.example"))).toBe(true);
      expect(origins.allows(new URL("https://hosts.example"))).toBe(false);
      expect(origins.allows(new URL("https://evilhosts.example"))).toBe(false);
      expect(origins.allows(new URL("https://a.hosts.example:444"))).toBe(
        false,
      );
    });
  });

  //
  // The record
  //

  describe("spaceHoldersFromRecord()", () => {
    const origins = originsOf(HOLDER_ORIGIN);

    it("returns each recorded space at its holder where the origin is allowed", () => {
      const holders = spaceHoldersFromRecord(
        {
          [heldSpace]: { address: HOLDER_ORIGIN, futureField: 1 },
        },
        alice,
        origins,
      );

      expect([...holders]).toEqual([[heldSpace, {
        address: new URL(HOLDER_ORIGIN),
        audience: alice,
      }]]);
    });

    it("returns a refusal for a space at an origin the deployment does not allow", () => {
      const holders = spaceHoldersFromRecord(
        {
          [heldSpace]: { address: "https://elsewhere.example" },
        },
        alice,
        origins,
      );

      expect(holders.get(heldSpace)).toEqual({
        refused: expect.stringContaining("not an origin this deployment"),
      });
    });

    it("returns a refusal for a malformed entry, and ignores a key that is no DID", () => {
      const holders = spaceHoldersFromRecord(
        {
          [heldSpace]: { address: `${HOLDER_ORIGIN}/api` },
          "not-a-did": { address: HOLDER_ORIGIN },
        },
        alice,
        origins,
      );

      expect([...holders.keys()]).toEqual([heldSpace]);
      expect(holders.get(heldSpace)).toHaveProperty("refused");
    });

    it("returns no holders for a record that is not an object", () => {
      expect(spaceHoldersFromRecord(undefined, alice, origins).size).toBe(0);
      expect(spaceHoldersFromRecord([HOLDER_ORIGIN], alice, origins).size)
        .toBe(0);
    });
  });

  //
  // Writes into a recorded space
  //

  describe("refusingHeldSpaces()", () => {
    const holders = spaceHoldersFromRecord(
      { [heldSpace]: { address: HOLDER_ORIGIN } },
      alice,
      originsOf(HOLDER_ORIGIN),
    );
    const sent: string[] = [];
    const scope: RoutedScope = {
      append: (space) => {
        sent.push(`append ${space}`);
        return Promise.resolve({ ok: { seq: 1, deduped: false } } as never);
      },
      commit: (space) => {
        sent.push(`commit ${space}`);
        return Promise.resolve({ seq: 1 });
      },
      acl: (space) => {
        sent.push(`acl ${space}`);
        return Promise.resolve({});
      },
      watchDocument: (space) => {
        sent.push(`watch ${space}`);
        return Promise.resolve(() => {});
      },
      dispose: () => {},
    };

    beforeEach(() => {
      sent.length = 0;
    });

    it("refuses an append, a commit, an access-list change and a watch in a recorded space as its owner would, sending none", async () => {
      const refusing = refusingHeldSpaces(scope, holders);

      for (
        const call of [
          () => refusing.append(heldSpace, {} as never),
          () => refusing.commit(heldSpace, {} as never),
          () => refusing.acl(heldSpace, {} as never),
          () => refusing.watchDocument(heldSpace, NOTE_ID, () => {}),
        ]
      ) {
        const thrown = await (call() as Promise<unknown>).then(
          () => undefined,
          (error: unknown) => error,
        );
        expect(isServedRefusal(thrown, "refused")).toBe(true);
      }
      expect(sent).toEqual([]);
    });

    it("sends an append, a commit, an access-list change and a watch in any other space", async () => {
      const refusing = refusingHeldSpaces(scope, holders);

      await refusing.append(servedSpace, {} as never);
      await refusing.commit(servedSpace, {} as never);
      await refusing.acl(servedSpace, {} as never);
      await refusing.watchDocument(servedSpace, NOTE_ID, () => {});

      expect(sent).toEqual([
        `append ${servedSpace}`,
        `commit ${servedSpace}`,
        `acl ${servedSpace}`,
        `watch ${servedSpace}`,
      ]);
    });

    it("returns a write refusal for a recorded space alone", () => {
      expect(heldSpaceWriteRefusal(holders, heldSpace)).toContain("only reads");
      expect(heldSpaceWriteRefusal(holders, servedSpace)).toBeUndefined();
      expect(heldSpaceWriteRefusal(undefined, heldSpace)).toBeUndefined();
    });
  });

  //
  // A deployment's serving runtime and the owner's toolshed
  //

  describe("a serving runtime of the deployment", () => {
    let roots: string[];
    let deploymentStore: URL;
    let deployment: MemoryV2Server.Server;
    let holder: MemoryV2Server.Server;
    /** Bob's own toolshed, which answers as Bob. */
    let bobToolshed: MemoryV2Server.Server;
    let hosts: ExecutorHost[];
    let managers: EmulatedStorageManager[];
    let runtimes: Runtime[];
    let clients: MemoryClient.Client[];
    let servingRuntime: Runtime | undefined;
    let activations: ArrivalLog<string>;
    let waveCycles: ArrivalLog<void>;
    /** Each origin a serving runtime dialed for a recorded space. */
    let dialed: string[];
    let releaseServerExecution: () => void;

    /** The transport to the holder at `address`: the test's holder at
     * {@link HOLDER_ORIGIN}, and a real WebSocket anywhere else. */
    const holderTransport = (
      address: URL,
      space: MemorySpace,
    ): MemoryClient.Transport => {
      dialed.push(address.origin);
      return address.origin === HOLDER_ORIGIN
        ? MemoryClient.loopback(holder, { inProcess: false })
        : address.origin === RELAY_ORIGIN
        ? MemoryClient.loopback(bobToolshed, { inProcess: false })
        : new WebSocketTransport(
          toSpaceWebSocketAddress(storageAddressForHost(address), space),
        );
    };

    /** A host on the deployment allowing `allowed` as holder origins. */
    const newHost = (allowed: string): ExecutorHost => {
      const host = new ExecutorHost({
        server: deployment,
        route: {
          createTransport: () =>
            MemoryClient.loopback(deployment, { inProcess: false }),
          sessionOpenAuth: testPrincipalSessionOpenAuthFactory(serviceSigner),
        },
        holderOrigins: originsOf(allowed),
        serviceIdentity: serviceSigner.did(),
        createRuntime: (space, context) => {
          const manager = LoopbackStorageManager.connect(deployment, {
            as: serviceSigner,
            servingHomeSpace: space,
            holderTransport,
            ...(context.foreignScopedReadGrant === undefined
              ? {}
              : { foreignScopedReadGrant: context.foreignScopedReadGrant }),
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
        onWaveCycle: (space) => {
          if (space === servedSpace) waveCycles.record();
        },
        onActivationSettled: (space, outcome) => {
          if (space === servedSpace && outcome === "active") {
            activations.record(outcome);
          }
        },
      });
      hosts.push(host);
      return host;
    };

    /** Commits `operations` into `space` on `server` engine-direct, as
     * `principal`. */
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

    /** The id of `home`'s space cell, the document holding its record. */
    const spaceCellId = (home: MemorySpace): string => {
      const manager = EmulatedStorageManager.connectTo(deployment, {
        as: aliceSigner,
      });
      managers.push(manager);
      const runtime = new Runtime({
        apiUrl: new URL(import.meta.url),
        storageManager: manager,
      });
      runtimes.push(runtime);
      return runtime.getSpaceCell(home).getAsNormalizedFullLink().id;
    };

    /** Creates `home` on the deployment, owned by its own DID, with `record`
     * as its space cell's `spaceHolders`. */
    const createHome = async (
      home: MemorySpace,
      record: Record<string, unknown>,
    ): Promise<void> => {
      await commitDirect(deployment, home, home, [
        { op: "set", id: `of:${home}`, value: { value: { [home]: "OWNER" } } },
        {
          op: "set",
          id: spaceCellId(home),
          value: { value: { spaceHolders: record } },
        },
      ]);
    };

    /** Activates the served space on the deployment's host through a client
     * of Alice's demanding a document in it, and returns its serving runtime
     * once active. */
    const activateServed = async (): Promise<Runtime> => {
      const manager = EmulatedStorageManager.connectTo(deployment, {
        as: aliceSigner,
      });
      managers.push(manager);
      const runtime = new Runtime({
        apiUrl: new URL(import.meta.url),
        storageManager: manager,
      });
      runtimes.push(runtime);
      const demand = runtime.getCell<{ n: number }>(
        servedSpace,
        "space-holders-demand",
        undefined,
      );
      const cancel = demand.sink(() => {});
      cleanups.push(cancel);
      await activations.reached(1);
      return servingRuntime!;
    };
    let cleanups: (() => void)[];

    /** Reads the note in the held space through `runtime`. */
    const readNote = async (runtime: Runtime): Promise<unknown> => {
      const cell = runtime.getCellFromEntityId<string>(heldSpace, NOTE_ID);
      await cell.sync();
      await runtime.storageManager.synced();
      return cell.get();
    };

    /**
     * A user's own toolshed over a store in `root`, answering as `identity`:
     * its own identity is its delegating class, and the deployment's service
     * identity a peer that only reads.
     */
    const newToolshed = (
      root: string,
      identity: string,
    ): MemoryV2Server.Server =>
      new MemoryV2Server.Server({
        authorizeSessionOpen: authorizeLoopbackSessionOpen,
        sessionOpenAuth: { audience: identity },
        subscriptionRefreshDelayMs: 0,
        store: toFileUrl(`${root}/`),
        requireExplicitAcl: true,
        acl: {
          mode: "enforce",
          delegatingDids: [holderSigner.did()],
          isDelegatingPeer: (principal) =>
            principal === serviceSigner.did() && "reads",
        },
        namesInstances: namesInstancesByDefault,
      });

    /** Whether `store` holds a store for `space`. */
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

    beforeEach(async () => {
      releaseServerExecution = acquireServerExecutionEnabler();
      roots = [
        await Deno.makeTempDir({ prefix: "space-holders-deployment-" }),
        await Deno.makeTempDir({ prefix: "space-holders-holder-" }),
        await Deno.makeTempDir({ prefix: "space-holders-bob-" }),
      ];
      deploymentStore = toFileUrl(`${roots[0]}/`);
      deployment = new MemoryV2Server.Server({
        authorizeSessionOpen: authorizeLoopbackSessionOpen,
        sessionOpenAuth: { audience: TEST_SESSION_OPEN_AUDIENCE },
        subscriptionRefreshDelayMs: 0,
        store: deploymentStore,
        acl: { mode: "off", delegatingDids: [serviceSigner.did()] },
        namesInstances: namesInstancesByDefault,
      });
      deployment.setServedRequestHandler(
        servedRequestHandler({ server: deployment }),
      );
      // Alice's own toolshed, which answers as Alice.
      holder = newToolshed(roots[1], alice);
      bobToolshed = newToolshed(roots[2], bob);
      hosts = [];
      managers = [];
      runtimes = [];
      clients = [];
      cleanups = [];
      servingRuntime = undefined;
      activations = new ArrivalLog();
      waveCycles = new ArrivalLog();
      dialed = [];

      // The held space on Alice's toolshed: her note, and a row of her
      // database.
      const genesis = await mountOver(
        MemoryClient.loopback(holder),
        heldSpace,
        heldSigner,
      );
      clients.push(genesis.client);
      await genesis.session.transact({
        localSeq: 1,
        reads: { confirmed: [], pending: [] },
        operations: [{
          op: "set",
          id: `of:${heldSpace}`,
          value: { value: { [alice]: "OWNER" } },
        }],
      });
      const owner = await mountOver(
        MemoryClient.loopback(holder),
        heldSpace,
        aliceSigner,
      );
      clients.push(owner.client);
      await owner.session.transact({
        localSeq: 1,
        reads: { confirmed: [], pending: [] },
        operations: [
          { op: "set", id: NOTE_ID, value: { value: "alice's note" } },
          {
            op: "sqlite",
            db: DB,
            sql: "INSERT INTO notes (body) VALUES (?)",
            params: ["alice's row"],
          },
        ] as never,
      });

      // The served space on the deployment, Alice's.
      await commitDirect(deployment, servedSpace, servedSpace, [{
        op: "set",
        id: `of:${servedSpace}`,
        value: { value: { [alice]: "OWNER" } },
      }]);
    });

    afterEach(async () => {
      for (const cleanup of cleanups) cleanup();
      for (const host of hosts) await host.close();
      for (const runtime of runtimes) await runtime.dispose();
      for (const manager of managers) await manager.close();
      for (const client of clients) await client.close();
      await deployment.close();
      await holder.close();
      await bobToolshed.close();
      for (const root of roots) await Deno.remove(root, { recursive: true });
      releaseServerExecution();
    });

    it("throws for a host given holder origins and no route", () => {
      expect(() =>
        new ExecutorHost({
          server: deployment,
          holderOrigins: originsOf(HOLDER_ORIGIN),
          serviceIdentity: serviceSigner.did(),
          createRuntime: () => Promise.reject(new Error("not reached")),
        })
      ).toThrow(/needs a route/);
    });

    it("reads a cell and runs a SQLite query in the owner's recorded space at its holder, and creates no store for it on the deployment", async () => {
      await createHome(alice, { [heldSpace]: { address: HOLDER_ORIGIN } });
      newHost(HOLDER_ORIGIN);
      const serving = await activateServed();

      expect(await readNote(serving)).toBe("alice's note");
      const answered = await serving.storageManager.open(heldSpace)
        .sqliteQuery!(DB, "SELECT body FROM notes", [], { principal: alice });

      expect(answered).toEqual({ rows: [{ body: "alice's row" }] });
      expect(dialed).toContain(HOLDER_ORIGIN);
      expect(await hasStore(deploymentStore, heldSpace)).toBe(false);
    });

    it("signs no session open for a holder answering as anyone but the space's owner, and reads nothing there", async () => {
      // Bob's space on Bob's own toolshed, and Alice's record naming it at an
      // allowed origin whose server relays to that toolshed.
      const genesis = await mountOver(
        MemoryClient.loopback(bobToolshed),
        heldSpace,
        heldSigner,
      );
      clients.push(genesis.client);
      await genesis.session.transact({
        localSeq: 1,
        reads: { confirmed: [], pending: [] },
        operations: [
          {
            op: "set",
            id: `of:${heldSpace}`,
            value: { value: { [bob]: "OWNER" } },
          },
        ],
      });
      const owner = await mountOver(
        MemoryClient.loopback(bobToolshed),
        heldSpace,
        bobSigner,
      );
      clients.push(owner.client);
      await owner.session.transact({
        localSeq: 1,
        reads: { confirmed: [], pending: [] },
        operations: [
          { op: "set", id: NOTE_ID, value: { value: "bob's note" } },
        ],
      });
      await createHome(alice, { [heldSpace]: { address: RELAY_ORIGIN } });
      newHost(`${HOLDER_ORIGIN}, ${RELAY_ORIGIN}`);
      const serving = await activateServed();

      const query = serving.storageManager.open(heldSpace).sqliteQuery!(
        DB,
        "SELECT body FROM notes",
        [],
        { principal: alice },
      );

      await expect(query).rejects.toThrow(
        `answers as ${bob}, not as the space's recorded owner ${alice}`,
      );
      expect(dialed).toEqual([RELAY_ORIGIN]);
    });

    it("reads no record in a space that owns itself, whose own space cell its members may write", async () => {
      await commitDirect(deployment, servedSpace, servedSpace, [{
        op: "set",
        id: `of:${servedSpace}`,
        value: { value: { [servedSpace]: "OWNER", [alice]: "WRITE" } },
      }]);
      await commitDirect(deployment, servedSpace, alice, [{
        op: "set",
        id: spaceCellId(servedSpace),
        value: {
          value: { spaceHolders: { [heldSpace]: { address: HOLDER_ORIGIN } } },
        },
      }]);
      newHost(HOLDER_ORIGIN);
      const serving = await activateServed();

      expect(await readNote(serving)).toBeUndefined();
      expect(dialed).toEqual([]);
    });

    it("dials no holder for a space only another user's home records", async () => {
      await createHome(alice, {});
      await createHome(bob, { [heldSpace]: { address: HOLDER_ORIGIN } });
      newHost(HOLDER_ORIGIN);
      const serving = await activateServed();

      expect(await readNote(serving)).toBeUndefined();
      expect(dialed).toEqual([]);
    });

    it("refuses a recorded space at an origin the deployment does not allow, dialing nothing, and creates no store for it", async () => {
      await createHome(alice, { [heldSpace]: { address: HOLDER_ORIGIN } });
      newHost("https://only-this.example");
      const serving = await activateServed();

      const query = serving.storageManager.open(heldSpace).sqliteQuery!(
        DB,
        "SELECT body FROM notes",
        [],
        { principal: alice },
      );

      await expect(query).rejects.toThrow(/not an origin this deployment/);
      expect(dialed).toEqual([]);
      expect(await hasStore(deploymentStore, heldSpace)).toBe(false);
    });

    it("fails a SQLite query with the reason when the holder cannot be reached", async () => {
      // Port 9 on the loopback address has no listener.
      const unreachable = "http://127.0.0.1:9";
      await createHome(alice, { [heldSpace]: { address: unreachable } });
      newHost(unreachable);
      const serving = await activateServed();

      const query = serving.storageManager.open(heldSpace).sqliteQuery!(
        DB,
        "SELECT body FROM notes",
        [],
        { principal: alice },
      );

      await expect(query).rejects.toThrow(/ECONNREFUSED|connection/i);
      expect(dialed).toEqual([unreachable]);
      expect(await hasStore(deploymentStore, heldSpace)).toBe(false);
    });

    it("refuses a served write into the recorded space, which changes nothing at the holder and creates no store on the deployment", async () => {
      await createHome(alice, { [heldSpace]: { address: HOLDER_ORIGIN } });
      newHost(HOLDER_ORIGIN);
      const serving = await activateServed();
      const note = serving.getCellFromEntityId<string>(heldSpace, NOTE_ID);
      await note.sync();

      const tx = serving.edit();
      stampWaveRunContext(tx, {
        actionId: "space-holders-handler",
        kind: "event-handler",
        eventId: "e-space-holders",
        acting: { user: alice, session: "sess-space-holders" },
        capabilityRef: "event-consequence:e-space-holders",
      });
      note.withTx(tx).set("overwritten");
      const settled = await tx.commit().settled;

      expect(settled.error?.message).toContain(
        "holds no structural write grant",
      );
      expect(
        readDoc(await holder.engineForSpace(heldSpace), { id: NOTE_ID })
          ?.value,
      ).toBe("alice's note");
      expect(await hasStore(deploymentStore, heldSpace)).toBe(false);
    });

    it("refuses a served write into the recorded space where the deployment holds a store of the same space that grants it", async () => {
      // A store of the held space on the deployment, granting Alice WRITE,
      // which the wave's own grant check admits a write into.
      await commitDirect(deployment, heldSpace, heldSpace, [
        {
          op: "set",
          id: `of:${heldSpace}`,
          value: { value: { [alice]: "OWNER" } },
        },
        { op: "set", id: NOTE_ID, value: { value: "a stray note" } },
      ]);
      await createHome(alice, { [heldSpace]: { address: HOLDER_ORIGIN } });
      newHost(HOLDER_ORIGIN);
      const serving = await activateServed();
      const note = serving.getCellFromEntityId<string>(heldSpace, NOTE_ID);
      await note.sync();

      const tx = serving.edit();
      stampWaveRunContext(tx, {
        actionId: "space-holders-stray-handler",
        kind: "event-handler",
        eventId: "e-space-holders-stray",
        acting: { user: alice, session: "sess-space-holders" },
        capabilityRef: "event-consequence:e-space-holders-stray",
      });
      note.withTx(tx).set("overwritten");
      const settled = await tx.commit().settled;
      // The wave the write joined commits, or fails its foreign part, as the
      // cycle it closed in ends.
      await waveCycles.reached(waveCycles.entries.length + 1);

      expect(settled.error).toBeUndefined();
      expect(
        readDoc(await deployment.engineForSpace(heldSpace), { id: NOTE_ID })
          ?.value,
      ).toBe("a stray note");
      expect(
        readDoc(await holder.engineForSpace(heldSpace), { id: NOTE_ID })
          ?.value,
      ).toBe("alice's note");
    });
  });
});
