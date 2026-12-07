/**
 * What a memory client and its `WebSocketTransport` do about a socket that
 * raises no event: one that never opens, and one that opens and whose `hello`
 * is never answered. The transport dials a second socket beside a silent
 * one and keeps whichever makes progress first, so a socket that is only
 * slow is not lost, and it abandons the dial when neither does for far
 * longer.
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
  MEMORY_SOCKET_ABANDON_MS,
  MEMORY_SOCKET_SILENCE_MS,
  MemoryDialLimiter,
  WebSocketTransport,
} from "../../src/storage/v2-remote-session.ts";
import { TEST_HELLO_SESSION_OPEN } from "../memory-v2-test-utils.ts";
import { expectSilentBackstop } from "../support/silent-backstop-guard.ts";
import {
  type DrivableSockets,
  drivableSockets,
  DrivableWebSocket,
} from "./drivable-web-socket.ts";

// Every case here moves the clock past the silence bound on purpose.
expectSilentBackstop("storage.v2.remote", "socket-silent");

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

    it("connects a waiting request on a second socket when the one that replaces the dropped one never opens", async () => {
      const sockets = drivableSockets();
      const { client } = await connectedClient(sockets);
      try {
        sockets.dials[0].close();
        const waiting = watch(client.restoreConnection());
        await sockets.dialed(2);
        const served = serveDial(sockets, 3);

        await clock.tick(MEMORY_SOCKET_SILENCE_MS);
        await served.settled();
        await clock.settle();

        expect(sockets.dials[1].readyState).toBe(DrivableWebSocket.CLOSED);
        expect(waiting.state).toBe("resolved");
        expect(client.connectionState).toBe("connected");
      } finally {
        await client.close();
      }
    });

    it("connects a waiting request on a second socket when the one that replaces the dropped one opens and its `hello` is never answered", async () => {
      const sockets = drivableSockets();
      const { client } = await connectedClient(sockets);
      try {
        sockets.dials[0].close();
        const waiting = watch(client.restoreConnection());
        await sockets.dialed(2);
        sockets.dials[1].openConnection();
        await sockets.dials[1].whenSent(1);
        const served = serveDial(sockets, 3);

        await clock.tick(MEMORY_SOCKET_SILENCE_MS);
        await served.settled();
        await clock.settle();

        expect(sockets.dials[2].sent).toEqual(sockets.dials[1].sent);
        expect(sockets.dials[1].readyState).toBe(DrivableWebSocket.CLOSED);
        expect(waiting.state).toBe("resolved");
        expect(client.connectionState).toBe("connected");
      } finally {
        await client.close();
      }
    });

    it("connects a waiting request on the socket that replaces the dropped one when that socket answers only after a second is dialed", async () => {
      const sockets = drivableSockets();
      const { client } = await connectedClient(sockets);
      try {
        sockets.dials[0].close();
        const waiting = watch(client.restoreConnection());
        await sockets.dialed(2);
        sockets.dials[1].openConnection();
        await sockets.dials[1].whenSent(1);

        await clock.tick(MEMORY_SOCKET_SILENCE_MS);
        await sockets.dialed(3);
        await serve(sockets.dials[1]);
        await clock.settle();

        expect(sockets.dials[2].readyState).toBe(DrivableWebSocket.CLOSED);
        expect(sockets.dials.length).toBe(3);
        expect(waiting.state).toBe("resolved");
        expect(client.connectionState).toBe("connected");
      } finally {
        await client.close();
      }
    });

    it("dials again, and connects a waiting request, when neither socket that replaces the dropped one opens", async () => {
      const sockets = drivableSockets();
      const { client } = await connectedClient(sockets);
      try {
        sockets.dials[0].close();
        const waiting = watch(client.restoreConnection());
        await sockets.dialed(2);
        const served = serveDial(sockets, 4);

        await clock.tick(HOUR_MS);
        await served.settled();
        await clock.settle();

        expect(sockets.dials.slice(1, 3).map((dial) => dial.readyState))
          .toEqual([DrivableWebSocket.CLOSED, DrivableWebSocket.CLOSED]);
        expect(waiting.state).toBe("resolved");
        expect(client.connectionState).toBe("connected");
      } finally {
        await client.close();
      }
    });
  });

  describe("connect()", () => {
    // Each handshake dials two sockets: the second beside the first, once
    // the first has stayed silent.
    const DIALS = 2 * MEMORY_FIRST_HANDSHAKE_ATTEMPTS;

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
        expect(sockets.dials.length).toBe(DIALS);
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
        for (let dial = 1; dial <= DIALS; dial++) {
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
          Array.from({ length: DIALS }, () => 1),
        );
      } finally {
        await abandon();
      }
    });
  });

  describe("WebSocketTransport", () => {
    /** A transport to `space` at the test host, dialing through `limiter`. */
    const transportFor = (
      sockets: DrivableSockets,
      space: string,
      limiter?: MemoryDialLimiter,
    ): WebSocketTransport =>
      new WebSocketTransport(
        new URL(`ws://memory.test/api/storage/memory?space=${space}`),
        true,
        () => {},
        sockets.createSocket,
        limiter,
      );

    /** A transport, the losses it reports, and the payloads it receives. */
    const observed = (sockets: DrivableSockets): {
      transport: WebSocketTransport;
      losses: (Error | undefined)[];
      received: string[];
    } => {
      const transport = transportFor(sockets, "one");
      const losses: (Error | undefined)[] = [];
      const received: string[] = [];
      transport.setCloseReceiver((error) => losses.push(error));
      transport.setReceiver((payload) => received.push(payload));
      return { transport, losses, received };
    };

    describe("whose socket has not opened", () => {
      it("dials a second socket, and keeps the first, at `MEMORY_SOCKET_SILENCE_MS`", async () => {
        const sockets = drivableSockets();
        const { transport, losses } = observed(sockets);
        const send = watch(transport.send("hello"));
        try {
          await clock.tick(MEMORY_SOCKET_SILENCE_MS - 1);
          expect(sockets.dials.length).toBe(1);

          await clock.tick(1);

          expect(sockets.dials.map((dial) => dial.readyState)).toEqual([
            DrivableWebSocket.CONNECTING,
            DrivableWebSocket.CONNECTING,
          ]);
          expect(transport.socketsConnecting).toBe(2);
          expect(send.state).toBe("pending");
          expect(losses).toEqual([]);
        } finally {
          await transport.close();
        }
      });

      it("sends on the first socket, and closes the second, when the first opens after the second is dialed", async () => {
        const sockets = drivableSockets();
        const { transport, losses } = observed(sockets);
        const send = transport.send("hello");
        try {
          await clock.tick(MEMORY_SOCKET_SILENCE_MS);
          sockets.dials[0].openConnection();
          await send;

          expect(sockets.dials[0].sent).toEqual(["hello"]);
          expect(sockets.dials[1].readyState).toBe(DrivableWebSocket.CLOSED);
          expect(losses).toEqual([]);
        } finally {
          await transport.close();
        }
      });

      it("sends on the second socket, and closes the first, when the second opens first", async () => {
        const sockets = drivableSockets();
        const { transport, losses } = observed(sockets);
        const send = transport.send("hello");
        try {
          await clock.tick(MEMORY_SOCKET_SILENCE_MS);
          sockets.dials[1].openConnection();
          await send;

          expect(sockets.dials[1].sent).toEqual(["hello"]);
          expect(sockets.dials[0].readyState).toBe(DrivableWebSocket.CLOSED);
          expect(losses).toEqual([]);
        } finally {
          await transport.close();
        }
      });

      it("sends on the second socket when the first fails after the second is dialed", async () => {
        const sockets = drivableSockets();
        const { transport, losses } = observed(sockets);
        const send = transport.send("hello");
        try {
          await clock.tick(MEMORY_SOCKET_SILENCE_MS);
          sockets.dials[0].fail(new Error("connect timed out"));
          sockets.dials[0].close();
          sockets.dials[1].openConnection();
          await send;

          expect(sockets.dials[1].sent).toEqual(["hello"]);
          expect(losses).toEqual([]);
        } finally {
          await transport.close();
        }
      });

      it("dials another second socket `MEMORY_SOCKET_SILENCE_MS` after the second fails", async () => {
        const sockets = drivableSockets();
        const { transport } = observed(sockets);
        const send = watch(transport.send("hello"));
        try {
          await clock.tick(MEMORY_SOCKET_SILENCE_MS);
          sockets.dials[1].fail(new Error("network is down"));
          sockets.dials[1].close();

          await clock.tick(MEMORY_SOCKET_SILENCE_MS - 1);
          expect(sockets.dials.length).toBe(2);
          await clock.tick(1);

          expect(sockets.dials.length).toBe(3);
          expect(send.state).toBe("pending");
        } finally {
          await transport.close();
        }
      });

      it("rejects a send, reports the loss, and closes both sockets at `MEMORY_SOCKET_ABANDON_MS`", async () => {
        const sockets = drivableSockets();
        const { transport, losses } = observed(sockets);
        const send = watch(transport.send("hello"));
        try {
          await clock.tick(MEMORY_SOCKET_ABANDON_MS - 1);
          expect(send.state).toBe("pending");

          await clock.tick(1);

          expect(send.error).toMatchObject({
            name: "ConnectionError",
            message:
              `Memory websocket did not open within ${MEMORY_SOCKET_ABANDON_MS} ms`,
          });
          expect(losses.map((loss) => loss?.name)).toEqual(["ConnectionError"]);
          expect(sockets.dials.map((dial) => dial.readyState)).toEqual([
            DrivableWebSocket.CLOSED,
            DrivableWebSocket.CLOSED,
          ]);
        } finally {
          await transport.close();
        }
      });

      it("counts the wait from when the dial starts, not from when it began waiting its turn", async () => {
        const sockets = drivableSockets();
        const limiter = new MemoryDialLimiter(1);
        const first = transportFor(sockets, "first", limiter);
        const second = transportFor(sockets, "second", limiter);
        const sends = [first, second].map((transport) =>
          transport.send("hello").then(() => {}, () => {})
        );
        try {
          await clock.tick(MEMORY_SOCKET_SILENCE_MS - 1);
          sockets.dials[0].openConnection();
          await sockets.dials[0].whenSent(1);
          sockets.dials[0].receive("hello.ok");
          await sockets.dialed(2);

          await clock.tick(MEMORY_SOCKET_SILENCE_MS - 1);
          expect(sockets.dials.length).toBe(2);

          await clock.tick(1);
          expect(sockets.dials.length).toBe(3);
          expect(new URL(sockets.dials[2].url).searchParams.get("space"))
            .toBe("second");
        } finally {
          await Promise.all([first.close(), second.close()]);
          await Promise.all(sends);
        }
      });
    });

    describe("whose open socket has not answered its first frame", () => {
      /** A transport whose first socket is open and was sent `hello`. */
      const unanswered = async (sockets: DrivableSockets) => {
        const made = observed(sockets);
        const send = made.transport.send("hello");
        sockets.dials[0].openConnection();
        await send;
        return made;
      };

      it("dials a second socket at `MEMORY_SOCKET_SILENCE_MS` from the first write, and sends it what the first was sent", async () => {
        const sockets = drivableSockets();
        const { transport, losses } = await unanswered(sockets);
        try {
          // The wait runs from the first write, so a second one does not
          // extend it.
          await clock.tick(MEMORY_SOCKET_SILENCE_MS - 1);
          await transport.send("again");
          expect(sockets.dials.length).toBe(1);

          await clock.tick(1);
          sockets.dials[1].openConnection();
          await sockets.dials[1].whenSent(2);

          expect(sockets.dials[1].sent).toEqual(["hello", "again"]);
          expect(sockets.dials[0].readyState).toBe(DrivableWebSocket.OPEN);
          expect(losses).toEqual([]);
        } finally {
          await transport.close();
        }
      });

      it("receives from the first socket, and closes the second, when the first answers first", async () => {
        const sockets = drivableSockets();
        const { transport, losses, received } = await unanswered(sockets);
        try {
          await clock.tick(MEMORY_SOCKET_SILENCE_MS);
          sockets.dials[1].openConnection();
          await sockets.dials[1].whenSent(1);
          sockets.dials[0].receive("hello.ok");
          await clock.settle();

          expect(received).toEqual(["hello.ok"]);
          expect(sockets.dials[1].readyState).toBe(DrivableWebSocket.CLOSED);
          expect(losses).toEqual([]);
          await transport.send("next");
          expect(sockets.dials[0].sent).toEqual(["hello", "next"]);
        } finally {
          await transport.close();
        }
      });

      it("receives from the second socket, sends on it, and closes the first, when the second answers first", async () => {
        const sockets = drivableSockets();
        const { transport, losses, received } = await unanswered(sockets);
        try {
          await clock.tick(MEMORY_SOCKET_SILENCE_MS);
          sockets.dials[1].openConnection();
          await sockets.dials[1].whenSent(1);
          sockets.dials[1].receive("hello.ok");
          await clock.settle();

          expect(received).toEqual(["hello.ok"]);
          expect(sockets.dials[0].readyState).toBe(DrivableWebSocket.CLOSED);
          expect(losses).toEqual([]);
          await transport.send("next");
          expect(sockets.dials[1].sent).toEqual(["hello", "next"]);
        } finally {
          await transport.close();
        }
      });

      it("sends the second socket what the first was sent when the second opens while the first is closing", async () => {
        const sockets = drivableSockets();
        const { transport, losses } = await unanswered(sockets);
        try {
          await clock.tick(MEMORY_SOCKET_SILENCE_MS);
          // A socket whose peer has begun to close it, before its `close`.
          sockets.dials[0].readyState = DrivableWebSocket.CLOSING;
          sockets.dials[1].openConnection();
          await sockets.dials[1].whenSent(1);

          expect(sockets.dials[1].sent).toEqual(["hello"]);
          expect(losses).toEqual([]);
        } finally {
          // The closing socket's `close` arrives, which the transport's own
          // close would otherwise wait for.
          sockets.dials[0].close();
          await transport.close();
        }
      });

      it("writes a later send to the second socket once it is kept, and reports the loss when that write fails", async () => {
        const sockets = drivableSockets();
        const { transport, losses } = await unanswered(sockets);
        try {
          await clock.tick(MEMORY_SOCKET_SILENCE_MS);
          sockets.dials[1].openConnection();
          await sockets.dials[1].whenSent(1);
          sockets.dials[1].receive("hello.ok");
          await clock.settle();
          // The kept socket begins to close before its `close` arrives.
          sockets.dials[1].readyState = DrivableWebSocket.CLOSING;
          sockets.dials[1].send = () => {
            throw new Error("socket is closing");
          };

          const send = watch(transport.send("next"));
          await clock.settle();

          expect(send.error).toMatchObject({ message: "socket is closing" });
          expect(losses.map((loss) => loss?.message)).toEqual([
            "socket is closing",
          ]);
        } finally {
          await transport.close();
        }
      });

      it("receives from the second socket, and reports no loss, when the first closes before the second has opened", async () => {
        const sockets = drivableSockets();
        const { transport, losses, received } = await unanswered(sockets);
        try {
          await clock.tick(MEMORY_SOCKET_SILENCE_MS);
          sockets.dials[0].fail(new Error("connection reset"));
          sockets.dials[0].close();
          const next = transport.send("next");
          sockets.dials[1].openConnection();
          await sockets.dials[1].whenSent(1);
          sockets.dials[1].receive("hello.ok");
          await next;
          await clock.settle();

          expect(sockets.dials[1].sent).toEqual(["hello", "next"]);
          expect(received).toEqual(["hello.ok"]);
          expect(losses).toEqual([]);
        } finally {
          await transport.close();
        }
      });

      it("receives from the second socket, and reports no loss, when the first closes after the second was sent what it was", async () => {
        const sockets = drivableSockets();
        const { transport, losses, received } = await unanswered(sockets);
        try {
          await clock.tick(MEMORY_SOCKET_SILENCE_MS);
          sockets.dials[1].openConnection();
          await sockets.dials[1].whenSent(1);
          sockets.dials[0].close();
          sockets.dials[1].receive("hello.ok");
          await clock.settle();

          expect(sockets.dials[1].sent).toEqual(["hello"]);
          expect(received).toEqual(["hello.ok"]);
          expect(losses).toEqual([]);
        } finally {
          await transport.close();
        }
      });

      it("reports the loss, and closes both sockets, at `MEMORY_SOCKET_ABANDON_MS` from the first write", async () => {
        const sockets = drivableSockets();
        const { transport, losses } = await unanswered(sockets);
        try {
          await clock.tick(MEMORY_SOCKET_ABANDON_MS - 1);
          expect(losses).toEqual([]);

          await clock.tick(1);

          expect(losses.map((loss) => loss?.message)).toEqual([
            "Memory websocket did not answer its first frame within " +
            `${MEMORY_SOCKET_ABANDON_MS} ms`,
          ]);
          expect(sockets.dials.map((dial) => dial.readyState)).toEqual([
            DrivableWebSocket.CLOSED,
            DrivableWebSocket.CLOSED,
          ]);
        } finally {
          await transport.close();
        }
      });
    });

    it("keeps a socket that delivered a frame after its first write, and dials no other, however long it is silent afterwards", async () => {
      const sockets = drivableSockets();
      const { transport, losses, received } = observed(sockets);
      const send = transport.send("hello");
      try {
        sockets.dials[0].openConnection();
        await send;
        sockets.dials[0].receive("hello.ok");
        await clock.settle();

        await clock.tick(HOUR_MS);

        expect(received).toEqual(["hello.ok"]);
        expect(losses).toEqual([]);
        expect(sockets.dials.length).toBe(1);
        expect(transport.socketOpen).toBe(true);
      } finally {
        await transport.close();
      }
    });
  });

  describe("MemoryDialLimiter", () => {
    it("starts a host's next dial once as many sockets as the host may have opening have not opened for `MEMORY_SOCKET_SILENCE_MS`", async () => {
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
      const dialedLast = () =>
        sockets.dials.some((dial) =>
          new URL(dial.url).searchParams.get("space") ===
            String(MEMORY_DIALS_PER_HOST)
        );
      try {
        await clock.tick(MEMORY_SOCKET_SILENCE_MS - 1);
        expect(dialedLast()).toBe(false);

        await clock.tick(1);

        expect(dialedLast()).toBe(true);
      } finally {
        await Promise.all(transports.map((transport) => transport.close()));
        await Promise.all(sends);
      }
    });
  });
});
