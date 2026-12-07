import { describeFailure } from "@commonfabric/js-values/describe-failure";
import {
  encodeMemoryBoundary,
  getMemoryProtocolFlags,
  type ServerMessage,
} from "@commonfabric/memory/v2";
import {
  type EncodedMemoryMessage,
  encodeMemoryCompressionControlMessage,
  isMemoryMessageFrame,
  MAX_DECOMPRESSED_MEMORY_MESSAGE_BYTES,
  MemoryMessageCompressionChannel,
  type MemoryMessageFrame,
  memoryMessageFrameBytes,
  parseMemoryCompressionControlMessage,
} from "@commonfabric/memory/v2/message-compression";
import * as MemoryServer from "@commonfabric/memory/v2/server";
import { upgradeMemoryWebSocket } from "@commonfabric/memory/v2/websocket-upgrade";
import { getLogger } from "@commonfabric/logger";

import type * as Routes from "./memory.routes.ts";
import { formatMemWriteTrace } from "./memwrite-trace.ts";
import type { AppRouteHandler } from "@/lib/types.ts";
import { createSpan } from "@/middlewares/opentelemetry.ts";
import { memoryServer } from "@/routes/storage/memory.ts";

type NegotiatedSocketHandlers = {
  onMessage: (message: MemoryMessageFrame) => void;
  onClose?: () => void;
  onError?: (error: Error) => void;
};

type NegotiationOptions = {
  maxBufferedBytes?: number;
};

const NEGOTIATION_BUFFER_MAX_BYTES = 1_048_576;

/**
 * Helper for `bufferTextMessagesUntilNegotiated()`, which builds the error to
 * report for a socket `error` event. Deno states why a socket failed only on
 * the event: an `ErrorEvent` whose message names the cause, such as
 * `Unexpected EOF` for a peer that left without a close frame, and whose
 * `.error` holds that failure as an `Error`. `summary` leads the message
 * whatever the cause, so a search for it finds every such failure.
 */
const socketFailureError = (summary: string, event: Event): Error => {
  if (!(event instanceof ErrorEvent)) {
    return new Error(summary);
  }
  const message = event.message === ""
    ? summary
    : `${summary}: ${event.message}`;
  const cause = event.error;
  return new Error(message, cause === undefined ? undefined : { cause });
};

export const bufferTextMessagesUntilNegotiated = (
  socket: WebSocket,
  options: NegotiationOptions = {},
): {
  firstMessage: Promise<string | undefined>;
  handoff: (handlers: NegotiatedSocketHandlers) => void;
  dispose: () => void;
} => {
  const maxBufferedBytes = options.maxBufferedBytes ??
    NEGOTIATION_BUFFER_MAX_BYTES;
  socket.binaryType = "arraybuffer";
  let settled = false;
  let bufferedMessages: MemoryMessageFrame[] = [];
  let bufferedBytes = 0;
  let cleanup = () => {};
  let handlers: NegotiatedSocketHandlers | null = null;
  let negotiationError: Error | null = null;

  const forwardMessage = (message: MemoryMessageFrame) => {
    if (handlers === null) {
      if (negotiationError !== null) {
        return;
      }
      const messageBytes = memoryMessageFrameBytes(message);
      if (bufferedBytes + messageBytes > maxBufferedBytes) {
        negotiationError = new Error(
          "Memory websocket negotiation buffer exceeded",
        );
        bufferedMessages = [];
        bufferedBytes = 0;
        try {
          socket.close(1009, negotiationError.message);
        } catch {
          // Ignore close races with the peer.
        }
        return;
      }
      bufferedBytes += messageBytes;
      bufferedMessages.push(message);
      return;
    }
    handlers.onMessage(message);
  };

  const firstMessage = new Promise<string | undefined>((resolve, reject) => {
    const onMessage = (event: MessageEvent) => {
      const frame = event.data;
      if (
        !isMemoryMessageFrame(frame) || (!settled && typeof frame !== "string")
      ) {
        const error = new Error(
          settled
            ? "Memory websocket expects text or binary frames"
            : "Memory websocket expects text before negotiation",
        );
        if (!settled) {
          cleanup();
          reject(error);
        } else {
          handlers?.onError?.(error);
        }
        return;
      }

      if (!settled) {
        settled = true;
        resolve(frame as string);
        return;
      }

      forwardMessage(frame);
    };

    const onClose = () => {
      cleanup();
      if (!settled) {
        settled = true;
        resolve(undefined);
        return;
      }
      handlers?.onClose?.();
    };

    const onError = (event: Event) => {
      cleanup();
      if (!settled) {
        reject(
          socketFailureError(
            "Memory websocket failed before negotiation",
            event,
          ),
        );
        return;
      }
      handlers?.onError?.(
        socketFailureError("Memory websocket receive failure", event),
      );
    };

    cleanup = () => {
      socket.removeEventListener("message", onMessage);
      socket.removeEventListener("close", onClose);
      socket.removeEventListener("error", onError);
    };

    socket.addEventListener("message", onMessage);
    socket.addEventListener("close", onClose, { once: true });
    socket.addEventListener("error", onError, { once: true });
  });

  return {
    firstMessage,
    handoff(nextHandlers) {
      handlers = nextHandlers;
      if (negotiationError !== null) {
        nextHandlers.onError?.(negotiationError);
        return;
      }
      const queued = bufferedMessages;
      bufferedMessages = [];
      bufferedBytes = 0;
      for (const message of queued) {
        nextHandlers.onMessage(message);
      }
    },
    dispose: cleanup,
  };
};

// Per-connection ordinal for the gated `CF_DEBUG_MEMORY_WRITES` trace. Each
// WebSocket connection is one client, so tagging every `[memwrite]` line with
// this `c=<n>` attributes a write storm to specific clients. See
// `memwrite-trace.ts`.
let memwriteConnSeq = 0;

const frameSizeLogger = getLogger("memory-socket", {
  enabled: true,
  level: "warn",
});

// Deno's own WebSocket client rejects a wire frame over 64 MiB ("Frame too
// large") and closes the connection. The Deno memory client no longer uses it:
// it opens its socket with `ws` and no frame cap (`maxPayload: 0`, in
// `memory-socket.deno.ts`), but an older client still has the cap. Warning at a
// quarter of it surfaces uncompressed or poorly-compressing payload growth
// while every client still loads (labs#6319).
const OUTBOUND_FRAME_WARN_BYTES = 16 * 1024 * 1024;

export const warnOnOversizedOutboundFrame = (
  frame: EncodedMemoryMessage,
  message: unknown,
  warnBytes: number = OUTBOUND_FRAME_WARN_BYTES,
  warn: (key: string, lazyArgs: () => unknown[]) => void = (key, lazyArgs) =>
    frameSizeLogger.warn(key, lazyArgs),
): void => {
  if (typeof frame === "string" && frame.length * 3 <= warnBytes) {
    return;
  }
  const frameBytes = memoryMessageFrameBytes(frame);
  if (frameBytes <= warnBytes) {
    return;
  }
  warn("oversized-outbound-frame", () => [
    "outbound memory frame at",
    frameBytes,
    "bytes approaches the 64 MiB client cap;",
    "type:",
    (message as { type?: string }).type ?? "unknown",
    "space:",
    (message as { space?: string }).space ?? "unknown",
  ]);
};

/** The bounds a memory server splits a sync to (`Server.connect()`). */
type SyncPartLimits = NonNullable<
  Parameters<MemoryServer.Server["connect"]>[1]
>;

/**
 * The bounds a sync sent on a memory socket is split to, for a client that
 * takes a sync in parts (`syncPartsV1`); a client that does not is sent every
 * sync whole, as before.
 *
 * A sync goes whole up to `whole`, the largest message the compression
 * encoder still compresses (`MAX_DECOMPRESSED_MEMORY_MESSAGE_BYTES`, in the
 * same UTF-8 bytes): past that the encoder sends text, and the frame grows
 * several times over at once. One longer is split into parts of at most `bytes`, each
 * compressed on its own, and a sync too long for the engine to encode whole
 * still goes, in parts. Splitting costs the server two more passes over the
 * entries, one to measure them and one to prepare and encode each part, so a
 * sync that would go compressed whole is never split.
 */
export const MEMORY_SOCKET_SYNC_PARTS: SyncPartLimits = {
  bytes: 32 * 1024 * 1024,
  values: null,
  whole: MAX_DECOMPRESSED_MEMORY_MESSAGE_BYTES,
};

/** The part of a memory server that a socket's pipeline talks to. */
export interface MemorySocketServer {
  /** The server's options; the write trace reads its slot limit. */
  readonly options?: { readonly untrustedMessageSlots?: number };
  connect(
    send: (message: ServerMessage, payload?: string) => void,
    syncParts?: SyncPartLimits,
  ): {
    readonly id: string;
    receive(payload: string): Promise<void>;
    close(): void;
  };
}

export const attachMemorySocketPipeline = (
  socket: WebSocket,
  negotiation: ReturnType<typeof bufferTextMessagesUntilNegotiated>,
  firstMessage: string,
  server: MemorySocketServer = memoryServer,
): boolean => {
  const parsedFirstMessage = MemoryServer.parseClientMessage(firstMessage);
  if (parsedFirstMessage === null) {
    return false;
  }
  const helloReceived = parsedFirstMessage.type === "hello";
  const compressionNegotiated = parsedFirstMessage.type === "hello" &&
    parsedFirstMessage.flags.messageCompressionV1 === true &&
    getMemoryProtocolFlags().messageCompressionV1;

  const safeSocketClose = (code: number, reason: string) => {
    if (
      socket.readyState === WebSocket.CLOSING ||
      socket.readyState === WebSocket.CLOSED
    ) {
      return;
    }
    try {
      socket.close(code, reason);
    } catch {
      // Ignore close races with the peer.
    }
  };
  let closed = false;
  const channel = new MemoryMessageCompressionChannel(
    (frame) => {
      if (socket.readyState === WebSocket.OPEN) {
        socket.send(frame);
      }
    },
    (error) => {
      // A close ends every session on the connection, mid-resume or not, and
      // the client sees only the close; the cause is recorded here.
      console.error(
        "memory websocket: closing the connection after a frame failure",
        error,
      );
      safeSocketClose(1011, "Memory websocket message failure");
      closeConnection();
    },
  );
  const connection = server.connect((message, payload) => {
    // A message the server encoded to measure it against its bounds comes
    // with that encoding, which is sent as it is rather than made again.
    const encoded = payload ?? encodeMemoryBoundary(message);
    channel.send(
      encoded,
      (frame) => warnOnOversizedOutboundFrame(frame, message),
    );
    if (compressionNegotiated && message.type === "hello.ok") {
      channel.enable();
    }
  }, MEMORY_SOCKET_SYNC_PARTS);
  function closeConnection(): void {
    if (closed) return;
    closed = true;
    channel.close();
    connection.close();
  }

  // Gated diagnostic write trace (off by default). `CF_DEBUG_MEMORY_WRITES=1`
  // logs one `[memwrite]` line per received op, tagged with this connection's
  // `c=<n>` so a write storm can be attributed to specific clients;
  // `CF_DEBUG_MEMORY_WRITE_VALUES=1` additionally dumps raw values (avoid on
  // real data — see memwrite-trace.ts).
  const debugMemWrites = Deno.env.get("CF_DEBUG_MEMORY_WRITES") === "1";
  const debugMemWriteValues =
    Deno.env.get("CF_DEBUG_MEMORY_WRITE_VALUES") === "1";
  const memConnId = debugMemWrites ? ++memwriteConnSeq : 0;
  const logMemWrites = (payload: string): void => {
    if (!debugMemWrites) return;
    try {
      // Observation only: receive() owns capability admission. Expand metadata
      // here so compact and inline requests produce the same diagnostic.
      // Under the server's own slot limit, so that a commit it admits under
      // a raised one is traced as well.
      const parsed = MemoryServer.parseClientMessage(payload, {
        commitLabelTableV1: true,
        groupedCommitReadsV1: true,
        slotLimit: server.options?.untrustedMessageSlots,
      });
      if (parsed?.type !== "transact") return;
      for (const op of parsed.commit.operations) {
        console.error(
          formatMemWriteTrace(op, memConnId, debugMemWriteValues),
        );
      }
    } catch {
      // Logging only.
    }
  };

  void (async () => {
    try {
      await connection.receive(firstMessage);
      logMemWrites(firstMessage);
      negotiation.handoff({
        onMessage(message) {
          if (!compressionNegotiated && typeof message !== "string") {
            safeSocketClose(
              1003,
              "Memory websocket expects text without compression negotiation",
            );
            closeConnection();
            return;
          }
          channel.receive(message, (payload) => {
            const control = parseMemoryCompressionControlMessage(payload);
            if (control && helloReceived) {
              const enabled = compressionNegotiated && control.enabled;
              channel.setSendCompressionEnabled(enabled);
              channel.send(encodeMemoryCompressionControlMessage({
                requestId: control.requestId,
                enabled,
              }));
              return;
            }
            // The connection takes the frame's place in its turn order as
            // it is handed over, so the handling is not waited for: waiting
            // would hold every later frame behind this one, whichever
            // spaces they name.
            connection.receive(payload).catch((error) => {
              console.error(
                `memory websocket: closing connection ${connection.id} ` +
                  "after a frame its server could not handle",
                error,
              );
              safeSocketClose(1011, "Memory websocket message failure");
              closeConnection();
            });
            logMemWrites(payload);
          });
        },
        onClose: closeConnection,
        onError(error) {
          console.error(
            `memory websocket: closing connection ${connection.id} after ` +
              "its socket failed",
            error,
          );
          safeSocketClose(
            error.message.startsWith("Memory websocket expects") ? 1003 : 1011,
            error.message,
          );
          closeConnection();
        },
      });
    } catch (error) {
      console.error(
        `memory websocket: closing connection ${connection.id} after its ` +
          "first frame failed",
        error,
      );
      safeSocketClose(1011, "Memory websocket setup failure");
      closeConnection();
    }
  })();

  return true;
};

/**
 * Waits for the first frame on an upgraded `socket`, then attaches the memory
 * pipeline when that frame is a memory protocol message, and closes the socket
 * with 1002 when it is not. A setup that fails, a socket failing before its
 * first frame among them, is logged with its cause and closes the socket with
 * 1011 if it is still open. A socket closed without an error before its first
 * frame is not a failure, and is not logged. The returned promise never
 * rejects. `server` is the memory server the pipeline connects to.
 */
export const setUpMemorySocket = (
  socket: WebSocket,
  server: MemorySocketServer = memoryServer,
): Promise<void> =>
  createSpan("memory.socket.setup", async (setupSpan) => {
    const negotiation = bufferTextMessagesUntilNegotiated(socket);
    const firstMessage = await negotiation.firstMessage;
    if (firstMessage === undefined) {
      negotiation.dispose();
      setupSpan.setAttribute("socket.setup", "closed-before-message");
      return;
    }

    if (attachMemorySocketPipeline(socket, negotiation, firstMessage, server)) {
      setupSpan.setAttribute("socket.setup", "memory");
      return;
    }

    negotiation.dispose();
    setupSpan.setAttribute("socket.setup", "unsupported-protocol");
    if (socket.readyState === WebSocket.OPEN) {
      socket.close(1002, "Memory websocket expects memory protocol");
    }
  }).catch((error) => {
    console.error("memory websocket: setup failed", error);
    if (socket.readyState === WebSocket.OPEN) {
      try {
        socket.close(1011, "Memory websocket setup failure");
      } catch {
        // Ignore close races with the peer.
      }
    }
  });

export const subscribe: AppRouteHandler<typeof Routes.subscribe> = (c) => {
  return createSpan("memory.subscribe", (span) => {
    try {
      span.setAttribute("memory.operation", "subscribe");

      const { socket, response } = upgradeMemoryWebSocket(c.req.raw);
      span.setAttribute("websocket.upgrade", "success");

      void setUpMemorySocket(socket);

      return response;
    } catch (error) {
      span.setAttribute("memory.status", "exception");
      span.setAttribute(
        "error.message",
        describeFailure(error),
      );
      span.setAttribute(
        "error.type",
        error instanceof Error ? error.name : "UnknownError",
      );
      throw error;
    }
  });
};
