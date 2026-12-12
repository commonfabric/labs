#!/usr/bin/env -S deno run -A

/**
 * Serves prefilled development sessions directly or through a loopback proxy.
 * Pass `--cache-assets` to serve the browser build at immutable URLs.
 */

// deno-lint-ignore no-external-import -- The shell handles the raw HTTP upgrade.
import { createServer, type IncomingMessage } from "node:http";
// deno-lint-ignore no-external-import -- HTTP upgrades expose the socket as a duplex.
import type { Duplex } from "node:stream";

import { parseArgs } from "@std/cli/parse-args";
import { dirname, join } from "@std/path";

import { prerenderWindow } from "../../ui/src/v2/test-utils/prerender.ts";
import { prepareShell, resolveFirst } from "../src/boot/assets.ts";
import { firstScreen } from "../src/boot/mod.ts";
import {
  encodeMessage,
  FrameWriter,
  MAX_FRAME_BYTES,
} from "../src/protocol/mod.ts";
import { developmentOrigins } from "./origins.ts";
import { openSession, type SessionSigners } from "./session.ts";
import { binarySocket, handshake } from "./ws-deflate.ts";

// Deno supplies origin headers through its extended socket constructor.
const LocalSocket = WebSocket as typeof WebSocket & {
  new (
    url: URL,
    options: { headers: HeadersInit; protocols: string[] },
  ): WebSocket;
};

/** Keeps each upstream in sequence until its one-use browser socket opens. */
function relay(upstream: WebSocket, remove: () => void) {
  const queued: Uint8Array[] = [];
  let waiting = 0;
  const cookie = "row=" + crypto.randomUUID();
  const expire = setTimeout(() => {
    remove();
    upstream.close();
  }, 30000);
  let peer: ReturnType<typeof binarySocket> | undefined;
  upstream.onmessage = (event) => {
    const bytes = new Uint8Array(event.data);
    if (peer) peer.send(bytes);
    else if (queued.length < 256 && waiting + bytes.length <= MAX_FRAME_BYTES) {
      queued.push(bytes);
      waiting += bytes.length;
    } else upstream.close();
  };
  upstream.onclose = () => {
    clearTimeout(expire);
    remove();
    peer?.close();
  };
  return {
    cookie,
    connect(request: Request, socket: Duplex) {
      const headers = request.headers;
      if (
        peer || upstream.readyState !== WebSocket.OPEN ||
        !headers.get("cookie")?.split(/;\s*/).includes(cookie)
      ) return new Response(null, { status: 403 });
      const upgrade = handshake(headers);
      if (!upgrade) return new Response(null, { status: 400 });
      clearTimeout(expire);
      remove();
      socket.once("close", () => upstream.close());
      socket.write(upgrade.response);
      peer = binarySocket(socket, upgrade.compress, (bytes) => {
        if (
          upstream.readyState !== WebSocket.OPEN ||
          upstream.bufferedAmount + bytes.length > MAX_FRAME_BYTES * 2
        ) return false;
        if (!(bytes.buffer instanceof ArrayBuffer)) return false;
        upstream.send(
          new Uint8Array(bytes.buffer, bytes.byteOffset, bytes.length),
        );
        return true;
      });
      for (const bytes of queued.splice(0)) peer.send(bytes);
    },
  };
}

/** Retains duplicate fields for exact authority and origin checks. */
function shellRequest(input: IncomingMessage) {
  if (input.method !== "GET" || !input.url?.startsWith("/")) return;
  const headers = new Headers();
  for (let i = 0; i < input.rawHeaders.length; i += 2) {
    headers.append(input.rawHeaders[i], input.rawHeaders[i + 1]);
  }
  const base = "http://127.0.0.1:" + input.socket.localPort;
  return new Request(base + input.url, { headers });
}

/** A development navigation selects a signer. Only its cookie can resume it. */
async function handler(
  native: string,
  dir: string,
  origins: ReadonlyMap<string, string>,
  cacheAssets: boolean,
  signers?: SessionSigners,
) {
  const authorities = new Set(origins.values());
  const { root, plans } = JSON.parse(
    await Deno.readTextFile(join(dir, "manifest.json")),
  );
  const assets = join(dir, "public");
  const bytes = await Deno.readFile(
    join(assets, "commonfabric_core_wasm.wasm"),
  );
  const module = await WebAssembly.compile(bytes);
  const shell = prepareShell(
    bytes,
    await Deno.readFile(join(assets, "worker.js")),
    await Deno.readFile(join(assets, "main.js")),
    cacheAssets,
  );
  // Instance columns belong to the compiler lock and are common to all sessions.
  const libraries: { hash: string; inputs: number[][] }[] = plans.slice(1);
  const columns = new FrameWriter("payload");
  if (libraries.length) {
    columns.list(libraries, ({ hash, inputs }) => {
      columns.bytes(Uint8Array.fromHex(hash));
      columns.list(inputs, (entry) => entry.forEach((n) => columns.u32(n)));
    });
    columns.u32(0);
  }
  const bindings = columns.finish();
  const sessions = new Map<string, ReturnType<typeof relay>>();
  return async (input: IncomingMessage, browser?: Duplex) => {
    const request = shellRequest(input);
    if (!request) return new Response(null, { status: 403 });
    const port = input.socket.localPort;
    const host = request.headers.get("host");
    const local = host === "127.0.0.1:" + port ||
      (port === 80 && host === "127.0.0.1");
    if (!host || (!local && !authorities.has(host))) {
      return new Response(null, { status: 403 });
    }
    const url = new URL(request.url);
    const asset = shell.assets.get(url.pathname);
    if (asset && !browser) return asset(request);
    if (url.pathname !== "/") {
      // A proxy can preserve Host or rewrite it to the listener. Only the
      // listener itself has an implicit HTTP origin.
      const origin = request.headers.get("origin");
      const allowed = origin &&
        (local
          ? origin === url.origin || origins.has(origin)
          : origins.get(origin) === host);
      if (!allowed || !browser) return new Response(null, { status: 403 });
      const session = sessions.get(url.pathname);
      if (!session) return new Response(null, { status: 404 });
      return session.connect(request, browser);
    }
    if (
      browser || request.headers.get("sec-fetch-mode") !== "navigate" ||
      request.headers.get("sec-fetch-dest") !== "document" ||
      !["none", "same-origin"].includes(
        request.headers.get("sec-fetch-site") ?? "",
      )
    ) {
      return new Response(null, { status: 403 });
    }
    const viewer = Number(url.searchParams.get("viewer"));
    const hash = url.searchParams.has("instance")
      ? plans[Number(url.searchParams.get("instance"))]?.hash
      : root;
    const headers = { Origin: native };
    const { frame, sub, socket, viewers } = await openSession(
      native,
      viewer,
      { hash },
      (url) => new LocalSocket(url, { headers, protocols: ["cf-row-v1"] }),
      headers,
      signers,
    );
    const generation = crypto.randomUUID();
    const live = "/live/" + generation;
    const session = relay(socket, () => sessions.delete(live));
    sessions.set(live, session);
    const window = prerenderWindow();
    try {
      const screen = await firstScreen(
        window.document as unknown as Document,
        generation,
        encodeMessage({ ...sub, includeChanges: true }),
        await resolveFirst(frame, module, bindings),
      );
      const response = shell.response(screen, {
        generation,
        live,
        viewer,
        viewers,
        localEditors: hash === root ? plans[0].localEditors : undefined,
      });
      response.headers.set(
        "set-cookie",
        session.cookie + "; HttpOnly; SameSite=Strict; Max-Age=30; Path=" +
          live,
      );
      return response;
    } catch (error) {
      socket.close();
      throw error;
    } finally {
      await window.happyDOM.close();
    }
  };
}

/** Prefers an executable release build unless the fixture selects its own server. */
function nativeServer() {
  const override = Deno.env.get("ROW_FIXTURE_SERVER");
  if (override !== undefined) return override;
  const target = new URL("../../core/target/", import.meta.url);
  const release = new URL("release/commonfabric-row-server", target);
  try {
    const info = Deno.statSync(release);
    if (info.isFile && (info.mode === null || (info.mode & 0o111) !== 0)) {
      return release;
    }
  } catch (error) {
    if (!(error instanceof Deno.errors.NotFound)) throw error;
  }
  return new URL("debug/commonfabric-row-server", target);
}

/** Reserves the configured port for the shell and keeps the native port private. */
export async function serve(signers?: SessionSigners) {
  const args = parseArgs(Deno.args, {
    string: ["dev-origin", "dev-principals", "_"],
    collect: ["dev-origin"],
    boolean: ["cache-assets"],
    unknown(arg) {
      if (arg.startsWith("-")) throw new Error("Unknown shell option.");
      return true;
    },
  });
  const [path] = args._;
  if (!path || args._.length !== 1) {
    throw new Error("Expected one config path.");
  }
  const { dev_origins, ...config } = JSON.parse(await Deno.readTextFile(path));
  const origins = developmentOrigins(args["dev-origin"], dev_origins);
  const principals = args["dev-principals"];
  const match = typeof config.listen === "string" &&
    /^127\.0\.0\.1:(\d+)$/.exec(config.listen);
  if (!match || Number(match[1]) > 65535) {
    throw new Error("Expected a loopback listener");
  }
  const local = await Deno.makeTempFile();
  await Deno.writeTextFile(
    local,
    JSON.stringify({ ...config, listen: "127.0.0.1:0" }),
  );
  const child = new Deno.Command(
    nativeServer(),
    {
      args: principals === undefined
        ? [local]
        : ["--dev-principals", principals, local],
      stderr: "piped",
    },
  ).spawn();
  let running = true;
  child.status.then(() => {
    running = false;
  });
  const stop = () => {
    if (running) child.kill("SIGTERM");
  };
  Deno.addSignalListener("SIGTERM", stop);
  Deno.addSignalListener("SIGINT", stop);
  const ready = Promise.withResolvers<string>();
  let listening = false;
  let log = "";
  const drain = child.stderr.pipeThrough(new TextDecoderStream()).pipeTo(
    new WritableStream({
      write(chunk) {
        if (listening) {
          console.error(chunk.trimEnd());
          return;
        }
        log += chunk;
        const address = log.match(/listening on (127\.0\.0\.1:\d+)\n/);
        if (address) {
          listening = true;
          ready.resolve("http://" + address[1]);
        }
      },
      close() {
        ready.reject(new Error(log));
      },
    }),
  );
  try {
    const handle = await handler(
      await ready.promise,
      dirname(path),
      origins,
      args["cache-assets"],
      signers,
    );
    const server = createServer(async (input, output) => {
      try {
        const response = (await handle(input))!;
        const body = await response.bytes();
        output.writeHead(response.status, Object.fromEntries(response.headers));
        output.end(body);
      } catch (error) {
        console.error(error);
        output.writeHead(500).end();
      }
    });
    server.on("upgrade", async (input, socket, head) => {
      socket.on("error", () => socket.destroy());
      try {
        if (head.length) socket.unshift(head);
        const denied = await handle(input, socket);
        if (denied) {
          socket.end(
            "HTTP/1.1 " + denied.status + " Rejected\r\n" +
              "Connection: close\r\nContent-Length: 0\r\n\r\n",
          );
        }
      } catch (error) {
        console.error(error);
        socket.destroy();
      }
    });
    server.on("error", (error) => {
      console.error(error);
      Deno.exitCode = 1;
      stop();
    });
    server.listen(Number(match[1]), "127.0.0.1", () => {
      const address = server.address();
      if (address && typeof address === "object") {
        console.error("Row shell listening on 127.0.0.1:" + address.port);
      }
    });
    await child.status;
    server.close();
  } finally {
    stop();
    await Promise.all([child.status, drain, Deno.remove(local)]);
  }
}

if (import.meta.main) await serve();
