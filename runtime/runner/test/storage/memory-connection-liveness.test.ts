/**
 * What a memory client and its `WebSocketTransport` do about a socket that
 * raises no event: one that never opens, and one that opens and whose `hello`
 * is never answered. Each case holds the socket in that state for an hour of
 * logical time, which stands for any length of time, since nothing in either
 * state is waiting on a timer.
 */

import { expect } from "@std/expect";

import {
  encodeMemoryBoundary,
  getMemoryProtocolFlags,
  MEMORY_PROTOCOL,
} from "@commonfabric/memory/v2";
import * as MemoryClient from "@commonfabric/memory/v2/client";
import { clock } from "@commonfabric/test-support/fake-clock";
import { describe, it } from "@commonfabric/test-support/test";

import {
  MEMORY_DIALS_PER_HOST,
  MEMORY_FIRST_HANDSHAKE_ATTEMPTS,
  MemoryDialLimiter,
  WebSocketTransport,
} from "../../src/storage/v2-remote-session.ts";
import { TEST_HELLO_SESSION_OPEN } from "../memory-v2-test-utils.ts";
import {
  type DrivableSockets,
  drivableSockets,
  DrivableWebSocket,
} from "./drivable-web-socket.ts";

const HOUR_MS = 60 * 60 * 1000;
const ADDRESS = new URL("ws://memory.test/api/storage/memory?space=one");

/** How a promise under watch has settled, or `pending` while it has not. */
type Outcome = { state: "pending" | "resolved" | "rejected"; error?: unknown };

/** Returns a record that follows how `promise` settles. */
function watch(promise: Promise<unknown>): Outcome {
  const outcome: Outcome = { state: "pending" };
  promise.then(
    () => {
      outcome.state = "resolved";
    },
    (error) => {
      outcome.state = "rejected";
      outcome.error = error;
    },
  );
  return outcome;
}

/** Opens `socket` and answers the `hello` the client sends on it. */
async function serve(socket: DrivableWebSocket): Promise<void> {
  socket.openConnection();
  await socket.whenSent(1);
  socket.receive(encodeMemoryBoundary({
    type: "hello.ok",
    protocol: MEMORY_PROTOCOL,
    // Compression stays off so that every frame on the socket is text.
    flags: { ...getMemoryProtocolFlags(), messageCompressionV1: false },
    sessionOpen: TEST_HELLO_SESSION_OPEN,
  }));
}

/**
 * Serves the socket `sockets` dials `count`th, once it is dialed. `settled()`
 * resolves at once while that dial has not happened, and otherwise once the
 * socket has been served.
 */
function serveDial(
  sockets: DrivableSockets,
  count: number,
): { settled(): Promise<void> } {
  let serving: Promise<void> | undefined;
  void sockets.dialed(count).then(() => {
    serving = serve(sockets.dials[count - 1]);
  });
  return { settled: () => serving ?? Promise.resolve() };
}

/** A transport to `ADDRESS` over `sockets`, and a client connected on it. */
async function connectedClient(sockets: DrivableSockets): Promise<{
  client: MemoryClient.Client;
  transport: WebSocketTransport;
}> {
  const transport = new WebSocketTransport(
    ADDRESS,
    true,
    () => {},
    sockets.createSocket,
  );
  const connecting = MemoryClient.connect({ transport });
  await serve(sockets.dials[0]);
  return { client: await connecting, transport };
}

describe("memory connection liveness", () => {
  describe("a connected client whose socket drops", () => {
    // Every request a session makes waits for its client's connection before
    // it is sent, as `restoreConnection()` does, so the call stands for a
    // load issued while the connection is down.

    it("dials again, and connects a waiting request, when the socket that replaces the dropped one never opens", async () => {
      const sockets = drivableSockets();
      const { client } = await connectedClient(sockets);
      try {
        sockets.dials[0].close();
        const waiting = watch(client.restoreConnection());
        await sockets.dialed(2);
        const served = serveDial(sockets, 3);

        await clock.tick(HOUR_MS);
        await served.settled();

        expect(sockets.dials[1].readyState).toBe(DrivableWebSocket.CLOSED);
        expect(waiting.state).toBe("resolved");
        expect(client.connectionState).toBe("connected");
      } finally {
        await client.close();
      }
    });

    it("dials again, and connects a waiting request, when the socket that replaces the dropped one opens and its `hello` is never answered", async () => {
      const sockets = drivableSockets();
      const { client } = await connectedClient(sockets);
      try {
        sockets.dials[0].close();
        const waiting = watch(client.restoreConnection());
        await sockets.dialed(2);
        sockets.dials[1].openConnection();
        await sockets.dials[1].whenSent(1);
        const served = serveDial(sockets, 3);

        await clock.tick(HOUR_MS);
        await served.settled();

        expect(sockets.dials[1].readyState).toBe(DrivableWebSocket.CLOSED);
        expect(waiting.state).toBe("resolved");
        expect(client.connectionState).toBe("connected");
      } finally {
        await client.close();
      }
    });
  });

  describe("connect()", () => {
    /** Starts a connect that makes the handshakes a session factory allows. */
    const connectTo = (sockets: DrivableSockets): {
      connecting: Outcome;
      abandon: () => Promise<void>;
    } => {
      const abort = new AbortController();
      const connect = MemoryClient.connect({
        transport: new WebSocketTransport(
          ADDRESS,
          true,
          () => {},
          sockets.createSocket,
        ),
        firstHandshakeAttempts: MEMORY_FIRST_HANDSHAKE_ATTEMPTS,
        address: ADDRESS.href,
        signal: abort.signal,
      });
      return {
        connecting: watch(connect),
        abandon: async () => {
          abort.abort();
          await connect.catch(() => {});
        },
      };
    };

    it("rejects as a failed first handshake when no socket it dials opens", async () => {
      const sockets = drivableSockets();
      const { connecting, abandon } = connectTo(sockets);
      try {
        await sockets.dialed(1);

        await clock.tick(HOUR_MS);

        expect(connecting.state).toBe("rejected");
        expect(MemoryClient.isFirstHandshakeFailure(connecting.error)).toBe(
          true,
        );
        expect(sockets.dials.length).toBe(MEMORY_FIRST_HANDSHAKE_ATTEMPTS);
      } finally {
        await abandon();
      }
    });

    it("rejects as a failed first handshake when every socket it dials opens and no `hello` is answered", async () => {
      const sockets = drivableSockets();
      const { connecting, abandon } = connectTo(sockets);
      try {
        // Each socket opens as it is dialed, so no attempt ends for want of
        // an open socket.
        for (let dial = 1; dial <= MEMORY_FIRST_HANDSHAKE_ATTEMPTS; dial++) {
          void sockets.dialed(dial).then(() =>
            sockets.dials[dial - 1].openConnection()
          );
        }

        await clock.tick(HOUR_MS);

        expect(connecting.state).toBe("rejected");
        expect(MemoryClient.isFirstHandshakeFailure(connecting.error)).toBe(
          true,
        );
        expect(sockets.dials.map((dial) => dial.sent.length)).toEqual(
          Array.from({ length: MEMORY_FIRST_HANDSHAKE_ATTEMPTS }, () => 1),
        );
      } finally {
        await abandon();
      }
    });
  });

  describe("MemoryDialLimiter", () => {
    it("starts a host's next dial while as many sockets as the host may have opening never open", async () => {
      const sockets = drivableSockets();
      const limiter = new MemoryDialLimiter();
      const transports = Array.from(
        { length: MEMORY_DIALS_PER_HOST + 1 },
        (_, i) =>
          new WebSocketTransport(
            new URL(`ws://memory.test/api/storage/memory?space=${i}`),
            true,
            () => {},
            sockets.createSocket,
            limiter,
          ),
      );
      const sends = transports.map((transport) =>
        transport.send("hello").then(() => {}, () => {})
      );
      try {
        expect(sockets.dials.length).toBe(MEMORY_DIALS_PER_HOST);

        await clock.tick(HOUR_MS);

        expect(
          sockets.dials.some((dial) =>
            new URL(dial.url).searchParams.get("space") ===
              String(MEMORY_DIALS_PER_HOST)
          ),
        ).toBe(true);
      } finally {
        await Promise.all(transports.map((transport) => transport.close()));
        await Promise.all(sends);
      }
    });
  });
});
