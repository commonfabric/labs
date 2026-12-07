/**
 * A space released around a connection outage. Releasing a space asks its
 * session to remove the watches the replica kept for itself, and the cases
 * here take the connection away before the release, while that removal is
 * unanswered, and while the storage manager closes.
 */

import { expect } from "@std/expect";
import { Identity } from "@commonfabric/identity";
import { defer } from "@commonfabric/async/defer";
import type { MemorySpace, URI } from "@commonfabric/memory/interface";
import {
  decodeMemoryBoundary,
  encodeMemoryBoundary,
} from "@commonfabric/memory/v2";
import * as MemoryV2Client from "@commonfabric/memory/v2/client";
import type * as MemoryV2Server from "@commonfabric/memory/v2/server";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

import type { JSONSchema } from "../src/builder/types.ts";
import { namesInstancesByDefault } from "../src/builder/instance-name.ts";
import { Runtime } from "../src/runtime.ts";
import { EmulatedStorageManager } from "../src/storage/v2-emulate.ts";
import {
  newSharedServer,
  testSessionOpenAuthFactory,
  TestStorageManager,
} from "./memory-v2-test-utils.ts";
import { flushMicrotasks } from "./speculation-intent-test-utils.ts";

const signer = await Identity.fromPassphrase("space-release-outage");

const counterSchema = {
  type: "object",
  properties: { n: { type: "number" } },
} as const satisfies JSONSchema;

/**
 * A transport to `server` whose connection a test takes away and gives back,
 * and which can keep a `session.watch.remove` from reaching the server.
 */
class OutageTransport implements MemoryV2Client.Transport {
  /** Whether a `session.watch.remove` is dropped instead of sent. */
  dropRemovals = false;

  /** Resolves when the first `session.watch.remove` has been dropped. */
  readonly removalDropped = defer<void>();

  readonly #server: MemoryV2Server.Server;
  #closed = false;
  #online = defer<void>();
  #offline = false;
  #receiver: (payload: string) => void = () => {};
  #closeReceiver: (error?: Error) => void = () => {};
  #connection: ReturnType<MemoryV2Server.Server["connect"]> | null = null;

  /** Constructs an instance which connects to `server` on its first send. */
  constructor(server: MemoryV2Server.Server) {
    this.#server = server;
  }

  /** Whether the client has closed this transport. */
  get closed(): boolean {
    return this.#closed;
  }

  /** @inheritDoc */
  async send(payload: string): Promise<void> {
    if (this.#offline) await this.#online.promise;
    const message = decodeMemoryBoundary(payload) as { type?: string };
    if (this.dropRemovals && message.type === "session.watch.remove") {
      this.removalDropped.resolve();
      return;
    }
    if (this.#connection === null) {
      this.#connection = this.#server.connect((message, payload) => {
        this.#receiver(payload ?? encodeMemoryBoundary(message as never));
      });
    }
    await this.#connection.receive(payload);
  }

  /** @inheritDoc */
  close(): Promise<void> {
    this.#closed = true;
    this.#connection?.close();
    this.#connection = null;
    return Promise.resolve();
  }

  /** @inheritDoc */
  setReceiver(receiver: (payload: string) => void): void {
    this.#receiver = receiver;
  }

  /** @inheritDoc */
  setCloseReceiver(receiver: (error?: Error) => void): void {
    this.#closeReceiver = receiver;
  }

  /** Ends the connection, and holds every send until `goOnline()`. */
  goOffline(): void {
    this.#offline = true;
    this.#online = defer<void>();
    this.#connection?.close();
    this.#connection = null;
    this.#closeReceiver(new Error("disconnect"));
  }

  /** Lets the sends held since `goOffline()` go out on a new connection. */
  goOnline(): void {
    this.#offline = false;
    this.#online.resolve();
  }
}

describe("a space released around a connection outage", () => {
  let server: MemoryV2Server.Server;
  let writerStorage: EmulatedStorageManager;
  let writer: Runtime;
  let readerStorage: TestStorageManager;
  let reader: Runtime;
  let space: MemorySpace;
  let id: URI;

  /** The transport and client of the reader's session in `space`. */
  let link:
    | { transport: OutageTransport; client: MemoryV2Client.Client }
    | undefined;

  beforeEach(async () => {
    link = undefined;
    server = newSharedServer({ subscriptionRefreshDelayMs: 0 });
    writerStorage = EmulatedStorageManager.connectTo(server, { as: signer });
    writer = new Runtime({
      apiUrl: new URL(import.meta.url),
      storageManager: writerStorage,
    });
    space = await writer.createSpace();
    readerStorage = TestStorageManager.create({
      as: signer,
      memoryHost: new URL("memory://"),
    }, {
      async create(opened, _signer, mountOptions = {}) {
        const transport = new OutageTransport(server);
        const client = await MemoryV2Client.connect({
          instanceNames: namesInstancesByDefault(),
          transport,
        });
        // The first session in `space` is the one the cases release.
        if (opened === space) link ??= { transport, client };
        const session = await client.mount(
          opened,
          mountOptions,
          testSessionOpenAuthFactory,
        );
        return { client, session };
      },
    });
    reader = new Runtime({
      apiUrl: new URL(import.meta.url),
      storageManager: readerStorage,
    });
    id = await write(1);
    expect((await watch()).error).toBeUndefined();
  });

  afterEach(async () => {
    await reader.dispose();
    await writer.dispose();
    await readerStorage.close();
    await writerStorage.close();
    await server.close();
  });

  /** Writes `{ n }` to the counter of `space`, and returns its id. */
  const write = async (n: number): Promise<URI> => {
    const tx = writer.edit();
    const counter = writer.getCell(space, "counter", counterSchema, tx);
    counter.set({ n });
    expect((await tx.commit().settled).error).toBeUndefined();
    await writerStorage.synced();
    await server.flushSessions();
    return counter.getAsNormalizedFullLink().id as URI;
  };

  /** Watches the counter for as long as the reader keeps `space` open. */
  const watch = () =>
    readerStorage.open(space).syncWhileOpen(id, { path: [], schema: false });

  /** The counter as the reader's replica holds it. */
  const held = () => readerStorage.open(space).replica.getDocument(id)?.value;

  /** Runs two release passes, so a space opened before the first goes. */
  const releaseTwice = async () => {
    await reader.scheduler.idle();
    await readerStorage.releaseUnreadDocuments();
    await readerStorage.releaseUnreadDocuments();
  };

  const isOpen = () => readerStorage.openedSpaces().includes(space);

  /**
   * Watches the counter again, which opens `space` again, and resolves once
   * that watch has asked for the session, which the release holds back, to
   * the watch still under way.
   */
  const reopening = async (): Promise<
    { watched: ReturnType<typeof watch> }
  > => {
    const watched = watch();
    // The watch asks for its session in a microtask of its own.
    await flushMicrotasks();
    return { watched };
  };

  /** Resolves once the connection the reader opened `space` on is `state`. */
  const connection = async (state: MemoryV2Client.ConnectionState) => {
    const { client } = link!;
    while (client.connectionState !== state) await client.whenStateChanged();
  };

  it("keeps a space open through a pass while its connection is down, and loads its watched document as the server holds it once a later pass has released it and it reopens", async () => {
    const { transport } = link!;
    transport.goOffline();
    await connection("reconnecting");
    await releaseTwice();
    expect(isOpen()).toBe(true);

    await write(2);
    transport.goOnline();
    await connection("connected");
    await releaseTwice();
    expect(isOpen()).toBe(false);

    expect((await watch()).error).toBeUndefined();
    expect(held()).toEqual({ n: 2 });
  });

  it("opens a released space again after its connection dropped while the removal of its watches was unanswered", async () => {
    const { transport } = link!;
    transport.dropRemovals = true;
    await releaseTwice();
    expect(isOpen()).toBe(false);
    await transport.removalDropped.promise;
    await write(2);

    transport.dropRemovals = false;
    transport.goOffline();
    await connection("reconnecting");
    transport.goOnline();

    expect((await watch()).error).toBeUndefined();
    expect(held()).toEqual({ n: 2 });
  });

  it("closes its storage manager while the removal of a released space's watches is unanswered", async () => {
    const { transport } = link!;
    transport.dropRemovals = true;
    await releaseTwice();
    await transport.removalDropped.promise;

    await readerStorage.close();

    expect(readerStorage.openedSpaces()).toEqual([]);
  });

  it("closes its storage manager while the connection is down and the removal of a released space's watches is unanswered", async () => {
    const { transport } = link!;
    transport.dropRemovals = true;
    await releaseTwice();
    await transport.removalDropped.promise;
    transport.goOffline();
    await connection("reconnecting");

    await readerStorage.close();

    expect(readerStorage.openedSpaces()).toEqual([]);
  });

  for (const how of ["close", "closeNow"] as const) {
    it(`settles \`${how}()\` while a reopening of a released space waits for the unanswered removal of its watches`, async () => {
      const { transport } = link!;
      transport.dropRemovals = true;
      await releaseTwice();
      await transport.removalDropped.promise;
      const { watched } = await reopening();

      await readerStorage[how]();

      expect((await watched).error).toBeDefined();
      expect(transport.closed).toBe(true);
    });
  }

  it("closes its storage manager while the connection is down and a reopening of a released space waits for the unanswered removal of its watches", async () => {
    const { transport } = link!;
    transport.dropRemovals = true;
    await releaseTwice();
    await transport.removalDropped.promise;
    transport.dropRemovals = false;
    transport.goOffline();
    await connection("reconnecting");
    const { watched } = await reopening();

    await readerStorage.close();

    expect((await watched).error).toBeDefined();
  });

  describe("a space opened again, with no session, while its release waits for the removal of its watches", () => {
    // Reading a document by address opens the space without opening a
    // session in it, so nothing of the reopened space is in use.

    /** Releases `space`, and opens it again once the removal is dropped. */
    const reopenedDuringRelease = async () => {
      const { transport } = link!;
      transport.dropRemovals = true;
      await releaseTwice();
      await transport.removalDropped.promise;
      readerStorage.open(space);
      await readerStorage.releaseUnreadDocuments();
      return transport;
    };

    it("stays open through a pass", async () => {
      await reopenedDuringRelease();

      expect(isOpen()).toBe(true);
    });

    it("loads its watched document once the connection dropped and returned", async () => {
      const transport = await reopenedDuringRelease();
      transport.dropRemovals = false;
      transport.goOffline();
      await connection("reconnecting");
      transport.goOnline();

      expect((await watch()).error).toBeUndefined();
      expect(held()).toEqual({ n: 1 });
    });

    it("has the released session's connection closed when its storage manager closes", async () => {
      const transport = await reopenedDuringRelease();

      await readerStorage.close();

      expect(transport.closed).toBe(true);
    });
  });

  it("closes its storage manager while the connection of a space it kept open is down", async () => {
    link!.transport.goOffline();
    await connection("reconnecting");
    await releaseTwice();
    expect(isOpen()).toBe(true);

    await readerStorage.close();

    expect(readerStorage.openedSpaces()).toEqual([]);
  });
});
