import { expect } from "@std/expect";
import { Identity } from "@commonfabric/identity";
import type { MemorySpace, Signer, URI } from "@commonfabric/memory/interface";
import {
  decodeMemoryBoundary,
  encodeMemoryBoundary,
  getMemoryProtocolFlags,
  MEMORY_PROTOCOL,
} from "@commonfabric/memory/v2";
import * as MemoryClient from "@commonfabric/memory/v2/client";
import { DEFAULT_ROUTED_HOST_LIMITS } from "@commonfabric/memory/v2/routed-host";
import {
  compressRoutedPayload,
  decodeRoutedFrame,
  encodeRoutedFrame,
  ROUTED_EXPANDED_LIMIT,
  ROUTED_RAW_LIMIT,
} from "@commonfabric/memory/v2/routed-parser";
import {
  ROUTER_CHUNK_BYTES,
  RouterAssembler,
} from "@commonfabric/memory/v2/router-protocol";
import { routedFrameOf } from "../../memory/test/support/routed-slots.ts";
import type { Server as MemoryServer } from "@commonfabric/memory/v2/server";
import {
  decodeCompressedMemoryMessage,
  encodeCompressedMemoryMessage,
  type EncodedMemoryMessage,
  encodeMemoryCompressionControlMessage,
  type MemoryMessageFrame,
  parseMemoryCompressionControlMessage,
} from "@commonfabric/memory/v2/message-compression";
import { describe, it } from "@commonfabric/test-support/test";
import { clock } from "@commonfabric/test-support/fake-clock";
import { namesInstancesByDefault } from "../src/builder/instance-name.ts";
import {
  createStorageAddressResolver,
  MEMORY_STORAGE_PATH,
  RemoteSessionFactory,
  ROUTED_FRAME_SLOTS,
  ROUTER_CREDIT_WAIT_MS,
  storageAddressForHost,
  toSpaceWebSocketAddress,
  toWebSocketAddress,
  WebSocketTransport,
} from "../src/storage/v2-remote-session.ts";
import {
  createNativeMemorySocket,
  type MemorySocket,
  type MemorySocketFactory,
} from "../src/storage/memory-socket.ts";
import { SpaceHostValidationError } from "../src/space-host.ts";
import { StorageManager } from "../src/storage/v2.ts";
import { EmulatedStorageManager } from "../src/storage/v2-emulate.ts";
import {
  newSharedServer,
  TEST_HELLO_SESSION_OPEN,
  testSessionOpenAuthFactory,
} from "./memory-v2-test-utils.ts";
import {
  drivableSockets,
  DrivableWebSocket,
} from "./storage/drivable-web-socket.ts";

function captureError(run: () => unknown): Error {
  try {
    run();
  } catch (error) {
    if (error instanceof Error) return error;
    throw error;
  }
  throw new Error("Expected call to throw");
}

function expectSafeValidationCause(
  error: Error,
  secret: string,
  message: string,
): void {
  expect(error.message).not.toContain(secret);
  expect(error.cause).toBeInstanceOf(SpaceHostValidationError);
  expect((error.cause as Error).message).toBe(message);
  expect((error.cause as Error).message).not.toContain(secret);
}

function urlWithThrowingHref(cause: Error): URL {
  const host = new URL("https://host-b.test/");
  Object.defineProperty(host, "href", {
    get() {
      throw cause;
    },
  });
  return host;
}

describe("memory v2 remote session websocket address", () => {
  it("upgrades http and https urls to websocket protocols", () => {
    expect(
      toWebSocketAddress(new URL("http://example.test/storage")).toString(),
    ).toBe("ws://example.test/storage");
    expect(
      toWebSocketAddress(new URL("https://example.test/storage")).toString(),
    ).toBe("wss://example.test/storage");
  });

  it("preserves existing websocket protocols", () => {
    expect(
      toWebSocketAddress(new URL("ws://example.test/storage")).toString(),
    ).toBe("ws://example.test/storage");
    expect(
      toWebSocketAddress(new URL("wss://example.test/storage")).toString(),
    ).toBe("wss://example.test/storage");
  });

  it("adds the memory space to the websocket query", () => {
    expect(
      toSpaceWebSocketAddress(
        new URL("https://example.test/api/storage/memory?trace=1"),
        "did:key:z6Mk-storage-space",
      ).toString(),
    ).toBe(
      "wss://example.test/api/storage/memory?trace=1&space=did%3Akey%3Az6Mk-storage-space",
    );
  });
});

describe("per-space storage address resolution", () => {
  const spaceA = "did:key:z6Mk-space-a" as MemorySpace;
  const spaceB = "did:key:z6Mk-space-b" as MemorySpace;

  it("resolves every space to the default host without a map", () => {
    const resolve = createStorageAddressResolver(
      new URL("https://host-a.test"),
    );
    expect(resolve(spaceA).toString()).toBe(
      `https://host-a.test${MEMORY_STORAGE_PATH}`,
    );
    expect(resolve(spaceB).toString()).toBe(
      `https://host-a.test${MEMORY_STORAGE_PATH}`,
    );
  });

  it("preserves a WebSocket-only default memory host", () => {
    const resolve = createStorageAddressResolver(
      new URL("wss://host-a.test/some/base/"),
    );
    expect(resolve(spaceA).toString()).toBe(
      `wss://host-a.test${MEMORY_STORAGE_PATH}`,
    );
    expect(toSpaceWebSocketAddress(resolve(spaceA), spaceA).protocol).toBe(
      "wss:",
    );
  });

  it("rejects an unsupported default memory host protocol", () => {
    expect(() => createStorageAddressResolver(new URL("ftp://host-a.test")))
      .toThrow("Unsupported memory host protocol: ftp:");
    expect(() => createStorageAddressResolver(new URL("memory://local")))
      .toThrow("Unsupported memory host protocol: memory:");
  });

  it("resolves a mapped space to its host and others to the default", () => {
    const resolve = createStorageAddressResolver(
      new URL("https://host-a.test"),
      { [spaceB]: "https://host-b.test:8000" },
    );
    expect(resolve(spaceA).toString()).toBe(
      `https://host-a.test${MEMORY_STORAGE_PATH}`,
    );
    expect(resolve(spaceB).toString()).toBe(
      `https://host-b.test:8000${MEMORY_STORAGE_PATH}`,
    );
  });

  it("yields distinct websocket targets for spaces on distinct hosts", () => {
    const resolve = createStorageAddressResolver(
      new URL("http://host-a.test"),
      { [spaceB]: "http://host-b.test" },
    );
    const wsA = toSpaceWebSocketAddress(resolve(spaceA), spaceA);
    const wsB = toSpaceWebSocketAddress(resolve(spaceB), spaceB);
    expect(wsA.host).not.toBe(wsB.host);
    expect(wsA.toString()).toBe(
      `ws://host-a.test${MEMORY_STORAGE_PATH}?space=${
        encodeURIComponent(spaceA)
      }`,
    );
    expect(wsB.toString()).toBe(
      `ws://host-b.test${MEMORY_STORAGE_PATH}?space=${
        encodeURIComponent(spaceB)
      }`,
    );
  });

  it("ignores any path on the host base URL (host selection only)", () => {
    const resolve = createStorageAddressResolver(
      new URL("https://host-a.test/some/base/"),
    );
    expect(resolve(spaceA).toString()).toBe(
      `https://host-a.test${MEMORY_STORAGE_PATH}`,
    );
  });

  it("rejects a malformed spaceHostMap entry eagerly, naming the space", () => {
    expect(() =>
      createStorageAddressResolver(
        new URL("https://host-a.test"),
        { [spaceB]: "not a url" },
      )
    ).toThrow(`Invalid spaceHostMap entry for ${spaceB}`);
  });

  it("rejects a host protocol that cannot serve storage and compute", () => {
    expect(() => storageAddressForHost("ftp://host-b.test"))
      .toThrow("Unsupported space host protocol");
    expect(() => storageAddressForHost("wss://host-b.test"))
      .toThrow("Unsupported space host protocol");
    expect(() =>
      createStorageAddressResolver(
        new URL("https://host-a.test"),
        { [spaceB]: "ftp://host-b.test" },
      )
    ).toThrow(`Invalid spaceHostMap entry for ${spaceB}`);
  });

  it("rejects route components beyond the origin", () => {
    for (
      const host of [
        "https://user@host-b.test/",
        "https://host-b.test/api",
        "https://host-b.test/api/..",
        "https://host-b.test/?region=west",
        "https://host-b.test/#primary",
      ]
    ) {
      expect(() => storageAddressForHost(host)).toThrow();
      expect(() =>
        createStorageAddressResolver(
          new URL("https://host-a.test"),
          { [spaceB]: host },
        )
      ).toThrow(`Invalid spaceHostMap entry for ${spaceB}`);
    }
  });

  it("preserves safe validation causes without repeating route secrets", () => {
    const hosts = [
      [
        "https://user:storage-password-sentinel@host-b.test/",
        "storage-password-sentinel",
        "Space host must not include credentials",
      ],
      [
        "https://host-b.test/?token=storage-query-sentinel",
        "storage-query-sentinel",
        "Space host must not include a query",
      ],
      [
        "https://user:storage-parse-password-sentinel@[/",
        "storage-parse-password-sentinel",
        "Invalid space host URL",
      ],
    ] as const;
    for (const [host, secret, message] of hosts) {
      const error = captureError(() =>
        createStorageAddressResolver(
          new URL("https://host-a.test"),
          { [spaceB]: host },
        )
      );
      expectSafeValidationCause(error, secret, message);
    }
  });

  it("propagates non-validation errors unchanged", () => {
    for (
      const cause of [
        new Error("unexpected route read failure"),
        new TypeError("unexpected route read type failure"),
      ]
    ) {
      const host = urlWithThrowingHref(cause) as unknown as string;
      const error = captureError(() =>
        createStorageAddressResolver(
          new URL("https://host-a.test"),
          { [spaceB]: host },
        )
      );
      expect(error).toBe(cause);
    }
  });
});

/**
 * Stand-in WebSocket that records every dialed URL and never connects.
 * Session creation stalls on the silent socket, which is fine: the test
 * only asserts which hosts were dialed.
 */
class RecordingWebSocket extends EventTarget {
  static readonly CONNECTING = 0;
  static readonly OPEN = 1;
  static readonly CLOSING = 2;
  static readonly CLOSED = 3;
  static dialed: string[] = [];
  static #waiters: Array<{ count: number; resolve: () => void }> = [];
  readyState = RecordingWebSocket.CONNECTING;
  binaryType: BinaryType = "blob";
  constructor(url: string | URL) {
    super();
    RecordingWebSocket.dialed.push(url.toString());
    RecordingWebSocket.#waiters = RecordingWebSocket.#waiters.filter(
      (waiter) => {
        if (RecordingWebSocket.dialed.length >= waiter.count) {
          waiter.resolve();
          return false;
        }
        return true;
      },
    );
  }

  /** Opens a connection over a new recording socket. */
  static readonly connect: MemorySocketFactory = (address) => {
    const socket = new RecordingWebSocket(address);
    // `EventTarget` types its listeners for DOM events, which the memory
    // socket's events are not.
    return {
      socket: socket as MemorySocket,
      send: (frame) => socket.send(frame),
    };
  };

  /** Resolves once `count` sockets have been dialed — no polling. */
  static whenDialed(count: number): Promise<void> {
    if (RecordingWebSocket.dialed.length >= count) return Promise.resolve();
    return new Promise((resolve) =>
      RecordingWebSocket.#waiters.push({ count, resolve })
    );
  }

  send(_payload: EncodedMemoryMessage): void {}
  close(): void {}
}

describe("StorageManager per-space host wiring", () => {
  it("dials a mapped space on its host and others on the default", {
    sanitizeOps: false,
    sanitizeResources: false,
  }, async () => {
    // The pending session promises hold no resources, but their microtask
    // chains outlive the test body; opt out of the op sanitizer for that.

    RecordingWebSocket.dialed.length = 0;
    const signer = await Identity.fromPassphrase("per-space-host-wiring");
    const spaceA = signer.did();
    const spaceB = "did:key:z6Mk-other-space" as MemorySpace;
    const manager = StorageManager.open({
      as: signer,
      memoryHost: new URL("http://host-a.test"),
      spaceHostMap: { [spaceB]: "http://host-b.test" },
      createSocket: RecordingWebSocket.connect,
    });
    manager.open(spaceA).sync("of:wiring-probe" as URI).catch(() => {});
    manager.open(spaceB).sync("of:wiring-probe" as URI).catch(() => {});
    await RecordingWebSocket.whenDialed(2);
    const hosts = RecordingWebSocket.dialed.map((url) => new URL(url).host)
      .sort();
    expect(hosts).toEqual(["host-a.test", "host-b.test"]);
    for (const url of RecordingWebSocket.dialed) {
      expect(new URL(url).pathname).toBe(MEMORY_STORAGE_PATH);
    }
  });

  it("forwards compression preferences without opening a session", async () => {
    const signer = await Identity.fromPassphrase("storage-compression-mode");
    const manager = StorageManager.open({
      as: signer,
      memoryHost: new URL("http://memory.test"),
    });
    try {
      await manager.setMessageCompressionEnabled(false);
    } finally {
      await manager.closeNow();
    }
  });
});

describe("StorageManager.setSessionReadCeiling", () => {
  it("throws once a session is open, so a late ceiling never leaves a session reading unbounded", async () => {
    const identity = await Identity.fromPassphrase(
      "read-ceiling-late-declaration",
    );
    const manager = EmulatedStorageManager.emulate({ as: identity });
    try {
      manager.open(identity.did());
      expect(() =>
        manager.setSessionReadCeiling({
          maxConfidentiality: [identity.did()],
        })
      ).toThrow(/already open/);
    } finally {
      await manager.close();
    }
  });
});

describe("StorageManager.registerSpaceHost", () => {
  // Site-table v0: runtime-learned host hints. A default-host connection
  // remains provisional until the first configured or accepted route is known.

  const spaceSeeded = "did:key:z6Mk-register-seeded" as MemorySpace;
  const spaceLearned = "did:key:z6Mk-register-learned" as MemorySpace;
  const spaceOpened = "did:key:z6Mk-register-opened" as MemorySpace;

  async function makeManager() {
    const signer = await Identity.fromPassphrase("register-space-host");
    return StorageManager.open({
      as: signer,
      memoryHost: new URL("http://host-a.test"),
      spaceHostMap: { [spaceSeeded]: "http://host-seed.test" },
      createSocket: RecordingWebSocket.connect,
    });
  }

  it("accepts a hint for an untouched space and refuses re-pointing a seeded one", async () => {
    const manager = await makeManager();
    expect(manager.registerSpaceHost(spaceLearned, "http://host-b.test"))
      .toBe(true);
    // Seed wins: same host confirms, different host refuses.
    expect(manager.registerSpaceHost(spaceSeeded, "http://host-seed.test"))
      .toBe(true);
    expect(manager.registerSpaceHost(spaceSeeded, "http://host-evil.test"))
      .toBe(false);
  });

  it("keeps an accepted hint stable and replaces a provisional default route", async () => {
    RecordingWebSocket.dialed.length = 0;
    let manager: Awaited<ReturnType<typeof makeManager>> | undefined;
    try {
      manager = await makeManager();
      expect(manager.registerSpaceHost(spaceLearned, "http://host-b.test"))
        .toBe(true);
      expect(manager.registerSpaceHost(spaceLearned, "http://host-b.test/"))
        .toBe(true);
      expect(manager.registerSpaceHost(spaceLearned, "http://host-c.test"))
        .toBe(false);
      manager.open(spaceLearned).sync("of:register-probe" as URI)
        .catch(() => {});
      await RecordingWebSocket.whenDialed(1);
      expect(new URL(RecordingWebSocket.dialed[0]).host).toBe("host-b.test");
      // Now that the space is open: same-host hint confirms; a
      // different host refuses rather than silently re-pointing.
      expect(manager.registerSpaceHost(spaceLearned, "http://host-b.test"))
        .toBe(true);
      expect(manager.registerSpaceHost(spaceLearned, "http://host-c.test"))
        .toBe(false);
      // The opened space refusal also applies with no prior hint.
      manager.open(spaceOpened).sync("of:register-probe" as URI)
        .catch(() => {});
      await RecordingWebSocket.whenDialed(2);
      expect(new URL(RecordingWebSocket.dialed[1]).host).toBe("host-a.test");
      expect(manager.registerSpaceHost(spaceOpened, "http://host-d.test"))
        .toBe(true);
      await RecordingWebSocket.whenDialed(3);
      expect(new URL(RecordingWebSocket.dialed[2]).host).toBe("host-d.test");
      expect(manager.registerSpaceHost(spaceOpened, "http://host-d.test"))
        .toBe(true);
      expect(manager.registerSpaceHost(spaceOpened, "http://host-e.test"))
        .toBe(false);
    } finally {
      await manager?.closeNow();
    }
  });

  it("throws on a malformed host, naming the space", async () => {
    const manager = await makeManager();
    expect(() => manager.registerSpaceHost(spaceLearned, "not a url"))
      .toThrow(`Invalid host for space ${spaceLearned}`);
  });

  describe("registerSpaceHostDetailed()", () => {
    it("returns an acceptance for a first hint and for its confirmation", async () => {
      const manager = await makeManager();
      expect(
        manager.registerSpaceHostDetailed(spaceLearned, "http://host-b.test"),
      ).toEqual({ accepted: true });
      expect(
        manager.registerSpaceHostDetailed(spaceLearned, "http://host-b.test/"),
      ).toEqual({ accepted: true });
      expect(
        manager.registerSpaceHostDetailed(spaceSeeded, "http://host-seed.test"),
      ).toEqual({ accepted: true });
    });

    it("returns `known-different-host` with the seeded host for a seeded space", async () => {
      const manager = await makeManager();
      expect(
        manager.registerSpaceHostDetailed(spaceSeeded, "http://host-evil.test"),
      ).toEqual({
        accepted: false,
        reason: "known-different-host",
        existingHost: "http://host-seed.test/",
      });
    });

    it("returns `known-different-host` with the accepted host for a later hint", async () => {
      const manager = await makeManager();
      expect(manager.registerSpaceHost(spaceLearned, "http://host-b.test"))
        .toBe(true);
      expect(
        manager.registerSpaceHostDetailed(spaceLearned, "http://host-c.test"),
      ).toEqual({
        accepted: false,
        reason: "known-different-host",
        existingHost: "http://host-b.test/",
      });
    });

    it("throws on a malformed host, naming the space", async () => {
      const manager = await makeManager();
      expect(() => manager.registerSpaceHostDetailed(spaceLearned, "not a url"))
        .toThrow(`Invalid host for space ${spaceLearned}`);
    });
  });

  it("rejects an unusable first hint without fixing the route", async () => {
    const manager = await makeManager();
    for (
      const host of [
        "mailto:memory@example.test",
        "wss://host-b.test",
        "https://user@host-b.test/",
        "https://host-b.test/api",
        "https://host-b.test/%2e%2e/",
        "https://host-b.test/?region=west",
        "https://host-b.test/#primary",
      ]
    ) {
      expect(() => manager.registerSpaceHost(spaceLearned, host))
        .toThrow(`Invalid host for space ${spaceLearned}`);
    }
    expect(manager.registerSpaceHost(spaceLearned, "https://host-b.test"))
      .toBe(true);
  });

  it("preserves safe live validation causes without repeating route secrets", async () => {
    const manager = await makeManager();
    try {
      for (
        const [host, secret, message] of [
          [
            "https://user:live-password-sentinel@host-b.test/",
            "live-password-sentinel",
            "Space host must not include credentials",
          ],
          [
            "https://host-b.test/?token=live-query-sentinel",
            "live-query-sentinel",
            "Space host must not include a query",
          ],
          [
            "https://user:live-parse-password-sentinel@[/",
            "live-parse-password-sentinel",
            "Invalid space host URL",
          ],
        ] as const
      ) {
        const error = captureError(() =>
          manager.registerSpaceHost(spaceLearned, host)
        );
        expectSafeValidationCause(error, secret, message);
      }
    } finally {
      await manager.closeNow();
    }
  });
});

describe("WebSocketTransport failure signaling", () => {
  // The transport's sockets are `DrivableWebSocket`s, which the test opens,
  // closes, and errors by hand. Nothing here waits on a real connection or a
  // timer: the transport reaches its close and error handlers because the test
  // dispatches those events synchronously.

  class DeferredBlob extends Blob {
    readonly started = Promise.withResolvers<void>();
    readonly released = Promise.withResolvers<void>();

    readonly #contents: ArrayBuffer;

    constructor(contents = new Uint8Array([0]).buffer) {
      super();
      this.#contents = contents;
    }

    override async arrayBuffer(): Promise<ArrayBuffer> {
      this.started.resolve();
      await this.released.promise;
      return this.#contents;
    }
  }

  // Install the drivable socket, hand the body a transport and its socket, then
  // always close the transport and restore the real global. `send()` reaches
  // `open()`, which constructs the socket synchronously, so `socket()` is
  // available before any event. The close ends the transport's wait on a
  // socket the body left unopened or unanswered, which would otherwise dial a
  // second socket once the clock moved on.
  function withTransport(
    body: (
      transport: WebSocketTransport,
      socket: () => DrivableWebSocket,
    ) => Promise<void>,
    write?: (frame: EncodedMemoryMessage) => Promise<void>,
    createSocket: MemorySocketFactory = createNativeMemorySocket,
  ): Promise<void> {
    const realWebSocket = globalThis.WebSocket;
    DrivableWebSocket.instances.length = 0;
    (globalThis as { WebSocket: unknown }).WebSocket = DrivableWebSocket;
    const transport = new WebSocketTransport(
      new URL("wss://memory.test/api/storage/memory"),
      true,
      () => {},
      (address) => {
        const connection = createSocket(address);
        return {
          socket: connection.socket,
          send: (frame) => {
            connection.send(frame);
            return write?.(frame);
          },
        };
      },
    );
    return body(transport, () => DrivableWebSocket.instances.at(-1)!)
      .finally(async () => {
        try {
          await transport.close();
        } finally {
          (globalThis as { WebSocket: unknown }).WebSocket = realWebSocket;
        }
      });
  }

  const requireTextFrame = (frame: EncodedMemoryMessage): string => {
    if (typeof frame !== "string") throw new Error("Expected text frame");
    return frame;
  };

  /** Returns the binary record a credited upload must send. */
  const requireRecord = (frame: EncodedMemoryMessage): Uint8Array => {
    if (typeof frame === "string") throw new Error("Expected router record");
    return frame;
  };

  /**
   * Opens and selects a credited connection, ready for its first upload.
   * With `answerHello`, the socket delivers a frame after the `hello`, as a
   * router does, so the transport's wait for a first frame is over.
   */
  const selectCredits = async (
    transport: WebSocketTransport,
    socket: () => DrivableWebSocket,
    window = 262_144,
    compressedBodies = false,
    answerHello = false,
  ): Promise<DrivableWebSocket> => {
    const hello = transport.send('fvj1:{"type":"hello"}');
    const active = socket();
    active.openConnection();
    await hello;
    if (answerHello) active.receive('fvj1:{"type":"hello.ok"}');
    transport.setRoutedMessagesEnabled(
      true,
      1,
      window,
      undefined,
      compressedBodies,
    );
    await active.whenSent(2);
    expect(active.sent[1]).toBe(
      'fvj1:{"type":"router.transport","version":1,"uploadCredits":true}',
    );
    active.trackBuffer = true;
    return active;
  };

  /** Encodes the router's binary acknowledgement in network byte order. */
  const creditFrame = (bytes: number): Uint8Array<ArrayBuffer> => {
    const frame = new Uint8Array([0x6d, 0x72, 0x63, 0x01, 0, 0, 0, 0]);
    new DataView(frame.buffer).setUint32(4, bytes, false);
    return frame;
  };

  /** Reports peer receipt, releasing exactly those bytes from native buffering. */
  const grantCredit = (socket: DrivableWebSocket, bytes: number): void => {
    socket.bufferedAmount -= bytes;
    socket.receive(creditFrame(bytes).buffer);
  };

  describe("negotiated upload credits", () => {
    for (const type of ["transact", "session.watch.set"]) {
      it(`uploads a ${type} body larger than 4 MiB through peer events`, async () => {
        await withTransport(async (transport, socket) => {
          const delivered = Promise.withResolvers<string | Uint8Array>();
          const receiver = new RouterAssembler();
          const received: string[] = [];
          transport.setReceiver((payload) => received.push(payload));
          try {
            const active = await selectCredits(transport, socket);
            // Credit is a peer event in a separate task, never a reply from
            // inside the write: native writes return `void`, and microtasks
            // alone cannot drain this queue. Under the fake clock that task is
            // a zero-delay timer, which also holds the transport's credit
            // deadline back while the turn is pending.
            active.onSend = (frame) => {
              const record = requireRecord(frame);
              setTimeout(() => {
                grantCredit(active, record.length);
                const result = receiver.receive(record);
                if (result !== undefined) delivered.resolve(result.payload);
              }, 0);
            };
            const payload = `fvj1:${
              JSON.stringify({
                type,
                requestId: "large",
                sessionId: "s",
                ...(type === "session.watch.set"
                  ? {
                    watches: Array.from({ length: 2048 }, (_, i) => ({
                      id: `watch-${i}`,
                      select: { document: `${i}-${"x".repeat(2560)}` },
                    })),
                  }
                  : { value: "x".repeat(5 * 1024 * 1024) }),
              })
            }`;
            await transport.send(payload);
            expect(await delivered.promise).toBe(payload);
            expect(active.peakBuffer).toBeLessThanOrEqual(262_144);
            expect(active.peakBuffer).toBeGreaterThan(32_768);
            expect(active.sent.slice(2).every((r) => r instanceof Uint8Array))
              .toBe(true);
            expect(active.sent.length).toBeGreaterThan(160);
            expect(received).toEqual([]);
          } finally {
            await transport.close();
          }
        });
      });
    }

    /** The request bodies a router peer completed on one socket. */
    type RoutedBody = { type: unknown; payload: string | Uint8Array };

    /**
     * Opens `socket` as a router in front of one toolshed would: it answers
     * the hello with `hello` and the routed fields in `advertised`, credits
     * every record at once, and answers each request whose body completes,
     * which it keeps in `bodies`.
     */
    const routerPeer = async (
      socket: DrivableWebSocket,
      audience: string,
      advertised: {
        routedCompressionV1?: boolean;
        routerRequestBytes?: number;
        routerRequestExpandedBytes?: number;
        /** Capabilities the toolshed behind the router advertises. */
        serverFlags?: Record<string, boolean>;
      },
      bodies: RoutedBody[],
    ): Promise<void> => {
      const { routedCompressionV1 = false, serverFlags = {}, ...bounds } =
        advertised;
      const sessionOpen = {
        ...TEST_HELLO_SESSION_OPEN,
        audience,
        deployment: "test",
      };
      socket.openConnection();
      await socket.whenSent(1);
      socket.receive(encodeMemoryBoundary({
        type: "hello.ok",
        protocol: MEMORY_PROTOCOL,
        flags: {
          ...getMemoryProtocolFlags(),
          routedAuthV1: true,
          connectionAuth: true,
          routedCompressionV1,
          ...serverFlags,
        },
        sessionOpen,
        routerTransport: 1,
        routerUploadWindow: 262_144,
        ...bounds,
      }));
      await socket.whenSent(2);
      socket.trackBuffer = true;
      const receiver = new RouterAssembler();
      let seq = 0;
      socket.onSend = (frame) => {
        const record = requireRecord(frame);
        grantCredit(socket, record.length);
        const result = receiver.receive(record);
        if (result === undefined) return;
        const { type, requestId } = result.header.route;
        bodies.push({ type, payload: result.payload });
        socket.receive(encodeMemoryBoundary({
          type: "response",
          requestId: String(requestId),
          ok: type === "session.open"
            ? {
              sessionId: "s",
              sessionToken: "token",
              serverSeq: 0,
              sessionOpen,
            }
            : type === "transact"
            ? { seq: ++seq, branch: "", revisions: [] }
            : {},
        }));
      };
    };

    /** A commit at `localSeq` setting one document to `value`. */
    const commitOf = (localSeq: number, value: string) => ({
      localSeq,
      reads: { confirmed: [], pending: [] },
      operations: [{
        op: "set" as const,
        id: `of:request-bounds-${localSeq}`,
        value: { value },
      }],
    });

    /** `length` characters drawn at random from `alphabet`. */
    const randomText = (length: number, alphabet: string): string => {
      const bytes = new Uint8Array(length);
      for (let at = 0; at < length; at += 65_536) {
        crypto.getRandomValues(bytes.subarray(at, at + 65_536));
      }
      return Array.from(bytes, (byte) => alphabet[byte % alphabet.length])
        .join("");
    };

    const MiB = 1024 * 1024;

    for (
      const [name, advertised, sent] of [
        ["advertises nothing", {}, false],
        ["advertises 6 MiB", { routerRequestBytes: 6 * MiB }, true],
      ] as const
    ) {
      it(`holds commits to the bound a router that ${name} takes, refusing one past it unsent`, async () => {
        const audience = (await Identity.fromPassphrase("request-bounds"))
          .did();
        await withTransport(async (transport, socket) => {
          const connecting = MemoryClient.connect({
            instanceNames: namesInstancesByDefault(),
            transport,
          });
          const bodies: RoutedBody[] = [];
          await routerPeer(socket(), audience, advertised, bodies);
          const client = await connecting;
          try {
            const session = await client.mount(audience);
            const five = session.transact(commitOf(1, "x".repeat(5 * MiB)));
            if (sent) expect((await five).seq).toBe(1);
            else {
              await expect(five).rejects.toMatchObject({
                name: "MessageTooLargeError",
              });
            }
            await expect(
              session.transact(commitOf(2, "x".repeat(6 * MiB))),
            ).rejects.toMatchObject({ name: "MessageTooLargeError" });
            expect(bodies.filter((body) => body.type === "transact"))
              .toHaveLength(sent ? 1 : 0);
            expect(socket().readyState).toBe(DrivableWebSocket.OPEN);
          } finally {
            await client.close();
          }
        });
      });
    }

    it("refuses a lifecycle or served request past the wire bound as `payload-too-large`, however large the expanded bound", async () => {
      const audience = (await Identity.fromPassphrase("request-wire-bound"))
        .did();
      await withTransport(async (transport, socket) => {
        const connecting = MemoryClient.connect({
          instanceNames: namesInstancesByDefault(),
          transport,
        });
        const bodies: RoutedBody[] = [];
        await routerPeer(socket(), audience, {
          routedCompressionV1: true,
          routerRequestExpandedBytes: 16 * MiB,
          serverFlags: { patternLifecycle: true, servedRequests: true },
        }, bodies);
        const client = await connecting;
        try {
          const session = await client.mount(audience);
          // Within the 8 MiB those requests take and the expanded bound, but
          // past the 4 MiB wire bound, and random enough that compression
          // would not bring it under: the transport could only refuse it as
          // too large.
          const large = randomText(
            5 * MiB,
            "abcdefghijklmnopqrstuvwxyz0123456789-_ABCDEFGHIJKLMNOPQRSTUVWXYZ",
          );
          const codeOf = (call: Promise<unknown>) =>
            call.then(
              () => undefined,
              (error: Error & { code?: string }) => error.code,
            );
          expect(
            await codeOf(session.runPatternLifecycle("upload", {
              source: large,
            })),
          ).toBe("payload-too-large");
          expect(
            await codeOf(session.runServed("append", { value: large })),
          ).toBe("payload-too-large");
          expect(
            bodies.filter((body) =>
              body.type === "pattern.lifecycle" || body.type === "served"
            ),
          ).toEqual([]);
          // Within the wire bound, each is sent.
          const small = "x".repeat(MiB);
          expect(
            await codeOf(session.runPatternLifecycle("upload", {
              source: small,
            })),
          ).toBeUndefined();
          expect(await codeOf(session.runServed("append", { value: small })))
            .toBeUndefined();
          expect(
            bodies.filter((body) =>
              body.type === "pattern.lifecycle" || body.type === "served"
            ).map((body) => body.type),
          ).toEqual(["pattern.lifecycle", "served"]);
        } finally {
          await client.close();
        }
      });
    });

    it("refuses unsent, and never sends again, a commit within the expanded bound that compresses past the wire bound", async () => {
      const audience = (await Identity.fromPassphrase("request-expanded"))
        .did();
      const sockets = drivableSockets();
      await withTransport(
        async (transport) => {
          const connecting = MemoryClient.connect({
            instanceNames: namesInstancesByDefault(),
            transport,
          });
          // A router that takes 4 MiB on the wire, expanded to 16 MiB.
          const advertised = {
            routedCompressionV1: true,
            routerRequestExpandedBytes: 16 * MiB,
          };
          const bodies: RoutedBody[] = [];
          await sockets.dialed(1);
          const first = sockets.dials[0];
          await routerPeer(first, audience, advertised, bodies);
          const client = await connecting;
          try {
            const session = await client.mount(audience);
            // Random text compresses to about three quarters of itself:
            // past 4 MiB on the wire, though within the expanded bound.
            await expect(
              session.transact(
                commitOf(
                  1,
                  randomText(
                    6 * MiB,
                    "abcdefghijklmnopqrstuvwxyz0123456789-_ABCDEFGHIJKLMNOPQRSTUVWXYZ",
                  ),
                ),
              ),
            ).rejects.toMatchObject({ name: "MessageTooLargeError" });
            // Hex compresses to about half: 5 MiB of it goes compressed.
            expect(
              (await session.transact(
                commitOf(2, randomText(5 * MiB, "0123456789abcdef")),
              )).seq,
            ).toBe(1);
            const transacts = bodies.filter((body) => body.type === "transact");
            expect(transacts).toHaveLength(1);
            const [compressed] = transacts;
            if (typeof compressed.payload === "string") {
              throw new Error("Expected a compressed body");
            }
            expect(compressed.payload.length).toBeLessThanOrEqual(4 * MiB);
            // The refusal left the connection as it was.
            expect(sockets.dials).toHaveLength(1);
            expect(first.readyState).toBe(DrivableWebSocket.OPEN);

            // On the next connection only the next commit goes.
            const replaced: RoutedBody[] = [];
            client.restartConnection(new Error("replace the connection"));
            const restored = client.restoreConnection();
            await sockets.dialed(2);
            await routerPeer(sockets.dials[1], audience, advertised, replaced);
            await restored;
            expect((await session.transact(commitOf(3, "small"))).seq).toBe(1);
            expect(replaced.filter((body) => body.type === "transact"))
              .toHaveLength(1);
          } finally {
            await client.close();
          }
        },
        undefined,
        sockets.createSocket,
      );
    });

    it("keeps sending a refused control's remaining body records after the refusal arrives mid-body", async () => {
      const audience = (await Identity.fromPassphrase("credit-refusal")).did();
      await withTransport(async (transport, socket) => {
        const connecting = MemoryClient.connect({
          instanceNames: namesInstancesByDefault(),
          transport,
        });
        const active = socket();
        active.openConnection();
        await active.whenSent(1);
        active.receive(encodeMemoryBoundary({
          type: "hello.ok",
          protocol: MEMORY_PROTOCOL,
          flags: {
            ...getMemoryProtocolFlags(),
            routedAuthV1: true,
            connectionAuth: true,
          },
          sessionOpen: {
            ...TEST_HELLO_SESSION_OPEN,
            audience,
            deployment: "test",
          },
          routerTransport: 1,
          routerUploadWindow: ROUTER_CHUNK_BYTES + 5,
          // A router that takes requests past 4 MiB, and still reads a
          // control whole within 4 MiB.
          routerRequestBytes: 8 * 1024 * 1024,
        }));
        const client = await connecting;
        try {
          await active.whenSent(2);
          active.trackBuffer = true;
          // The router refuses an oversized control at its header while the
          // client is still sending the body, discards and credits every
          // body record, and must see that body complete before any other
          // header. The assembler throws on an interleaved header.
          const receiver = new RouterAssembler();
          const completed: string[] = [];
          let records = 0;
          let settledAfterRecords: number | undefined;
          active.onSend = (frame) => {
            const record = requireRecord(frame);
            records++;
            const result = receiver.receive(record);
            if (result !== undefined) {
              const requestId = result.header.route.requestId;
              if (typeof requestId !== "string") {
                throw new Error("Expected a request identifier");
              }
              completed.push(requestId);
              if (requestId === "small") {
                active.receive(encodeMemoryBoundary({
                  type: "response",
                  requestId,
                  ok: {},
                }));
              }
            }
            if (records === 1) {
              active.receive(encodeMemoryBoundary({
                type: "response",
                requestId: "big-watch",
                error: { name: "ProtocolError", message: "frame-limit" },
              }));
            }
            setTimeout(() => grantCredit(active, record.length), 0);
          };
          const refused = client.request({
            type: "session.watch.set",
            requestId: "big-watch",
            space: audience,
            sessionId: "s",
            watches: Array.from({ length: 2048 }, (_, i) => ({
              id: `watch-${i}`,
              select: { document: `${i}-${"x".repeat(2560)}` },
            })),
          }).catch((error: Error) => {
            settledAfterRecords = records;
            return error;
          });
          const answered = client.request({
            type: "session.watch.add",
            requestId: "small",
            space: audience,
            sessionId: "s",
            watches: [],
          });
          expect(await refused).toMatchObject({ message: "frame-limit" });
          expect(await answered).toEqual({});
          expect(completed).toEqual(["big-watch", "small"]);
          // The refusal arrived after the first record, and the request
          // settled only once the whole body, completion record included,
          // had been handed to the socket.
          const bigWatchRecords = active.sent.length - 2 - 3;
          expect(bigWatchRecords).toBeGreaterThan(160);
          expect(settledAfterRecords).toBeGreaterThanOrEqual(bigWatchRecords);
        } finally {
          await client.close();
        }
      });
    });

    it("fails a blocked upload whose credit never arrives within the wait limit and resets the connection", async () => {
      await withTransport(async (transport, socket) => {
        try {
          const active = await selectCredits(
            transport,
            socket,
            ROUTER_CHUNK_BYTES + 5,
            false,
            true,
          );
          const closed = Promise.withResolvers<Error | undefined>();
          transport.setCloseReceiver(closed.resolve);
          let settled = false;
          const upload = transport.send(`fvj1:${
            JSON.stringify({
              type: "transact",
              value: "x".repeat(40_000),
            })
          }`);
          upload.then(() => settled = true, () => settled = true);
          // The header is sent; the first chunk waits for credit that never
          // comes.
          await active.whenSent(3);
          await clock.settle();
          await clock.tick(ROUTER_CREDIT_WAIT_MS - 1);
          expect(settled).toBe(false);
          expect(active.readyState).toBe(DrivableWebSocket.OPEN);
          await clock.tick(1);
          // The failure is the payload's own, on a socket that was open, so
          // the connection resets instead of replaying the payload on it.
          await expect(upload).rejects.toMatchObject({
            name: "ConnectionError",
            ownWriteFailed: true,
            cause: {
              message: expect.stringContaining("credit did not arrive"),
            },
          });
          expect(active.readyState).toBe(DrivableWebSocket.CLOSED);
          expect(await closed.promise).toMatchObject({ ownWriteFailed: true });
        } finally {
          await transport.close();
        }
      });
    });

    it("stalls at a one-record window and accepts partial and coalesced credit", async () => {
      await withTransport(async (transport, socket) => {
        try {
          const active = await selectCredits(
            transport,
            socket,
            ROUTER_CHUNK_BYTES + 5,
          );
          let completed = false;
          const upload = transport.send(`fvj1:${
            JSON.stringify({
              type: "transact",
              value: "x".repeat(40_000),
            })
          }`).then(() => completed = true);
          await active.whenSent(3);
          await clock.settle();
          expect(active.sent).toHaveLength(3);
          expect(completed).toBe(false);
          const headerBytes = requireRecord(active.sent[2]).length;
          grantCredit(active, headerBytes - 1);
          await clock.settle();
          expect(active.sent).toHaveLength(3);
          const response = Promise.withResolvers<string>();
          transport.setReceiver(response.resolve);
          const responseFrame =
            'fvj1:{"type":"response","requestId":"other","ok":{}}';
          active.receive(responseFrame);
          expect(await response.promise).toBe(responseFrame);
          expect(active.sent).toHaveLength(3);
          grantCredit(active, 1);
          await active.whenSent(4);
          await clock.settle();
          expect(active.sent).toHaveLength(4);
          expect(completed).toBe(false);
          grantCredit(active, requireRecord(active.sent[3]).length);
          await upload;
          expect(active.sent).toHaveLength(6);
          expect(completed).toBe(true);
          grantCredit(active, active.bufferedAmount);
          const marker = Promise.withResolvers<void>();
          transport.setReceiver(() => marker.resolve());
          active.receive('fvj1:{"type":"response","requestId":"barrier"}');
          await marker.promise;
          expect(active.readyState).toBe(DrivableWebSocket.OPEN);
        } finally {
          await transport.close();
        }
      });
    });

    for (
      const [name, frame] of [
        ["zero grant", creditFrame(0)],
        ["grant above outstanding bytes", creditFrame(1024)],
        ["grant above the window", creditFrame(262_145)],
        ["maximum unsigned grant", creditFrame(0xffff_ffff)],
        ["empty frame", new Uint8Array()],
        ["short frame", creditFrame(1).subarray(0, 7)],
        ["long frame", new Uint8Array([...creditFrame(1), 0])],
        ["wrong first magic byte", creditFrame(1).with(0, 0)],
        ["wrong second magic byte", creditFrame(1).with(1, 0)],
        ["wrong third magic byte", creditFrame(1).with(2, 0)],
        ["wrong version byte", creditFrame(1).with(3, 2)],
      ] as const
    ) {
      it(`closes and rejects a blocked upload for invalid binary credit: ${name}`, async () => {
        await withTransport(async (transport, socket) => {
          try {
            const active = await selectCredits(transport, socket, 32_773);
            const closed = Promise.withResolvers<Error | undefined>();
            transport.setCloseReceiver(closed.resolve);
            const upload = transport.send(`fvj1:${
              JSON.stringify({
                type: "transact",
                value: "x".repeat(40_000),
              })
            }`);
            const rejected = expect(upload).rejects.toMatchObject({
              name: "ConnectionError",
            });
            await active.whenSent(3);
            active.receive(frame);
            const error = await closed.promise;
            expect(error?.cause).toBeInstanceOf(Error);
            expect((error?.cause as Error).message).toBe(
              "Invalid router upload credit",
            );
            await rejected;
            expect(active.readyState).toBe(DrivableWebSocket.CLOSED);
            expect(active.sent).toHaveLength(3);
          } finally {
            await transport.close();
          }
        });
      });
    }

    for (const ending of ["close", "reset", "peer-close", "error"]) {
      it(`rejects blocked and queued uploads on ${ending} without crossing connections`, async () => {
        await withTransport(async (transport, socket) => {
          try {
            const active = await selectCredits(transport, socket, 32_773);
            const payload = `fvj1:${
              JSON.stringify({
                type: "transact",
                value: "x".repeat(40_000),
              })
            }`;
            const first = transport.send(payload);
            const second = transport.send(payload);
            const rejected = Promise.all(
              [first, second].map((send) =>
                expect(send).rejects.toMatchObject({ name: "ConnectionError" })
              ),
            );
            await active.whenSent(3);
            await clock.settle();
            expect(active.sent).toHaveLength(3);
            if (ending === "close") await transport.close();
            else if (ending === "reset") transport.reset();
            else if (ending === "peer-close") active.close();
            else active.fail(new Error("lost peer"));
            if (ending !== "close") {
              const fresh = transport.send('fvj1:{"type":"hello"}');
              const replacement = socket();
              expect(replacement).not.toBe(active);
              replacement.openConnection();
              active.receive(creditFrame(1));
              await fresh;
              expect(replacement.sent).toEqual(['fvj1:{"type":"hello"}']);
            }
            await rejected;
            expect(active.sent).toHaveLength(3);
          } finally {
            await transport.close();
          }
        });
      });
    }

    it("rejects unsolicited credit on a legacy selection or an idle credited connection", async () => {
      for (const window of [undefined, 262_144]) {
        await withTransport(async (transport, socket) => {
          try {
            const hello = transport.send('fvj1:{"type":"hello"}');
            const active = socket();
            active.openConnection();
            await hello;
            transport.setRoutedMessagesEnabled(true, 1, window);
            await active.whenSent(2);
            const closed = Promise.withResolvers<Error | undefined>();
            transport.setCloseReceiver(closed.resolve);
            active.receive(creditFrame(1));
            expect(await closed.promise).toBeInstanceOf(Error);
            expect(active.readyState).toBe(DrivableWebSocket.CLOSED);
          } finally {
            await transport.close();
          }
        });
      }
    });

    it("accepts binary credit carried by a Blob or an offset byte view", async () => {
      for (const asBlob of [true, false]) {
        await withTransport(async (transport, socket) => {
          try {
            const active = await selectCredits(transport, socket, 32_773);
            const upload = transport.send(`fvj1:${
              JSON.stringify({
                type: "transact",
                value: "x".repeat(40_000),
              })
            }`);
            const rejected = expect(upload).rejects.toMatchObject({
              name: "ConnectionError",
            });
            await active.whenSent(3);
            const frame = creditFrame(requireRecord(active.sent[2]).length);
            const padded = new Uint8Array(12);
            padded.set(frame, 2);
            active.receive(asBlob ? new Blob([frame]) : padded.subarray(2, 10));
            await active.whenSent(4);
            expect(active.readyState).toBe(DrivableWebSocket.OPEN);
            expect(requireRecord(active.sent[3]).length).toBe(32_773);
            await transport.close();
            await rejected;
          } finally {
            await transport.close();
          }
        });
      }
    });

    it("ignores an old socket's credit while the replacement upload is blocked", async () => {
      await withTransport(async (transport, socket) => {
        try {
          const old = await selectCredits(transport, socket, 32_773);
          transport.reset();
          const active = await selectCredits(transport, socket, 32_773);
          const upload = transport.send(`fvj1:${
            JSON.stringify({
              type: "transact",
              value: "x".repeat(40_000),
            })
          }`);
          const rejected = expect(upload).rejects.toMatchObject({
            name: "ConnectionError",
          });
          await active.whenSent(3);
          const headerBytes = requireRecord(active.sent[2]).length;
          old.receive(creditFrame(headerBytes));
          await clock.settle();
          expect(active.sent).toHaveLength(3);
          expect(active.readyState).toBe(DrivableWebSocket.OPEN);
          await transport.close();
          await rejected;
        } finally {
          await transport.close();
        }
      });
    });

    it("rejects text impersonating a router credit without releasing the blocked upload", async () => {
      await withTransport(async (transport, socket) => {
        try {
          const active = await selectCredits(transport, socket, 32_773);
          const upload = transport.send(`fvj1:${
            JSON.stringify({
              type: "transact",
              value: "x".repeat(40_000),
            })
          }`);
          const rejected = expect(upload).rejects.toMatchObject({
            name: "ConnectionError",
          });
          const closed = Promise.withResolvers<Error | undefined>();
          transport.setCloseReceiver(closed.resolve);
          await active.whenSent(3);
          await clock.settle();
          expect(active.sent).toHaveLength(3);
          const headerBytes = requireRecord(active.sent[2]).length;
          active.receive(
            `fvj1:${
              JSON.stringify({ type: "router.credit", bytes: headerBytes })
            }`,
          );
          const error = await closed.promise;
          expect(error?.cause).toMatchObject({
            message: "Unexpected text router credit",
          });
          await rejected;
          expect(active.sent).toHaveLength(3);
        } finally {
          await transport.close();
        }
      });
    });

    it("rejects as unsent a payload whose first record waits for credit when its socket closes", async () => {
      await withTransport(async (transport, socket) => {
        try {
          const active = await selectCredits(
            transport,
            socket,
            ROUTER_CHUNK_BYTES + 5,
          );
          // A body of exactly one chunk: once its chunk and completion record
          // are sent, with only the header's bytes and the completion's
          // credited, its records fill the window.
          const shell = `fvj1:${
            JSON.stringify({ type: "transact", value: "" })
          }`;
          const filling = transport.send(`fvj1:${
            JSON.stringify({
              type: "transact",
              value: "x".repeat(ROUTER_CHUNK_BYTES - shell.length),
            })
          }`);
          await active.whenSent(3);
          await clock.settle();
          grantCredit(active, requireRecord(active.sent[2]).length);
          await active.whenSent(4);
          await clock.settle();
          grantCredit(active, 5);
          await filling;
          expect(active.sent).toHaveLength(5);

          const waiting = transport.send(
            `fvj1:${JSON.stringify({ type: "transact", value: "y" })}`,
          ).then(() => undefined, (error) => error);
          await clock.settle();
          // Its header waits for credit, and nothing of it is written.
          expect(active.sent).toHaveLength(5);
          active.close();
          const failure = await waiting;
          expect((failure as Error).name).toBe("ConnectionError");
          expect(MemoryClient.isUnsentConnectionError(failure)).toBe(true);
          expect(active.sent).toHaveLength(5);
        } finally {
          await transport.close();
        }
      });
    });

    it("rejects a partially woken credit waiter when reset precedes its continuation", async () => {
      await withTransport(async (transport, socket) => {
        try {
          const active = await selectCredits(transport, socket, 32_773);
          const upload = transport.send(`fvj1:${
            JSON.stringify({
              type: "transact",
              value: { text: "x".repeat(40_000) },
            })
          }`);
          const rejected = expect(upload).rejects.toMatchObject({
            name: "ConnectionError",
          });
          await active.whenSent(3);
          await clock.settle();
          grantCredit(active, 1);
          // The receive continuation resolves the waiter, then reset runs
          // before that waiter's continuation can register another wait.
          queueMicrotask(() => transport.reset());
          await rejected;
          expect(active.sent).toHaveLength(3);
          // Its header reached the socket, so the server may hold part of it.
          const failure = await upload.then(() => undefined, (error) => error);
          expect(MemoryClient.isUnsentConnectionError(failure)).toBe(false);
        } finally {
          await transport.close();
        }
      });
    });

    it("disposes a Memory client while its session commit is blocked on credit", async () => {
      const audience = (await Identity.fromPassphrase("credit-disposal")).did();
      await withTransport(async (transport, socket) => {
        const connecting = MemoryClient.connect({
          instanceNames: namesInstancesByDefault(),
          transport,
        });
        const active = socket();
        active.openConnection();
        await active.whenSent(1);
        const sessionOpen = {
          ...TEST_HELLO_SESSION_OPEN,
          audience,
          deployment: "test",
        };
        active.receive(encodeMemoryBoundary({
          type: "hello.ok",
          protocol: MEMORY_PROTOCOL,
          flags: {
            ...getMemoryProtocolFlags(),
            routedAuthV1: true,
            connectionAuth: true,
          },
          sessionOpen,
          routerTransport: 1,
          routerUploadWindow: 32_773,
        }));
        const client = await connecting;
        try {
          await active.whenSent(2);
          active.trackBuffer = true;
          const receiver = new RouterAssembler();
          active.onSend = (frame) => {
            const record = requireRecord(frame);
            grantCredit(active, record.length);
            const result = receiver.receive(record);
            if (result !== undefined) {
              const requestId = result.header.route.requestId;
              if (typeof requestId !== "string") {
                throw new Error("Expected session request identifier");
              }
              active.receive(encodeMemoryBoundary({
                type: "response",
                requestId,
                ok: {
                  sessionId: "s",
                  sessionToken: "token",
                  serverSeq: 0,
                  sessionOpen,
                },
              }));
            }
          };
          const session = await client.mount(audience);
          active.onSend = undefined;
          const sent = active.sent.length;
          const commit = session.transact({
            localSeq: 1,
            reads: { confirmed: [], pending: [] },
            operations: [{
              op: "set",
              id: "of:credit-test",
              value: { text: "x".repeat(40_000) },
            }],
          });
          const rejected = expect(commit).rejects.toThrow("closed");
          await active.whenSent(sent + 1);
          await clock.settle();
          expect(active.sent).toHaveLength(sent + 1);
          await client.close();
          await rejected;
          expect(active.readyState).toBe(DrivableWebSocket.CLOSED);
        } finally {
          await client.close();
        }
      });
    });

    it("compresses streamed uploads when compression is on and expands a compressed body between credits", async () => {
      const space = (await Identity.fromPassphrase("streamed-compression"))
        .did();
      const value = Array.from({ length: 2000 }, (_, i) => `entry ${i}`)
        .join(" ");
      await withTransport(async (transport, socket) => {
        const received = Promise.withResolvers<string>();
        transport.setReceiver(received.resolve);
        try {
          const active = await selectCredits(
            transport,
            socket,
            262_144,
            true,
          );
          transport.setMessageCompressionEnabled(true);
          const payload = `fvj1:${
            JSON.stringify({
              type: "transact",
              requestId: "compressed",
              space,
              sessionId: "s",
              value,
            })
          }`;
          const upload = transport.send(payload);
          const receiver = new RouterAssembler();
          let result;
          for (let at = 2; result === undefined; at++) {
            await active.whenSent(at + 1);
            const record = requireRecord(active.sent[at]);
            grantCredit(active, record.length);
            result = receiver.receive(record);
          }
          await upload;
          // The envelope, marked binary, much smaller than the text, and
          // carrying the frame's space as its hint.
          expect(result.header.binary).toBe(true);
          if (typeof result.payload === "string") {
            throw new Error("Expected a compressed body");
          }
          expect(result.payload.length).toBeLessThan(payload.length / 4);
          const decoded = decodeRoutedFrame(result.payload, true, null);
          expect(decoded.payload).toBe(payload);
          expect(decoded.space).toBe(space);
          // A compressed body arriving beside credit is expanded, not taken
          // for credit.
          const push = `fvj1:${
            JSON.stringify({
              type: "session/effect",
              space,
              sessionId: "s",
              value,
            })
          }`;
          const envelope = encodeRoutedFrame(push, null);
          expect(envelope).toBeInstanceOf(Uint8Array);
          active.receive((envelope as Uint8Array<ArrayBuffer>).buffer);
          expect(await received.promise).toBe(push);
          expect(active.readyState).toBe(DrivableWebSocket.OPEN);
        } finally {
          await transport.close();
        }
      });
    });

    it("sends text and refuses a compressed body without routedCompressionV1, compression or not", async () => {
      const space = (await Identity.fromPassphrase("uncompressed-refusal"))
        .did();
      await withTransport(async (transport, socket) => {
        try {
          // Message compression negotiated, end-to-end compression not: an
          // SDK and a router of the same build against an older toolshed.
          const active = await selectCredits(transport, socket);
          transport.setMessageCompressionEnabled(true);
          const upload = `fvj1:${
            JSON.stringify({
              type: "transact",
              requestId: "plain",
              space,
              sessionId: "s",
              value: Array.from({ length: 2000 }, (_, i) => `entry ${i}`)
                .join(" "),
            })
          }`;
          const sent = transport.send(upload);
          const receiver = new RouterAssembler();
          let result;
          for (let at = 2; result === undefined; at++) {
            await active.whenSent(at + 1);
            const record = requireRecord(active.sent[at]);
            grantCredit(active, record.length);
            result = receiver.receive(record);
          }
          await sent;
          expect(result.header.binary).toBe(false);
          expect(result.payload).toBe(upload);
          const closed = Promise.withResolvers<Error | undefined>();
          transport.setCloseReceiver(closed.resolve);
          const push = `fvj1:${
            JSON.stringify({
              type: "session/effect",
              space,
              sessionId: "s",
              value: Array.from({ length: 2000 }, (_, i) => `entry ${i}`)
                .join(" "),
            })
          }`;
          const envelope = encodeRoutedFrame(push, null) as Uint8Array<
            ArrayBuffer
          >;
          active.receive(envelope.buffer);
          const error = await closed.promise;
          expect(error?.message).toBe(
            "Unable to decode compressed memory websocket message",
          );
          expect(active.readyState).toBe(DrivableWebSocket.CLOSED);
        } finally {
          await transport.close();
        }
      });
    });

    it("streams compression controls and consumes their responses", async () => {
      await withTransport(async (transport, socket) => {
        try {
          const active = await selectCredits(transport, socket);
          transport.setMessageCompressionEnabled(true);
          const changing = transport.requestMessageCompression(false);
          await active.whenSent(5);
          const receiver = new RouterAssembler();
          let result;
          for (const record of active.sent.slice(2)) {
            result = receiver.receive(requireRecord(record));
          }
          expect(result?.header.route.type).toBe("memory.compression");
          if (typeof result?.payload !== "string") {
            throw new Error("Expected complete compression control");
          }
          grantCredit(active, active.bufferedAmount);
          active.receive(result.payload);
          expect(await changing).toBe(false);
        } finally {
          await transport.close();
        }
      });
    });

    it("negotiates supported windows from the Memory hello and falls back for unsupported windows", async () => {
      const audience = (await Identity.fromPassphrase("credit-router")).did();
      for (
        const window of [
          262_144,
          32_773,
          undefined,
          0,
          32_772,
          262_145,
          1.5,
          "262144",
        ]
      ) {
        await withTransport(async (transport, socket) => {
          const connecting = MemoryClient.connect({
            instanceNames: namesInstancesByDefault(),
            transport,
          });
          const active = socket();
          active.openConnection();
          await active.whenSent(1);
          active.receive(encodeMemoryBoundary({
            type: "hello.ok",
            protocol: MEMORY_PROTOCOL,
            flags: {
              ...getMemoryProtocolFlags(),
              routedAuthV1: true,
              connectionAuth: true,
            },
            sessionOpen: {
              ...TEST_HELLO_SESSION_OPEN,
              audience,
              deployment: "test",
            },
            routerTransport: 1,
            ...(window === undefined ? {} : { routerUploadWindow: window }),
          }));
          const client = await connecting;
          try {
            await active.whenSent(2);
            expect(active.sent[1]).toBe(
              window === 262_144 || window === 32_773
                ? 'fvj1:{"type":"router.transport","version":1,"uploadCredits":true}'
                : 'fvj1:{"type":"router.transport","version":1}',
            );
          } finally {
            await client.close();
          }
        });
      }
    });
  });

  it("orders transport selection before streamed data and preserves large restore controls", async () => {
    const space = (await Identity.fromPassphrase("streaming-restore")).did();
    await withTransport(async (transport, socket) => {
      try {
        const opening = transport.send(
          'fvj1:{"type":"hello","protocol":"memory","flags":{}}',
        );
        socket().openConnection();
        await opening;
        transport.setRoutedMessagesEnabled(true, 1);
        const restore = `fvj1:${
          JSON.stringify({
            type: "session.watch.set",
            requestId: "restore",
            space,
            sessionId: "s",
            watches: Array.from(
              { length: 2048 },
              (_, i) => ({
                id: `watch-${i}`,
                select: { document: `document-${i}` },
              }),
            ),
          })
        }`;
        expect(new TextEncoder().encode(restore).length).toBeGreaterThan(
          64 * 1024,
        );
        await transport.send(restore);
        const payload = `fvj1:${
          JSON.stringify({
            type: "transact",
            requestId: "r",
            space,
            sessionId: "s",
            value: "x".repeat(100_000),
          })
        }`;
        await transport.send(payload);
        expect(socket().sent[1]).toBe(
          'fvj1:{"type":"router.transport","version":1}',
        );
        expect(socket().sent[2]).toBe(restore);
        const receiver = new RouterAssembler();
        let result;
        for (const record of socket().sent.slice(3)) {
          expect(record).toBeInstanceOf(Uint8Array);
          result = receiver.receive(record as Uint8Array);
        }
        expect(result?.payload).toBe(payload);
      } finally {
        await transport.close();
      }
    });
  });

  it("terminates a streamed upload when native socket buffering reaches its bound", async () => {
    const space = (await Identity.fromPassphrase("streaming-output-bound"))
      .did();
    await withTransport(async (transport, socket) => {
      try {
        const opening = transport.send('fvj1:{"type":"hello"}');
        socket().openConnection();
        await opening;
        transport.setRoutedMessagesEnabled(true, 1);
        await socket().whenSent(2);
        socket().bufferedAmount = 4 * 1024 * 1024;
        await expect(
          transport.send(
            `fvj1:${
              JSON.stringify({
                type: "transact",
                requestId: "r",
                space,
                sessionId: "s",
              })
            }`,
          ),
        ).rejects.toThrow("Router socket output limit");
        expect(socket().readyState).toBe(DrivableWebSocket.CLOSED);
      } finally {
        await transport.close();
      }
    });
  });

  /**
   * Aborts `controller` at the moment the memory client stops listening for
   * aborts on the signal, which it does once its handshake is done and before
   * the promise `create` is awaiting resolves. Nothing else on the signal is
   * disturbed, and aborting twice is harmless, so the later removals do no
   * more than the first.
   *
   * Returns whether the abort has happened yet. Where in the client's own
   * cleanup the first removal falls is the client's business rather than this
   * file's, so a case reads that back and states which side of the handshake
   * the abort landed on. A client that grew an earlier removal would then fail
   * the case rather than quietly move it to a window it was not written for.
   */
  const abortWhenClientStopsListening = (
    controller: AbortController,
    reason: Error,
  ): () => boolean => {
    const signal = controller.signal;
    const remove = signal.removeEventListener.bind(signal);
    signal.removeEventListener = ((
      ...args: Parameters<AbortSignal["removeEventListener"]>
    ) => {
      remove(...args);
      controller.abort(reason);
    }) as AbortSignal["removeEventListener"];
    return () => signal.aborted;
  };

  /**
   * Aborts `controller` at the moment a mount resolves, before whoever awaited
   * it is resumed. Returns the undo, which every caller runs: the patch is on
   * the shared client prototype.
   */
  const abortWhenMountResolves = (
    controller: AbortController,
    reason: Error,
  ): () => void => {
    const prototype = MemoryClient.Client.prototype;
    const mount = prototype.mount;
    prototype.mount = function (
      this: MemoryClient.Client,
      ...args: Parameters<MemoryClient.Client["mount"]>
    ) {
      return mount.apply(this, args).then((session) => {
        controller.abort(reason);
        return session;
      });
    };
    return () => {
      prototype.mount = mount;
    };
  };

  /** Answers `hello` as a server using signed session-open authentication. */
  const answerHello = (socket: DrivableWebSocket): void => {
    socket.receive(encodeMemoryBoundary({
      type: "hello.ok",
      protocol: MEMORY_PROTOCOL,
      flags: { ...getMemoryProtocolFlags(), connectionAuth: false },
      sessionOpen: TEST_HELLO_SESSION_OPEN,
    }));
  };

  /** Answers the `session.open` the client sent as its second frame. */
  const answerSessionOpen = (
    socket: DrivableWebSocket,
    sessionId: string,
    requestIndex = 1,
  ): void => {
    const open = decodeMemoryBoundary(
      requireTextFrame(socket.sent[requestIndex]),
    ) as {
      requestId: string;
    };
    socket.receive(encodeMemoryBoundary({
      type: "response",
      requestId: open.requestId,
      ok: {
        sessionId,
        sessionToken: `token:${sessionId}`,
        serverSeq: 0,
        sessionOpen: TEST_HELLO_SESSION_OPEN,
      },
    }));
  };

  /**
   * A transport that never negotiates message compression, so every frame it
   * sends is text an in-process memory server can read.
   */
  class TextOnlyTransport extends WebSocketTransport {
    /** @inheritDoc */
    override get supportsMessageCompression(): boolean {
      return false;
    }
  }

  /** Returns the message type of the text frame `frame`. */
  const frameType = (frame: EncodedMemoryMessage): string | undefined =>
    (decodeMemoryBoundary(requireTextFrame(frame)) as { type?: string }).type;

  /**
   * Returns a socket factory whose sockets reach `server`. Each socket opens as
   * soon as the transport has attached its listeners, so the client's
   * reconnects need nothing from the test. A frame reaches the server once
   * `write` has settled successfully for it, and only while its socket is still
   * open, as a frame still being written when the connection drops is lost with
   * it.
   */
  const serverWiredSockets = (
    server: MemoryServer,
    write: (frame: EncodedMemoryMessage) => Promise<void> | undefined,
  ): MemorySocketFactory =>
  (address) => {
    const socket = new DrivableWebSocket(address);
    const peer = server.connect((message) => {
      if (socket.readyState === DrivableWebSocket.OPEN) {
        socket.receive(encodeMemoryBoundary(message));
      }
    });
    socket.addEventListener("close", () => peer.close());
    queueMicrotask(() => socket.openConnection());
    return {
      socket: socket as unknown as MemorySocket,
      send: async (frame) => {
        socket.send(frame);
        await write(frame);
        if (socket.readyState === DrivableWebSocket.OPEN) {
          void peer.receive(requireTextFrame(frame));
        }
      },
    };
  };

  /** Returns a commit setting the document `id` to `localSeq`. */
  const commitAt = (localSeq: number, id: string) => ({
    localSeq,
    reads: { confirmed: [], pending: [] },
    operations: [{ op: "set" as const, id, value: { value: localSeq } }],
  });

  it("resets an open connection and ignores its queued frames and late close events", async () => {
    await withTransport(async (transport, socket) => {
      const received: string[] = [];
      const delivered = Promise.withResolvers<void>();
      let disconnects = 0;
      transport.setReceiver((payload) => {
        received.push(payload);
        delivered.resolve();
      });
      transport.setCloseReceiver(() => disconnects++);
      const initialSend = transport.send("initial");
      const initial = socket();
      initial.openConnection();
      await initialSend;

      initial.receive("stale");
      transport.reset();
      expect(initial.readyState).toBe(DrivableWebSocket.CLOSED);
      const nextSend = transport.send("next");
      const next = socket();
      expect(next).not.toBe(initial);
      next.openConnection();
      await nextSend;
      initial.dispatchEvent(new Event("close"));
      next.receive("fresh");
      await delivered.promise;
      expect(received).toEqual(["fresh"]);
      expect(disconnects).toBe(0);
      expect(next.sent).toEqual(["next"]);
      await transport.close();
      await expect(transport.send("closed")).rejects.toThrow(
        "Memory transport closed",
      );
    });
  });

  it("rejects an opening connection on reset and permits a new one", async () => {
    await withTransport(async (transport, socket) => {
      const pending = transport.send("initial");
      const rejected = expect(pending).rejects.toThrow(
        "memory websocket transport closed before opening",
      );
      transport.reset();
      await rejected;

      const next = transport.send("next");
      socket().openConnection();
      await next;
      expect(socket().sent).toEqual(["next"]);
      await transport.close();
    });
  });

  it("refuses to open a session declaring a read ceiling on a server that does not advertise `sessionReadCeiling`", async () => {
    // Such a server would accept the descriptor and serve every query
    // unbounded, so the refusal lands before the session opens.
    const identity = await Identity.fromPassphrase(
      "read-ceiling-gate-remote-session",
    );
    await withTransport(async (_transport, socket) => {
      const factory = new RemoteSessionFactory(
        () => new URL("wss://memory.test/api/storage/memory"),
        identity,
        createNativeMemorySocket,
      );
      const opening = factory.create(identity.did(), identity, {
        readCeiling: { maxConfidentiality: [identity.did()] },
      });
      const activeSocket = socket();
      activeSocket.openConnection();
      await activeSocket.whenSent(1);
      const { sessionReadCeiling: _, ...older } = getMemoryProtocolFlags();
      activeSocket.receive(encodeMemoryBoundary({
        type: "hello.ok",
        protocol: MEMORY_PROTOCOL,
        flags: older,
        sessionOpen: TEST_HELLO_SESSION_OPEN,
      }));
      await expect(opening).rejects.toThrow(/sessionReadCeiling/);
      expect(activeSocket.readyState).toBe(DrivableWebSocket.CLOSED);
      // Only the hello went out: no session.open was signed for a server
      // that could not honor it.
      expect(activeSocket.sent).toHaveLength(1);
    });
  });

  it("rejects the in-flight send and closes cleanly when the socket closes before opening", async () => {
    await withTransport(async (transport, socket) => {
      let closeCalled = false;
      let closeError: Error | undefined;
      transport.setCloseReceiver((error) => {
        closeCalled = true;
        closeError = error;
      });

      const send = transport.send("frame").then(
        () => undefined,
        (error: unknown) => error,
      );
      socket().readyState = DrivableWebSocket.CLOSED;
      socket().dispatchEvent(new Event("close"));

      const failure = await send;
      expect(failure).toBeInstanceOf(Error);
      expect((failure as Error).name).toBe("ConnectionError");
      expect((failure as Error).message).toBe(
        "memory websocket transport closed before opening",
      );
      // A close before opening is not an error, so the receiver gets none.
      expect(closeCalled).toBe(true);
      expect(closeError).toBeUndefined();
    });
  });

  it("rejects a compression control when the socket closes before opening", async () => {
    await withTransport(async (transport, socket) => {
      transport.setMessageCompressionEnabled(true);
      const control = transport.requestMessageCompression(false);
      socket().readyState = DrivableWebSocket.CLOSED;
      socket().dispatchEvent(new Event("close"));

      await expect(control).rejects.toThrow(
        "memory websocket transport closed before opening",
      );
    });
  });

  it("declines compression controls before negotiation", async () => {
    await withTransport(async (transport) => {
      expect(await transport.requestMessageCompression(false)).toBe(false);
      expect(DrivableWebSocket.instances).toHaveLength(0);
    });
  });

  it("counts the frames it hands to the socket and the frames the socket delivers, by their UTF-8 size", async () => {
    await withTransport(async (transport, socket) => {
      transport.setReceiver(() => {});
      const send = transport.send("abcé");
      socket().openConnection();
      await send;
      socket().receive("xyz");
      socket().receive("😀");

      expect(transport.getSizes()).toEqual({
        messagesSent: 1,
        bytesSent: 5,
        messagesReceived: 2,
        bytesReceived: 7,
      });
    });
  });

  it("counts no message lost before its socket opens", async () => {
    await withTransport(async (transport, socket) => {
      const send = transport.send("abc");
      socket().readyState = DrivableWebSocket.CLOSED;
      socket().dispatchEvent(new Event("close"));

      await expect(send).rejects.toThrow();
      expect(transport.getSizes()).toMatchObject({
        messagesSent: 0,
        bytesSent: 0,
      });
    });
  });

  it("counts a streamed message once in `messagesSent` and every record in `bytesSent`", async () => {
    const space = (await Identity.fromPassphrase("streaming-sizes")).did();
    await withTransport(async (transport, socket) => {
      try {
        const opening = transport.send('fvj1:{"type":"hello"}');
        socket().openConnection();
        await opening;
        transport.setRoutedMessagesEnabled(true, 1);
        await socket().whenSent(2);
        const payload = `fvj1:${
          JSON.stringify({
            type: "transact",
            requestId: "r",
            space,
            sessionId: "s",
            value: "x".repeat(100_000),
          })
        }`;
        await transport.send(payload);
        const records = socket().sent.slice(2);
        expect(records.length).toBeGreaterThan(3);
        const bytesSent = socket().sent.reduce(
          (sum, frame) =>
            sum +
            (typeof frame === "string"
              ? new TextEncoder().encode(frame).length
              : frame.length),
          0,
        );
        // The hello, the transport selection, and one streamed message.
        expect(transport.getSizes()).toEqual({
          messagesSent: 3,
          bytesSent,
          messagesReceived: 0,
          bytesReceived: 0,
        });
      } finally {
        await transport.close();
      }
    });
  });

  it("reports the bytes the open socket holds queued, and none without a socket", async () => {
    await withTransport(async (transport, socket) => {
      expect(transport.bufferedAmount).toBe(0);
      const send = transport.send("abcd");
      socket().openConnection();
      await send;
      Object.defineProperty(socket(), "bufferedAmount", { value: 42 });

      expect(transport.bufferedAmount).toBe(42);
    });
  });

  it("keeps a closed connection's traffic in the factory's totals", async () => {
    const identity = await Identity.fromPassphrase(
      "connection-sizes-remote-session",
    );
    await withTransport(async (_transport, socket) => {
      const factory = new RemoteSessionFactory(
        () => new URL("wss://memory.test/api/storage/memory"),
        identity,
        createNativeMemorySocket,
      );
      const flags = factory.serverFlags(identity.did());
      const activeSocket = socket();
      expect(factory.getSizes()).toMatchObject({
        transports: 1,
        socketsOpen: 0,
        socketsConnecting: 1,
      });
      activeSocket.openConnection();
      await activeSocket.whenSent(1);
      expect(factory.getSizes()).toMatchObject({
        transports: 1,
        transportsClosed: 0,
        socketsOpen: 1,
        socketsConnecting: 0,
        messagesSent: 1,
        bytesSent: requireTextFrame(activeSocket.sent[0]).length,
      });
      const helloOk = encodeMemoryBoundary({
        type: "hello.ok",
        protocol: MEMORY_PROTOCOL,
        flags: getMemoryProtocolFlags(),
        sessionOpen: TEST_HELLO_SESSION_OPEN,
      });
      activeSocket.receive(helloOk);
      await flags;

      expect(factory.getSizes()).toEqual({
        transports: 0,
        transportsClosed: 1,
        socketsOpen: 0,
        socketsConnecting: 0,
        messagesSent: 1,
        bytesSent: requireTextFrame(activeSocket.sent[0]).length,
        messagesReceived: 1,
        bytesReceived: helloOk.length,
        bufferedAmount: 0,
      });
    });
  });

  it("dials once for two sends issued while the socket is opening", async () => {
    await withTransport(async (transport, socket) => {
      const first = transport.send("first");
      const second = transport.send("second");
      const activeSocket = socket();
      activeSocket.openConnection();

      await Promise.all([first, second]);
      expect(activeSocket.sent).toEqual(["first", "second"]);
      expect(DrivableWebSocket.instances).toHaveLength(1);
    });
  });

  it("sends and accepts a routed frame of ROUTED_FRAME_SLOTS values and refuses one more", async () => {
    // The constant matches the toolshed's default `limits.frameSlots`; a
    // deployment that lowers either must lower both.
    expect(ROUTED_FRAME_SLOTS).toBe(DEFAULT_ROUTED_HOST_LIMITS.frameSlots);
    await withTransport(async (transport, socket) => {
      const received: string[] = [];
      const delivered = Promise.withResolvers<void>();
      const closed = Promise.withResolvers<Error | undefined>();
      transport.setReceiver((payload) => {
        received.push(payload);
        delivered.resolve();
      });
      transport.setCloseReceiver((error) => closed.resolve(error));
      const exact = routedFrameOf(ROUTED_FRAME_SLOTS);
      const over = routedFrameOf(ROUTED_FRAME_SLOTS + 1);
      try {
        // Opening resets the codec, so the routed hello selects it afterwards.
        const hello = transport.send("hello");
        const activeSocket = socket();
        activeSocket.openConnection();
        await hello;
        transport.setRoutedMessagesEnabled(true);
        transport.setMessageCompressionEnabled(true);
        await transport.send(exact);
        expect(activeSocket.sent).toHaveLength(2);
        const sent = activeSocket.sent[1];
        expect(sent).toBeInstanceOf(Uint8Array);
        expect(
          decodeRoutedFrame(sent as Uint8Array, true, ROUTED_FRAME_SLOTS)
            .payload,
        ).toBe(exact);
        // One value more is refused before it is sent.
        await expect(transport.send(over)).rejects.toThrow();
        expect(activeSocket.sent).toHaveLength(2);

        activeSocket.receive(exact);
        await delivered.promise;
        expect(received).toEqual([exact]);
        // One value more received closes the socket and reports the failure.
        activeSocket.receive(over);
        expect(await closed.promise).toBeInstanceOf(Error);
        expect(activeSocket.readyState).toBe(DrivableWebSocket.CLOSED);
        expect(received).toHaveLength(1);
      } finally {
        await transport.close();
      }
    });
  });

  describe("routed messages past 8 MiB on the wire or 16 MiB expanded", () => {
    /** A response whose `ok` is `length` random characters of `alphabet`. */
    const responseOf = (length: number, alphabet: string): string => {
      const bytes = new Uint8Array(length);
      for (let at = 0; at < length; at += 65_536) {
        crypto.getRandomValues(bytes.subarray(at, at + 65_536));
      }
      const codes = new TextEncoder().encode(alphabet);
      for (let at = 0; at < length; at++) {
        bytes[at] = codes[bytes[at] % codes.length];
      }
      return encodeMemoryBoundary({
        type: "response",
        requestId: "large",
        ok: new TextDecoder().decode(bytes),
      });
    };
    const MiB = 1024 * 1024;
    // Past the wire bound as text; and text that gzips to about a quarter,
    // past the expanded bound though well within the wire bound.
    const wide = responseOf(9 * MiB, "abcdefghijklmnopqrstuvwxyz");
    const deep = responseOf(20 * MiB, "aaaaaaab");
    const deepBytes = new TextEncoder().encode(deep);
    const compressed = compressRoutedPayload(
      deep,
      deepBytes,
      undefined,
      deepBytes.length,
    );

    it("builds frames past only one bound each", () => {
      expect(new TextEncoder().encode(wide).length).toBeGreaterThan(
        ROUTED_RAW_LIMIT,
      );
      expect(compressed).toBeInstanceOf(Uint8Array);
      expect(compressed.length).toBeLessThan(ROUTED_RAW_LIMIT);
      expect(deepBytes.length).toBeGreaterThan(ROUTED_EXPANDED_LIMIT);
    });

    for (const framing of ["legacy", "streamed"] as const) {
      for (const largeMessages of [true, false]) {
        for (
          const [name, frame, payload] of [
            ["text past 8 MiB", wide, wide],
            ["an envelope past 16 MiB expanded", compressed, deep],
          ] as const
        ) {
          it(
            `${
              largeMessages ? "takes" : "closes with 4007 on"
            } ${name} on ${framing} framing ${
              largeMessages ? "once" : "unless"
            } \`routedLargeMessagesV1\` was negotiated`,
            async () => {
              await withTransport(async (transport, socket) => {
                const received: string[] = [];
                const delivered = Promise.withResolvers<void>();
                const closed = Promise.withResolvers<Error | undefined>();
                transport.setReceiver((message) => {
                  received.push(message);
                  delivered.resolve();
                });
                transport.setCloseReceiver(closed.resolve);
                try {
                  const hello = transport.send("hello");
                  const active = socket();
                  active.openConnection();
                  await hello;
                  transport.setRoutedMessagesEnabled(
                    true,
                    framing === "streamed" ? 1 : undefined,
                    undefined,
                    undefined,
                    true,
                    undefined,
                    largeMessages,
                  );
                  transport.setMessageCompressionEnabled(true);
                  active.receive(
                    typeof frame === "string" ? frame : frame.buffer,
                  );
                  // The frame is either handed on or closes the socket.
                  const outcome = await Promise.race([
                    delivered.promise.then(() => "delivered"),
                    closed.promise.then(() => "closed"),
                  ]);
                  if (largeMessages) {
                    expect(outcome).toBe("delivered");
                    expect(received).toEqual([payload]);
                    expect(active.readyState).toBe(DrivableWebSocket.OPEN);
                  } else {
                    expect(outcome).toBe("closed");
                    expect((await closed.promise)?.message).toBe(
                      "Unable to decode compressed memory websocket message",
                    );
                    expect(active.closeCode).toBe(4007);
                    expect(received).toEqual([]);
                  }
                } finally {
                  await transport.close();
                }
              });
            },
          );
        }
      }
    }
  });

  for (const mode of ["raw", "compressed", "streamed", "credited"]) {
    for (const limit of [null, 1_000]) {
      it(`uses the negotiated ${String(limit)} slot limit for ${mode} sends and receives`, async () => {
        await withTransport(async (transport, socket) => {
          try {
            const opening = transport.send("hello");
            const active = socket();
            active.openConnection();
            await opening;
            const streaming = mode === "streamed" || mode === "credited";
            transport.setRoutedMessagesEnabled(
              true,
              streaming ? 1 : undefined,
              mode === "credited" ? 262_144 : undefined,
              limit,
            );
            transport.setMessageCompressionEnabled(mode === "compressed");
            if (streaming) await active.whenSent(2);
            if (mode === "credited") {
              active.onSend = (record) =>
                active.receive(creditFrame(requireRecord(record).length));
            }
            const sentBefore = active.sent.length;
            const payload = routedFrameOf(
              limit === null ? ROUTED_FRAME_SLOTS + 1 : limit,
            );
            await transport.send(payload);
            let receivedFrame: MemoryMessageFrame = payload;
            if (streaming) {
              const assembler = new RouterAssembler();
              let result;
              for (const record of active.sent.slice(sentBefore)) {
                result = assembler.receive(requireRecord(record));
              }
              expect(result?.payload).toBe(payload);
            } else {
              const sent = active.sent[sentBefore];
              receivedFrame = sent;
              if (mode === "compressed") {
                expect(receivedFrame).toBeInstanceOf(Uint8Array);
              }
              expect(
                decodeRoutedFrame(
                  sent,
                  mode === "compressed",
                  limit,
                ).payload,
              ).toBe(payload);
            }
            const delivered = Promise.withResolvers<string>();
            transport.setReceiver(delivered.resolve);
            active.receive(receivedFrame);
            expect(await delivered.promise).toBe(payload);

            if (limit !== null) {
              const over = routedFrameOf(limit + 1);
              const sentCount = active.sent.length;
              await expect(transport.send(over)).rejects.toThrow(
                "Routed memory request denied",
              );
              expect(active.sent).toHaveLength(sentCount);
              const closed = Promise.withResolvers<Error | undefined>();
              transport.setCloseReceiver(closed.resolve);
              active.receive(
                mode === "compressed" ? encodeRoutedFrame(over, null) : over,
              );
              expect(await closed.promise).toMatchObject({
                cause: { message: "Routed memory request denied" },
              });
              expect(active.readyState).toBe(WebSocket.CLOSED);
            }
          } finally {
            await transport.close();
          }
        });
      });
    }
  }

  for (const transition of ["disabled", "omitted", "reset", "peer-close"]) {
    it(`restores the default slot bound after the ${transition} transition from null`, async () => {
      await withTransport(async (transport, socket) => {
        try {
          const opening = transport.send("hello");
          socket().openConnection();
          await opening;
          transport.setRoutedMessagesEnabled(true, undefined, undefined, null);
          const over = routedFrameOf(ROUTED_FRAME_SLOTS + 1);
          await transport.send(over);
          if (transition === "disabled") {
            transport.setRoutedMessagesEnabled(false);
          } else if (transition === "reset" || transition === "peer-close") {
            const previous = socket();
            if (transition === "reset") transport.reset();
            else previous.close();
            const reopening = transport.send("hello");
            expect(socket()).not.toBe(previous);
            socket().openConnection();
            await reopening;
          }
          transport.setRoutedMessagesEnabled(true);
          await transport.send(routedFrameOf(ROUTED_FRAME_SLOTS));
          const sentCount = socket().sent.length;
          await expect(transport.send(over)).rejects.toThrow(
            "Routed memory request denied",
          );
          expect(socket().sent).toHaveLength(sentCount);
        } finally {
          await transport.close();
        }
      });
    });
  }

  it("throws on invalid directly supplied slot limits without changing the selection", async () => {
    await withTransport(async (transport, socket) => {
      try {
        const opening = transport.send("hello");
        socket().openConnection();
        await opening;
        transport.setRoutedMessagesEnabled(true, undefined, undefined, null);
        for (
          const invalid of [
            false,
            true,
            0,
            -1,
            1.5,
            NaN,
            Infinity,
            2 ** 53,
            "150000",
            {},
            [],
          ]
        ) {
          expect(() =>
            Reflect.apply(transport.setRoutedMessagesEnabled, transport, [
              true,
              undefined,
              undefined,
              invalid,
            ])
          ).toThrow(TypeError);
        }
        await transport.send(routedFrameOf(ROUTED_FRAME_SLOTS + 1));
      } finally {
        await transport.close();
      }
    });
  });

  it("sends a routed frame naming more watches than a session may hold", async () => {
    // The router and the toolshed answer a watch mutation past a session's
    // bound, so the transport does not refuse it for them: a frame's
    // watches have no count bound of their own, only the slot cap.
    const frame = `fvj1:${
      JSON.stringify({
        type: "session.watch.add",
        requestId: "r1",
        sessionId: "s1",
        watches: Array.from(
          { length: DEFAULT_ROUTED_HOST_LIMITS.watchesPerSession + 1 },
          (_, i) => ({ id: `w${i}` }),
        ),
      })
    }`;
    await withTransport(async (transport, socket) => {
      try {
        const hello = transport.send("hello");
        const activeSocket = socket();
        activeSocket.openConnection();
        await hello;
        transport.setRoutedMessagesEnabled(true);
        // As text, and as a compressed envelope.
        await transport.send(frame);
        transport.setMessageCompressionEnabled(true);
        await transport.send(frame);
        expect(activeSocket.sent).toHaveLength(3);
        expect(activeSocket.sent[1]).toBe(frame);
        expect(
          decodeRoutedFrame(
            activeSocket.sent[2] as Uint8Array,
            true,
            ROUTED_FRAME_SLOTS,
          ).payload,
        ).toBe(frame);
      } finally {
        await transport.close();
      }
    });
  });

  it("applies ROUTED_FRAME_SLOTS to a raw routed frame when compression is off", async () => {
    await withTransport(async (transport, socket) => {
      const exact = routedFrameOf(ROUTED_FRAME_SLOTS);
      try {
        const hello = transport.send("hello");
        const activeSocket = socket();
        activeSocket.openConnection();
        await hello;
        transport.setRoutedMessagesEnabled(true);
        transport.setMessageCompressionEnabled(false);
        await transport.send(exact);
        expect(activeSocket.sent).toEqual(["hello", exact]);
        await expect(transport.send(routedFrameOf(ROUTED_FRAME_SLOTS + 1)))
          .rejects.toThrow();
        expect(activeSocket.sent).toHaveLength(2);
      } finally {
        await transport.close();
      }
    });
  });

  it("opens a fresh socket after socket construction fails", async () => {
    const failure = new Error("Unable to construct memory socket");
    let attempts = 0;
    await withTransport(
      async (transport, socket) => {
        try {
          await expect(transport.send("first")).rejects.toBe(failure);
          expect(attempts).toBe(1);
          expect(DrivableWebSocket.instances).toHaveLength(0);

          const second = transport.send("second");
          expect(attempts).toBe(2);
          expect(DrivableWebSocket.instances).toHaveLength(1);
          socket().openConnection();
          await second;
          expect(socket().sent).toEqual(["second"]);
        } finally {
          await transport.close();
        }
      },
      undefined,
      (address) => {
        if (++attempts === 1) throw failure;
        return createNativeMemorySocket(address);
      },
    );
  });

  it("waits for local write completion before resolving or sending the next frame", async () => {
    const write = Promise.withResolvers<void>();
    await withTransport(async (transport, socket) => {
      let completed = false;
      const first = transport.send("first").then(() => completed = true);
      const second = transport.send("second");
      const activeSocket = socket();
      activeSocket.openConnection();
      await activeSocket.whenSent(1);
      await clock.settle();
      expect(completed).toBe(false);
      expect(activeSocket.sent).toEqual(["first"]);

      write.resolve();
      await Promise.all([first, second]);
      expect(completed).toBe(true);
      expect(activeSocket.sent).toEqual(["first", "second"]);
      await transport.close();
    }, () => write.promise);
  });

  it("reports a failed write as a lost connection and sends later frames on a new socket", async () => {
    const write = Promise.withResolvers<void>();
    await withTransport(async (transport, socket) => {
      let closeError: Error | undefined;
      transport.setCloseReceiver((error) => {
        closeError = error;
      });
      const writeFailure = new Error("TLS write failed");
      const first = transport.send("first").then(
        () => undefined,
        (error: unknown) => error,
      );
      const second = transport.send("second").then(
        () => undefined,
        (error: unknown) => error,
      );
      const failed = socket();
      failed.openConnection();
      await failed.whenSent(1);
      write.reject(writeFailure);

      const failure = await first;
      expect(failure).toBeInstanceOf(Error);
      expect((failure as Error).name).toBe("ConnectionError");
      expect((failure as Error).message).toBe("TLS write failed");
      expect((failure as Error).cause).toBe(writeFailure);
      // The transport reports the loss itself; the socket has reported nothing.
      expect(closeError).toBe(failure);
      // A frame queued behind the failed write is lost with the connection.
      expect(((await second) as Error).name).toBe("ConnectionError");
      expect(failed.sent).toEqual(["first"]);

      // The send queue is not poisoned: the next send opens a new socket.
      const third = transport.send("third");
      const replacement = socket();
      expect(replacement).not.toBe(failed);
      replacement.openConnection();
      await third;
      expect(replacement.sent).toEqual(["third"]);
      await transport.close();
    }, (frame) => frame === "first" ? write.promise : Promise.resolve());
  });

  it("rejects a send with a `ConnectionError` carrying the failure when its write fails with a value other than an `Error`", async () => {
    const write = Promise.withResolvers<void>();
    await withTransport(async (transport, socket) => {
      const send = transport.send("frame").then(
        () => undefined,
        (error: unknown) => error,
      );
      const activeSocket = socket();
      activeSocket.openConnection();
      await activeSocket.whenSent(1);
      write.reject("socket gone");
      const failure = await send;
      expect(failure).toBeInstanceOf(Error);
      expect((failure as Error).name).toBe("ConnectionError");
      expect((failure as Error).message).toBe("Memory websocket write failed");
      expect((failure as Error).cause).toBe("socket gone");
      // The write began, so the frame may have reached the server.
      expect(MemoryClient.isUnsentConnectionError(failure)).toBe(false);
      await transport.close();
    }, () => write.promise);
  });

  it("rejects queued sends after close without reopening the socket", async () => {
    const write = Promise.withResolvers<void>();
    await withTransport(async (transport, socket) => {
      const first = transport.send("first");
      const second = transport.send("second");
      const failure = expect(second).rejects.toThrow("changed before send");
      const activeSocket = socket();
      activeSocket.openConnection();
      await activeSocket.whenSent(1);
      await transport.close();
      write.resolve();
      await first;
      await failure;
      await expect(transport.send("after close")).rejects.toThrow(
        "Memory transport closed",
      );
      expect(activeSocket.sent).toEqual(["first"]);
      expect(DrivableWebSocket.instances).toHaveLength(1);
    }, () => write.promise);
  });

  it("rejects a send queued behind a pending write with a `ConnectionError` when the socket closes", async () => {
    const write = Promise.withResolvers<void>();
    await withTransport(async (transport, socket) => {
      const first = transport.send("first");
      const second = transport.send("second").then(
        () => undefined,
        (error: unknown) => error,
      );
      const activeSocket = socket();
      activeSocket.openConnection();
      await activeSocket.whenSent(1);
      activeSocket.close();
      write.resolve();
      await first;
      const failure = await second;
      expect(failure).toBeInstanceOf(Error);
      expect((failure as Error).name).toBe("ConnectionError");
      expect((failure as Error).message).toBe(
        "Memory websocket changed before send",
      );
      // None of it was written, and the error says so.
      expect(MemoryClient.isUnsentConnectionError(failure)).toBe(true);
      expect(activeSocket.sent).toEqual(["first"]);
    }, () => write.promise);
  });

  it("queues compression controls behind outstanding writes", async () => {
    const write = Promise.withResolvers<void>();
    await withTransport(async (transport, socket) => {
      const first = transport.send("first");
      const activeSocket = socket();
      activeSocket.openConnection();
      await activeSocket.whenSent(1);
      transport.setMessageCompressionEnabled(true);
      const control = transport.requestMessageCompression(false);
      await clock.settle();
      expect(activeSocket.sent).toEqual(["first"]);
      write.resolve();
      await first;
      await activeSocket.whenSent(2);
      activeSocket.receive(requireTextFrame(activeSocket.sent[1]));
      expect(await control).toBe(false);
      await transport.close();
    }, () => write.promise);
  });

  it("preserves errors from a non-DOM socket event", async () => {
    await withTransport(async (transport, socket) => {
      const first = transport.send("first");
      const activeSocket = socket();
      activeSocket.openConnection();
      await first;
      const closed = Promise.withResolvers<Error | undefined>();
      transport.setCloseReceiver(closed.resolve);
      const error = new Error("Node TLS failure");
      activeSocket.dispatchEvent(Object.assign(new Event("error"), { error }));
      expect(await closed.promise).toBe(error);
      activeSocket.close();
      await transport.close();
    });
  });

  it("compresses and expands negotiated messages without reordering them", async () => {
    await withTransport(async (transport, socket) => {
      const opening = transport.send("hello");
      const activeSocket = socket();
      activeSocket.openConnection();
      await opening;
      transport.setMessageCompressionEnabled(true);

      const payloads = [
        "first compressed message ".repeat(1_000),
        "small second",
        "third compressed message ".repeat(1_000),
        "small fourth",
      ];
      await Promise.all(payloads.map((payload) => transport.send(payload)));

      expect(activeSocket.sent[1]).toBeInstanceOf(Uint8Array);
      expect(typeof activeSocket.sent[2]).toBe("string");
      expect(activeSocket.sent[3]).toBeInstanceOf(Uint8Array);
      expect(typeof activeSocket.sent[4]).toBe("string");
      expect(
        await Promise.all(
          activeSocket.sent.slice(1).map(decodeCompressedMemoryMessage),
        ),
      ).toEqual(payloads);

      const received = Promise.withResolvers<string>();
      transport.setReceiver(received.resolve);
      activeSocket.receive(await encodeCompressedMemoryMessage(payloads[0]));
      expect(await received.promise).toBe(payloads[0]);
    });
  });

  it("uses the compression mode active when each send is submitted", async () => {
    await withTransport(async (transport, socket) => {
      const hello = transport.send("hello");
      transport.setMessageCompressionEnabled(true);
      const large = "submitted before compression was disabled ".repeat(1_000);
      const submittedWhileEnabled = transport.send(large);
      const disabling = transport.requestMessageCompression(false);

      const activeSocket = socket();
      activeSocket.openConnection();
      await activeSocket.whenSent(3);

      expect(activeSocket.sent[0]).toBe("hello");
      expect(activeSocket.sent[1]).toBeInstanceOf(Uint8Array);
      const control = parseMemoryCompressionControlMessage(
        requireTextFrame(activeSocket.sent[2]),
      );
      if (!control) throw new Error("Expected disable control");
      activeSocket.receive(encodeMemoryCompressionControlMessage({
        requestId: control.requestId,
        enabled: false,
      }));

      await Promise.all([hello, submittedWhileEnabled, disabling]);
      expect(await decodeCompressedMemoryMessage(activeSocket.sent[1])).toBe(
        large,
      );
    });
  });

  it("changes compression on a live socket", async () => {
    await withTransport(async (transport, socket) => {
      const opening = transport.send("hello");
      const activeSocket = socket();
      activeSocket.openConnection();
      await opening;
      transport.setMessageCompressionEnabled(true);

      const disabling = transport.requestMessageCompression(false);
      await activeSocket.whenSent(2);
      const disableControl = parseMemoryCompressionControlMessage(
        requireTextFrame(activeSocket.sent[1]),
      );
      expect(disableControl?.enabled).toBe(false);
      if (!disableControl) throw new Error("Expected disable control");
      activeSocket.receive(encodeMemoryCompressionControlMessage({
        requestId: disableControl.requestId,
        enabled: false,
      }));
      expect(await disabling).toBe(false);

      const large = "visible memory websocket message ".repeat(1_000);
      await transport.send(large);
      expect(activeSocket.sent[2]).toBe(large);

      const received = Promise.withResolvers<string>();
      transport.setReceiver(received.resolve);
      activeSocket.receive(await encodeCompressedMemoryMessage(large));
      expect(await received.promise).toBe(large);

      const enabling = transport.requestMessageCompression(true);
      await activeSocket.whenSent(4);
      const enableControl = parseMemoryCompressionControlMessage(
        requireTextFrame(activeSocket.sent[3]),
      );
      expect(enableControl?.enabled).toBe(true);
      if (!enableControl) throw new Error("Expected enable control");
      activeSocket.receive(encodeMemoryCompressionControlMessage({
        requestId: enableControl.requestId,
        enabled: true,
      }));
      expect(await enabling).toBe(true);
      await transport.send(large);
      expect(activeSocket.sent[4]).toBeInstanceOf(Uint8Array);
    });
  });

  it("rejects unsupported websocket message values", async () => {
    await withTransport(async (transport, socket) => {
      const opening = transport.send("hello");
      const activeSocket = socket();
      activeSocket.openConnection();
      await opening;
      const closed = Promise.withResolvers<Error | undefined>();
      transport.setCloseReceiver(closed.resolve);

      activeSocket.receive({ invalid: true } as unknown as MemoryMessageFrame);

      await expect(closed.promise).resolves.toMatchObject({
        message: "Unable to decode compressed memory websocket message",
        cause: { message: "Unsupported memory websocket frame type" },
      });
    });
  });

  it("rejects binary websocket messages before negotiation", async () => {
    await withTransport(async (transport, socket) => {
      const opening = transport.send("hello");
      const activeSocket = socket();
      activeSocket.openConnection();
      await opening;
      const closed = Promise.withResolvers<Error | undefined>();
      transport.setCloseReceiver(closed.resolve);

      activeSocket.receive(new Uint8Array([1, 2, 3]));

      await expect(closed.promise).resolves.toMatchObject({
        message: "Unable to decode compressed memory websocket message",
        cause: {
          message:
            "Memory websocket expects text before compression negotiation",
        },
      });
    });
  });

  it("rejects invalid negotiated compression envelopes", async () => {
    await withTransport(async (transport, socket) => {
      const opening = transport.send("hello");
      const activeSocket = socket();
      activeSocket.openConnection();
      await opening;
      transport.setMessageCompressionEnabled(true);
      const closed = Promise.withResolvers<Error | undefined>();
      transport.setCloseReceiver(closed.resolve);

      activeSocket.receive(new Uint8Array([1, 2, 3]));

      await expect(closed.promise).resolves.toMatchObject({
        message: "Unable to decode compressed memory websocket message",
        cause: { message: "Invalid memory compression envelope" },
      });
    });
  });

  it("rejects a queued control when its websocket is replaced", async () => {
    await withTransport(async (transport, socket) => {
      const opening = transport.send("hello");
      const activeSocket = socket();
      activeSocket.openConnection();
      await opening;
      transport.setMessageCompressionEnabled(true);

      const control = transport.requestMessageCompression(false).then(
        () => undefined,
        (error: unknown) => error,
      );
      activeSocket.fail(new Error("replace socket before control send"));

      const failure = await control;
      expect(failure).toBeInstanceOf(Error);
      expect((failure as Error).name).toBe("ConnectionError");
      expect((failure as Error).message).toBe(
        "Memory websocket changed before compression control",
      );
    });
  });

  it("ignores stale close events after a replacement socket enables compression", async () => {
    await withTransport(async (transport, socket) => {
      const firstOpening = transport.send("first hello");
      const firstSocket = socket();
      firstSocket.openConnection();
      await firstOpening;
      transport.setMessageCompressionEnabled(true);
      const closes: Array<Error | undefined> = [];
      transport.setCloseReceiver((error) => closes.push(error));

      firstSocket.fail(new Error("replace first socket"));
      const replacementOpening = transport.send("replacement hello");
      const replacementSocket = socket();
      replacementSocket.openConnection();
      await replacementOpening;
      transport.setMessageCompressionEnabled(true);
      firstSocket.receive("stale response");
      firstSocket.close();

      await transport.send("replacement compressed message ".repeat(1_000));
      expect(replacementSocket.sent.at(-1)).toBeInstanceOf(Uint8Array);
      expect(closes).toHaveLength(1);
    });
  });

  it("ignores a stale decode failure after the socket is replaced", async () => {
    await withTransport(async (transport, socket) => {
      const firstOpening = transport.send("first hello");
      const firstSocket = socket();
      firstSocket.openConnection();
      await firstOpening;
      transport.setMessageCompressionEnabled(true);
      const closes: Array<Error | undefined> = [];
      transport.setCloseReceiver((error) => closes.push(error));
      const staleFrame = new DeferredBlob();
      firstSocket.receive(staleFrame);
      await staleFrame.started.promise;

      firstSocket.fail(new Error("replace decoding socket"));
      const replacementOpening = transport.send("replacement hello");
      const replacementSocket = socket();
      replacementSocket.openConnection();
      await replacementOpening;
      transport.setMessageCompressionEnabled(true);
      const received = Promise.withResolvers<string>();
      transport.setReceiver(received.resolve);
      staleFrame.released.resolve();
      replacementSocket.receive("replacement response");

      expect(await received.promise).toBe("replacement response");
      expect(closes).toHaveLength(1);
      await transport.send("replacement compressed message ".repeat(1_000));
      expect(replacementSocket.sent.at(-1)).toBeInstanceOf(Uint8Array);
    });
  });

  it("ignores a stale decoded message after the socket is replaced", async () => {
    await withTransport(async (transport, socket) => {
      const firstOpening = transport.send("first hello");
      const firstSocket = socket();
      firstSocket.openConnection();
      await firstOpening;
      transport.setMessageCompressionEnabled(true);
      const payload = "stale compressed response ".repeat(1_000);
      const encoded = await encodeCompressedMemoryMessage(payload);
      if (!(encoded instanceof Uint8Array)) {
        throw new Error("Expected compressed response");
      }
      const staleFrame = new DeferredBlob(encoded.buffer.slice(0));
      firstSocket.receive(staleFrame);
      await staleFrame.started.promise;

      firstSocket.fail(new Error("replace decoded socket"));
      const replacementOpening = transport.send("replacement hello");
      const replacementSocket = socket();
      replacementSocket.openConnection();
      await replacementOpening;
      transport.setMessageCompressionEnabled(true);
      const received = Promise.withResolvers<string>();
      transport.setReceiver(received.resolve);
      staleFrame.released.resolve();
      replacementSocket.receive("replacement response");

      expect(await received.promise).toBe("replacement response");
    });
  });

  it("reports receiver failures without labeling them as decode failures", async () => {
    await withTransport(async (transport, socket) => {
      const opening = transport.send("hello");
      const activeSocket = socket();
      activeSocket.openConnection();
      await opening;
      const failure = new Error("receiver failed");
      const reported = Promise.withResolvers<unknown>();
      const onError = (event: ErrorEvent) => {
        event.preventDefault();
        reported.resolve(event.error);
      };
      globalThis.addEventListener("error", onError, { once: true });
      const closes: Array<Error | undefined> = [];
      transport.setCloseReceiver((error) => closes.push(error));
      transport.setReceiver(() => {
        throw failure;
      });
      try {
        activeSocket.receive("ordinary response");
        expect(await reported.promise).toBe(failure);
        expect(closes).toEqual([]);
        expect(activeSocket.readyState).toBe(WebSocket.OPEN);
      } finally {
        globalThis.removeEventListener("error", onError);
      }
    });
  });

  it("rejects a remote session whose signal is aborted before it dials", async () => {
    const signer = await Identity.fromPassphrase("pre-aborted-remote-session");
    const controller = new AbortController();
    const reason = new Error("memory replica route replaced");
    controller.abort(reason);

    await withTransport(async () => {
      const factory = new RemoteSessionFactory(
        () => new URL("wss://memory.test/api/storage/memory"),
        signer,
        createNativeMemorySocket,
      );

      await expect(
        factory.create(signer.did(), signer, {}, controller.signal),
      ).rejects.toBe(reason);
      expect(DrivableWebSocket.instances).toHaveLength(0);
    });
  });

  it("applies a disabled preference to remote sessions opened later", async () => {
    const signer = await Identity.fromPassphrase(
      "disabled-compression-remote-session",
    );
    await withTransport(async (_transport, socket) => {
      const factory = new RemoteSessionFactory(
        () => new URL("wss://memory.test/api/storage/memory"),
        signer,
        createNativeMemorySocket,
      );
      await factory.setMessageCompressionEnabled(false);
      const opening = factory.create(signer.did(), signer, {});
      const activeSocket = socket();
      activeSocket.openConnection();
      await activeSocket.whenSent(1);
      answerHello(activeSocket);

      await activeSocket.whenSent(2);
      const control = parseMemoryCompressionControlMessage(
        requireTextFrame(activeSocket.sent[1]),
      );
      expect(control?.enabled).toBe(false);
      if (!control) throw new Error("Expected disable control");
      activeSocket.receive(encodeMemoryCompressionControlMessage({
        requestId: control.requestId,
        enabled: false,
      }));

      await activeSocket.whenSent(3);
      expect(typeof activeSocket.sent[2]).toBe("string");
      answerSessionOpen(activeSocket, "disabled-compression-session", 2);
      const created = await opening;
      await created.client.close();
    });
  });

  it("rejects a remote session whose signer reports a signing failure", async () => {
    const identity = await Identity.fromPassphrase("failing-signer-session");
    const failure = new Error("signing key unavailable");
    const signer: Signer = {
      did: () => identity.did(),
      verifier: identity.verifier,
      sign: () => ({ error: failure }),
    };

    await withTransport(async (_transport, socket) => {
      const factory = new RemoteSessionFactory(
        () => new URL("wss://memory.test/api/storage/memory"),
        signer,
        createNativeMemorySocket,
      );
      const opening = factory.create(signer.did(), signer, {});
      const activeSocket = socket();
      activeSocket.openConnection();
      await activeSocket.whenSent(1);
      answerHello(activeSocket);

      await expect(opening).rejects.toBe(failure);
      // The failure lands while signing the session.open, so that frame was
      // never sent.
      expect(activeSocket.sent).toHaveLength(1);
    });
  });

  it("cancels a remote session while its websocket is opening", async () => {
    const signer = await Identity.fromPassphrase(
      "cancel-opening-remote-session",
    );
    const space = signer.did();
    const controller = new AbortController();
    const reason = new Error("memory replica route replaced");
    await withTransport(async (_transport, socket) => {
      const factory = new RemoteSessionFactory(
        () => new URL("wss://memory.test/api/storage/memory"),
        signer,
        createNativeMemorySocket,
      );
      const opening = factory.create(
        space,
        signer,
        {},
        controller.signal,
      );

      controller.abort(reason);

      await expect(opening).rejects.toBe(reason);
      expect(socket().readyState).toBe(DrivableWebSocket.CLOSED);
    });
  });

  it("cancels a remote session while its session signature is pending", async () => {
    const identity = await Identity.fromPassphrase(
      "cancel-signing-remote-session",
    );
    const signingStarted = Promise.withResolvers<void>();
    const releaseSigning = Promise.withResolvers<void>();
    const signer: Signer = {
      did: () => identity.did(),
      verifier: identity.verifier,
      async sign(payload) {
        signingStarted.resolve();
        await releaseSigning.promise;
        return await identity.sign(payload);
      },
    };
    const controller = new AbortController();
    const reason = new Error("memory replica route replaced");

    await withTransport(async (_transport, socket) => {
      const factory = new RemoteSessionFactory(
        () => new URL("wss://memory.test/api/storage/memory"),
        signer,
        createNativeMemorySocket,
      );
      const opening = factory.create(
        signer.did(),
        signer,
        {},
        controller.signal,
      );
      const activeSocket = socket();
      activeSocket.openConnection();
      await activeSocket.whenSent(1);
      activeSocket.receive(encodeMemoryBoundary({
        type: "hello.ok",
        protocol: MEMORY_PROTOCOL,
        flags: { ...getMemoryProtocolFlags(), connectionAuth: false },
        sessionOpen: TEST_HELLO_SESSION_OPEN,
      }));
      await signingStarted.promise;

      controller.abort(reason);

      await expect(opening).rejects.toBe(reason);
      expect(activeSocket.readyState).toBe(DrivableWebSocket.CLOSED);
      expect(activeSocket.sent).toHaveLength(1);
      releaseSigning.resolve();
    });
  });

  it("cancels reconnect session signing before closing the old client", async () => {
    const identity = await Identity.fromPassphrase(
      "cancel-reconnect-signing-remote-session",
    );
    const reconnectSigningStarted = Promise.withResolvers<void>();
    const releaseReconnectSigning = Promise.withResolvers<void>();
    let signatures = 0;
    const signer: Signer = {
      did: () => identity.did(),
      verifier: identity.verifier,
      async sign(payload) {
        signatures++;
        if (signatures === 2) {
          reconnectSigningStarted.resolve();
          await releaseReconnectSigning.promise;
        }
        return await identity.sign(payload);
      },
    };
    const controller = new AbortController();
    const reason = new Error("memory replica route replaced");

    await withTransport(async (_transport, socket) => {
      const factory = new RemoteSessionFactory(
        () => new URL("wss://memory.test/api/storage/memory"),
        signer,
        createNativeMemorySocket,
      );
      // Positional, so the signed open this case reads as a text frame stays
      // under the size the transport compresses from, which a naming
      // declaration takes it over.
      factory.setInstanceNames(false);
      let opened:
        | Awaited<ReturnType<RemoteSessionFactory["create"]>>
        | undefined;
      try {
        const opening = factory.create(
          signer.did(),
          signer,
          {},
          controller.signal,
        );
        const initialSocket = socket();
        initialSocket.openConnection();
        await initialSocket.whenSent(1);
        initialSocket.receive(encodeMemoryBoundary({
          type: "hello.ok",
          protocol: MEMORY_PROTOCOL,
          flags: { ...getMemoryProtocolFlags(), connectionAuth: false },
          sessionOpen: TEST_HELLO_SESSION_OPEN,
        }));
        await initialSocket.whenSent(2);
        const initialOpen = decodeMemoryBoundary(
          requireTextFrame(initialSocket.sent[1]),
        ) as { requestId: string };
        initialSocket.receive(encodeMemoryBoundary({
          type: "response",
          requestId: initialOpen.requestId,
          ok: {
            sessionId: "session:cancel-reconnect-signing",
            sessionToken: "token:cancel-reconnect-signing",
            serverSeq: 0,
            sessionOpen: TEST_HELLO_SESSION_OPEN,
          },
        }));
        opened = await opening;

        initialSocket.close();
        const reconnectSocket = socket();
        expect(reconnectSocket).not.toBe(initialSocket);
        reconnectSocket.openConnection();
        await reconnectSocket.whenSent(1);
        reconnectSocket.receive(encodeMemoryBoundary({
          type: "hello.ok",
          protocol: MEMORY_PROTOCOL,
          flags: { ...getMemoryProtocolFlags(), connectionAuth: false },
          sessionOpen: TEST_HELLO_SESSION_OPEN,
        }));
        await reconnectSigningStarted.promise;

        controller.abort(reason);
        await opened.client.close();

        expect(reconnectSocket.readyState).toBe(DrivableWebSocket.CLOSED);
        expect(reconnectSocket.sent).toHaveLength(1);
        expect(signatures).toBe(2);
      } finally {
        controller.abort(reason);
        releaseReconnectSigning.resolve();
        await opened?.client.close();
      }
    });
  });

  it("cancels a remote session aborted between connecting and mounting", async () => {
    const signer = await Identity.fromPassphrase(
      "cancel-connected-remote-session",
    );
    const controller = new AbortController();
    const reason = new Error("memory replica route replaced");
    const hasAborted = abortWhenClientStopsListening(controller, reason);

    await withTransport(async (_transport, socket) => {
      const factory = new RemoteSessionFactory(
        () => new URL("wss://memory.test/api/storage/memory"),
        signer,
        createNativeMemorySocket,
      );
      const opening = factory.create(
        signer.did(),
        signer,
        {},
        controller.signal,
      );
      const activeSocket = socket();
      activeSocket.openConnection();
      await activeSocket.whenSent(1);
      // The route is still live while the handshake is in flight: this case is
      // about the abort that lands after it, not during it.
      expect(hasAborted()).toBe(false);
      answerHello(activeSocket);

      await expect(opening).rejects.toBe(reason);
      expect(hasAborted()).toBe(true);
      // No session.open followed the handshake, and the connection the
      // handshake opened did not survive the rejection.
      expect(activeSocket.sent).toHaveLength(1);
      expect(activeSocket.readyState).toBe(DrivableWebSocket.CLOSED);
    });
  });

  it("cancels a remote session aborted between mounting and returning", async () => {
    const signer = await Identity.fromPassphrase(
      "cancel-mounted-remote-session",
    );
    const controller = new AbortController();
    const reason = new Error("memory replica route replaced");
    const restoreMount = abortWhenMountResolves(controller, reason);

    try {
      await withTransport(async (_transport, socket) => {
        const factory = new RemoteSessionFactory(
          () => new URL("wss://memory.test/api/storage/memory"),
          signer,
          createNativeMemorySocket,
        );
        // Positional, so the signed open this case reads as a text frame
        // stays under the size the transport compresses from, which a naming
        // declaration takes it over.
        factory.setInstanceNames(false);
        const opening = factory.create(
          signer.did(),
          signer,
          {},
          controller.signal,
        );
        const activeSocket = socket();
        activeSocket.openConnection();
        await activeSocket.whenSent(1);
        answerHello(activeSocket);
        await activeSocket.whenSent(2);
        answerSessionOpen(activeSocket, "session:cancel-mounted");

        // The server opened the session, so the mount resolved; the route was
        // replaced before `create` could hand the session back.
        await expect(opening).rejects.toBe(reason);
        expect(activeSocket.readyState).toBe(DrivableWebSocket.CLOSED);
      });
    } finally {
      restoreMount();
    }
  });

  it("surfaces the underlying Error of a socket error to the close receiver", async () => {
    await withTransport(async (transport, socket) => {
      let closeError: Error | undefined;
      transport.setCloseReceiver((error) => {
        closeError = error;
      });

      const boom = new Error("connection refused");
      const send = transport.send("frame").then(
        () => undefined,
        (error: unknown) => error,
      );
      socket().dispatchEvent(new ErrorEvent("error", { error: boom }));

      const failure = await send;
      expect(failure).toBeInstanceOf(Error);
      expect((failure as Error).name).toBe("ConnectionError");
      expect((failure as Error).message).toBe("connection refused");
      expect((failure as Error).cause).toBe(boom);
      expect(closeError).toBe(boom);
    });
  });

  it("reports a generic transport error when the error event carries no Error", async () => {
    await withTransport(async (transport, socket) => {
      let closeError: Error | undefined;
      transport.setCloseReceiver((error) => {
        closeError = error;
      });

      const send = transport.send("frame").then(
        () => undefined,
        (error: unknown) => error,
      );
      socket().dispatchEvent(new Event("error"));

      const failure = await send;
      expect(failure).toBeInstanceOf(Error);
      expect((failure as Error).name).toBe("ConnectionError");
      expect((failure as Error).message).toBe(
        "memory websocket transport error",
      );
      expect(closeError).toBeInstanceOf(Error);
      expect(closeError?.message).toContain("memory websocket transport error");
    });
  });

  it("resolves commits queued behind a pending write when the socket closes, once the client reconnects", async () => {
    // The first commit's write is still in progress when the peer drops the
    // connection, and the second commit waits behind it. Neither reaches the
    // server on that connection, so the client replays both on the next one.

    DrivableWebSocket.instances.length = 0;
    const server = newSharedServer();
    const write = Promise.withResolvers<void>();
    let holdNextTransact = false;
    const transport = new TextOnlyTransport(
      new URL("wss://memory.test/api/storage/memory"),
      true,
      () => {},
      serverWiredSockets(server, (frame) => {
        if (!holdNextTransact || frameType(frame) !== "transact") return;
        holdNextTransact = false;
        return write.promise;
      }),
    );
    const client = await MemoryClient.connect({
      instanceNames: namesInstancesByDefault(),
      transport,
    });
    try {
      const session = await client.mount(
        "did:key:z6Mk-queued-commit-replay",
        {},
        testSessionOpenAuthFactory,
      );
      const dropped = DrivableWebSocket.instances.at(-1)!;
      const sentBefore = dropped.sent.length;
      holdNextTransact = true;
      const outcomes = Promise.allSettled([
        session.transact(commitAt(1, "of:first")),
        session.transact(commitAt(2, "of:second")),
      ]);
      await dropped.whenSent(sentBefore + 1);
      dropped.close();
      write.resolve();
      await client.restoreConnection();

      expect((await outcomes).map((outcome) => outcome.status)).toEqual([
        "fulfilled",
        "fulfilled",
      ]);
      expect(DrivableWebSocket.instances.at(-1)).not.toBe(dropped);
    } finally {
      await client.close();
      await server.close();
    }
  });

  it("resolves a commit whose write fails while the socket is closing, once the client reconnects", async () => {
    // The peer has started closing the connection, so the socket refuses the
    // write before it reports the close. The commit never reached the server
    // and is replayed on the next connection.

    DrivableWebSocket.instances.length = 0;
    const server = newSharedServer();
    const write = Promise.withResolvers<void>();
    let holdNextTransact = false;
    const transport = new TextOnlyTransport(
      new URL("wss://memory.test/api/storage/memory"),
      true,
      () => {},
      serverWiredSockets(server, (frame) => {
        if (!holdNextTransact || frameType(frame) !== "transact") return;
        holdNextTransact = false;
        return write.promise;
      }),
    );
    const client = await MemoryClient.connect({
      instanceNames: namesInstancesByDefault(),
      transport,
    });
    try {
      const session = await client.mount(
        "did:key:z6Mk-closing-commit-replay",
        {},
        testSessionOpenAuthFactory,
      );
      const closing = DrivableWebSocket.instances.at(-1)!;
      const sentBefore = closing.sent.length;
      holdNextTransact = true;
      const outcomes = Promise.allSettled([
        session.transact(commitAt(1, "of:closing")),
      ]);
      await closing.whenSent(sentBefore + 1);
      closing.readyState = DrivableWebSocket.CLOSING;
      write.reject(new Error("WebSocket is not open: readyState 2 (CLOSING)"));
      await clock.settle();
      closing.close();
      await client.restoreConnection();

      expect((await outcomes).map((outcome) => outcome.status)).toEqual([
        "fulfilled",
      ]);
      expect(DrivableWebSocket.instances.at(-1)).not.toBe(closing);
    } finally {
      await client.close();
      await server.close();
    }
  });
  it("resolves a commit whose write fails on a socket that reports nothing, ahead of the commit after it", async () => {
    // The first commit's write fails, but the socket neither closes nor errors
    // and goes on carrying frames. The transport reported the write as a lost
    // connection, so it must also start the reconnect that replays the commit,
    // and must not deliver the second commit on the old socket ahead of it.

    DrivableWebSocket.instances.length = 0;
    const server = newSharedServer();
    let failNextTransact = false;
    const transport = new TextOnlyTransport(
      new URL("wss://memory.test/api/storage/memory"),
      true,
      () => {},
      serverWiredSockets(server, (frame) => {
        if (!failNextTransact || frameType(frame) !== "transact") return;
        failNextTransact = false;
        return Promise.reject(new Error("write failed"));
      }),
    );
    const client = await MemoryClient.connect({
      instanceNames: namesInstancesByDefault(),
      transport,
    });
    try {
      const session = await client.mount(
        "did:key:z6Mk-silent-write-failure",
        {},
        testSessionOpenAuthFactory,
      );
      const silent = DrivableWebSocket.instances.at(-1)!;
      failNextTransact = true;
      const settled = { first: false, second: false };
      const first = session.transact(commitAt(1, "of:first"));
      const second = session.transact(commitAt(2, "of:second"));
      first.then(() => settled.first = true, () => settled.first = true);
      second.then(() => settled.second = true, () => settled.second = true);

      await clock.settle();
      await clock.tick(120_000);
      await clock.settle();

      expect(settled).toEqual({ first: true, second: true });
      expect((await first).seq).toBe(1);
      expect((await second).seq).toBe(2);
      expect(DrivableWebSocket.instances.at(-1)).not.toBe(silent);
    } finally {
      await client.close();
      await server.close();
    }
  });

  it("resolves a commit the server applied before its write reported failure, without applying it twice", async () => {
    // The frame reaches the server, which applies the commit, but the closing
    // socket drops the response and reports the write as failed. The replay on
    // the next connection is a duplicate the server answers from its record.

    DrivableWebSocket.instances.length = 0;
    const server = newSharedServer();
    let duplicateNextTransact = false;
    const localSeqsSeenByServer: number[] = [];
    const transport = new TextOnlyTransport(
      new URL("wss://memory.test/api/storage/memory"),
      true,
      () => {},
      (address) => {
        const socket = new DrivableWebSocket(address);
        const peer = server.connect((message) => {
          if (socket.readyState === DrivableWebSocket.OPEN) {
            socket.receive(encodeMemoryBoundary(message));
          }
        });
        socket.addEventListener("close", () => peer.close());
        queueMicrotask(() => socket.openConnection());
        return {
          socket: socket as unknown as MemorySocket,
          send: async (frame) => {
            socket.send(frame);
            const text = requireTextFrame(frame);
            if (frameType(frame) !== "transact") {
              void peer.receive(text);
              return;
            }
            localSeqsSeenByServer.push(
              (decodeMemoryBoundary(text) as { commit: { localSeq: number } })
                .commit.localSeq,
            );
            if (!duplicateNextTransact) {
              void peer.receive(text);
              return;
            }
            duplicateNextTransact = false;
            socket.readyState = DrivableWebSocket.CLOSING;
            await peer.receive(text);
            throw new Error("WebSocket is not open: readyState 2 (CLOSING)");
          },
        };
      },
    );
    const client = await MemoryClient.connect({
      instanceNames: namesInstancesByDefault(),
      transport,
    });
    try {
      const session = await client.mount(
        "did:key:z6Mk-duplicate-commit",
        {},
        testSessionOpenAuthFactory,
      );
      const closing = DrivableWebSocket.instances.at(-1)!;
      duplicateNextTransact = true;
      const first = session.transact(commitAt(1, "of:duplicate"));
      first.catch(() => {});
      await clock.settle();
      closing.close();
      await client.restoreConnection();

      expect(await first).toMatchObject({ seq: 1, replayed: true });
      // Applied twice, the first commit would have taken seq 2 as well.
      expect((await session.transact(commitAt(2, "of:after"))).seq).toBe(2);
      expect(localSeqsSeenByServer).toEqual([1, 1, 2]);
    } finally {
      await client.close();
      await server.close();
    }
  });
  it("rejects a commit whose own write fails on one connection after another, and lands the commit behind it", async () => {
    // The first commit's write fails on every socket, so each replay takes the
    // new connection down with it. After a bounded number of connections the
    // client rejects that commit with the write's error, and the commit behind
    // it lands.

    DrivableWebSocket.instances.length = 0;
    const server = newSharedServer();
    const writeFailure = new Error("frame refused by socket");
    let refusedWrites = 0;
    const transport = new TextOnlyTransport(
      new URL("wss://memory.test/api/storage/memory"),
      true,
      () => {},
      serverWiredSockets(server, (frame) => {
        if (frameType(frame) !== "transact") return;
        const { commit } = decodeMemoryBoundary(requireTextFrame(frame)) as {
          commit: { localSeq: number };
        };
        if (commit.localSeq !== 1) return;
        refusedWrites += 1;
        return Promise.reject(writeFailure);
      }),
    );
    const client = await MemoryClient.connect({
      instanceNames: namesInstancesByDefault(),
      transport,
    });
    try {
      const session = await client.mount(
        "did:key:z6Mk-refused-write",
        {},
        testSessionOpenAuthFactory,
      );
      const settled = { first: false, second: false };
      const first = session.transact(commitAt(1, "of:refused"));
      const second = session.transact(commitAt(2, "of:behind"));
      first.then(() => settled.first = true, () => settled.first = true);
      second.then(() => settled.second = true, () => settled.second = true);

      await clock.settle();
      await clock.tick(600_000);
      await clock.settle();

      expect(settled).toEqual({ first: true, second: true });
      await expect(first).rejects.toBe(writeFailure);
      expect((await second).seq).toBe(1);
      expect(refusedWrites).toBe(5);
      expect(client.isConnected()).toBe(true);
    } finally {
      await client.close();
      await server.close();
    }
  });
  it("keeps replaying a commit that closing sockets refuse, and lands it once a socket accepts it", async () => {
    // Each socket has started closing when the commit's write reaches it, as
    // a peer restarting over and over would leave it. A refusal from a closing
    // socket says nothing about the commit, so none counts against it, however
    // many there are in a row.

    DrivableWebSocket.instances.length = 0;
    const server = newSharedServer();
    let refusedWrites = 0;
    const transport = new TextOnlyTransport(
      new URL("wss://memory.test/api/storage/memory"),
      true,
      () => {},
      serverWiredSockets(server, (frame) => {
        if (frameType(frame) !== "transact" || refusedWrites === 6) return;
        refusedWrites += 1;
        DrivableWebSocket.instances.at(-1)!.readyState =
          DrivableWebSocket.CLOSING;
        return Promise.reject(
          new Error("WebSocket is not open: readyState 2 (CLOSING)"),
        );
      }),
    );
    const client = await MemoryClient.connect({
      instanceNames: namesInstancesByDefault(),
      transport,
    });
    try {
      const session = await client.mount(
        "did:key:z6Mk-closing-refusals",
        {},
        testSessionOpenAuthFactory,
      );
      const outcome = Promise.allSettled([
        session.transact(commitAt(1, "of:refused-while-closing")),
      ]);

      await clock.settle();
      await clock.tick(600_000);
      await clock.settle();

      const [result] = await outcome;
      expect(result.status).toBe("fulfilled");
      expect(refusedWrites).toBe(6);
      expect(client.isConnected()).toBe(true);
    } finally {
      await client.close();
      await server.close();
    }
  });
});
