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

import { createSpace, instantiate } from "../integration/directory.ts";
import { WebSocketRowTransport } from "../src/host/transport.ts";
import { SigningKey } from "../src/identity/mod.ts";
import { RowDriver } from "../src/driver/mod.ts";
import { buildFixture } from "../scripts/native-fixture.ts";
import { spaceDatabase } from "../scripts/space-path.ts";
import { prepareShell, resolveFirst } from "../src/boot/assets.ts";
import { firstScreen } from "../src/boot/mod.ts";
import { encodeMessage, MAX_FRAME_BYTES } from "../src/protocol/mod.ts";
import { type HistorySession, spaceHistory } from "./history.ts";
import { developmentOrigins } from "./origins.ts";
import {
  connectDirectory,
  openLocalSession,
  type SessionSigners,
} from "./session.ts";
import { spaceIndex, spaceRoutes } from "./space.ts";
import { binarySocket, handshake } from "./ws-deflate.ts";

/** Keeps each upstream in sequence until its one-use browser socket opens. */
export function relay(
  upstream: WebSocket,
  remove: () => void,
  reopen: () => Promise<WebSocket>,
  history?: HistorySession,
) {
  const transport = new WebSocketRowTransport(upstream);
  // The welcome and its bearer token stay here. The page needs to know
  // whether a frame can refer to a child on this particular connection.
  const mountReuse = () =>
    transport.welcome?.offers?.includes("mount-reuse") === true;
  const queued: Uint8Array[] = [];
  let waiting = 0;
  const cookie = "row=" + crypto.randomUUID();
  const expire = setTimeout(() => {
    remove();
    upstream.close();
  }, 30000);
  let peer: ReturnType<typeof binarySocket> | undefined;
  let closed = false;
  let running: Promise<void> | undefined;
  let awaitingDecision = false;
  const held: Uint8Array[] = [];
  let heldBytes = 0;

  /** Holds frames ahead of the review decision until the new branch is known. */
  function receive(bytes: Uint8Array): boolean {
    if (awaitingDecision) {
      if (held.length >= 256 || heldBytes + bytes.length > MAX_FRAME_BYTES) {
        return false;
      }
      held.push(Uint8Array.from(bytes));
      heldBytes += bytes.length;
      return true;
    }
    if (
      upstream.readyState !== WebSocket.OPEN ||
      upstream.bufferedAmount + bytes.length > MAX_FRAME_BYTES * 2
    ) return false;
    if (!(bytes.buffer instanceof ArrayBuffer)) return false;
    const payload = new Uint8Array(
      bytes.buffer,
      bytes.byteOffset,
      bytes.length,
    );
    try {
      const routed = history ? history.route(payload) : payload;
      // Presence publications are disposable under backpressure.
      return !routed || transport.send(routed) || routed[5] === 37;
    } catch {
      return false;
    }
  }

  /** Reestablishes the engine after a directory operation retires its clients. */
  async function reconnect() {
    const next = await reopen();
    if (closed) {
      next.close();
      return;
    }
    if (next.readyState !== WebSocket.OPEN) {
      next.close();
      throw new Error("Replacement engine disconnected");
    }
    upstream = next;
    attach();
  }

  /** Keeps the browser connection stable across signed engine sessions. */
  function attach() {
    transport.connect(upstream);
    upstream.onmessage = (event) => {
      const bytes = new Uint8Array(event.data);
      if (peer) peer.send(bytes);
      else if (
        queued.length < 256 && waiting + bytes.length <= MAX_FRAME_BYTES
      ) {
        queued.push(bytes);
        waiting += bytes.length;
      } else upstream.close();
    };
    upstream.onclose = () => {
      clearTimeout(expire);
      remove();
      if (!peer || closed) return peer?.close();
      reconnect().then(
        () => {
          peer?.control({ reset: true, mountReuse: mountReuse() });
          peer?.resume();
        },
        () => peer?.close(),
      );
    };
  }
  attach();

  /** A new subscription starts its own sequence at the requested baseline. */
  async function command(message: string) {
    const switchView = message !== "refresh";
    if (switchView) {
      upstream.onclose = null;
      upstream.close();
    }
    let result;
    try {
      result = await history!.command(message, (value) => {
        if (closed) history!.confirm(false);
        else {
          awaitingDecision = history!.reviewing;
          peer?.control(value);
          peer?.resume();
        }
      });
    } catch (error) {
      result = {
        error: error instanceof Error ? error.message : "History unavailable",
        active: history!.activeId,
      };
    }
    awaitingDecision = false;
    if (switchView && !closed) {
      await reconnect();
      if (closed) return;
      for (const bytes of held) {
        if (!receive(bytes)) return peer?.close();
      }
      held.length = 0;
      heldBytes = 0;
    }
    peer?.control({ ...result, mountReuse: mountReuse() });
  }
  function control(message: string) {
    if (!history) return false;
    if (awaitingDecision && (message === "confirm" || message === "cancel")) {
      // The socket can read another frame before the command resumes.
      awaitingDecision = false;
      history.confirm(message === "confirm");
      return true;
    }
    if (running) return false;
    running = command(message).catch(() => peer?.close()).finally(() => {
      running = undefined;
      peer?.resume();
    });
    return true;
  }
  return {
    cookie,
    mountReuse,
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
      socket.once("close", () => {
        closed = true;
        upstream.close();
        history?.confirm(false);
        void Promise.resolve(running).then(() => history?.close()).catch(
          console.error,
        );
      });
      socket.write(upgrade.response);
      peer = binarySocket(
        socket,
        upgrade.compress,
        receive,
        history ? control : undefined,
        () => upstream.readyState === WebSocket.OPEN || awaitingDecision,
      );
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
    read("prefilled.js").catch((error) => {
      // Fixtures can supply a single custom page for both launch modes.
      if (error instanceof Deno.errors.NotFound) return read("main.js");
      throw error;
    }),
    read("map.js").catch((error) => {
      if (error instanceof Deno.errors.NotFound) return undefined;
      throw error;
    }),
  ]);
}

/** Requires one consistent browser build before starting any database. */
export async function sharedBuild(routes: readonly { dir: string }[]) {
  const build = await browserBuild(routes[0].dir);
  if (routes.length === 1) return build;
  const hash = (bytes: Uint8Array | undefined) =>
    bytes && sha256(bytes).toHex();
  const hashes = build.map(hash);
  for (const { dir } of routes.slice(1)) {
    const other = await browserBuild(dir);
    if (other.some((bytes, i) => hash(bytes) !== hashes[i])) {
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
    history?: ReturnType<typeof spaceHistory>[];
  }[],
  build: Awaited<ReturnType<typeof browserBuild>>,
  origins: ReadonlyMap<string, string>,
  cacheAssets: boolean,
  space: string | undefined,
  viewerCount: number,
  signers: SessionSigners,
) {
  // deno-lint-ignore cf-imports/no-inline-module-import -- Only HTTP rendering needs the DOM and its environment-reading WebSocket library.
  const { prerenderWindow } = await import(
    "../../ui/src/v2/test-utils/prerender.ts"
  );
  const authorities = new Set(origins.values());
  const module = await WebAssembly.compile(build[0]);
  const shell = prepareShell(
    build[0],
    build[1],
    build[2],
    cacheAssets,
    build[3],
  );
  const installed = new Map(
    await Promise.all(routes.map(async (route) =>
      [
        route.path,
        {
          ...await manifest(route.dir),
          native: route.native,
          history: route.history,
        },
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
    const { frame, planHash, sub, socket, viewers } = await openLocalSession(
      origin,
      viewer,
      {
        index,
        root: plans.find((plan: { hash: string }) => plan.hash === root),
      },
      signers,
    );
    const generation = crypto.randomUUID();
    const live = (space ? url.pathname : "") + "/live/" + generation;
    const history = route.history?.[viewer]?.();
    const session = relay(
      socket,
      () => sessions.delete(live),
      async () => (await connectDirectory(origin, viewer, signers)).socket,
      history,
    );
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
        history: !!history,
        mountReuse: session.mountReuse(),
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

/** Keeps each native listener private and ties its lifetime to the shell. */
async function startNative(
  resources: AsyncDisposableStack,
  config: object,
  seed: string,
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
      args: ["--compile-mode", "in-process", local],
      env: { CF_SIGNING_SEED_FILE: seed },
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

/** Creates the signed directory used by the shell and direct browser tests. */
export async function provision(
  resources: AsyncDisposableStack,
  routes: { dir: string; owner?: number }[],
  directory?: string,
  command?: string | URL,
  beforeInstall?: (db: string) => Promise<void>,
  files?: {
    max_file_bytes: number;
    max_pending_file_bytes: number;
    upload_lifetime_ms: number;
    file_retention_ms: number;
  },
) {
  const temp = await Deno.makeTempDir();
  resources.defer(() => Deno.remove(temp, { recursive: true }));
  const loader = await buildFixture(
    temp,
    fromFileUrl(new URL("./fixtures.rs", import.meta.url)),
  );

  command ??= Deno.env.get("ROW_FIXTURE_SERVER") ?? loader.server;
  const data = directory ?? temp;
  const seed = join(data, "deployment.seed");
  const key = async (path: string) => {
    try {
      await Deno.writeFile(path, crypto.getRandomValues(new Uint8Array(32)), {
        createNew: true,
        mode: 0o600,
      });
    } catch (e) {
      if (!(e instanceof Deno.errors.AlreadyExists)) throw e;
    }
    return new SigningKey(await Deno.readFile(path));
  };
  const identity = (await key(seed)).did;
  const keys = await Promise.all(
    [0, 1].map((i) => key(join(data, "viewer-" + i + ".seed"))),
  );
  const signers = { identity, keys };
  const viewers = keys.map((k) => k.did);
  const nativeConfig = {
    static_dir: join(routes[0].dir, "public"),
    data_dir: data,
  };
  const creators: Record<string, number> = {};
  for (const { owner } of routes) {
    const did = viewers[owner ?? 0];
    creators[did] = (creators[did] ?? 0) + 1;
  }
  await Deno.writeTextFile(
    join(data, "creation.json"),
    JSON.stringify({ creators, ...files }),
  );
  const spaces = join(data, "demo-spaces.json");
  let ids: string[] = [];
  try {
    ids = JSON.parse(await Deno.readTextFile(spaces));
  } catch (e) {
    if (!(e instanceof Deno.errors.NotFound)) throw e;
  }
  if (!ids.length) {
    const installs = await Promise.all(routes.map(async (route) => {
      const settings = JSON.parse(
        await Deno.readTextFile(join(route.dir, "demo.json")),
      );
      if (settings.source) {
        settings.source.lock = await Deno.readTextFile(
          join(route.dir, "instance.lock"),
        );
      }
      for (const row of settings.bootstrap?.rows ?? []) {
        if (typeof row.subject === "number") row.subject = viewers[row.subject];
      }
      return { ...settings, owner: route.owner };
    }));
    {
      await using setup = new AsyncDisposableStack();
      const { native } = await startNative(setup, nativeConfig, seed, command);
      for (const item of installs) {
        ids.push(
          (await createSpace(
            native,
            identity,
            keys[item.owner ?? 0],
            item.lineage,
            item.owner === undefined ? viewers[1] : undefined,
            item.owner === undefined ? undefined : keys[item.owner],
          )).space,
        );
      }
    }
    // Linked plans install with their root while the server is stopped.
    const saves = (item: typeof installs[number]) =>
      item.source && item.plans.length === 1;
    const load = async (seedRows: boolean) => {
      for (const [i, item] of installs.entries()) {
        const db = spaceDatabase(data, ids[i]);
        if (!seedRows) await beforeInstall?.(db);
        const job = new Deno.Command(loader.fixture, {
          // Seed rows belong to the first installation. An online instantiate
          // would persist an empty descriptor before the fixture can supply them.
          args: !seedRows &&
              (item.bootstrap?.rows?.length || item.source && !saves(item))
            ? ["--import"]
            : [],
          stdin: "piped",
          stdout: "piped",
          stderr: "inherit",
        }).spawn();
        const writer = job.stdin.getWriter();
        await writer.write(
          new TextEncoder().encode(
            JSON.stringify([
              db,
              item.plans,
              item.libraries ?? [],
              item.owner === undefined ? viewers : [viewers[item.owner]],
              seedRows ? item.bootstrap : null,
              !!saves(item),
              item.source ?? null,
            ]),
          ),
        );
        await writer.close();
        const result = await job.output();
        if (!result.success) throw new Error("Fixture initialization failed");
        if (!seedRows) {
          item.inputs = JSON.parse(new TextDecoder().decode(result.stdout));
        }
      }
    };
    await load(false);
    {
      await using setup = new AsyncDisposableStack();
      const { native } = await startNative(setup, nativeConfig, seed, command);
      for (const [i, item] of installs.entries()) {
        if (item.inputs === null) continue;
        const driver = await RowDriver.connectDirectory(
          native,
          keys[item.owner ?? 0],
          identity,
          ids[i],
        );
        try {
          if (saves(item)) {
            const { entry, modules, hash, lock } = item.source;
            const encoder = new TextEncoder();
            const { result } = await driver.save(
              {
                entry,
                modules: new Map(
                  Object.entries<string>(modules).map((
                    [name, text],
                  ) => [name, encoder.encode(text)]),
                ),
                lock: encoder.encode(lock),
              },
              "check",
              hash,
              {
                condition: { kind: "first" },
                clientEventId: crypto.getRandomValues(new Uint8Array(32))
                  .toHex(),
              },
            );
            if (
              result.kind !== "accepted" || result.outcome.kind !== "committed"
            ) {
              throw new Error("Demo save failed " + result.kind);
            }
          }
          await instantiate(driver, item.lineage, true, item.inputs);
        } finally {
          await driver.close();
        }
      }
    }
    await load(true);
    await Deno.writeTextFile(spaces, JSON.stringify(ids));
  }
  const child = await startNative(resources, nativeConfig, seed, command);
  return { child, ids, signers };
}

/** Reserves the configured port for the shell and keeps the native port private. */
export async function serve(argv = Deno.args) {
  const args = parseArgs(argv, {
    string: ["dev-origin", "_"],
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

  const match = typeof config.listen === "string" &&
    /^127\.0\.0\.1:(\d+)$/.exec(config.listen);
  if (!match || Number(match[1]) > 65535) {
    throw new Error("Expected a loopback listener");
  }
  const multi = Object.hasOwn(config, "instances");
  const routes = multi
    ? spaceRoutes(dirname(path), config.space, config.instances)
    : [{ path: "/", name: "", dir: dirname(path), fixture: false }];
  const count = 2;
  const home = config.home_root;
  if (home !== undefined) {
    if (!multi || typeof home !== "string" || !home) {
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
  const { child, ids, signers } = await provision(
    resources,
    // Home is the principal's own space. Each viewer signs an independent
    // genesis and grants no other viewer access.
    routes.flatMap((route) =>
      home !== undefined && route.path === "/home"
        ? [0, 1].map((owner) => ({ ...route, owner }))
        : [route]
    ),
    config.data_dir,
  );
  const running = routes.map((route, i) => {
    const personal = home !== undefined && route.path === "/home";
    const spaces = personal ? ids.slice(i) : [ids[i]];
    const urls = spaces.map((id) => child.native + "/spaces/" + id);
    return {
      ...route,
      ...child,
      native: personal ? urls : urls[0],
      history: multi
        ? spaces.map((id, owner) =>
          spaceHistory(urls[owner], id, signers, owner)
        )
        : undefined,
    };
  });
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
