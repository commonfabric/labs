/** Observes complete WebSocket messages and forwards the shell's HTTP traffic. */

import { upgradeMemoryWebSocket } from "@commonfabric/memory/v2/websocket-upgrade";

interface Frame {
  connection: number;
  direction: "up" | "down";
  data: string | ArrayBuffer;
  at: number;
}

/** The relay forwards each frame unchanged over the delayed upstream socket. */
export class WireRelay {
  #http: Deno.HttpServer<Deno.NetAddr>;
  #lifetime = new AbortController();
  #sockets = new Set<WebSocket>();
  #nextSocket = 0;

  constructor(
    target: URL,
    observe: (frame: Frame) => void,
  ) {
    this.#http = Deno.serve({
      hostname: "127.0.0.1",
      port: 0,
      onListen: () => {},
      signal: this.#lifetime.signal,
    }, (request) => {
      const incoming = new URL(request.url);
      const url = new URL(incoming.pathname + incoming.search, target);
      if (request.headers.get("upgrade")?.toLowerCase() !== "websocket") {
        const forwarded = new Request(url, request);
        forwarded.headers.delete("host");
        return fetch(forwarded, { redirect: "manual" });
      }
      url.protocol = "ws:";
      const { socket, response } = upgradeMemoryWebSocket(request);
      const server = new WebSocket(url);
      const connection = ++this.#nextSocket;
      const ready = Promise.withResolvers<void>();
      server.addEventListener("open", () => ready.resolve(), { once: true });
      server.addEventListener("close", () => ready.resolve(), { once: true });
      for (
        const [from, to, direction] of [
          [socket, server, "up"],
          [server, socket, "down"],
        ] as const
      ) {
        this.#sockets.add(from);
        from.binaryType = "arraybuffer";
        from.addEventListener("message", (message) => {
          const data = message.data;
          if (typeof data !== "string" && !(data instanceof ArrayBuffer)) {
            return;
          }
          const at = performance.now();
          void ready.promise.then(() => {
            if (to.readyState !== WebSocket.OPEN) return;
            to.send(data);
            observe({ connection, direction, data, at });
          });
        });
        from.addEventListener("close", () => {
          this.#sockets.delete(from);
          if (to.readyState < WebSocket.CLOSING) to.close();
        }, { once: true });
      }
      return response;
    });
  }

  get url(): URL {
    return new URL(`http://127.0.0.1:${this.#http.addr.port}/`);
  }

  async close(): Promise<void> {
    for (const socket of this.#sockets) {
      if (socket.readyState < WebSocket.CLOSING) socket.close();
    }
    this.#lifetime.abort();
    await this.#http.finished;
  }
}
