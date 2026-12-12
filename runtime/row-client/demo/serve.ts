#!/usr/bin/env -S deno run -A

/** Serves prefilled development sessions directly or through a loopback proxy. */

import { parseArgs } from "@std/cli/parse-args";
import { dirname, join } from "@std/path";

import { prerenderWindow } from "../../ui/src/v2/test-utils/prerender.ts";
import { resolveFirst, shellResponse } from "../src/boot/assets.ts";
import { firstScreen } from "../src/boot/mod.ts";
import {
  decodeServerMessage,
  encodeMessage,
  FrameWriter,
} from "../src/protocol/mod.ts";
import { developmentOrigins } from "./origins.ts";
import { openSession } from "./session.ts";

// Deno supplies origin headers through its extended socket constructor.
const LocalSocket = WebSocket as typeof WebSocket & {
  new (
    url: URL,
    options: { headers: HeadersInit; protocols: string[] },
  ): WebSocket;
};

/** Keeps each upstream in sequence until its one-use browser socket opens. */
function relay(upstream: WebSocket, remove: () => void) {
  const queued: ArrayBuffer[] = [];
  const cookie = "row=" + crypto.randomUUID();
  const expire = setTimeout(() => upstream.close(), 30000);
  let peer: WebSocket | undefined;
  upstream.onmessage = (event) => {
    if (peer?.readyState === WebSocket.OPEN) peer.send(event.data);
    else if (queued.length < 256) queued.push(event.data);
    else upstream.close();
  };
  upstream.onclose = () => {
    clearTimeout(expire);
    remove();
    peer?.close();
  };
  return {
    cookie,
    connect(request: Request) {
      if (
        peer || !request.headers.get("cookie")?.split("; ").includes(cookie) ||
        request.headers.get("upgrade")?.toLowerCase() !== "websocket"
      ) return new Response(null, { status: 403 });
      const { socket, response } = Deno.upgradeWebSocket(request);
      peer = socket;
      socket.binaryType = "arraybuffer";
      socket.onopen = () => {
        clearTimeout(expire);
        for (const bytes of queued.splice(0)) socket.send(bytes);
      };
      socket.onmessage = (event) => upstream.send(event.data);
      socket.onclose = () => upstream.close();
      return response;
    },
  };
}

/** A development navigation selects a signer. Only its cookie can resume it. */
async function handler(
  native: string,
  dir: string,
  origins: ReadonlyMap<string, string>,
) {
  const authorities = new Set(origins.values());
  const { root, plans } = JSON.parse(
    await Deno.readTextFile(join(dir, "manifest.json")),
  );
  const assets = join(dir, "public");
  const bytes = await Deno.readFile(
    join(assets, "commonfabric_core_wasm.wasm"),
  );
  const wasm = bytes.toBase64();
  const module = await WebAssembly.compile(bytes);
  const worker = (await Deno.readFile(join(assets, "worker.js"))).toBase64();
  const js = await Deno.readTextFile(join(assets, "main.js"));
  const sessions = new Map<string, ReturnType<typeof relay>>();
  return async (request: Request, port: number) => {
    const host = request.headers.get("host");
    const local = host === "127.0.0.1:" + port ||
      (port === 80 && host === "127.0.0.1");
    if (
      !host || (!local && !authorities.has(host)) || request.method !== "GET"
    ) {
      return new Response(null, { status: 403 });
    }
    const url = new URL(request.url);
    if (url.pathname !== "/") {
      // A proxy can preserve Host or rewrite it to the listener. Only the
      // listener itself has an implicit HTTP origin.
      const origin = request.headers.get("origin");
      const allowed = origin &&
        (local
          ? origin === url.origin || origins.has(origin)
          : origins.get(origin) === host);
      if (!allowed) return new Response(null, { status: 403 });
      return sessions.get(url.pathname)?.connect(request) ??
        new Response(null, { status: 404 });
    }
    if (
      request.headers.get("sec-fetch-mode") !== "navigate" ||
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
    );
    const first = decodeServerMessage(frame);
    if (first.kind !== "first") throw new Error("Expected first delivery");
    // Instance columns are compiler lock metadata, outside executable bytes.
    const metadata = new FrameWriter("payload");
    metadata.bytes(first.identifiers);
    const libraries: { hash: string; inputs: number[][] }[] = plans.slice(1);
    if (libraries.length) {
      metadata.list(libraries, ({ hash, inputs }) => {
        metadata.bytes(Uint8Array.fromHex(hash));
        metadata.list(inputs, (entry) => entry.forEach((n) => metadata.u32(n)));
      });
      metadata.u32(0);
    }
    const initial = encodeMessage({
      ...first,
      identifiers: metadata.finish(),
    });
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
        await resolveFirst(initial, module),
      );
      const response = shellResponse(screen, {
        generation,
        live,
        viewer,
        viewers,
        wasm,
        worker,
      }, js);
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

/** Reserves the configured port for the shell and keeps the native port private. */
async function serve() {
  const args = parseArgs(Deno.args, {
    string: ["dev-origin", "dev-principals", "_"],
    collect: ["dev-origin"],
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
    Deno.env.get("ROW_FIXTURE_SERVER") ??
      new URL(
        "../../core/target/debug/commonfabric-row-server",
        import.meta.url,
      ),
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
    const handle = await handler(await ready.promise, dirname(path), origins);
    const server = Deno.serve({
      hostname: "127.0.0.1",
      port: Number(match[1]),
      onListen: ({ port }) =>
        console.error("Row shell listening on 127.0.0.1:" + port),
    }, (request): Promise<Response> => handle(request, server.addr.port));
    await child.status;
    await server.shutdown();
  } finally {
    stop();
    await Promise.all([child.status, drain, Deno.remove(local)]);
  }
}

await serve();
