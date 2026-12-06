import { expect } from "@std/expect";
import { spy, stub } from "@std/testing/mock";
import { Identity } from "@commonfabric/identity";
import type { MemorySpace, URI } from "@commonfabric/memory/interface";
import {
  resolvePrincipalSessionKey,
  SERVER_EXECUTION_EFFECTS_DOC_ID,
  toDirtyKey,
} from "@commonfabric/memory/v2";
import { connect, loopback } from "@commonfabric/memory/v2/client";
import * as Engine from "@commonfabric/memory/v2/engine";
import { Server, SessionRegistry } from "@commonfabric/memory/v2/server";
import type * as MemoryV2Server from "@commonfabric/memory/v2/server";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

import type { JSONSchema } from "../src/builder/types.ts";
import type { Cell } from "../src/cell.ts";
import { Runtime } from "../src/runtime.ts";
import { hasPresenceStorageCapability } from "../src/storage/interface.ts";
import {
  type Options,
  type SessionFactory,
  StorageManager,
} from "../src/storage/v2.ts";
import { EmulatedStorageManager } from "../src/storage/v2-emulate.ts";
import { namesInstancesByDefault } from "../src/builder/instance-name.ts";
import { newSharedServer } from "./memory-v2-test-utils.ts";

const signer = await Identity.fromPassphrase("runner-space-session-release");
const stranger = await Identity.fromPassphrase(
  "runner-space-session-release-stranger",
);

class TestStorageManager extends StorageManager {
  constructor(options: Options, factory: SessionFactory) {
    super(options, factory);
  }
}

/**
 * A storage manager acting as `signer`, on a memory server of its own that
 * refuses every request in `target`, the space of `stranger`, for want of
 * access.
 */
function refusingManager() {
  const target = stranger.did() as MemorySpace;
  const server = new Server({
    namesInstances: namesInstancesByDefault,
    store: new URL("memory://space-session-release-refusing"),
    sessionOpenAuth: { audience: home },
    authorizeSessionOpen: () => home,
    acl: { mode: "enforce" },
  });
  const refusal = {
    name: "AuthorizationError",
    message: `Not authorized for ${target}`,
    permanentEvidence: true as const,
    aclRevision: 2,
  };
  const clients: { close(): Promise<void> }[] = [];
  const factory: SessionFactory = {
    async create(space) {
      const client = await connect({
        instanceNames: namesInstancesByDefault(),
        transport: loopback({
          connect: (send, syncParts) =>
            server.connect((message, payload) => {
              if (space === target && message.type === "response") {
                send({
                  type: "response",
                  requestId: message.requestId,
                  error: refusal,
                });
              } else {
                send(message, payload);
              }
            }, syncParts),
        }),
      });
      clients.push(client);
      const session = await client.mount(
        home,
        {},
        (_space, _options, context) => ({
          invocation: {
            aud: context.audience,
            challenge: context.challenge.value,
          },
          authorization: {},
        }),
      );
      return { client, session };
    },
  };
  const manager = new TestStorageManager({
    as: signer,
    memoryHost: new URL("memory://"),
  }, factory);
  return {
    target,
    manager,
    async close() {
      await manager.close();
      for (const client of clients) await client.close();
      await server.close();
    },
  };
}
const home: MemorySpace = signer.did();

/** A presence room, as a room id is spelled. */
const ROOM = "space-session-release-room";

const counterSchema = {
  type: "object",
  properties: { n: { type: "number" } },
} as const satisfies JSONSchema;

describe("space-session-release", () => {
  let server: MemoryV2Server.Server;
  let sessions: SessionRegistry;
  let writerStorage: EmulatedStorageManager;
  let readerStorage: EmulatedStorageManager;
  let writer: Runtime;
  let reader: Runtime;

  beforeEach(() => {
    sessions = new SessionRegistry();
    server = newSharedServer({ subscriptionRefreshDelayMs: 0, sessions });
    writerStorage = EmulatedStorageManager.connectTo(server, { as: signer });
    readerStorage = EmulatedStorageManager.connectTo(server, { as: signer });
    writer = new Runtime({
      apiUrl: new URL(import.meta.url),
      storageManager: writerStorage,
    });
    reader = new Runtime({
      apiUrl: new URL(import.meta.url),
      storageManager: readerStorage,
    });
  });

  afterEach(async () => {
    await writer?.dispose();
    await reader?.dispose();
    await writerStorage?.close();
    await readerStorage?.close();
    await server?.close();
  });

  /** A new space holding the counter `{ n }`, and the counter's id. */
  const spaceWith = async (
    n: number,
  ): Promise<{ space: MemorySpace; id: URI }> => {
    const space = await writer.createSpace();
    const id = await write(space, n);
    return { space, id };
  };

  /** Writes `{ n }` to the counter in `space`, and returns its id. */
  const write = async (space: MemorySpace, n: number): Promise<URI> => {
    const tx = writer.edit();
    const counter = writer.getCell(space, "counter", counterSchema, tx);
    counter.set({ n });
    expect((await tx.commit().settled).error).toBeUndefined();
    await writerStorage.synced();
    await server.flushSessions();
    return counter.getAsNormalizedFullLink().id as URI;
  };

  /** Loads the counter `id` of `space` into the reader with no cell to hold it. */
  const load = async (space: MemorySpace, id: URI) => {
    expect(
      (await readerStorage.open(space).sync(id, { path: [], schema: false }))
        .error,
    ).toBeUndefined();
  };

  /** Runs two release passes, so a document loaded before the first goes. */
  const releaseTwice = async () => {
    await reader.scheduler.idle();
    await readerStorage.releaseUnreadDocuments();
    await readerStorage.releaseUnreadDocuments();
  };

  /** Whether the reader holds `space` open. */
  const isOpen = (space: MemorySpace) =>
    readerStorage.openedSpaces().includes(space);

  it("releases each space nothing uses once its documents are released", async () => {
    const spaces = await Promise.all([
      spaceWith(1),
      spaceWith(2),
      spaceWith(3),
    ]);
    for (const { space, id } of spaces) await load(space, id);
    expect(spaces.map(({ space }) => isOpen(space))).toEqual([
      true,
      true,
      true,
    ]);

    await releaseTwice();

    expect(spaces.map(({ space }) => isOpen(space))).toEqual([
      false,
      false,
      false,
    ]);
  });

  it("tells the observers of `subscribeSpacesReleased()` which spaces it released", async () => {
    const { space, id } = await spaceWith(1);
    await load(space, id);
    const released: MemorySpace[] = [];
    const cancel = readerStorage.subscribeSpacesReleased((each) => {
      released.push(each);
    });

    await releaseTwice();
    cancel();

    expect(released).toEqual([space]);
  });

  it("opens a released space again on its next read, with the value the server now holds", async () => {
    const { space, id } = await spaceWith(1);
    await load(space, id);
    await releaseTwice();
    expect(isOpen(space)).toBe(false);
    await write(space, 2);

    const counter = reader.getCell(space, "counter", counterSchema);
    const value = await counter.pull();

    expect(isOpen(space)).toBe(true);
    expect(value).toEqual({ n: 2 });
  });

  it("releases a space on a runtime with server execution on, whose effects channel subscribed to it", async () => {
    // The effects channel subscribes to every space the runtime opens; its
    // subscription is the runtime's own, which keeps no space open.

    const storage = EmulatedStorageManager.connectTo(server, { as: signer });
    const runtime = new Runtime({
      apiUrl: new URL(import.meta.url),
      storageManager: storage,
      experimental: { serverExecution: true },
    });
    try {
      expect(runtime.experimental.serverExecution).toBe(true);
      const { space, id } = await spaceWith(1);
      expect(
        (await storage.open(space).sync(id, { path: [], schema: false }))
          .error,
      ).toBeUndefined();
      await runtime.idle();
      await storage.synced();
      const documents = () =>
        runtime.getSizes().storage?.bySpace.find((entry) =>
          entry.space === space
        )?.documents ?? 0;
      expect(documents()).toBeGreaterThan(1);

      await runtime.scheduler.idle();
      await storage.releaseUnreadDocuments();
      await storage.releaseUnreadDocuments();

      expect(storage.openedSpaces()).not.toContain(space);
    } finally {
      await runtime.dispose();
      await storage.close();
    }
  });

  it("keeps the effects channel's watch of a space something else keeps open", async () => {
    // The memory server delivers a navigation intent only to a session
    // whose watches reach its effects document, so the case reads what the
    // server tracks for the session once the release passes have run.

    const storage = EmulatedStorageManager.connectTo(server, { as: signer });
    const runtime = new Runtime({
      apiUrl: new URL(import.meta.url),
      storageManager: storage,
      experimental: { serverExecution: true },
    });
    try {
      const { space } = await spaceWith(1);
      const counter = runtime.getCell(space, "counter", counterSchema);
      const cancel = counter.sink(() => {});
      await runtime.idle();
      await storage.synced();
      const effects = toDirtyKey(
        SERVER_EXECUTION_EFFECTS_DOC_ID,
        resolvePrincipalSessionKey(signer.did(), storage.id),
      );
      const tracksEffects = () =>
        sessions.sessionsForSpace(space).some((session) =>
          session.trackedIds.has(effects)
        );
      expect(tracksEffects()).toBe(true);

      await runtime.scheduler.idle();
      await storage.releaseUnreadDocuments();
      await storage.releaseUnreadDocuments();

      expect(storage.openedSpaces()).toContain(space);
      expect(tracksEffects()).toBe(true);
      cancel();
    } finally {
      await runtime.dispose();
      await storage.close();
    }
  });

  it("loads a document `syncWhileOpen()` watched again, as the server now holds it, once its released space reopens", async () => {
    // The reader holds no cell of the counter, so nothing but the watch
    // decides what its replica holds.

    const { space, id } = await spaceWith(1);
    const watch = () =>
      readerStorage.open(space).syncWhileOpen(id, { path: [], schema: false });
    expect((await watch()).error).toBeUndefined();
    await releaseTwice();
    expect(isOpen(space)).toBe(false);
    await write(space, 2);

    expect((await watch()).error).toBeUndefined();

    expect(readerStorage.open(space).replica.getDocument(id)?.value).toEqual({
      n: 2,
    });
  });

  it("enacts, once a released space reopens, an intent stored in the session's effects document while it was released", async () => {
    // The intent is written at the store, as the session's own, while no
    // session of the runtime is open in the space, so only the load the
    // reopening makes can bring it.

    const navigated: string[] = [];
    const storage = EmulatedStorageManager.connectTo(server, { as: signer });
    const runtime = new Runtime({
      apiUrl: new URL(import.meta.url),
      storageManager: storage,
      experimental: { serverExecution: true },
      navigateCallback: (target) => {
        navigated.push(target.getAsNormalizedFullLink().id);
      },
    });
    try {
      const { space, id } = await spaceWith(1);
      expect(
        (await storage.open(space).sync(id, { path: [], schema: false }))
          .error,
      ).toBeUndefined();
      await runtime.idle();
      await storage.synced();
      await runtime.scheduler.idle();
      await storage.releaseUnreadDocuments();
      await storage.releaseUnreadDocuments();
      expect(storage.openedSpaces()).not.toContain(space);
      Engine.applyCommit(await server.engineForSpace(space), {
        sessionId: storage.id,
        principal: signer.did(),
        commit: {
          // Far past any local sequence the session itself has used.
          localSeq: 1_000_000,
          reads: { confirmed: [], pending: [] },
          operations: [{
            op: "set",
            id: SERVER_EXECUTION_EFFECTS_DOC_ID,
            scope: "session",
            value: {
              value: {
                entries: [{
                  nonce: "stored-while-released",
                  kind: "navigate",
                  args: { target: { id, path: [] } },
                  issuedIn: null,
                }],
              },
            },
          }],
        },
      });

      expect(
        (await storage.open(space).sync(id, { path: [], schema: false }))
          .error,
      ).toBeUndefined();
      await runtime.idle();
      await storage.synced();

      expect(navigated).toEqual([id]);
    } finally {
      await runtime.dispose();
      await storage.close();
    }
  });

  it("opens a released space again after a first open of it fails", async () => {
    // A failed open is followed by one that presents the same resume, which
    // the server still holding the closed session takes.

    const { space, id } = await spaceWith(1);
    await load(space, id);
    await releaseTwice();
    expect(isOpen(space)).toBe(false);
    const connect = stub(server, "connect", () => {
      connect.restore();
      throw new Error("connection refused");
    });
    try {
      const failed = await readerStorage.open(space).sync(id, {
        path: [],
        schema: false,
      });
      expect(failed.error).toBeDefined();
      expect(connect.calls.length).toBe(1);
    } finally {
      if (!connect.restored) connect.restore();
    }

    const counter = reader.getCell(space, "counter", counterSchema);

    expect(await counter.pull()).toEqual({ n: 1 });
    expect(readerStorage.spaceAccessError(space)).toBeUndefined();
  });

  it("releases a space again once nothing uses it after it reopened", async () => {
    const { space, id } = await spaceWith(1);
    await load(space, id);
    await releaseTwice();
    expect(isOpen(space)).toBe(false);
    await load(space, id);
    expect(isOpen(space)).toBe(true);

    await releaseTwice();

    expect(isOpen(space)).toBe(false);
  });

  it("sends a write to a released space once it opens again", async () => {
    const { space, id } = await spaceWith(1);
    await load(space, id);
    await releaseTwice();
    expect(isOpen(space)).toBe(false);

    const written = await reader.editWithRetry((tx) => {
      reader.getCell(space, "counter", counterSchema, tx).set({ n: 5 });
    });
    expect(written.error).toBeUndefined();
    await readerStorage.synced();
    await server.flushSessions();
    const seen = writer.getCell(space, "counter", counterSchema);

    expect(await seen.pull()).toEqual({ n: 5 });
  });

  it("opens a released space again once the server has forgotten the closed session, and takes a write there", async () => {
    // The server keeps a closed session resumable for a while; removing it
    // stands for that while running out, and for a server restarted since.

    const { space, id } = await spaceWith(1);
    await load(space, id);
    await releaseTwice();
    expect(isOpen(space)).toBe(false);
    // The reader's closed session is detached, as the one the space's
    // creation opened is; the writer's stays attached.
    const closed = () =>
      sessions.sessionsForSpace(space).filter((session) =>
        session.expiresAt !== null
      );
    expect(closed().length).toBeGreaterThan(0);
    for (const session of closed()) sessions.remove(space, session.id);
    expect(closed()).toEqual([]);
    await write(space, 2);

    const counter = reader.getCell(space, "counter", counterSchema);
    expect(await counter.pull()).toEqual({ n: 2 });
    const written = await reader.editWithRetry((tx) => {
      reader.getCell(space, "counter", counterSchema, tx).set({ n: 3 });
    });
    expect(written.error).toBeUndefined();
    await readerStorage.synced();
    await server.flushSessions();

    expect(readerStorage.spaceAccessError(space)).toBeUndefined();
    expect(
      await writer.getCell(space, "counter", counterSchema).pull(),
    ).toEqual({ n: 3 });
  });

  it("kicks a link-target load again once the target's space is released", async () => {
    // A load named for another principal's instance lands nothing here, as
    // server execution is off, so no document is dropped that would forget
    // the kick; only the space's release does.

    const { space } = await spaceWith(1);
    const link = writer.getCell(
      space,
      "absent",
      counterSchema,
      undefined,
      "user",
    ).getAsNormalizedFullLink();
    const identity = { principal: stranger.did() };
    const syncCell = spy(readerStorage, "syncCell");
    try {
      reader.ensureLinkedDocLoaded(link, undefined, identity);
      await readerStorage.synced();
      reader.ensureLinkedDocLoaded(link, undefined, identity);
      expect(syncCell.calls.length).toBe(1);
      await releaseTwice();
      expect(isOpen(space)).toBe(false);

      reader.ensureLinkedDocLoaded(link, undefined, identity);

      expect(syncCell.calls.length).toBe(2);
      expect(isOpen(space)).toBe(true);
    } finally {
      syncCell.restore();
    }
  });

  describe("a space in use", () => {
    it("keeps the signer's home space", async () => {
      const id = await write(home, 1);
      await load(home, id);

      await releaseTwice();

      expect(isOpen(home)).toBe(true);
    });

    it("keeps a space whose document a cell holds", async () => {
      const { space } = await spaceWith(1);
      const counter: Cell<unknown> = reader.getCell(
        space,
        "counter",
        counterSchema,
      );
      await counter.pull();

      await releaseTwice();

      expect(isOpen(space)).toBe(true);
      expect(counter.get()).toEqual({ n: 1 });
    });

    it("keeps a space a sink on its replica names", async () => {
      const { space, id } = await spaceWith(1);
      // `sink()` is the provider's own, which the interface leaves out.
      const provider = readerStorage.open(space) as unknown as {
        sink(uri: URI, callback: () => void): () => void;
      };
      const cancel = provider.sink(id, () => {});
      await readerStorage.synced();

      await releaseTwice();

      expect(isOpen(space)).toBe(true);
      cancel();
      await releaseTwice();
      expect(isOpen(space)).toBe(false);
    });

    it("keeps a space a presence membership is open in", async () => {
      const { space, id } = await spaceWith(1);
      await load(space, id);
      const provider = readerStorage.open(space);
      if (!hasPresenceStorageCapability(provider)) {
        throw new Error("the reader's provider joins no presence room");
      }
      const membership = await provider.joinPresenceRoom(ROOM, () => {});

      await releaseTwice();

      expect(isOpen(space)).toBe(true);
      await membership.leave();
      await releaseTwice();
      expect(isOpen(space)).toBe(false);
    });

    it("keeps a space whose history a seq observer follows", async () => {
      const { space, id } = await spaceWith(1);
      await load(space, id);
      const stop = readerStorage.open(space).subscribeServerSeq!(() => {});

      await releaseTwice();

      expect(isOpen(space)).toBe(true);
      stop();
      await releaseTwice();
      expect(isOpen(space)).toBe(false);
    });

    it("keeps a space whose session the server refused", async () => {
      const refusing = refusingManager();
      try {
        const result = await refusing.manager.open(refusing.target).sync(
          `of:${refusing.target}` as URI,
        );
        expect(result.error?.name).toBe("AuthorizationError");
        expect(refusing.manager.spaceAccessError(refusing.target))
          .toBeDefined();

        await refusing.manager.releaseUnreadDocuments();
        await refusing.manager.releaseUnreadDocuments();

        expect(refusing.manager.openedSpaces()).toContain(refusing.target);
      } finally {
        await refusing.close();
      }
    });
  });
});
