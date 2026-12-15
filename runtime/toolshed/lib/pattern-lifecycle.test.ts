import { assert } from "@std/assert";
import { expect } from "@std/expect";
import { createSession, Identity } from "@commonfabric/identity";
import type { MemorySpace } from "@commonfabric/memory/interface";
import type { EntityDocument } from "@commonfabric/memory/v2";
import * as MemoryV2Server from "@commonfabric/memory/v2/server";
import { entityIdFrom, isStream, Runtime } from "@commonfabric/runner";
import {
  PiecesController,
  servedLifecycleRunner,
  type ServedLifecycleVerbDescriptor,
  type ServedLifecycleVerbRunner,
} from "@commonfabric/piece/ops";
import { ExecutorHost } from "@commonfabric/runner/executor/host";
import { LoopbackStorageManager } from "@commonfabric/runner/executor/loopback-storage";
import { authorizeLoopbackSessionOpen } from "@commonfabric/memory/v2/session-open-auth";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";
import {
  createAclServer,
  genesisAcl,
  LoopbackSessionFactory,
  TestStorageManager,
} from "@/test/support/memory-acl.ts";
import {
  type LifecycleDeps,
  type LifecycleResult,
  processFollow,
  processInstantiate,
  processLifecycleCall,
  processSetSource,
  processUpload,
  type RegistrationDeliveryScope,
  registrationDeliveryTransport,
} from "./pattern-lifecycle.ts";

const PROGRAM = {
  main: "/main.tsx",
  files: [{
    name: "/main.tsx",
    contents: [
      "import { pattern } from 'commonfabric';",
      "export default pattern<{ seed?: string }, { label: string }>(",
      "  ({ seed }) => ({ label: seed ?? 'unset' }),",
      ");",
      "",
    ].join("\n"),
  }],
};

const NUMERIC_SEED_PROGRAM = {
  main: "/main.tsx",
  files: [{
    name: "/main.tsx",
    contents: [
      "import { pattern } from 'commonfabric';",
      "export default pattern<{ seed?: number }, { label: string }>(",
      "  ({ seed }) => ({ label: String(seed ?? 0) }),",
      ");",
      "",
    ].join("\n"),
  }],
};

/**
 * Answers `fetch` for the deployment's patterns route with `routes`, by
 * path, and a 404 for every other path and every identity request, passing
 * any other URL through. Returns what puts the original back.
 */
function servePatternsRoute(routes: Record<string, string>): () => void {
  const original = globalThis.fetch;
  globalThis.fetch = ((input: string | URL | Request, init?: RequestInit) => {
    const url = new URL(
      typeof input === "string"
        ? input
        : input instanceof URL
        ? input.href
        : input.url,
    );
    if (!url.pathname.startsWith("/api/patterns/")) {
      return original(input, init);
    }
    const contents = url.searchParams.has("identity")
      ? undefined
      : routes[url.pathname];
    return Promise.resolve(
      contents === undefined
        ? new Response("not found", { status: 404 })
        : new Response(contents, {
          status: 200,
          headers: { "content-type": "text/typescript-jsx" },
        }),
    );
  }) as typeof globalThis.fetch;
  return () => {
    globalThis.fetch = original;
  };
}

/** Narrow a result to its receipt, failing loudly otherwise. */
const ok = <T>(result: LifecycleResult<T>): T => {
  assert("ok" in result, `expected a receipt, got ${JSON.stringify(result)}`);
  return result.ok;
};

/** Narrow a result to its refusal, failing loudly otherwise. */
const refused = (result: LifecycleResult<unknown>) => {
  assert("refusal" in result, "expected a refusal");
  return result.refusal;
};

describe("pattern-lifecycle verbs (transport half)", () => {
  // Authorization against a real ACL document, and the verbs against a
  // real serving host. The memory server's own enforcement is off so the
  // serving side's loopback sessions need no grant; what is under test is
  // the writer check made against the ACL, and the routing of a verb into
  // the host and of its outcome into a receipt or a refusal's code.

  let server: MemoryV2Server.Server;
  let factory: LoopbackSessionFactory;
  let operator: Identity;
  let alice: Identity;
  let bob: Identity;
  let mallory: Identity;
  let spaceIdentity: Identity;
  let space: string;
  let storageManager: TestStorageManager;
  let runtime: Runtime;
  let host: ExecutorHost | undefined;
  let deps: LifecycleDeps;

  /** A serving host over the test server, holding leases as `serviceDid`. */
  const newHost = (serviceDid: string): ExecutorHost =>
    new ExecutorHost({
      server,
      serviceIdentity: serviceDid,
      createRuntime: (servedSpace) => {
        const manager = LoopbackStorageManager.connect(server, {
          as: operator,
          servingHomeSpace: servedSpace,
        });
        const serving = new Runtime({
          apiUrl: new URL("https://pl-test.invalid"),
          storageManager: manager,
          servingPosture: true,
          experimental: { serverExecution: true },
        });
        return Promise.resolve({
          runtime: serving,
          dispose: async () => {
            await serving.dispose();
            await manager.close();
          },
        });
      },
      policy: { flushDeadlineMs: 5_000, idleParkMs: 600_000 },
      ensureSpaceRoots: false,
    });

  beforeEach(async () => {
    server = createAclServer(
      `pattern-lifecycle-${crypto.randomUUID()}`,
      "off",
    );
    factory = new LoopbackSessionFactory(server);
    operator = await Identity.fromPassphrase("pl-operator");
    alice = await Identity.fromPassphrase("pl-alice");
    bob = await Identity.fromPassphrase("pl-bob");
    mallory = await Identity.fromPassphrase("pl-mallory");
    spaceIdentity = await Identity.fromPassphrase("pl-space");
    space = spaceIdentity.did();
    storageManager = TestStorageManager.overServer({ as: operator }, factory);
    runtime = new Runtime({
      apiUrl: new URL("https://pl-test.invalid"),
      storageManager,
    });
    host = newHost(operator.did());
    deps = {
      authority: {
        runtime,
        operatorDid: operator.did(),
        serviceDids: [],
        hostsSpace: () => true,
        aclMode: "enforce",
      },
      host: () => host && servedLifecycleRunner(host, operator),
      append: (entry) => server.commitDelegatedAppend(entry),
      readDocument: (space, id) => server.readDocument(space, id),
      watchAdmittedCommits: (watcher) => server.watchAdmittedCommits(watcher),
    };
    await genesisAcl(factory, spaceIdentity, {
      [alice.did()]: "OWNER",
      [bob.did()]: "WRITE",
      [operator.did()]: "READ",
    });
  });

  afterEach(async () => {
    await host?.close();
    await runtime.dispose();
    await storageManager.close();
    await server.close();
  });

  it("registers and retries in a private space when the process has delegation authority only", async () => {
    await host?.close();
    await runtime.dispose();
    await storageManager.close();
    await server.close();
    server = new MemoryV2Server.Server({
      store: new URL(`memory://private-registration-${crypto.randomUUID()}`),
      authorizeSessionOpen: authorizeLoopbackSessionOpen,
      sessionOpenAuth: {
        audience: "did:key:z6Mk-private-registration-audience",
      },
      acl: { mode: "enforce", delegatingDids: [operator.did()] },
      subscriptionRefreshDelayMs: 0,
    });
    factory = new LoopbackSessionFactory(server);
    storageManager = TestStorageManager.overServer({ as: operator }, factory);
    runtime = new Runtime({
      apiUrl: new URL("https://pl-test.invalid"),
      storageManager,
    });
    host = newHost(operator.did());
    const acl = { [alice.did()]: "OWNER", [bob.did()]: "WRITE" } as const;
    await genesisAcl(factory, spaceIdentity, acl);
    deps = {
      ...deps,
      authority: {
        ...deps.authority,
        runtime,
        readAcl: async (target) =>
          (await server.readDocument(target, `of:${target}`))?.value,
      },
      host: () => host && servedLifecycleRunner(host, operator),
      append: (entry) => server.commitDelegatedAppend(entry),
      readDocument: (space, id) => server.readDocument(space, id),
      watchAdmittedCommits: (watcher) => server.watchAdmittedCommits(watcher),
    };
    const ownerStorage = TestStorageManager.overServer({ as: alice }, factory);
    const ownerRuntime = new Runtime({
      apiUrl: new URL("https://pl-test.invalid"),
      storageManager: ownerStorage,
    });
    try {
      // The root records the principal its `addPiece` acts for.
      const root = ok(
        await processInstantiate(deps, alice.did(), {
          space,
          program: {
            main: "/main.tsx",
            files: [{
              name: "/main.tsx",
              contents: `
import { computed, currentPrincipal, handler, pattern, Writable } from "commonfabric";
const addPiece = handler<{piece: Writable<unknown>}, {panels: Writable<Writable<unknown>[]>, adder: Writable<string>}>(
  ({piece}, {panels, adder}) => { panels.addUnique(piece); adder.set(currentPrincipal() ?? ""); },
);
export default pattern(() => {
  const panels = new Writable<Writable<unknown>[]>([]);
  const adder = new Writable<string>("");
  return {panels, adder, pieceRegistry: computed(() => panels.get().map(piece => piece)), addPiece: addPiece({panels, adder})};
});`,
            }],
          },
          register: false,
        }),
      );
      const owner = new PiecesController(
        await createSession({ identity: alice, spaceDid: spaceIdentity.did() }),
        ownerRuntime,
      );
      await owner.ready;
      await owner.linkDefaultPattern(
        ownerRuntime.getCellFromEntityId(
          space as MemorySpace,
          entityIdFrom(root.pieceId),
        ),
      );
      const request = {
        space,
        program: PROGRAM,
        register: true,
        requestKey: "private-created-and-registered",
      };
      const created = ok(await processInstantiate(deps, bob.did(), request));
      expect(created.registration.error).toBeUndefined();
      expect(created.registration).toMatchObject({ status: "handled" });
      const repeated = ok(await processInstantiate(deps, bob.did(), request));
      // Each request times its own steps; the receipt itself is durable.
      const { timings: _createdTimings, ...createdReceipt } = created;
      const { timings: _repeatedTimings, ...repeatedReceipt } = repeated;
      expect(repeatedReceipt).toEqual(createdReceipt);
      expect((await owner.getRegisteredPieces()).map((piece) => piece.id))
        .toEqual([created.pieceId]);
      // The requesting writer, neither the space's owner nor the process.
      expect(
        await ownerRuntime.getCellFromEntityId(
          space as MemorySpace,
          entityIdFrom(root.pieceId),
        ).asSchema({
          type: "object",
          properties: { adder: { type: "string" } },
        }).key("adder").pull(),
      ).toBe(bob.did());
      expect((await server.readDocument(space, `of:${space}`))?.value).toEqual(
        acl,
      );
    } finally {
      await ownerRuntime.dispose();
      await ownerStorage.close();
    }
  });

  it("refuses foreign registration targets before observing private events or appending", async () => {
    const foreign = await Identity.fromPassphrase(
      "pl-private-registration-target",
    );
    await genesisAcl(factory, foreign, { [mallory.did()]: "OWNER" });
    const foreignRoot = ok(
      await processInstantiate(deps, mallory.did(), {
        space: foreign.did(),
        register: false,
        program: {
          main: "/main.tsx",
          files: [{
            name: "/main.tsx",
            contents: `
import { computed, handler, pattern, Writable } from "commonfabric";
const addPiece = handler<{piece: Writable<unknown>}, {panels: Writable<Writable<unknown>[]>}>(({piece}, {panels}) => panels.addUnique(piece));
export default pattern(() => {
  const panels = new Writable<Writable<unknown>[]>([]);
  return {pieceRegistry: computed(() => panels.get().map(piece => piece)), addPiece: addPiece({panels})};
});`,
          }],
        },
      }),
    );
    const local = new PiecesController(
      await createSession({ identity: alice, spaceDid: spaceIdentity.did() }),
      runtime,
    );
    await local.ready;
    const foreignHandler = await runtime.getCellFromEntityId(
      foreign.did(),
      entityIdFrom(foreignRoot.pieceId),
    ).asSchema({
      type: "object",
      properties: { addPiece: { asCell: ["stream"] } },
    }).key("addPiece").pull();
    expect(isStream(foreignHandler)).toBe(true);
    const localRoot = runtime.getCell(
      space as MemorySpace,
      "foreign-handler-local-root",
    );
    await localRoot.sync();
    const seeded = await runtime.editWithRetry((tx) =>
      localRoot.withTx(tx).set({
        addPiece: foreignHandler,
        pieceRegistry: [],
      })
    );
    expect(seeded.error).toBeUndefined();
    await local.linkDefaultPattern(localRoot);
    const operations: string[] = [];
    const result = ok(
      await processInstantiate(
        {
          ...deps,
          readDocument: () => {
            operations.push("read event sidecar");
            throw new Error("Private target event details");
          },
          append: () => {
            operations.push("append event");
            throw new Error("Unauthorized target append");
          },
          watchAdmittedCommits: (watcher) => {
            operations.push("watch event sidecar");
            return server.watchAdmittedCommits(watcher);
          },
        },
        bob.did(),
        {
          space,
          program: PROGRAM,
          register: true,
          requestKey: "foreign-handler-refusal",
        },
      ),
    );
    expect(operations).toEqual([]);
    expect(result.registration.status).toBe("failed");
    expect(result.registration.error).toContain(
      "Not authorized to write to that space",
    );
    expect(result.registration.terminal).toBeUndefined();
  });

  it("delivers a registration into the verb's own space on its own server, with a route present", async () => {
    const root = ok(
      await processInstantiate(deps, alice.did(), {
        space,
        register: false,
        program: {
          main: "/main.tsx",
          files: [{
            name: "/main.tsx",
            contents: `
import { computed, handler, pattern, Writable } from "commonfabric";
const addPiece = handler<{piece: Writable<unknown>}, {panels: Writable<Writable<unknown>[]>}>(({piece}, {panels}) => panels.addUnique(piece));
export default pattern(() => {
  const panels = new Writable<Writable<unknown>[]>([]);
  return {pieceRegistry: computed(() => panels.get().map(piece => piece)), addPiece: addPiece({panels})};
});`,
          }],
        },
      }),
    );
    const owner = new PiecesController(
      await createSession({ identity: alice, spaceDid: spaceIdentity.did() }),
      runtime,
    );
    await owner.ready;
    await owner.linkDefaultPattern(runtime.getCellFromEntityId(
      space as MemorySpace,
      entityIdFrom(root.pieceId),
    ));
    // The verb's space is the one this process serves, so the delivery
    // stays on this server whatever route the process has.
    const result = ok(
      await processInstantiate(
        {
          ...deps,
          route: () => ({
            scope: () => {
              throw new Error("the route was dialed for a home delivery");
            },
          }),
        },
        bob.did(),
        { space, program: PROGRAM, register: true, requestKey: "home-route" },
      ),
    );
    expect(result.registration.status).toBe("handled");
  });

  for (
    const mode of [
      "terminal",
      "terminal-with-late-notice",
      "uncertain",
      "readback-unavailable",
    ] as const
  ) {
    it(`retains ${mode} registration evidence after an append response fails`, async () => {
      const root = ok(
        await processInstantiate(deps, alice.did(), {
          space,
          register: false,
          program: {
            main: "/main.tsx",
            files: [{
              name: "/main.tsx",
              contents: `
import { computed, handler, pattern, Writable } from "commonfabric";
const addPiece = handler<{piece: Writable<unknown>}, {panels: Writable<Writable<unknown>[]>}>(({piece}, {panels}) => panels.addUnique(piece));
export default pattern(() => {
  const panels = new Writable<Writable<unknown>[]>([]);
  return {pieceRegistry: computed(() => panels.get().map(piece => piece)), addPiece: addPiece({panels})};
});`,
            }],
          },
        }),
      );
      const owner = new PiecesController(
        await createSession({ identity: alice, spaceDid: spaceIdentity.did() }),
        runtime,
      );
      await owner.ready;
      await owner.linkDefaultPattern(runtime.getCellFromEntityId(
        space as MemorySpace,
        entityIdFrom(root.pieceId),
      ));
      const terminal = mode.startsWith("terminal");
      let retained: EntityDocument | null = null;
      let delivery: Parameters<LifecycleDeps["append"]>[0] | undefined;
      const eventIds: string[] = [];
      let cancelled = 0;
      let reads = 0;
      const transport: LifecycleDeps = {
        ...deps,
        readDocument: () => {
          reads++;
          if (mode === "readback-unavailable") {
            return Promise.reject(new Error("readback unavailable"));
          }
          return Promise.resolve(retained);
        },
        append: async (entry) => {
          eventIds.push(entry.eventId);
          delivery = entry;
          await Promise.resolve();
          retained = terminal
            ? {
              value: {
                entries: [{
                  eventId: entry.eventId,
                  status: "dropped",
                  reason: "handler refused",
                }],
              },
            }
            : null;
          throw new Error("append acknowledgement lost");
        },
        watchAdmittedCommits: (watcher) => () => {
          cancelled++;
          if (mode === "terminal-with-late-notice" && delivery) {
            watcher({
              space: delivery.targetSpace,
              seq: 1,
              class: "derived",
              sessionId: "queued-before-disposal",
              writes: [{ id: delivery.targetStream, scopeKey: "space" }],
            });
          }
        },
      };
      const request = {
        space,
        program: PROGRAM,
        register: true,
        requestKey: `append-${mode}`,
      };
      const first = ok(await processInstantiate(transport, bob.did(), request));
      expect(first.registration.status).toBe("failed");
      expect(first.registration.terminal).toBe(
        terminal ? true : undefined,
      );
      expect(first.registration.error).toContain(
        terminal ? "handler refused" : "acknowledgement lost",
      );
      retained = null;
      const retry = ok(await processInstantiate(transport, bob.did(), request));
      expect(retry.pieceId).toBe(first.pieceId);
      expect(eventIds).toHaveLength(2);
      if (terminal) expect(eventIds[1]).not.toBe(eventIds[0]);
      else expect(eventIds[1]).toBe(eventIds[0]);
      expect(cancelled).toBe(2);
      expect(reads).toBeGreaterThanOrEqual(4);
      if (mode === "terminal-with-late-notice") expect(reads).toBe(4);
    });
  }

  for (const refusalAt of [2, 3]) {
    it(`preserves the durable creation receipt when registration phase ${refusalAt} loses authority`, async () => {
      let reads = 0;
      const request = {
        space,
        program: PROGRAM,
        register: true,
        requestKey: "withdrawn-after-creation",
      };
      const result = ok(
        await processInstantiate(
          {
            ...deps,
            authority: {
              ...deps.authority,
              readAcl: () =>
                Promise.resolve({
                  [alice.did()]: "OWNER",
                  [bob.did()]: ++reads < refusalAt ? "WRITE" : "READ",
                }),
            },
          },
          bob.did(),
          request,
        ),
      );
      expect(reads).toBe(refusalAt);
      expect(result.requestKey).toBe(request.requestKey);
      expect(result.pieceId).toMatch(/\S/);
      expect(result.registration.status).toBe("failed");
      expect(result.registration.terminal).toBeUndefined();
      const repeated = ok(await processInstantiate(deps, bob.did(), request));
      expect(repeated.pieceId).toBe(result.pieceId);
    });
  }

  it("returns `internal`, not `forbidden`, when the space's ACL cannot be read", async () => {
    const result = refused(
      await processInstantiate(
        {
          ...deps,
          authority: {
            ...deps.authority,
            readAcl: () => Promise.reject(new Error("disk unavailable")),
          },
        },
        alice.did(),
        { space, program: PROGRAM },
      ),
    );

    expect(result.code).toBe("internal");
    expect(host!.stats().lifecycleVerbs.runs).toBe(0);
  });

  it("refuses a caller the ACL names as a reader only, and one it does not name", async () => {
    const mallorySees = refused(
      await processInstantiate(deps, mallory.did(), {
        space,
        program: PROGRAM,
      }),
    );
    expect(mallorySees.code).toBe("forbidden");
    const operatorSees = refused(
      await processInstantiate(deps, operator.did(), {
        space,
        program: PROGRAM,
      }),
    );
    expect(operatorSees.code).toBe("forbidden");
    // Refused before the host saw anything.
    expect(host!.stats().lifecycleVerbs.runs).toBe(0);
  });

  it("refuses with `server-execution-off` on a deployment without the serving loop", async () => {
    const seen = refused(
      await processInstantiate(
        { ...deps, host: () => undefined },
        alice.did(),
        { space, program: PROGRAM },
      ),
    );
    expect(seen.code).toBe("server-execution-off");
  });

  it("refuses a request naming both a program and a pattern, or neither", async () => {
    const both = refused(
      await processInstantiate(deps, alice.did(), {
        space,
        program: PROGRAM,
        pattern: { identity: "x", symbol: "default" },
      }),
    );
    expect(both.code).toBe("invalid-source");
    const neither = refused(
      await processInstantiate(deps, alice.did(), { space }),
    );
    expect(neither.code).toBe("invalid-source");
  });

  it("returns the same durable piece when a caller repeats its request key", async () => {
    const input = {
      space,
      program: PROGRAM,
      requestKey: "creation-retry",
      register: false,
    };
    const first = ok(await processInstantiate(deps, alice.did(), input));
    const retry = ok(await processInstantiate(deps, alice.did(), input));
    expect(retry.pieceId).toBe(first.pieceId);
    expect(retry.requestKey).toBe("creation-retry");
  });

  it("returns the time each served step took and marks the request span with it", async () => {
    const attributes = new Map<string, unknown>();
    const requestSpan: NonNullable<LifecycleDeps["requestSpan"]> = {
      setAttribute(key, value) {
        attributes.set(key, value);
        return this;
      },
    };
    const created = ok(
      await processInstantiate({ ...deps, requestSpan }, alice.did(), {
        space,
        program: PROGRAM,
        requestKey: "timed-creation",
        register: false,
      }),
    );
    expect(created.timings.map((timing) => timing.phase)).toEqual([
      "instantiate.authorize",
      "instantiate.session",
      "instantiate.queue",
      "instantiate.run",
      "instantiate.commit",
      "instantiate.confirm",
    ]);
    for (const { ms } of created.timings) {
      expect(Number.isInteger(ms) && ms >= 0).toBe(true);
    }
    expect(attributes.get("cf.request_key")).toBe("timed-creation");
    expect(attributes.get("cf.lifecycle.instantiate.run_ms")).toBe(
      created.timings.find((timing) => timing.phase === "instantiate.run")?.ms,
    );
  });

  it("marks the request span with the key the server generated when the caller sent none", async () => {
    const attributes = new Map<string, unknown>();
    const requestSpan: NonNullable<LifecycleDeps["requestSpan"]> = {
      setAttribute(key, value) {
        attributes.set(key, value);
        return this;
      },
    };
    const created = ok(
      await processInstantiate({ ...deps, requestSpan }, alice.did(), {
        space,
        program: PROGRAM,
        register: false,
      }),
    );
    expect(created.requestKey).toMatch(/\S/);
    expect(attributes.get("cf.request_key")).toBe(created.requestKey);
  });

  it("instantiates for an owner and for a writer, and uploads the pattern they share", async () => {
    const created = ok(
      await processInstantiate(deps, alice.did(), {
        space,
        program: PROGRAM,
        argument: { seed: "one" },
      }),
    );
    expect(created.pieceId).toMatch(/\S/);
    expect(created.pattern.symbol).toBe("default");
    const byWriter = ok(
      await processInstantiate(deps, bob.did(), { space, program: PROGRAM }),
    );
    expect(byWriter.pattern).toEqual(created.pattern);

    const uploaded = ok(
      await processUpload(deps, alice.did(), { space, program: PROGRAM }),
    );
    expect(uploaded.pattern).toEqual(created.pattern);
  });

  it("instantiates, replaces the source of, and uploads into the Home space of the identity the serving runtime runs as", async () => {
    // A deployment whose toolshed runs as the same identity its user signs
    // with, as a single person's own deployment does: the user's Home space
    // is then the serving runtime's own identity's Home, and a verb into it
    // finds the space's cell without resolving whose Home it is.

    const home = operator.did();
    await genesisAcl(factory, operator, { [home]: "OWNER" });
    const created = ok(
      await processInstantiate(deps, home, {
        space: home,
        program: PROGRAM,
        requestKey: "home-creation",
        register: false,
        start: false,
      }),
    );
    expect(created.pieceId).toMatch(/\S/);
    expect(created.registration.status).toBe("skipped");

    const updated = ok(
      await processSetSource(deps, home, {
        space: home,
        piece: created.pieceId,
        program: NUMERIC_SEED_PROGRAM,
        dangerouslyAllowIncompatibleSchema: true,
        start: false,
      }),
    );
    expect(updated.pieceId).toBe(created.pieceId);

    const uploaded = ok(
      await processUpload(deps, home, { space: home, program: PROGRAM }),
    );
    expect(uploaded.pattern).toEqual(created.pattern);
  });

  it("replaces a piece's source for a writer, and refuses each other request with its code", async () => {
    const created = ok(
      await processInstantiate(deps, alice.did(), {
        space,
        program: PROGRAM,
      }),
    );
    const updated = ok(
      await processSetSource(deps, bob.did(), {
        space,
        piece: created.pieceId,
        program: NUMERIC_SEED_PROGRAM,
        dangerouslyAllowIncompatibleSchema: true,
        start: false,
      }),
    );
    expect(updated.pieceId).toBe(created.pieceId);
    expect(updated.pattern.identity).not.toBe(created.pattern.identity);
    expect(updated.revisionId).toMatch(/\S/);
    expect(updated.seq).toBeGreaterThan(0);
    expect(updated.detachedOrigin).toBeNull();

    const incompatible = refused(
      await processSetSource(deps, alice.did(), {
        space,
        piece: created.pieceId,
        program: PROGRAM,
      }),
    );
    expect(incompatible.code).toBe("incompatible");

    const missing = refused(
      await processSetSource(deps, alice.did(), {
        space,
        piece: "no-such-piece",
        program: PROGRAM,
      }),
    );
    expect(missing.code).toBe("piece-not-found");

    const moved = refused(
      await processSetSource(deps, alice.did(), {
        space,
        piece: created.pieceId,
        program: PROGRAM,
        expectedPattern: created.pattern,
      }),
    );
    expect(moved.code).toBe("source-moved");

    const reader = refused(
      await processSetSource(deps, mallory.did(), {
        space,
        piece: created.pieceId,
        program: PROGRAM,
      }),
    );
    expect(reader.code).toBe("forbidden");

    // A pattern the space already holds, by identity, moves the piece back.
    const restored = ok(
      await processSetSource(deps, alice.did(), {
        space,
        piece: created.pieceId,
        pattern: created.pattern,
        dangerouslyAllowIncompatibleSchema: true,
      }),
    );
    expect(restored.pattern).toEqual(created.pattern);
    expect(restored.origin).toBeUndefined();

    // Naming an origin records it, and the piece follows it from then on.
    const followed = ok(
      await processSetSource(deps, alice.did(), {
        space,
        piece: created.pieceId,
        pattern: created.pattern,
        origin: "system:released.tsx",
      }),
    );
    expect(followed.origin).toBe("system:released.tsx");
    expect(followed.detachedOrigin).toBeNull();

    const sourceless = refused(
      await processSetSource(deps, alice.did(), {
        space,
        piece: created.pieceId,
      }),
    );
    expect(sourceless.code).toBe("invalid-source");
  });

  it("follows an origin for a writer over two verbs, and refuses each other request with its code", async () => {
    const restoreFetch = servePatternsRoute({
      "/api/patterns/released.tsx": PROGRAM.files[0].contents.replace(
        "'unset'",
        "'released'",
      ),
      "/api/patterns/numeric.tsx": NUMERIC_SEED_PROGRAM.files[0].contents,
    });
    try {
      const created = ok(
        await processInstantiate(deps, alice.did(), {
          space,
          program: PROGRAM,
          start: false,
        }),
      );
      const runsBefore = host!.stats().lifecycleVerbs.runs;

      const reader = refused(
        await processFollow(deps, mallory.did(), {
          space,
          piece: created.pieceId,
          origin: "system:released.tsx",
        }),
      );
      expect(reader.code).toBe("forbidden");

      // Refused in the first verb, which counts as a failed run: the second
      // never runs.
      const incompatible = refused(
        await processFollow(deps, alice.did(), {
          space,
          piece: created.pieceId,
          origin: "system:numeric.tsx",
        }),
      );
      expect(incompatible.code).toBe("incompatible");
      expect(host!.stats().lifecycleVerbs).toEqual({
        runs: runsBefore + 1,
        failures: 1,
      });

      const unreachable = refused(
        await processFollow(deps, alice.did(), {
          space,
          piece: created.pieceId,
          origin: "system:absent.tsx",
        }),
      );
      expect(unreachable.code).toBe("origin-unreachable");

      const moved = refused(
        await processFollow(deps, alice.did(), {
          space,
          piece: created.pieceId,
          origin: "system:released.tsx",
          expectedPattern: { identity: "elsewhere", symbol: "default" },
        }),
      );
      expect(moved.code).toBe("source-moved");

      const runsBeforeFollow = host!.stats().lifecycleVerbs.runs;
      const followed = ok(
        await processFollow(deps, bob.did(), {
          space,
          piece: created.pieceId,
          origin: "system:released.tsx",
          expectedPattern: created.pattern,
          start: false,
        }),
      );
      expect(followed.pieceId).toBe(created.pieceId);
      expect(followed.origin).toBe("system:released.tsx");
      expect(followed.pattern.identity).not.toBe(created.pattern.identity);
      expect(followed.revisionId).toMatch(/\S/);
      expect(followed.acceptedIncompatibility).toBeUndefined();
      expect(host!.stats().lifecycleVerbs.runs).toBe(runsBeforeFollow + 2);
    } finally {
      restoreFetch();
    }
  });

  it("refuses a program that does not compile with `compile-failed`", async () => {
    const attributes = new Map<string, unknown>();
    const requestSpan: NonNullable<LifecycleDeps["requestSpan"]> = {
      setAttribute(key, value) {
        attributes.set(key, value);
        return this;
      },
    };
    const broken = refused(
      await processInstantiate({ ...deps, requestSpan }, alice.did(), {
        space,
        program: {
          main: "/main.tsx",
          files: [{ name: "/main.tsx", contents: "export default nope;" }],
        },
      }),
    );
    expect(broken.code).toBe("compile-failed");
    expect(attributes.get("cf.lifecycle.instantiate.run_ms")).toEqual(
      expect.any(Number),
    );
    expect(attributes.has("cf.lifecycle.instantiate.confirm_ms")).toBe(false);
  });

  it("refuses with `internal` when the verb fails for a reason it does not name", async () => {
    const failing: ServedLifecycleVerbRunner = {
      runLifecycleVerb: () => Promise.reject(new Error("the loop fell over")),
    };
    const seen = refused(
      await processUpload(
        { ...deps, host: () => failing },
        alice.did(),
        { space, program: PROGRAM },
      ),
    );
    expect(seen.code).toBe("internal");
    expect(seen.message).toContain("the loop fell over");
  });

  it("refuses with `space-not-served` when the space is served elsewhere", async () => {
    // Another holder's unexpired lease: this deployment's host cannot
    // acquire, so the verb cannot run here. The host built in beforeEach
    // activated the space when the genesis session opened, so it parks
    // first, a rival takes the lease, and a fresh host stands in for it.
    await host!.close();
    const rival = newHost((await Identity.fromPassphrase("pl-rival")).did());
    try {
      await rival.runLifecycleVerb(space as MemorySpace, {
        name: "hold",
        run: () => Promise.resolve(undefined),
      });
      host = newHost(operator.did());
      const seen = refused(
        await processInstantiate(deps, alice.did(), {
          space,
          program: PROGRAM,
        }),
      );
      expect(seen.code).toBe("space-not-served");
    } finally {
      await rival.close();
    }
  });
  describe("processLifecycleCall()", () => {
    /** The memory session the handed-over calls came on. */
    const SESSION = "session-of-the-call";

    it("returns an `upload` receipt as the outcome's `ok`", async () => {
      const outcome = await processLifecycleCall(deps, {
        space,
        principal: alice.did(),
        sessionId: SESSION,
        verb: "upload",
        body: { program: PROGRAM },
      });
      const direct = ok(
        await processUpload(deps, alice.did(), { space, program: PROGRAM }),
      );
      expect(outcome).toEqual({ ok: direct });
    });

    it("returns an `instantiate` receipt with its timings as the outcome's `ok`", async () => {
      const outcome = await processLifecycleCall(deps, {
        space,
        principal: bob.did(),
        sessionId: SESSION,
        verb: "instantiate",
        body: { program: PROGRAM, register: false },
      });
      assert("ok" in outcome, JSON.stringify(outcome));
      expect(outcome.ok.pieceId).toMatch(/\S/);
      expect(outcome.ok.timings).toEqual(expect.any(Array));
    });

    it("refuses with `invalid-request` arguments the verb's schema refuses, before the host sees them", async () => {
      const noPiece = await processLifecycleCall(deps, {
        space,
        principal: alice.did(),
        sessionId: SESSION,
        verb: "setsrc",
        body: { program: PROGRAM },
      });
      const noOrigin = await processLifecycleCall(deps, {
        space,
        principal: alice.did(),
        sessionId: SESSION,
        verb: "follow",
        body: { piece: "of:piece" },
      });
      const unknownScope = await processLifecycleCall(deps, {
        space,
        principal: alice.did(),
        sessionId: SESSION,
        verb: "setsrc",
        body: {
          piece: "of:piece",
          pattern: { identity: "x", symbol: "default" },
          scope: "galaxy",
        },
      });
      const bothSources = await processLifecycleCall(deps, {
        space,
        principal: alice.did(),
        sessionId: SESSION,
        verb: "instantiate",
        body: {
          program: PROGRAM,
          pattern: { identity: "x", symbol: "default" },
        },
      });

      expect(noPiece).toEqual({
        refusal: { code: "invalid-request", message: expect.any(String) },
      });
      expect(noOrigin).toEqual({
        refusal: { code: "invalid-request", message: expect.any(String) },
      });
      expect(unknownScope).toEqual({
        refusal: { code: "invalid-request", message: expect.any(String) },
      });
      expect(bothSources).toEqual({
        refusal: { code: "invalid-request", message: expect.any(String) },
      });
      expect(host!.stats().lifecycleVerbs.runs).toBe(0);
    });

    it("names the requester's instance of a user- or session-scoped piece in the verbs `setsrc` and `follow` run, and none for a space piece", async () => {
      const sent: ServedLifecycleVerbDescriptor[] = [];
      const recording: ServedLifecycleVerbRunner = {
        runLifecycleVerb: (_space, verb) => {
          sent.push(verb);
          return Promise.resolve({ receipt: {}, timings: [] });
        },
      };
      const recorded = { ...deps, host: () => recording };
      const pattern = { identity: "p", symbol: "default" };
      for (const scope of [undefined, "space", "user", "session"] as const) {
        const scoped = scope === undefined ? {} : { scope };
        for (
          const [verb, body] of [
            ["setsrc", { piece: "of:piece", pattern, ...scoped }],
            ["follow", {
              piece: "of:piece",
              origin: "system:a.tsx",
              ...scoped,
            }],
          ] as const
        ) {
          const outcome = await processLifecycleCall(recorded, {
            space,
            principal: alice.did(),
            sessionId: SESSION,
            verb,
            body,
          });
          assert("ok" in outcome, JSON.stringify(outcome));
        }
      }

      const user = { scope: "user", identity: { principal: alice.did() } };
      const session = {
        scope: "session",
        identity: { principal: alice.did(), sessionId: SESSION },
      };
      expect(
        sent.flatMap((verb) =>
          verb.name === "setsrc" || verb.name === "follow-prepare"
            ? [[verb.name, verb.request.instance]]
            : []
        ),
      ).toEqual([
        ["setsrc", undefined],
        ["follow-prepare", undefined],
        ["setsrc", undefined],
        ["follow-prepare", undefined],
        ["setsrc", user],
        ["follow-prepare", user],
        ["setsrc", session],
        ["follow-prepare", session],
      ]);
    });

    it("passes a follow's permission for an incompatible schema to its preparing verb only when the request gives one", async () => {
      const sent: ServedLifecycleVerbDescriptor[] = [];
      const recording: ServedLifecycleVerbRunner = {
        runLifecycleVerb: (_space, verb) => {
          sent.push(verb);
          return Promise.resolve({ receipt: {}, timings: [] });
        },
      };
      const recorded = { ...deps, host: () => recording };
      for (const allow of [true, false, undefined]) {
        const outcome = await processLifecycleCall(recorded, {
          space,
          principal: alice.did(),
          sessionId: SESSION,
          verb: "follow",
          body: {
            piece: "of:piece",
            origin: "system:a.tsx",
            ...(allow === undefined
              ? {}
              : { dangerouslyAllowIncompatibleSchema: allow }),
          },
        });
        assert("ok" in outcome, JSON.stringify(outcome));
      }

      expect(
        sent.flatMap((verb) =>
          verb.name === "follow-prepare"
            ? [
              Object.hasOwn(verb.request, "dangerouslyAllowIncompatibleSchema")
                ? verb.request.dangerouslyAllowIncompatibleSchema
                : "absent",
            ]
            : []
        ),
      ).toEqual([true, false, "absent"]);
    });

    it("throws before running a verb for a session-scoped piece on a request that names no session", async () => {
      const sent: ServedLifecycleVerbDescriptor[] = [];
      const recording: ServedLifecycleVerbRunner = {
        runLifecycleVerb: (_space, verb) => {
          sent.push(verb);
          return Promise.resolve({ receipt: {}, timings: [] });
        },
      };
      const recorded = { ...deps, host: () => recording };

      await expect(
        processSetSource(recorded, alice.did(), {
          space,
          piece: "of:piece",
          pattern: { identity: "p", symbol: "default" },
          scope: "session",
        }),
      ).rejects.toThrow("this request names none");
      await expect(
        processFollow(recorded, alice.did(), {
          space,
          piece: "of:piece",
          origin: "system:a.tsx",
          scope: "session",
        }),
      ).rejects.toThrow("this request names none");
      expect(sent).toEqual([]);
    });

    it("runs a `setsrc` request's revision pin and revision id on the serving runtime, refusing a stale pin, a held id, and an id out of form", async () => {
      const created = ok(
        await processInstantiate(deps, alice.did(), {
          space,
          program: PROGRAM,
        }),
      );
      const setsrc = (body: Record<string, unknown>) =>
        processLifecycleCall(deps, {
          space,
          principal: alice.did(),
          sessionId: SESSION,
          verb: "setsrc",
          body: {
            piece: created.pieceId,
            pattern: created.pattern,
            start: false,
            ...body,
          },
        });

      const first = await setsrc({ revisionId: "cfs-wire-1" });
      assert("ok" in first, JSON.stringify(first));
      expect(first.ok.revisionId).toBe("cfs-wire-1");
      const second = await setsrc({
        expectedPattern: created.pattern,
        expectedRevision: "cfs-wire-1",
        revisionId: "cfs-wire-2",
      });
      assert("ok" in second, JSON.stringify(second));
      expect(second.ok.revisionId).toBe("cfs-wire-2");

      expect(
        await setsrc({ expectedRevision: "cfs-wire-1", revisionId: "cfs-x" }),
      ).toEqual({
        refusal: {
          code: "source-moved",
          message: expect.stringContaining("cfs-wire-2"),
        },
      });
      expect(await setsrc({ revisionId: "cfs-wire-2" })).toEqual({
        refusal: { code: "revision-exists", message: expect.any(String) },
      });
      const runs = host!.stats().lifecycleVerbs.runs;
      for (const revisionId of ["has space", "none", ""]) {
        expect(await setsrc({ revisionId })).toEqual({
          refusal: { code: "invalid-request", message: expect.any(String) },
        });
      }
      expect(host!.stats().lifecycleVerbs.runs).toBe(runs);
    });

    it("returns a verb's refusal under its own code", async () => {
      const outcome = await processLifecycleCall(deps, {
        space,
        principal: mallory.did(),
        sessionId: SESSION,
        verb: "instantiate",
        body: { program: PROGRAM },
      });

      expect(outcome).toEqual({
        refusal: { code: "forbidden", message: expect.any(String) },
      });
    });
  });
});

describe("registrationDeliveryTransport()", () => {
  // Which server a registration's delivery appends to and watches: the
  // process's own for the space the verb ran in, and the stream's owner
  // through the route for any other space, when the process has a route.
  const home = "did:key:z6MkhomeSpace" as MemorySpace;
  const foreign = "did:key:z6MkforeignSpace" as MemorySpace;
  const entry = {
    targetSpace: foreign,
    targetStream: "of:stream",
    eventId: "event-1",
    payload: { piece: "piece-1" },
    actingPrincipal: "did:key:z6Mkbob",
    actingSession: "did:key:z6Mkbob",
    capabilityRef: "stream-append:of:stream",
  };

  type Call = { kind: string; args: unknown[] };

  const fakeDeps = (
    calls: Call[],
  ): Pick<LifecycleDeps, "append" | "watchAdmittedCommits"> => ({
    append: (sent) => {
      calls.push({ kind: "local append", args: [sent] });
      return Promise.resolve({ deduped: false });
    },
    watchAdmittedCommits: (watcher) => {
      calls.push({ kind: "local watch", args: [watcher] });
      return () => calls.push({ kind: "local cancel", args: [] });
    },
  });

  const fakeScope = (calls: Call[]): RegistrationDeliveryScope => ({
    append: (space, sent) => {
      calls.push({ kind: "routed append", args: [space, sent] });
      return Promise.resolve({ deduped: false });
    },
    watchDocument: (space, id, onChange) => {
      calls.push({ kind: "routed watch", args: [space, id, onChange] });
      return Promise.resolve(() =>
        calls.push({ kind: "routed cancel", args: [] })
      );
    },
    dispose: () => calls.push({ kind: "routed dispose", args: [] }),
  });

  const transportOf = (
    calls: Call[],
    verbSpace: string,
    streamSpace: string,
    routed: boolean,
  ) =>
    registrationDeliveryTransport(
      {
        ...fakeDeps(calls),
        ...(routed ? { route: () => ({ scope: () => fakeScope(calls) }) } : {}),
      },
      verbSpace,
      streamSpace,
    );

  it("appends to and watches its own server for the verb's space, and a foreign one without a route", async () => {
    for (
      const [streamSpace, routed] of [[home, true], [foreign, false]] as const
    ) {
      const calls: Call[] = [];
      const transport = transportOf(calls, home, streamSpace, routed);
      const fired: string[] = [];
      const cancel = await transport.watch(
        streamSpace,
        "of:stream",
        () => fired.push("change"),
      );
      await transport.append({ ...entry, targetSpace: streamSpace });
      cancel();
      transport.dispose();
      expect(calls.map((call) => call.kind)).toEqual([
        "local watch",
        "local append",
        "local cancel",
      ]);
      // Its own server's notices are filtered to the stream's document in
      // the stream's space, each delivery under a session of its own.
      const watcher = calls[0].args[0] as (notice: {
        space: string;
        writes: { id: string }[];
      }) => void;
      watcher({ space: streamSpace, writes: [{ id: "of:other" }] });
      watcher({
        space: home === streamSpace ? foreign : home,
        writes: [{ id: "of:stream" }],
      });
      expect(fired).toEqual([]);
      watcher({ space: streamSpace, writes: [{ id: "of:stream" }] });
      expect(fired).toEqual(["change"]);
      const sent = calls[1].args[0] as { sessionId: string; localSeq: number };
      expect(typeof sent.sessionId).toBe("string");
      expect(sent.localSeq).toBe(1);
    }
  });

  it("appends to and watches the stream's owner through the route for another space", async () => {
    const calls: Call[] = [];
    const transport = transportOf(calls, home, foreign, true);
    const cancel = await transport.watch(foreign, "of:stream", () => {});
    await transport.append(entry);
    cancel();
    transport.dispose();
    expect(calls.map((call) => call.kind)).toEqual([
      "routed watch",
      "routed append",
      "routed cancel",
      "routed dispose",
    ]);
    expect(calls[0].args.slice(0, 2)).toEqual([foreign, "of:stream"]);
    // The owner's session names the target and the sender's session, and
    // the plane numbers the entry on that session.
    const [space, sent] = calls[1].args as [string, Record<string, unknown>];
    expect(space).toBe(foreign);
    expect(sent.targetSpace).toBeUndefined();
    expect(sent.sessionId).toBeUndefined();
    expect(sent.localSeq).toBeUndefined();
    expect(sent.eventId).toBe("event-1");
  });
});
