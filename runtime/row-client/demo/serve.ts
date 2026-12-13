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
import { dirname, fromFileUrl, join, resolve } from "@std/path";

import { sha256 } from "@commonfabric/content-hash";

import { prerenderWindow } from "../../ui/src/v2/test-utils/prerender.ts";
import { buildFixture } from "../scripts/native-fixture.ts";
import { prepareShell, resolveFirst } from "../src/boot/assets.ts";
import { firstScreen } from "../src/boot/mod.ts";
import { encodeMessage, MAX_FRAME_BYTES } from "../src/protocol/mod.ts";
import { developmentOrigins } from "./origins.ts";
import { openSession, type SessionSigners } from "./session.ts";
import { spaceIndex, spaceRoutes } from "./space.ts";
import { binarySocket, handshake } from "./ws-deflate.ts";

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

/** Reads only the public resources shared by all routes on this listener. */
async function browserBuild(dir: string) {
  const read = (name: string) => Deno.readFile(join(dir, "public", name));
  return await Promise.all([
    read("commonfabric_core_wasm.wasm"),
    read("worker.js"),
    read("main.js"),
  ]);
}

/** Requires one consistent browser build before starting any database. */
async function sharedBuild(routes: readonly { dir: string }[]) {
  const build = await browserBuild(routes[0].dir);
  if (routes.length === 1) return build;
  const hashes = build.map((bytes) => sha256(bytes).toHex());
  for (const { dir } of routes.slice(1)) {
    const other = await browserBuild(dir);
    if (other.some((bytes, i) => sha256(bytes).toHex() !== hashes[i])) {
      throw new Error("Rebuild all instances with the same browser assets.");
    }
  }
  return build;
}

/** Reads the root and its dependencies in compiler order. */
async function manifest(dir: string) {
  const { root, plans } = JSON.parse(
    await Deno.readTextFile(join(dir, "manifest.json")),
  );
  return { root, plans };
}

/** A development navigation selects a signer. Only its cookie can resume it. */
async function handler(
  routes: {
    path: string;
    name: string;
    dir: string;
    native: string | string[];
  }[],
  build: Awaited<ReturnType<typeof browserBuild>>,
  origins: ReadonlyMap<string, string>,
  cacheAssets: boolean,
  space: string | undefined,
  viewerCount: number,
  signers?: SessionSigners,
) {
  const authorities = new Set(origins.values());
  const module = await WebAssembly.compile(build[0]);
  const shell = prepareShell(...build, cacheAssets);
  const installed = new Map(
    await Promise.all(routes.map(async (route) =>
      [
        route.path,
        { ...await manifest(route.dir), native: route.native },
      ] as const
    )),
  );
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
    if (browser) {
      // A proxy can preserve Host or rewrite it to the listener. Only the
      // listener itself has an implicit HTTP origin.
      const origin = request.headers.get("origin");
      const allowed = origin &&
        (local
          ? origin === url.origin || origins.has(origin)
          : origins.get(origin) === host);
      if (!allowed) return new Response(null, { status: 403 });
      const session = sessions.get(url.pathname);
      if (!session) return new Response(null, { status: 404 });
      return session.connect(request, browser);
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
    if (space) {
      if (
        !Number.isInteger(viewer) || viewer < 0 || viewer >= viewerCount ||
        url.searchParams.has("instance")
      ) {
        return new Response(null, { status: 400 });
      }
      if (url.pathname === "/") {
        return spaceIndex(space, routes, viewerCount, viewer);
      }
    }
    const route = installed.get(url.pathname);
    if (!route) return new Response(null, { status: 404 });
    const { native, root, plans } = route;
    const index = Number(url.searchParams.get("instance"));
    if (!Number.isSafeInteger(index) || index < 0) {
      return new Response(null, { status: 400 });
    }
    const origin = Array.isArray(native) ? native[viewer] : native;
    const headers = { Origin: new URL(origin).origin };
    const LocalSocket = WebSocket as typeof WebSocket & {
      new (
        url: URL,
        options: { headers: HeadersInit; protocols: string[] },
      ): WebSocket;
    };
    const { frame, planHash, sub, socket, viewers } = await openSession(
      origin,
      viewer,
      {
        index,
        root: plans.find((plan: { hash: string }) => plan.hash === root),
      },
      (url) => new LocalSocket(url, { headers, protocols: ["cf-row-v1"] }),
      headers,
      signers,
    );
    const generation = crypto.randomUUID();
    const live = (space ? url.pathname : "") + "/live/" + generation;
    const session = relay(socket, () => sessions.delete(live));
    sessions.set(live, session);
    const window = prerenderWindow();
    try {
      const screen = await firstScreen(
        window.document as unknown as Document,
        generation,
        encodeMessage({ ...sub, includeChanges: true }),
        await resolveFirst(frame, module),
      );
      const response = shell.response(screen, {
        generation,
        live,
        viewer,
        viewers,
        localEditors: planHash === root ? plans[0].localEditors : undefined,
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

/** Keeps each native listener private and ties its lifetime to the shell. */
async function startNative(
  resources: AsyncDisposableStack,
  config: object,
  principals: string | undefined,
  command: string | URL,
) {
  const local = await Deno.makeTempFile();
  resources.defer(() => Deno.remove(local));
  await Deno.writeTextFile(
    local,
    JSON.stringify({ ...config, listen: "127.0.0.1:0" }),
  );
  const child = new Deno.Command(
    command,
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
  resources.defer(async () => {
    stop();
    await Promise.all([child.status, drain]);
  });
  return { native: await ready.promise, status: child.status };
}

/** Reserves the configured port for the shell and keeps the native port private. */
export async function serve(signers?: SessionSigners, argv = Deno.args) {
  const args = parseArgs(argv, {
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
  const multi = Object.hasOwn(config, "instances");
  const routes = multi
    ? spaceRoutes(dirname(path), config.space, config.instances)
    : [{ path: "/", name: "", dir: dirname(path), fixture: false }];
  const count = signers?.viewers.length ?? Number(principals ?? 2);
  if (multi && (!Number.isInteger(count) || count < 1 || count > 64)) {
    throw new Error("Expected between 1 and 64 development viewers.");
  }
  const home = config.home_root;
  if (home !== undefined) {
    if (!multi || signers || typeof home !== "string" || !home) {
      throw new Error(
        "Expected a home root directory for a development space.",
      );
    }
    routes.push({
      path: "/home",
      name: "My home",
      dir: resolve(dirname(path), home),
      fixture: false,
    });
  }
  const build = await sharedBuild(routes);
  await using resources = new AsyncDisposableStack();
  const shutdown = Promise.withResolvers<void>();
  const stop = () => shutdown.resolve();
  for (const signal of ["SIGTERM", "SIGINT"] as const) {
    Deno.addSignalListener(signal, stop);
    resources.defer(() => Deno.removeSignalListener(signal, stop));
  }
  let fixture: { dir: string; command: string } | undefined;
  if (home || routes.some((route) => route.fixture)) {
    if (count !== 2 || signers) {
      throw new Error("Fixtures require two development viewers.");
    }
    const dir = await Deno.makeTempDir();
    resources.defer(() => Deno.remove(dir, { recursive: true }));
    const loader = await buildFixture(
      dir,
      fromFileUrl(new URL("./fixtures.rs", import.meta.url)),
    );
    fixture = { dir, command: loader.fixture };
  }
  const running = [];
  const installations = [];
  const databases = new Set<string>();
  for (const [index, route] of routes.entries()) {
    const settings = multi
      ? JSON.parse(await Deno.readTextFile(join(route.dir, "server.json")))
      : config;
    if (route.fixture && fixture) {
      // Seeded rows refer to the ephemeral signers of this launch.
      const template = settings.fixture_template;
      settings.database = join(fixture.dir, index + ".db");
      if (template) await Deno.copyFile(template, settings.database);
    }
    if (multi) {
      const database = resolve(settings.database);
      if (databases.has(database)) {
        throw new Error("Each instance needs its own database.");
      }
      databases.add(database);
    }
    // Only the outer shell accepts proxy origins.
    delete settings.dev_origins;
    if (home && fixture) {
      const { root, plans } = await manifest(route.dir);
      for (const { hash, file } of plans) {
        if (!/^[0-9a-f]{64}$/.test(hash)) throw new Error("Invalid plan hash.");
        await Deno.copyFile(
          join(route.dir, file),
          join(fixture.dir, hash + ".plan"),
        );
      }
      installations.push({
        settings,
        root,
        libraries: plans.slice(1).map(({ hash }: { hash: string }) => hash),
      });
      continue;
    }
    const child = await startNative(
      resources,
      settings,
      multi && !signers ? String(count) : principals,
      route.fixture && fixture ? fixture.command : nativeServer(),
    );
    running.push({ ...route, ...child });
  }
  if (home && fixture) {
    const root = installations.pop()!;
    const child = await startNative(
      resources,
      {
        plans_dir: fixture.dir,
        home_plan_hash: root.root,
        home_bootstrap: root.settings.bootstrap,
        static_dir: root.settings.static_dir,
        installations,
      },
      String(count),
      fixture.command,
    );
    const scoped = (id: string) => child.native + "/spaces/" + id;
    const addresses: number[][] = JSON.parse(
      await Deno.readTextFile(join(fixture.dir, "addresses.json")),
    );
    for (const [i, route] of routes.entries()) {
      const native = i === installations.length
        ? addresses.map((bytes) => scoped(Uint8Array.from(bytes).toHex()))
        : scoped(installations[i].settings.space);
      running.push({ ...route, native, status: child.status });
    }
  }
  const handle = await handler(
    running,
    build,
    origins,
    args["cache-assets"],
    multi ? config.space : undefined,
    count,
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
  resources.defer(() => {
    server.close();
  });
  const exit = await Promise.race([
    shutdown.promise,
    ...running.map((route) => route.status),
  ]);
  if (exit) throw new Error("Native server exited with code " + exit.code);
}

if (import.meta.main) await serve();
