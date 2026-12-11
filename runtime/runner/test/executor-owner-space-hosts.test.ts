/**
 * Spaces hosted by an owner's own toolshed (serving-loop.md §2, "A space
 * hosted by the owner's own toolshed"). The deployment and the owner's
 * toolshed are two memory servers over store directories of their own. The
 * owner's toolshed counts the deployment's service identity as a peer that
 * only reads. The deployment serves a space of Alice's, whose serving runtime
 * reads the site table in Alice's home and reads the space it places on her
 * toolshed there.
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
import {
  type SiteTable,
  siteTableCause,
  siteTableSchema,
} from "@commonfabric/home-schemas";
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
  ownerHostedWriteRefusal,
  ownerSpaceHostsFromSiteTable,
  parseSpaceHostOrigins,
  refusingOwnerHostedSpaces,
  type SpaceHostOrigins,
} from "../src/executor/owner-space-hosts.ts";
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

const serviceSigner = await Identity.fromPassphrase(
  "owner space hosts service",
);
const aliceToolshedSigner = await Identity.fromPassphrase(
  "owner space hosts alice toolshed",
);
const aliceSigner = await Identity.fromPassphrase("owner space hosts alice");
const bobSigner = await Identity.fromPassphrase("owner space hosts bob");
const servedSigner = await Identity.fromPassphrase("owner space hosts served");
const hostedSigner = await Identity.fromPassphrase("owner space hosts hosted");
const alice = aliceSigner.did() as MemorySpace;
const bob = bobSigner.did() as MemorySpace;
/** Alice's space the deployment serves. */
const servedSpace = servedSigner.did() as MemorySpace;
/** Alice's space her own toolshed holds. */
const hostedSpace = hostedSigner.did() as MemorySpace;

/** Where Alice's own toolshed is, as her site table names it. */
const HOST_ORIGIN = "https://alice.toolshed.example:8443";

/** An allowed origin whose server relays to Bob's own toolshed. */
const RELAY_ORIGIN = "https://relay.example:8443";

const NOTE_ID = "of:owner-space-hosts-note";

const DB: SqliteDbRef = {
  id: "of:owner-space-hosts-db",
  tables: {
    notes: table({
      id: "integer primary key",
      author_cf_link: cfLink(),
      body: "text",
    }),
  },
};

/** The origins `value` lists, which the test expects it to. */
const originsOf = (value: string): SpaceHostOrigins => {
  const parsed = parseSpaceHostOrigins(value);
  if (parsed === undefined || "refused" in parsed) {
    throw new Error(`expected origins in ${value}`);
  }
  return parsed.origins;
};

describe("owner-space-hosts", () => {
  //
  // The allowed origins
  //

  describe("parseSpaceHostOrigins()", () => {
    it("returns `undefined` for an absent or blank value", () => {
      expect(parseSpaceHostOrigins(undefined)).toBeUndefined();
      expect(parseSpaceHostOrigins(" , ")).toBeUndefined();
    });

    it("returns the reason for an entry that is not an HTTP or HTTPS origin", () => {
      expect(parseSpaceHostOrigins("https://ok.example, wss://x.example"))
        .toEqual({
          refused: expect.stringContaining("wss://x.example"),
        });
      expect(parseSpaceHostOrigins("https://x.example/path")).toEqual({
        refused: expect.stringContaining("path"),
      });
    });

    it("returns the reason for a `*` that is not a whole first label", () => {
      expect(parseSpaceHostOrigins("https://a.*.example")).toEqual({
        refused: expect.stringContaining("first label"),
      });
      expect(parseSpaceHostOrigins("https://x*.example")).toEqual({
        refused: expect.stringContaining("first label"),
      });
    });

    it("allows an exact origin, and no other scheme, host or port", () => {
      const origins = originsOf("https://alice.toolshed.example:8443");

      expect(origins.allows(new URL("https://alice.toolshed.example:8443")))
        .toBe(
          true,
        );
      expect(origins.allows(new URL("http://alice.toolshed.example:8443")))
        .toBe(
          false,
        );
      expect(origins.allows(new URL("https://alice.toolshed.example"))).toBe(
        false,
      );
      expect(origins.allows(new URL("https://other.example:8443"))).toBe(
        false,
      );
      expect(origins.allows(new URL("https://a.alice.toolshed.example:8443")))
        .toBe(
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
  // The site table
  //

  describe("ownerSpaceHostsFromSiteTable()", () => {
    const origins = originsOf(HOST_ORIGIN);

    it("returns each space at its recorded origin where that origin is allowed, with the owner as the identity it answers as", () => {
      const hosts = ownerSpaceHostsFromSiteTable(
        [{ did: hostedSpace, host: HOST_ORIGIN, source: "local-source-sync" }],
        alice,
        origins,
      );

      expect([...hosts]).toEqual([[hostedSpace, {
        address: new URL(HOST_ORIGIN),
        audience: alice,
      }]]);
    });

    it("returns no space whose last row names an origin the deployment does not allow", () => {
      const hosts = ownerSpaceHostsFromSiteTable(
        [
          { did: hostedSpace, host: HOST_ORIGIN },
          { did: hostedSpace, host: "https://deployment.example" },
        ],
        alice,
        origins,
      );

      expect(hosts.size).toBe(0);
    });

    it("returns the space at the last row's origin, passing over rows that name no origin", () => {
      const hosts = ownerSpaceHostsFromSiteTable(
        [
          { did: hostedSpace, host: "https://deployment.example" },
          { did: hostedSpace, host: HOST_ORIGIN },
          { did: hostedSpace, host: `${HOST_ORIGIN}/api` },
          { did: "not-a-did", host: HOST_ORIGIN },
        ],
        alice,
        origins,
      );

      expect([...hosts.keys()]).toEqual([hostedSpace]);
    });

    it("returns no row placing the owner's home itself, which is read before any row applies", () => {
      const hosts = ownerSpaceHostsFromSiteTable(
        [{ did: alice, host: HOST_ORIGIN }],
        alice,
        origins,
      );

      expect(hosts.size).toBe(0);
    });

    it("returns no spaces for a table that is not an array", () => {
      expect(ownerSpaceHostsFromSiteTable(undefined, alice, origins).size)
        .toBe(0);
      expect(
        ownerSpaceHostsFromSiteTable(
          { [hostedSpace]: HOST_ORIGIN },
          alice,
          origins,
        ).size,
      ).toBe(0);
    });
  });

  //
  // Writes into an owner-hosted space
  //

  describe("refusingOwnerHostedSpaces()", () => {
    const hosts = ownerSpaceHostsFromSiteTable(
      [{ did: hostedSpace, host: HOST_ORIGIN }],
      alice,
      originsOf(HOST_ORIGIN),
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

    it("refuses an append, a commit, an access-list change and a watch in an owner-hosted space as its owner would, sending none", async () => {
      const refusing = refusingOwnerHostedSpaces(scope, hosts);

      for (
        const call of [
          () => refusing.append(hostedSpace, {} as never),
          () => refusing.commit(hostedSpace, {} as never),
          () => refusing.acl(hostedSpace, {} as never),
          () => refusing.watchDocument(hostedSpace, NOTE_ID, () => {}),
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
      const refusing = refusingOwnerHostedSpaces(scope, hosts);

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

    it("returns a write refusal for an owner-hosted space alone", () => {
      expect(ownerHostedWriteRefusal(hosts, hostedSpace)).toContain(
        "only reads",
      );
      expect(ownerHostedWriteRefusal(hosts, servedSpace)).toBeUndefined();
      expect(ownerHostedWriteRefusal(undefined, hostedSpace)).toBeUndefined();
    });
  });

  //
  // A deployment's serving runtime and the owner's toolshed
  //

  describe("a serving runtime of the deployment", () => {
    let roots: string[];
    let deploymentStore: URL;
    let deployment: MemoryV2Server.Server;
    let aliceToolshed: MemoryV2Server.Server;
    /** Bob's own toolshed, which answers as Bob. */
    let bobToolshed: MemoryV2Server.Server;
    let hosts: ExecutorHost[];
    let managers: EmulatedStorageManager[];
    let runtimes: Runtime[];
    let clients: MemoryClient.Client[];
    let servingRuntime: Runtime | undefined;
    let activations: ArrivalLog<string>;
    let waveCycles: ArrivalLog<void>;
    /** The reasons the served space parked for, in order. */
    let parks: ArrivalLog<string>;
    /** Each origin a serving runtime dialed for an owner-hosted space. */
    let dialed: string[];
    let releaseServerExecution: () => void;

    /** The transport to the toolshed at `address`: Alice's toolshed at
     * {@link HOST_ORIGIN}, and a real WebSocket anywhere else. */
    const spaceHostTransport = (
      address: URL,
      space: MemorySpace,
    ): MemoryClient.Transport => {
      dialed.push(address.origin);
      return address.origin === HOST_ORIGIN
        ? MemoryClient.loopback(aliceToolshed, { inProcess: false })
        : address.origin === RELAY_ORIGIN
        ? MemoryClient.loopback(bobToolshed, { inProcess: false })
        : new WebSocketTransport(
          toSpaceWebSocketAddress(storageAddressForHost(address), space),
        );
    };

    /** A host on the deployment allowing `allowed` as space host origins. */
    const newHost = (allowed: string, idleParkMs = 600_000): ExecutorHost => {
      const host = new ExecutorHost({
        server: deployment,
        route: {
          createTransport: () =>
            MemoryClient.loopback(deployment, { inProcess: false }),
          sessionOpenAuth: testPrincipalSessionOpenAuthFactory(serviceSigner),
        },
        spaceHostOrigins: originsOf(allowed),
        serviceIdentity: serviceSigner.did(),
        createRuntime: (space, context) => {
          const manager = LoopbackStorageManager.connect(deployment, {
            as: serviceSigner,
            servingHomeSpace: space,
            spaceHostTransport,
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
        policy: { flushDeadlineMs: 5_000, idleParkMs },
        onSpaceParked: (space, reason) => {
          if (space === servedSpace) parks.record(reason);
        },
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

    /** The id of `home`'s site table document. */
    const siteTableId = (home: MemorySpace): string => {
      const manager = EmulatedStorageManager.connectTo(deployment, {
        as: aliceSigner,
      });
      managers.push(manager);
      const runtime = new Runtime({
        apiUrl: new URL(import.meta.url),
        storageManager: manager,
      });
      runtimes.push(runtime);
      return runtime.getCell(home, siteTableCause(home), siteTableSchema)
        .getAsNormalizedFullLink().id;
    };

    /** Creates `home` on the deployment, owned by its own DID, with `rows`
     * as its site table. */
    const createHome = async (
      home: MemorySpace,
      rows: SiteTable,
    ): Promise<void> => {
      await commitDirect(deployment, home, home, [
        { op: "set", id: `of:${home}`, value: { value: { [home]: "OWNER" } } },
        { op: "set", id: siteTableId(home), value: { value: rows } },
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
        "owner-space-hosts-demand",
        undefined,
      );
      const cancel = demand.sink(() => {});
      cleanups.push(cancel);
      demandingClient = runtime;
      await activations.reached(1);
      return servingRuntime!;
    };
    let cleanups: (() => void)[];
    /** The client whose demand activated the served space. */
    let demandingClient: Runtime | undefined;

    /** Reads the note in the hosted space through `runtime`. */
    const readNote = async (runtime: Runtime): Promise<unknown> => {
      const cell = runtime.getCellFromEntityId<string>(hostedSpace, NOTE_ID);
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
          delegatingDids: [aliceToolshedSigner.did()],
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
        await Deno.makeTempDir({ prefix: "owner-space-hosts-deployment-" }),
        await Deno.makeTempDir({ prefix: "owner-space-hosts-alice-" }),
        await Deno.makeTempDir({ prefix: "owner-space-hosts-bob-" }),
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
      aliceToolshed = newToolshed(roots[1], alice);
      bobToolshed = newToolshed(roots[2], bob);
      hosts = [];
      managers = [];
      runtimes = [];
      clients = [];
      cleanups = [];
      servingRuntime = undefined;
      activations = new ArrivalLog();
      waveCycles = new ArrivalLog();
      parks = new ArrivalLog();
      dialed = [];

      // The hosted space on Alice's toolshed: her note, and a row of her
      // database.
      const genesis = await mountOver(
        MemoryClient.loopback(aliceToolshed),
        hostedSpace,
        hostedSigner,
      );
      clients.push(genesis.client);
      await genesis.session.transact({
        localSeq: 1,
        reads: { confirmed: [], pending: [] },
        operations: [{
          op: "set",
          id: `of:${hostedSpace}`,
          value: { value: { [alice]: "OWNER" } },
        }],
      });
      const owner = await mountOver(
        MemoryClient.loopback(aliceToolshed),
        hostedSpace,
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
      await aliceToolshed.close();
      await bobToolshed.close();
      for (const root of roots) await Deno.remove(root, { recursive: true });
      releaseServerExecution();
    });

    it("throws for a host given space host origins and no route", () => {
      expect(() =>
        new ExecutorHost({
          server: deployment,
          spaceHostOrigins: originsOf(HOST_ORIGIN),
          serviceIdentity: serviceSigner.did(),
          createRuntime: () => Promise.reject(new Error("not reached")),
        })
      ).toThrow(/needs a route/);
    });

    it("reads a cell and runs a SQLite query in a space at the owner's own toolshed, and creates no store for it on the deployment", async () => {
      await createHome(alice, [{ did: hostedSpace, host: HOST_ORIGIN }]);
      newHost(HOST_ORIGIN);
      const serving = await activateServed();

      expect(await readNote(serving)).toBe("alice's note");
      const answered = await serving.storageManager.open(hostedSpace)
        .sqliteQuery!(DB, "SELECT body FROM notes", [], { principal: alice });

      expect(answered).toEqual({ rows: [{ body: "alice's row" }] });
      expect(dialed).toContain(HOST_ORIGIN);
      expect(await hasStore(deploymentStore, hostedSpace)).toBe(false);
    });

    it("signs no session open for a toolshed answering as anyone but the space's owner, and reads nothing there", async () => {
      // Bob's space on Bob's own toolshed, and Alice's site table placing it at an
      // allowed origin whose server relays to that toolshed.
      const genesis = await mountOver(
        MemoryClient.loopback(bobToolshed),
        hostedSpace,
        hostedSigner,
      );
      clients.push(genesis.client);
      await genesis.session.transact({
        localSeq: 1,
        reads: { confirmed: [], pending: [] },
        operations: [
          {
            op: "set",
            id: `of:${hostedSpace}`,
            value: { value: { [bob]: "OWNER" } },
          },
        ],
      });
      const owner = await mountOver(
        MemoryClient.loopback(bobToolshed),
        hostedSpace,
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
      await createHome(alice, [{ did: hostedSpace, host: RELAY_ORIGIN }]);
      newHost(`${HOST_ORIGIN}, ${RELAY_ORIGIN}`);
      const serving = await activateServed();

      const query = serving.storageManager.open(hostedSpace).sqliteQuery!(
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

    it("reads no site table in a space that owns itself, whose own site table its members may write", async () => {
      await commitDirect(deployment, servedSpace, servedSpace, [{
        op: "set",
        id: `of:${servedSpace}`,
        value: { value: { [servedSpace]: "OWNER", [alice]: "WRITE" } },
      }]);
      await commitDirect(deployment, servedSpace, alice, [{
        op: "set",
        id: siteTableId(servedSpace),
        value: { value: [{ did: hostedSpace, host: HOST_ORIGIN }] },
      }]);
      newHost(HOST_ORIGIN);
      const serving = await activateServed();

      expect(await readNote(serving)).toBeUndefined();
      expect(dialed).toEqual([]);
    });

    it("keeps no runtime that read a space at the owner's own toolshed once it parks idle", async () => {
      await createHome(alice, [{ did: hostedSpace, host: HOST_ORIGIN }]);
      const host = newHost(HOST_ORIGIN, 0);
      const serving = await activateServed();
      expect(await readNote(serving)).toBe("alice's note");

      for (const cancel of cleanups.splice(0)) cancel();
      await demandingClient!.dispose();
      await parks.matching((reason) => reason === "idle");

      expect(host.stats().parkedRuntimes.retained).toBe(0);
    });

    it("keeps a runtime that read no space at the owner's own toolshed once it parks idle", async () => {
      await createHome(alice, []);
      const host = newHost(HOST_ORIGIN, 0);
      await activateServed();

      for (const cancel of cleanups.splice(0)) cancel();
      await demandingClient!.dispose();
      await parks.matching((reason) => reason === "idle");

      expect(host.stats().parkedRuntimes.retained).toBe(1);
    });

    it("throws for a host installed for a space the runtime already read through the route", async () => {
      await createHome(alice, []);
      newHost(HOST_ORIGIN);
      const serving = await activateServed();
      await readNote(serving);

      expect(() =>
        serving.storageManager.installOwnerSpaceHosts!(
          ownerSpaceHostsFromSiteTable(
            [{ did: hostedSpace, host: HOST_ORIGIN }],
            alice,
            originsOf(HOST_ORIGIN),
          ),
        )
      ).toThrow("was opened before its owner's site table placed it");
      expect(dialed).toEqual([]);
    });

    it("dials no toolshed for a space only another user's site table places there", async () => {
      await createHome(alice, []);
      await createHome(bob, [{ did: hostedSpace, host: HOST_ORIGIN }]);
      newHost(HOST_ORIGIN);
      const serving = await activateServed();

      expect(await readNote(serving)).toBeUndefined();
      expect(dialed).toEqual([]);
    });

    it("reads a space whose site table row names an origin the deployment does not allow through the route, dialing nothing", async () => {
      await createHome(alice, [{ did: hostedSpace, host: HOST_ORIGIN }]);
      newHost("https://only-this.example");
      const serving = await activateServed();

      const answered = await serving.storageManager.open(hostedSpace)
        .sqliteQuery!(DB, "SELECT body FROM notes", [], { principal: alice });

      // The deployment, which has none of Alice's rows, answered.
      expect(answered).toEqual({ rows: [] });
      expect(dialed).toEqual([]);
    });

    it("fails a SQLite query with the reason when the owner's toolshed cannot be reached", async () => {
      // Port 9 on the loopback address has no listener.
      const unreachable = "http://127.0.0.1:9";
      await createHome(alice, [{ did: hostedSpace, host: unreachable }]);
      newHost(unreachable);
      const serving = await activateServed();

      const query = serving.storageManager.open(hostedSpace).sqliteQuery!(
        DB,
        "SELECT body FROM notes",
        [],
        { principal: alice },
      );

      await expect(query).rejects.toThrow(/ECONNREFUSED|connection/i);
      expect(dialed).toEqual([unreachable]);
      expect(await hasStore(deploymentStore, hostedSpace)).toBe(false);
    });

    it("refuses a served write into a space at the owner's own toolshed, which changes nothing there and creates no store on the deployment", async () => {
      await createHome(alice, [{ did: hostedSpace, host: HOST_ORIGIN }]);
      newHost(HOST_ORIGIN);
      const serving = await activateServed();
      const note = serving.getCellFromEntityId<string>(hostedSpace, NOTE_ID);
      await note.sync();

      const tx = serving.edit();
      stampWaveRunContext(tx, {
        actionId: "owner-space-hosts-handler",
        kind: "event-handler",
        eventId: "e-owner-space-hosts",
        acting: { user: alice, session: "sess-owner-space-hosts" },
        capabilityRef: "event-consequence:e-owner-space-hosts",
      });
      note.withTx(tx).set("overwritten");
      const settled = await tx.commit().settled;

      expect(settled.error?.message).toContain(
        "holds no structural write grant",
      );
      expect(
        readDoc(await aliceToolshed.engineForSpace(hostedSpace), {
          id: NOTE_ID,
        })
          ?.value,
      ).toBe("alice's note");
      expect(await hasStore(deploymentStore, hostedSpace)).toBe(false);
    });

    it("refuses a served write into a space at the owner's own toolshed where the deployment keeps a store of the same space that grants it", async () => {
      // A store of the hosted space on the deployment, granting Alice WRITE,
      // which the wave's own grant check admits a write into.
      await commitDirect(deployment, hostedSpace, hostedSpace, [
        {
          op: "set",
          id: `of:${hostedSpace}`,
          value: { value: { [alice]: "OWNER" } },
        },
        { op: "set", id: NOTE_ID, value: { value: "a stray note" } },
      ]);
      await createHome(alice, [{ did: hostedSpace, host: HOST_ORIGIN }]);
      newHost(HOST_ORIGIN);
      const serving = await activateServed();
      const note = serving.getCellFromEntityId<string>(hostedSpace, NOTE_ID);
      await note.sync();

      const tx = serving.edit();
      stampWaveRunContext(tx, {
        actionId: "owner-space-hosts-stray-handler",
        kind: "event-handler",
        eventId: "e-owner-space-hosts-stray",
        acting: { user: alice, session: "sess-owner-space-hosts" },
        capabilityRef: "event-consequence:e-owner-space-hosts-stray",
      });
      note.withTx(tx).set("overwritten");
      const settled = await tx.commit().settled;
      // The wave the write joined commits, or fails its foreign part, as the
      // cycle it closed in ends.
      await waveCycles.reached(waveCycles.entries.length + 1);

      expect(settled.error).toBeUndefined();
      expect(
        readDoc(await deployment.engineForSpace(hostedSpace), { id: NOTE_ID })
          ?.value,
      ).toBe("a stray note");
      expect(
        readDoc(await aliceToolshed.engineForSpace(hostedSpace), {
          id: NOTE_ID,
        })
          ?.value,
      ).toBe("alice's note");
    });
  });
});
