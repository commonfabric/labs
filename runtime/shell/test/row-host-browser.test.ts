/**
 * Serves the verified build from a host on another origin than the row
 * server, as a local service does, and drives its page in Chrome and in
 * WebKit: the page makes a device key, the host signs its delegation, and
 * the page mounts the same address twice in elements of its own document.
 * Every session socket of the page passes through a route the test holds,
 * which drops connections and delivers the server's notice of a restart.
 */

import { expect } from "@std/expect";
import { existsSync } from "@std/fs/exists";

import { emptyPlanLockForTestingOnly as emptyPlanLock } from "@commonfabric/pattern-language/for-testing-only";
import {
  type Bytes,
  type Control,
  decodeControl,
  decodeServerMessage,
  encodeControl,
  encodeMessage,
  spaceArguments,
  viewRefusalMessage,
} from "@commonfabric/client/protocol";
import { describe, it } from "@commonfabric/test-support/test";

import { browserFrame } from "../../client/scripts/browser-transfers.ts";
import {
  chrome,
  type Page,
  webkit,
  type WebSocketRoute,
} from "../../client/integration/browser.ts";
import { playwrightInstalled } from "../../client/integration/playwright.ts";
import {
  createSpace,
  instantiate,
} from "../../client/integration/directory.ts";
import { newestBuild } from "../../client/src/boot/reload.ts";
import { RowDriver } from "../../client/src/driver/mod.ts";
import {
  decodeSettled,
  encodeSettled,
  hasRoute,
} from "../../client/src/protocol/codec.ts";
import {
  detachDelegation,
  didFromDigest,
  encodeDelegation,
  encodeRevocation,
  fullScope,
  issueDelegation,
  SigningKey,
  signRevocation,
} from "../../client/src/identity/mod.ts";
import { refusingCore } from "../../client/test/refusing-core.fixture.ts";
import { rowLocation } from "../src/row/location.ts";
import {
  installBuild,
  installWorkerHold,
  releaseWorker,
  saveInstance,
  seedCounter,
  withDirectory,
} from "./row-shell-directory.ts";

/** What the host page offers the test, defined by its inline module. */
interface HostPage {
  request(): string;
  accept(statement: string, principal: string): Promise<string[]>;
  renew(statement: string): Promise<string>;
  restore(): Promise<string[] | undefined>;
  mount(id: string, address: string, wasm?: string): Promise<void>;
  failure(id: string, address: string): Promise<string>;
  restyle(id: string): void;
  settled(id?: string): Promise<void>;
  close(id: string): Promise<void>;
  readable(path: string): Promise<number | string>;
  errors: string[];
  connections: [string, boolean][];
  titles: string[];
  addresses: string[];
  urls: string[];
}

declare global {
  var host: HostPage;
}

/** The page a host serves from its own origin around the build's module. */
function hostPage(server: string, identity: string, files: Paths) {
  const settings = JSON.stringify({ server, identity, ...files });
  return `<!doctype html><meta charset=utf-8><link rel="icon" href="data:,">
<title>Host</title><section id=first></section><section id=second></section>
<section id=third></section>
<script type=module>
const { server, identity, main, worker, wasm } = ${settings};
const row = await import(main);
const deployment = { base: new URL(server), identity };
const mounts = new Map();
let request, device;
const describe = (d) => [d.principal, d.did, String(d.expires)];
globalThis.host = {
  errors: [],connections:[],titles:[],addresses:[],urls:[],
  async request() {
    request = await row.DeviceIdentity.request(localStorage);
    return request.did;
  },
  async accept(hex, principal) {
    device = await request.accept(Uint8Array.fromHex(hex), principal, { server: identity });
    return describe(device);
  },
  async renew(hex) {
    await device.accept(Uint8Array.fromHex(hex));
    return String(device.expires);
  },
  async restore() {
    device = await row.DeviceIdentity.restore(localStorage, undefined, identity);
    return device && describe(device);
  },
  async mount(id, address, core = wasm) {
    const element = document.getElementById(id);
    delete element.dataset.ended;
    const mount = await row.mountAddress(
      element,
      address,
      { deployment, device, assets: { worker, wasm: core },
        theme: { colorScheme: "dark", density: "compact", tokens: {"--cf-theme-color-text":"#123456"} },
        onTitleChange: title=>host.titles.push(title),
        onOpenAddress: address=>host.addresses.push(address),
        onOpenExternalUrl:url=>host.urls.push(url),
        onConnectionChange:connected=>host.connections.push([id,connected]),
        onError: (e) => host.errors.push(String(e)) },
    );
    mounts.set(id, mount);
    mount.ended.then((end) => {
      const reason = end.message?.reason;
      element.dataset.lost = end.unconfirmed?.map((a) => a.label).join() ?? "";
      element.dataset.sent = end.unconfirmed?.filter((a) => a.clientEventId)
        .map((a) => a.label).join() ?? "";
      element.dataset.ended = end.kind + (reason ? " " + reason : "");
    });
  },
  async failure(id, address) {
    try {
      await host.mount(id, address);
      return "mounted";
    } catch (error) {
      return error.message;
    }
  },
  restyle: (id) => mounts.get(id).setTheme({colorScheme:"light",density:"spacious",colors:{text:"#654321"}}),
  settled: async (id) => { await Promise.all((id ? [mounts.get(id)] : [...mounts.values()]).map(m => m.whenSettled())); },
  close: (id) => mounts.get(id).close(),
  async readable(path) {
    try {
      return (await fetch(new URL(path, server), { credentials: "omit" }))
        .status;
    } catch {
      return "blocked";
    }
  },
};
document.body.dataset.ready = "true";
</script>`;
}

/** Host paths of the build's module, worker and core. */
type Paths = { main: string; worker: string; wasm: string };

/** Serves a page and the verified build on a loopback origin of its own. */
function hostServer() {
  let page = "";
  let files = new Map<string, Bytes>();
  const server = Deno.serve(
    { hostname: "127.0.0.1", port: 0, onListen() {} },
    (request) => {
      const { pathname } = new URL(request.url);
      if (pathname === "/") {
        return new Response(page, {
          headers: {
            "content-type": "text/html; charset=utf-8",
            "content-security-policy": "frame-src 'none'",
          },
        });
      }
      const bytes = files.get(pathname);
      if (!bytes) return new Response(null, { status: 404 });
      const type = pathname.endsWith(".wasm")
        ? "application/wasm"
        : "text/javascript";
      return new Response(bytes.slice(), {
        headers: { "content-type": type },
      });
    },
  );
  return {
    origin: "http://127.0.0.1:" + server.addr.port,
    /** Serves `build` and a page that loads it against `deployment`. */
    publish(
      build: Awaited<ReturnType<typeof newestBuild>>,
      deployment: { url: string; identity: string },
      served: Map<string, Bytes>,
    ) {
      files = served;
      const path = (name: string) =>
        build.manifest.files.find((f) => f.name === name)!.path;
      page = hostPage(deployment.url, deployment.identity, {
        main: path("main.js"),
        worker: path("worker.js"),
        wasm: path("commonfabric_core_wasm.wasm"),
      });
    },
    shutdown: () => server.shutdown(),
  };
}

/** Signs a `represents` delegation from the person to the page's key. */
function delegation(
  person: SigningKey,
  delegate: string,
  server: string,
  lifetimeMs: bigint,
) {
  const notBefore = BigInt(Date.now()) - 1000n;
  return encodeDelegation(issueDelegation(person, {
    kind: "represents",
    delegate,
    server,
    scope: { ...fullScope, further: false },
    notBefore,
    expires: notBefore + lifetimeMs,
  })).toHex();
}

/**
 * The hex of what an `open` carries for `delegation`: the delegation without
 * its issuer's key, which the `open` holds apart.
 */
function detached(delegation: string) {
  return detachDelegation(Uint8Array.fromHex(delegation)).statement.toHex();
}

/** What the network does to the page's session sockets. */
interface Network {
  /** Set while new sockets close before they reach the server. */
  down: boolean;

  /** Sessions that opened with this chain receive nothing more. */
  silent?: string;

  /**
   * Each session that opened with this chain loses its connection as soon as
   * it sends its first request.
   */
  lost?: string;

  /** Called for each signed action that the page sends. */
  onAction?: () => void;

  /** Called for each socket that closed because the network was down. */
  onRefused?: () => void;

  /** Called for each session that lost its connection after it opened. */
  onLost?: () => void;

  /** The number of next sockets that the server refuses as unavailable. */
  unavailable: number;

  /** Called for each socket that the server refused as unavailable. */
  onUnavailable?: () => void;

  /**
   * The first session that opens with this chain is refused its view. Unless
   * `onWithheld` is set, the next two sockets are refused as unavailable.
   */
  withheld?: string;

  /**
   * Where set, that refusal has a reason that the page does not know, and is
   * sent when this settles.
   */
  unexplained?: Promise<void>;

  /**
   * Where set, the server's answer about an earlier action comes after that
   * refusal, when this settles.
   */
  answered?: Promise<void>;

  /** Called for each action that a page sends. Its answer is lost. */
  onUnanswered?: () => void;

  /** Called when a session is refused its view. */
  onWithheld?: () => void;
}

/** One session socket of the page, as its route saw it. */
interface Session {
  /** The client kind in the opening message. */
  kind: string;

  /** The hex of the delegation the session opened with, as `detached()` gives it. */
  chain: string;

  /** Whether neither side has closed the socket. */
  open: boolean;

  /** The page's side of the socket. */
  page: WebSocketRoute;
}

/**
 * Passes every session socket of the page to the server through a route,
 * recording how each opened, and marks `body[data-closed]` with the number
 * of sessions that have closed, so a wait on the page sees each close.
 */
async function routeSessions(page: Page, server: string, network: Network) {
  const sessions: Session[] = [];
  const socket = new URL("/ws", server);
  socket.protocol = "ws:";
  await page.routeWebSocket(socket.href, (route) => {
    if (network.down) {
      route.close();
      network.onRefused?.();
      return;
    }
    if (network.unavailable) {
      network.unavailable--;
      route.send(Buffer.from(encodeControl({
        kind: "refused",
        reason: "unavailable",
        features: [],
        retryAfterMs: 100,
      })));
      route.close();
      network.onUnavailable?.();
      return;
    }
    const upstream = route.connectToServer();
    const session: Session = { kind: "", chain: "", open: true, page: route };
    sessions.push(session);
    let held: (string | Buffer)[] | undefined;
    let deaf = false;
    let answer: ReturnType<typeof decodeSettled> | undefined;
    const closed = () => {
      if (!session.open) return;
      session.open = false;
      const count = sessions.filter((s) => !s.open).length;
      page.evaluate((n) => {
        document.body.dataset.closed = String(n);
      }, count).catch(() => {});
    };
    route.onMessage((message) => {
      if (session.kind && session.chain === network.lost) {
        closed();
        route.close();
        upstream.close();
        network.onLost?.();
        return;
      }
      if (typeof message !== "string" && !session.kind) {
        let control: Control | undefined;
        try {
          control = decodeControl(new Uint8Array(message));
        } catch {
          control = undefined;
        }
        if (control?.kind === "open") {
          session.kind = control.clientKind;
          session.chain = control.chain[0]?.toHex() ?? "";
        }
      }
      if (message[5] === 41) network.onAction?.();
      upstream.send(message);
      if (network.onUnanswered && message[5] === 41) {
        deaf = true;
        network.onUnanswered();
      }
    });
    upstream.onMessage((message) => {
      if (deaf) return;
      if (held) {
        held.push(message);
        return;
      }
      if (session.chain && session.chain === network.withheld) {
        const bytes = browserFrame(message as Buffer);
        if (network.answered && bytes[5] === 25) {
          answer = decodeSettled(bytes);
          return;
        }
        const reply = hasRoute(bytes[5])
          ? decodeServerMessage(bytes)
          : undefined;
        const asked = reply?.kind === "first"
          ? reply
          : reply?.kind === "frame"
          ? reply.deltas.find((d) => d.requestId)
          : undefined;
        if (reply && "seq" in reply && asked?.requestId) {
          if (network.onWithheld) network.onWithheld();
          else network.unavailable = 2;
          const refusal = Buffer.from(encodeMessage({
            kind: "refusal",
            seq: answer?.seq ?? reply.seq,
            subId: asked.subId,
            requestId: asked.requestId,
            reason: "refused",
            ...(network.unexplained ? { code: "unknown" as const } : {}),
          }));
          if (network.unexplained) {
            const waiting: (string | Buffer)[] = held = [];
            if (answer) {
              const { seq } = reply;
              waiting.push(Buffer.from(encodeSettled({ ...answer, seq })));
            }
            network.unexplained.then(async () => {
              route.send(refusal);
              await network.answered;
              held = undefined;
              for (const bytes of waiting) route.send(bytes);
            });
          } else route.send(refusal);
          return;
        }
      }
      if (session.chain !== network.silent || !session.chain) {
        route.send(message);
      }
    });
    route.onClose(() => {
      closed();
      upstream.close();
    });
    upstream.onClose(() => {
      closed();
      route.close();
    });
  });
  return sessions;
}

/** Records the person's revocation of every delegation to `delegate`. */
async function revoke(
  deployment: { url: string; identity: string },
  person: SigningKey,
  home: { space: string; instance: string },
  delegate: string,
) {
  const driver = await RowDriver.connectDirectory(
    deployment.url,
    person,
    deployment.identity,
    home.space,
  );
  try {
    const api = await driver.describe(home.instance);
    const verb = api.exports.find((e) =>
      e.kind === "verb" && e.name === "revoke-delegation"
    );
    if (!verb) throw new Error("The home space records no revocation");
    const statement = encodeRevocation(
      signRevocation(person, person.did, delegate),
    );
    const outcome = await driver.call(
      verb.id,
      spaceArguments(new Map([[1, { kind: "bytes", value: statement }]])),
      { instance: home.instance },
    );
    expect(outcome.kind).toBe("committed");
  } finally {
    await driver.close();
  }
}

/** Reads the files of a build, for a host that serves them itself. */
async function buildFiles(build: Awaited<ReturnType<typeof newestBuild>>) {
  const served = new Map<string, Bytes>();
  for (const file of build.manifest.files) {
    served.set(
      file.path,
      new Uint8Array(await (await build.file(file.name).blob()).arrayBuffer()),
    );
  }
  return served;
}

/** Runs the host page through every case in one browser. */
async function drive(page: Page) {
  const owner = new SigningKey();
  const listed = hostServer();
  const unlisted = hostServer();
  try {
    await withDirectory(
      owner,
      owner.did,
      async (deployment) => {
        const address = "cf://" + new URL(deployment.url).host + "/" +
          didFromDigest(Uint8Array.fromHex(deployment.space)) + "/~root";
        await seedCounter(deployment, owner, address);
        // The person's home space records revocations.
        const home = await createSpace(
          deployment.url,
          deployment.identity,
          owner,
          undefined,
          undefined,
          owner,
        );
        // The host verifies the build against the pinned deployment and
        // serves its files from its own origin.
        const build = await newestBuild(
          new URL(deployment.url),
          deployment.identity,
        );
        const served = await buildFiles(build);
        listed.publish(build, deployment, served);
        unlisted.publish(build, deployment, served);
        const network: Network = { down: false, unavailable: 0 };
        const sessions = await routeSessions(page, deployment.url, network);
        const ready = () =>
          page.locator("body[data-ready=true]").waitFor({ state: "attached" });
        const closedAt = (count: number) =>
          page.locator(`body[data-closed="${count}"]`).waitFor({
            state: "attached",
          });
        const endedAs = (id: string, end: string) =>
          page.locator(`#${id}[data-ended="${end}"]`).waitFor({
            state: "attached",
          });
        const counter = (id: string, count: number) =>
          page.locator("#" + id).getByRole("button", {
            name: String(count),
            exact: true,
          });
        const both = (count: number) =>
          Promise.all(
            ["first", "second"].map((id) => counter(id, count).waitFor()),
          );
        // Waits for the count in both views, on the elements marked before.
        const kept = (count: number) =>
          Promise.all(
            ["first", "second"].map((id) =>
              counter(id, count).and(page.locator("[data-stale=true]"))
                .waitFor()
            ),
          );
        const focusKept = () =>
          page.evaluate(() =>
            document.activeElement instanceof HTMLElement &&
            document.activeElement.dataset.stale === "true"
          );
        const stale = async (count: number) => {
          for (const id of ["first", "second"]) {
            await counter(id, count).evaluate((button) => {
              button.dataset.stale = "true";
            });
          }
        };
        const mount = (id: string) =>
          page.evaluate(([i, a]) => host.mount(i, a), [id, address]);
        const engines = (chain: string) =>
          sessions.filter((s) =>
            s.kind === "engine" && s.chain === detached(chain)
          );

        expect((await page.goto(listed.origin + "/"))?.status()).toBe(200);
        await ready();
        const before = await page.evaluate(
          () => [location.href, String(history.length), document.title],
        );

        // The page gives out only its key's identifier, and the host signs
        // for it where the person's key is.
        const did = await page.evaluate(() => host.request());
        const first = delegation(owner, did, deployment.identity, 600_000n);
        expect(
          await page.evaluate(
            ([s, p]) => host.accept(s, p),
            [first, owner.did],
          ),
        ).toEqual([owner.did, did, expect.any(String)]);
        // A mount whose element leaves the page stops waiting.
        const waiting = Promise.withResolvers<void>();
        network.unavailable = Infinity;
        network.onUnavailable = waiting.resolve;
        const gone = page.evaluate((a) => {
          const element = document.createElement("section");
          element.id = "gone";
          document.body.append(element);
          return host.failure("gone", a);
        }, address);
        await waiting.promise;
        await page.evaluate(() => document.getElementById("gone")!.remove());
        expect(await gone).toBe("The element left the page");
        const attempts = { after: 0 };
        network.onUnavailable = () => attempts.after++;

        // An unavailable server delays a mount and does not end it.
        network.unavailable = 2;
        await mount("first");
        expect(network.unavailable).toBe(0);
        expect(attempts.after).toBe(2);
        await mount("second");
        await both(1);
        expect(sessions.map((s) => s.kind)).toEqual(["engine", "engine"]);
        await counter("first", 1).click();
        await both(2);
        expect(
          await page.evaluate(
            () => [location.href, String(history.length), document.title],
          ),
        ).toEqual(before);
        expect(
          await page.evaluate(() =>
            [...document.body.children].map((e) => e.localName)
          ),
        ).toEqual(["section", "section", "section", "script"]);
        const elsewhere = address.replace(
          /^cf:\/\/[^/]+/,
          "cf://other.example",
        );
        expect(
          await page.evaluate(
            ([i, a]) => host.failure(i, a),
            ["third", elsewhere],
          ),
        ).toBe("The address is not on this deployment");
        for (
          const path of [
            "/.well-known/cf-server",
            "/build-manifest.json",
            build.manifest.files[0].path,
          ]
        ) {
          expect(await page.evaluate((p) => host.readable(p), path))
            .toBe(200);
        }

        // Each mount spends request IDs on directory reads when it opens.
        // Renewals skip those reads and must still advance the core's IDs.
        await stale(2);
        await counter("first", 2).focus();
        let previous = first;
        for (const lifetime of [1_200_000n, 1_800_000n]) {
          const closedBefore = sessions.filter((s) => !s.open).length;
          const newer = delegation(owner, did, deployment.identity, lifetime);
          await page.evaluate((s) => host.renew(s), newer);
          await closedAt(closedBefore + 2);
          await page.evaluate(() => host.settled());
          expect(
            sessions.filter((s) => s.chain === detached(newer)).map((s) =>
              s.kind
            ),
          )
            .toEqual(["engine", "engine"]);
          expect(engines(previous).map((s) => s.open)).toEqual([false, false]);
          expect(await focusKept()).toBe(true);
          previous = newer;
        }
        await counter("second", 2).click();
        await both(3);
        expect(await page.evaluate(() => host.connections)).toEqual([]);

        // A lost connection moves each view to a new session and keeps what
        // it has drawn, also when the first attempts do not reach the server.
        // A click before that is sent once the view is there.
        await stale(3);
        await counter("first", 3).focus();
        const lost = sessions.filter((s) => s.open);
        expect(lost.map((s) => s.kind)).toEqual(["engine", "engine"]);
        const retried = Promise.withResolvers<void>();
        let refusals = 0;
        network.down = true;
        // Two views make three attempts only when one of them tries again.
        network.onRefused = () => {
          if (++refusals === 3) retried.resolve();
        };
        for (const session of lost) session.page.close();
        await retried.promise;
        // The page learns of the loss once for each view, however often the
        // view tries, and of the return.
        const connections = () => page.evaluate(() => host.connections.sort());
        expect(await connections()).toEqual([
          ["first", false],
          ["second", false],
        ]);
        await counter("second", 3).click();
        await counter("first", 3).focus();
        network.down = false;
        await kept(4);
        await page.waitForFunction(() => host.connections.length === 4);
        expect(await connections()).toEqual([
          ["first", false],
          ["first", true],
          ["second", false],
          ["second", true],
        ]);
        expect(sessions.filter((s) => s.open).length).toBe(2);
        expect(await focusKept()).toBe(true);

        // So does the server's notice of a restart, after the interval it
        // states.
        const restart = (reason: "restart" | "unknown" = "restart") => {
          for (const session of sessions.filter((s) => s.open)) {
            session.page.send(Buffer.from(encodeControl({
              kind: "closing",
              reason,
              retryAfterMs: 200,
            })));
            session.page.close();
          }
        };
        restart();
        await counter("first", 4).click();
        await kept(5);

        // The page also learns of the loss when a renewal's new connection
        // drops while the journal asks for the answer to a click. Either view
        // can be the first to move.
        await page.evaluate(() => {
          host.connections.length = 0;
        });
        network.silent = detached(previous);
        await counter("first", 5).click();
        const last = delegation(owner, did, deployment.identity, 2_400_000n);
        network.lost = detached(last);
        await page.evaluate((s) => host.renew(s), last);
        const heard = (connected: boolean) =>
          page.waitForFunction(
            (now) =>
              host.connections.findLast(([id]) => id === "first")?.[1] === now,
            connected,
          );
        await heard(false);
        network.lost = undefined;
        await heard(true);
        await kept(6);
        // Each view reports one loss and one return, or nothing where it lost
        // no connection.
        await page.waitForFunction(() =>
          host.connections.findLast(([id]) => id === "second")?.[1] !== false
        );
        const told = await page.evaluate(() => host.connections);
        const toldBy = (view: string) =>
          told.filter(([id]) => id === view).map(([, now]) => now);
        expect(toldBy("first")).toEqual([false, true]);
        expect([[], [false, true]]).toContainEqual(toldBy("second"));
        expect(await page.evaluate(() => host.errors)).toEqual([]);

        // After a reload the page restores the renewed device.
        await page.reload();
        await ready();
        const restored = await page.evaluate(() => host.restore());
        expect(restored?.slice(0, 2)).toEqual([owner.did, did]);
        await mount("first");
        await mount("second");
        await both(6);

        // Views wait while a server that restarted refuses sessions, also when
        // it ended them for a reason that the page does not know. The
        // intervals between attempts are short again in the new page.
        await stale(6);
        restart("unknown");
        network.unavailable = 3;
        await counter("first", 6).click();
        await kept(7);
        expect(network.unavailable).toBe(0);
        expect(await page.evaluate(() => host.errors)).toEqual([]);
        // The host hears of the wait once, and not of each attempt.
        await heard(true);
        expect(
          await page.evaluate(() =>
            host.connections.filter(([id]) => id === "first").map(([, now]) =>
              now
            )
          ),
        ).toEqual([false, true]);

        // A core that cannot read the pattern's plan ends its own mount, so
        // that the host serves the newest build. When that build has the same
        // core, the host learns that the page cannot be shown.
        await page.evaluate(() => host.close("second"));
        const refusing = refusingCore("invalid_plan");
        served.set("/old.wasm", refusing);
        await page.evaluate(
          ([i, a, w]) => host.mount(i, a, w),
          ["second", address, "/old.wasm"],
        );
        await endedAs("second", "update");
        const core = build.manifest.files.find((f) =>
          f.name === "commonfabric_core_wasm.wasm"
        )!.path;
        const readable = served.get(core)!;
        served.set(core, refusing);
        await mount("third");
        await page.waitForFunction(() =>
          host.errors.length === 1
        );
        expect(await page.evaluate(() => host.errors.splice(0))).toEqual([
          expect.stringContaining("needs another version of Common Fabric"),
        ]);
        await page.evaluate(() => host.close("third"));
        served.set(core, readable);
        await counter("first", 7).waitFor();

        // A view that the server refused is drawn from the start, also when
        // the server description cannot be read, a socket closes before it
        // opens a session, and a session loses its connection before the view
        // is there. The host hears of one loss and one return. The intervals
        // between attempts are short again in a new mount.
        await page.evaluate(() => host.close("first"));
        await mount("first");
        await counter("first", 7).waitFor();
        await page.evaluate(() => {
          host.connections.length = 0;
        });
        const redrawn = delegation(
          owner,
          did,
          deployment.identity,
          2_700_000n,
        );
        const description = new URL("/.well-known/cf-server", deployment.url)
          .href;
        const faults: string[] = [];
        network.withheld = detached(redrawn);
        network.onWithheld = () => {
          network.withheld = undefined;
          network.down = true;
        };
        network.onRefused = () => {
          faults.push("socket");
          network.down = false;
          network.lost = detached(redrawn);
        };
        network.onLost = () => {
          faults.push("session");
          network.lost = undefined;
        };
        await page.route(description, async (route) => {
          if (!network.down || faults.length) return await route.fallback();
          faults.push("description");
          await route.abort();
        });
        await page.evaluate((s) => host.renew(s), redrawn);
        await heard(false);
        await heard(true);
        await counter("first", 7).waitFor();
        await page.unroute(description);
        network.onWithheld = network.onRefused = network.onLost = undefined;
        expect(faults).toEqual(["description", "socket", "session"]);
        expect(
          await page.evaluate(() => host.connections.map(([, now]) => now)),
        ).toEqual([false, true]);
        expect(await page.evaluate(() => host.errors.splice(0))).toHaveLength(
          1,
        );

        // The host hears that a view is gone when the server refuses it and
        // is then unavailable. The connection was not lost before. A new mount
        // starts with short intervals between attempts.
        await page.evaluate(() => host.close("first"));
        await mount("first");
        await counter("first", 7).waitFor();
        await page.evaluate(() => {
          host.connections.length = 0;
        });
        const barred = delegation(
          owner,
          did,
          deployment.identity,
          3_000_000n,
        );
        network.withheld = detached(barred);
        network.onUnavailable = () => network.withheld = undefined;
        await page.evaluate((s) => host.renew(s), barred);
        await heard(false);
        await heard(true);
        await counter("first", 7).waitFor();
        expect(network.unavailable).toBe(0);
        expect(
          await page.evaluate(() => host.connections.map(([, now]) => now)),
        ).toEqual([false, true]);
        expect((await page.evaluate(() => host.errors.splice(0))).length)
          .toBeGreaterThan(0);

        // A message that the server could not read ends the mount. The page
        // does not connect again, and names the action that had no answer.
        network.silent = detached(barred);
        const sent = Promise.withResolvers<void>();
        network.onAction = sent.resolve;
        await counter("first", 7).click();
        await sent.promise;
        const opened = sessions.length;
        for (const session of sessions.filter((s) => s.open)) {
          session.page.send(Buffer.from(encodeControl({
            kind: "closing",
            reason: "protocol",
          })));
          session.page.close();
        }
        await endedAs("first", "ended protocol");
        const unconfirmed = () =>
          page.locator("#first").evaluate((element) => element.dataset.lost);
        expect(await unconfirmed()).toBe("7");
        expect(await page.locator("#first").innerHTML()).toBe("");
        expect(sessions).toHaveLength(opened);
        network.silent = network.onAction = undefined;
        await mount("first");
        await counter("first", 8).waitFor();

        // It also names the action that the worker had not yet handed back.
        // The mount waits for the worker only after its first answer.
        await page.evaluate(() => host.settled("first"));
        await page.evaluate(installWorkerHold);
        await page.evaluate("worker.held = []");
        await counter("first", 8).click();
        for (const session of sessions.filter((s) => s.open)) {
          session.page.send(Buffer.from(encodeControl({
            kind: "closing",
            reason: "protocol",
          })));
          session.page.close();
        }
        await page.evaluate(releaseWorker);
        await endedAs("first", "ended protocol");
        expect(await unconfirmed()).toBe("8");
        // The worker did hand it back, so it became an action.
        expect(await page.locator("#first").getAttribute("data-sent"))
          .toBe("8");
        await mount("first");
        await counter("first", 8).waitFor();

        // It does not wait for a worker that never loads. It names a click
        // that needs it, and also when the host closes the mount.
        const abandon = async (clicks: boolean, end: "protocol" | "closed") => {
          await page.evaluate(() => host.close("first"));
          await page.evaluate("worker.held = []");
          await mount("first");
          await counter("first", 8).waitFor();
          if (clicks) await counter("first", 8).click();
          if (end === "closed") await page.evaluate(() => host.close("first"));
          else {
            for (const session of sessions.filter((s) => s.open)) {
              session.page.send(Buffer.from(encodeControl({
                kind: "closing",
                reason: end,
              })));
              session.page.close();
            }
          }
          await endedAs("first", end === "closed" ? end : "ended " + end);
          expect(await page.locator("#first").innerHTML()).toBe("");
          return await unconfirmed();
        };
        expect(await abandon(false, "protocol")).toBe("");
        expect(await abandon(true, "protocol")).toBe("8");
        expect(await abandon(true, "closed")).toBe("8");
        await page.evaluate("worker.held = undefined");
        await mount("first");
        await counter("first", 8).waitFor();

        // After a refusal for an unknown reason the view is gone, and its
        // session stays. The next session draws the view again. It has the
        // action whose answer was lost, and the one made before the refusal.
        await page.evaluate(() => {
          host.connections.length = 0;
        });
        const unexplained = delegation(
          owner,
          did,
          deployment.identity,
          3_300_000n,
        );
        const unanswered = Promise.withResolvers<void>();
        network.onUnanswered = unanswered.resolve;
        await counter("first", 8).click();
        await unanswered.promise;
        network.onUnanswered = undefined;
        const withheld = Promise.withResolvers<void>();
        const refuse = Promise.withResolvers<void>();
        network.withheld = detached(unexplained);
        network.unexplained = refuse.promise;
        network.onWithheld = () => {
          network.withheld = undefined;
          withheld.resolve();
        };
        await page.evaluate((s) => host.renew(s), unexplained);
        await withheld.promise;
        await counter("first", 8).click();
        refuse.resolve();
        await page.waitForFunction(
          (text) => host.errors.some((e) => e.includes(text)),
          viewRefusalMessage(undefined, "unknown"),
        );
        await page.locator("#first:empty").waitFor({ state: "attached" });
        await page.evaluate(() => host.errors.splice(0));
        expect(await page.evaluate(() => host.connections)).toEqual([]);
        const [refused] = engines(unexplained);
        expect(refused.open).toBe(true);
        await refused.page.close();
        await heard(false);
        await heard(true);
        await counter("first", 10).waitFor();
        expect(engines(unexplained)).toHaveLength(2);

        // A view that lost its connection can be refused before the page knows
        // what became of an action. The host then hears at once that there is a
        // connection again.
        await page.evaluate(() => {
          host.connections.length = 0;
        });
        const acted = Promise.withResolvers<void>();
        network.onUnanswered = acted.resolve;
        await counter("first", 10).click();
        await acted.promise;
        network.onUnanswered = undefined;
        const answered = Promise.withResolvers<void>();
        network.answered = answered.promise;
        network.withheld = detached(unexplained);
        await engines(unexplained)[1].page.close();
        await heard(false);
        await page.locator("#first:empty").waitFor({ state: "attached" });
        await heard(true);
        answered.resolve();
        network.answered = undefined;
        await page.evaluate(() => host.errors.splice(0));
        await engines(unexplained)[2].page.close();
        await heard(false);
        await counter("first", 11).waitFor();
        await heard(true);
        expect(
          await page.evaluate(() => host.connections.map(([, now]) => now)),
        ).toEqual([false, true, false, true]);
        network.onWithheld = network.unexplained = undefined;

        // A mount that the host closes names the action that had no answer, and
        // nothing when no action waits.
        await page.evaluate(() => host.close("first"));
        await endedAs("first", "closed");
        expect(await unconfirmed()).toBe("");
        const act = async (count: number) => {
          await mount("first");
          await counter("first", count).waitFor();
          const { promise, resolve } = Promise.withResolvers<void>();
          network.onUnanswered = resolve;
          await counter("first", count).click();
          await promise;
          network.onUnanswered = undefined;
        };
        await act(11);
        await page.evaluate(() => host.close("first"));
        await endedAs("first", "closed");
        expect(await unconfirmed()).toBe("11");

        // It also names an action made without a connection.
        await mount("first");
        await counter("first", 12).waitFor();
        network.down = true;
        for (const session of sessions.filter((s) => s.open)) {
          session.page.close();
        }
        await heard(false);
        await page.evaluate(watchPress);
        await counter("first", 12).click();
        await page.evaluate("press");
        await page.evaluate(() => host.close("first"));
        await endedAs("first", "closed");
        expect(await unconfirmed()).toBe("12");
        network.down = false;

        // So does a mount that fails, here because its element left the page
        // while the mount opened the address again.
        await act(12);
        const parted = delegation(owner, did, deployment.identity, 3_400_000n);
        network.withheld = detached(parted);
        // The server's answer about the action never comes.
        network.answered = new Promise(() => {});
        const unavailable = Promise.withResolvers<void>();
        network.onUnavailable = () => {
          network.withheld = undefined;
          unavailable.resolve();
        };
        await page.evaluate((s) => host.renew(s), parted);
        await unavailable.promise;
        await page.evaluate(async () => {
          const element = document.getElementById("first")!;
          const { nextSibling, parentNode } = element;
          element.remove();
          if (!element.dataset.ended) {
            await new Promise((resolve) =>
              new MutationObserver(resolve).observe(element, {
                attributeFilter: ["data-ended"],
              })
            );
          }
          parentNode!.insertBefore(element, nextSibling);
        });
        await endedAs("first", "failed");
        expect(await unconfirmed()).toBe("12");
        await page.evaluate(() => host.errors.splice(0));
        network.answered = network.onUnavailable = undefined;
        network.unavailable = 0;
        await mount("first");
        await counter("first", 13).waitFor();

        // A revocation ends the mount, and the host learns why.
        await revoke(deployment, owner, home, did);
        await endedAs("first", "ended authority");
        expect(await unconfirmed()).toBe("");
        expect(await page.locator("#first").innerHTML()).toBe("");

        // A delegation that is not renewed ends the mount when it expires.
        const brief = await page.evaluate(() => host.request());
        await page.evaluate(
          ([s, p]) => host.accept(s, p),
          [delegation(owner, brief, deployment.identity, 15_000n), owner.did],
        );
        await mount("third");
        await counter("third", 13).waitFor();
        await endedAs("third", "ended authority");
        expect(await page.locator("#third").innerHTML()).toBe("");
        expect(await page.evaluate(() => host.errors)).toEqual([]);

        // The same page on an origin the server does not list can read
        // neither the description nor the build, and cannot mount.
        await page.goto(unlisted.origin + "/");
        await ready();
        const stranger = await page.evaluate(() => host.request());
        await page.evaluate(
          ([s, p]) => host.accept(s, p),
          [
            delegation(owner, stranger, deployment.identity, 600_000n),
            owner.did,
          ],
        );
        for (
          const path of ["/.well-known/cf-server", "/build-manifest.json"]
        ) {
          expect(await page.evaluate((p) => host.readable(p), path))
            .toBe("blocked");
        }
        expect(
          await page.evaluate(
            ([i, a]) => host.failure(i, a),
            ["first", address],
          ),
        ).not.toBe("mounted");
      },
      installBuild("../shell/src/row/start.ts"),
      false,
      {
        host_origins: [listed.origin],
        creation: {
          creators: { [owner.did]: 2 },
          invitation_lifetime_ms: 120000,
          invitation_by_secret: true,
        },
      },
    );
  } finally {
    await Promise.all([listed.shutdown(), unlisted.shutdown()]);
  }
}

/**
 * Runs in the page. The page's global `press` resolves when the page has read
 * the worker's answer to the next press.
 */
function watchPress() {
  const post = Worker.prototype.postMessage;
  const press = new Promise((resolve) => {
    Worker.prototype.postMessage = function (
      this: Worker,
      message: { id?: number; entry?: string },
      transfer?: Transferable[] | StructuredSerializeOptions,
    ) {
      const options = Array.isArray(transfer) ? { transfer } : transfer;
      if (message.entry === "submit") {
        Worker.prototype.postMessage = post;
        this.addEventListener("message", ({ data }) => {
          if (data.id === message.id) setTimeout(resolve);
        });
      }
      post.call(this, message, options);
    };
  });
  Object.assign(globalThis, { press });
}

// Playwright's stable Chrome channel on headless Linux images.
const noChrome = Deno.build.os === "linux" &&
  !existsSync("/opt/google/chrome/chrome");

describe("row-host-browser", () => {
  it(
    "drives a host page in Chrome through renewal, a lost connection, a restart, revocation and expiry",
    {
      ignore: noChrome,
    },
    () => chrome(drive, ["--disable-updater-scheduler"]),
  );

  it(
    "drives a host page in WebKit through renewal, a lost connection, a restart, revocation and expiry",
    {
      ignore: !playwrightInstalled("webkit"),
    },
    () => webkit(drive),
  );

  it(
    "saves the last letters that a person typed before the host closed the page",
    {
      ignore: noChrome,
    },
    async () => {
      const owner = new SigningKey();
      const listed = hostServer();
      const install = installBuild("../shell/src/row/start.ts");
      try {
        await withDirectory(
          owner,
          owner.did,
          async (deployment) => {
            const { url, identity } = deployment;
            const { space } = await createSpace(url, identity, owner);
            // A server admits a device only when it hosts the person's home.
            await createSpace(
              url,
              identity,
              owner,
              undefined,
              undefined,
              owner,
            );
            const driver = await RowDriver.connectDirectory(
              url,
              owner,
              identity,
              space,
            );
            const note = await saveInstance(
              driver,
              new URL(
                "../../../patterns/system/notes/note.tsx",
                import.meta.url,
              ),
            );
            await driver.close();
            const build = await newestBuild(new URL(url), identity);
            listed.publish(build, deployment, await buildFiles(build));
            const did = didFromDigest(Uint8Array.fromHex(space));
            const address = `cf://${new URL(url).host}/${did}/cfrow1:${note}`;
            await chrome(async (page) => {
              // A second letter waits this long for the answer to the first.
              let answers = true;
              await page.routeWebSocket(/\/ws$/, (socket) => {
                const server = socket.connectToServer();
                server.onMessage((message) => {
                  if (answers) setTimeout(() => socket.send(message), 300);
                });
              });
              await page.goto(listed.origin + "/");
              await page.locator("body[data-ready=true]").waitFor({
                state: "attached",
              });
              const key = await page.evaluate(() => host.request());
              await page.evaluate(
                ([s, p]) => host.accept(s, p),
                [delegation(owner, key, identity, 600_000n), owner.did],
              );
              const mount = (id: string) =>
                page.evaluate(([i, a]) => host.mount(i, a), [id, address]);
              await mount("first");
              const text = "Milk and honey";
              await page.locator("#first").locator(
                "cf-code-editor[data-version] textarea:not([readonly])",
              ).pressSequentially(text);
              const [rest, end] = await page.evaluate(async () => {
                const element = document.getElementById("first")!;
                const closing = host.close("first");
                // The element belongs to the host again at once.
                const rest = element.innerHTML;
                element.textContent = "Closed";
                await closing;
                return [rest, element.textContent];
              });
              expect([rest, end]).toEqual(["", "Closed"]);
              await mount("second");
              const saved = page.locator(
                "#second cf-code-editor[data-version][data-pending=false] textarea:not([readonly])",
              );
              await saved.waitFor();
              expect(await saved.inputValue()).toBe(text);
              expect(await page.evaluate(() => host.errors)).toEqual([]);

              // The host's own page can go without closing the mount.
              const asked: string[] = [];
              page.on("dialog", async (dialog) => {
                asked.push(dialog.type());
                await dialog.accept();
              });
              const more = " for tea";
              const append = async (letters: string) => {
                await saved.focus();
                await saved.evaluate((element) => {
                  const input = element as HTMLTextAreaElement;
                  const end = input.value.length;
                  input.setSelectionRange(end, end);
                });
                await saved.pressSequentially(letters);
              };
              await append(more);
              const field = page.locator("#second cf-code-editor textarea");
              expect(await field.inputValue()).toBe(text + more);
              // A browser can end a hidden page without another event.
              const kept = await page.evaluate(() => {
                document.dispatchEvent(
                  new Event("visibilitychange", { bubbles: true }),
                );
                return sessionStorage.getItem("cf.row.unsaved.1");
              });
              expect(kept).not.toBe(null);
              await page.reload();
              expect(asked).toEqual(["beforeunload"]);
              await page.locator("body[data-ready=true]").waitFor({
                state: "attached",
              });
              await page.evaluate(() => host.restore());
              await mount("second");
              await saved.waitFor();
              await page.waitForFunction(
                ([element, expected]) => {
                  const input = element as HTMLTextAreaElement;
                  const root = input.getRootNode() as ShadowRoot;
                  return input.value === expected &&
                    root.host.getAttribute("data-pending") === "false";
                },
                [await saved.elementHandle(), text + more] as const,
              ).catch(async (error) => {
                const value = await field.inputValue();
                const errors = await page.evaluate(() => host.errors);
                throw new Error(JSON.stringify({ value, errors }), {
                  cause: error,
                });
              });

              // Nothing else has a text that the tab cannot keep.
              answers = false;
              const lost = [" and", " coffee"];
              await append(lost[0]);
              const part = await page.evaluate(() => {
                document.dispatchEvent(
                  new Event("visibilitychange", { bubbles: true }),
                );
                const part = sessionStorage.getItem("cf.row.unsaved.1");
                const { setItem } = Storage.prototype;
                Storage.prototype.setItem = function (key, value) {
                  if (this === sessionStorage) throw new Error("No room");
                  setItem.call(this, key, value);
                };
                return part;
              });
              expect(part).not.toBe(null);
              // The editor still waits for the server.
              await page.locator("#second cf-code-editor textarea")
                .pressSequentially(lost[1]);
              await page.evaluate(() => host.close("second"));
              const report = page.locator("body > div").filter({
                hasText: "This text may not have been saved:",
              });
              expect(await report.locator("p").textContent()).toBe(
                lost.join(""),
              );
              expect(
                await page.evaluate(() =>
                  sessionStorage.getItem("cf.row.unsaved.1")
                ),
              ).toBe(null);
            });
          },
          install,
          false,
          { host_origins: [listed.origin] },
          "commonfabric-row-server",
          3,
        );
      } finally {
        await listed.shutdown();
      }
    },
  );
});

/**
 * Draws the guest in the shell, whose policy admits no inline script, from
 * sign-in through its other panels, an update and the embedded route.
 */
async function exerciseShell(
  page: Page,
  address: string,
  url: string,
  seed: Uint8Array,
) {
  const violations: string[] = [];
  await page.exposeFunction("violated", (violation: string) => {
    violations.push(violation);
  });
  await page.addInitScript(() => {
    document.addEventListener("securitypolicyviolation", (event) => {
      Reflect.get(globalThis, "violated")(
        event.effectiveDirective + " " + event.blockedURI,
      );
    });
  });
  const route = rowLocation(new URL(url), { address, embed: false });
  await page.goto(
    route.href + "#k=" +
      seed.toBase64({ alphabet: "base64url", omitPadding: true }),
  );
  await page.getByRole("button", { name: "Sign in", exact: true }).click();
  const holder = page.locator("cf-iframe iframe");
  const frame = holder.contentFrame().locator("iframe");
  const button = frame.contentFrame().locator("button");
  await button.filter({ hasText: /^0$/ }).waitFor();
  await page.locator('cf-map .map-pin[title="Park"]').waitFor();
  for (const element of [holder, frame]) {
    expect(await element.getAttribute("sandbox")).toBe("allow-scripts");
    expect(await element.getAttribute("title")).toBe("Board");
  }
  expect(await button.getAttribute("data-popup")).toBe("blocked");
  expect(await button.getAttribute("data-navigation")).toBe("blocked");
  expect(
    await button.evaluate(() => [
      self.origin,
      location.href,
      parent.length,
      parent.parent.length,
    ]),
  ).toEqual(["null", "about:srcdoc", 0, 0]);
  await button.click();
  await frame.contentFrame().locator("button[data-outcome=committed]")
    .filter({ hasText: /^2$/ }).waitFor();

  await page.getByRole("link", { name: "Inspector" }).click();
  await page.getByRole("button", { name: "Show source history" }).waitFor();
  await page.getByRole("link", { name: "Members" }).click();
  await page.getByRole("button", { name: "Make single-use link" }).waitFor();
  await page.getByRole("link", { name: "History" }).click();
  await page.getByLabel("History position").waitFor();

  await page.goto(route.href);
  await button.filter({ hasText: /^2$/ }).waitFor();
  await page.evaluate(() =>
    history.replaceState({ ...history.state, cfUpdate: true }, "")
  );
  await page.reload();
  await button.filter({ hasText: /^2$/ }).waitFor();
  expect(await page.evaluate(() => history.state.cfUpdate)).toBeUndefined();

  await page.goto(rowLocation(new URL(url), { address, embed: true }).href);
  await button.filter({ hasText: /^2$/ }).waitFor();
  expect(violations).toEqual([]);
}

/** Where the installed pattern is drawn, and which pattern it is. */
type Surface = "host" | "shell" | "links" | "refusal" | "rows";

/** Installs the pattern and the exact script that speaks the v1 port protocol. */
async function compiledGuest(page: Page, surface: Surface = "host") {
  const links = surface === "links";
  const plain = links || surface === "refusal" || surface === "rows";
  const seed = crypto.getRandomValues(new Uint8Array(32));
  const owner = new SigningKey(seed);
  const listed = hostServer();
  try {
    await withDirectory(
      owner,
      owner.did,
      async (deployment) => {
        const { url, identity } = deployment;
        await createSpace(url, identity, owner, undefined, undefined, owner);
        const lineage = crypto.getRandomValues(new Uint8Array(32)).toHex();
        const { space } = await createSpace(url, identity, owner, lineage);
        const driver = await RowDriver.connectDirectory(
          url,
          owner,
          identity,
          space,
        );
        const encode = (text: string) => new TextEncoder().encode(text);
        const modules = new Map([
          [
            "main.tsx",
            encode(
              links
                ? linkPattern
                : surface === "refusal"
                ? refusalPattern
                : surface === "rows"
                ? rowsPattern
                : `
import { guest, handler, pattern, UI, type Default, type Presence } from "@commonfabric/pattern-language";
interface State { count: Default<number,0>; cursor:Presence<number> }
interface Contract { inputs: {count:number}; verbs:{increment:{by:number}}; presence:{cursor:number}; self:{}; participants:{} }
const Board=guest<Contract>({document:"./index.html",script:"./guest.js", assets:"./assets"});
const increment=handler<{by:number},State>((e,s)=>{s.count=s.count+e.by;});
export default pattern<State,{}>((s)=>({[UI]:<cf-theme>
  <Board count={s.count} onIncrement={increment(s)} cursor={s.cursor} self participants title="Board"/>
  <cf-map markers={[{position:{lat:42,lng:-71},title:"Park"}]} center={{lat:42,lng:-71}} zoom={10} selection={s.count}/>
</cf-theme>}));
`,
            ),
          ],
          ["index.html", encode("<button>Waiting</button>")],
          ["assets/icon.png", new Uint8Array(70 * 1024).fill(255)],
          [
            "guest.js",
            encode(`
addEventListener("message",function listen(event) {
 if (event.source!==parent || event.data.kind!=="guest-port") return;
 removeEventListener("message",listen);
 const [port]=event.ports;
 const button=document.querySelector("button");
 try { button.dataset.popup=window.open("about:blank")?"opened":"blocked"; }catch{button.dataset.popup="blocked";}
 try { parent.location="https://invalid.test/"; } catch {button.dataset.navigation="blocked";}
 port.onmessage=({data})=>{
   if(data.kind==="init"){
     button.dataset.viewer=data.self.id;
     button.dataset.member=String(data.participants.some(p=>p.id===data.self.id));
     port.postMessage({kind:"present",name:"cursor",value:7});
   }
   if(data.presence?.cursor?.some(e=>e.own && e.number===0 && e.value===7)){
     button.dataset.cursor="seen";
     port.postMessage({kind:"present",name:"cursor"});
   } else if(data.presence?.cursor?.length===0 && button.dataset.cursor==="seen"){
     button.dataset.cursor="cleared";
   }
   if(data.inputs)button.textContent=String(data.inputs.count);
   if(data.kind==="outcome")button.dataset.outcome=data.outcome.kind;
 };
 button.onclick=()=>port.postMessage({kind:"call",name:"increment",args:{by:2},call:1});
 port.postMessage({kind:"hello",version:1});
});
`),
          ],
        ]);
        if (plain) {
          for (const path of [...modules.keys()]) {
            if (path !== "main.tsx") modules.delete(path);
          }
        }
        try {
          const lock = encode(emptyPlanLock(lineage));
          const preview = await driver.save(
            { entry: "main.tsx", modules, lock },
            "update",
            undefined,
            { check: true, condition: { kind: "first" } },
          );
          if (!plain) {
            expect(preview.guests).toHaveLength(1);
            expect(preview.guests![0]).toContain("input count");
            expect(preview.guests![0]).toContain("verb increment");
            expect(preview.guests![0]).toContain("grants []");
          }
          const { result } = await driver.save(
            { entry: "main.tsx", modules, lock },
            "update",
            undefined,
            {
              condition: { kind: "first" },
              clientEventId: crypto.getRandomValues(new Uint8Array(32)).toHex(),
            },
          );
          if (
            result.kind !== "accepted" || result.outcome.kind !== "committed"
          ) throw new Error(Deno.inspect(result));
          await instantiate(driver, lineage);
        } finally {
          await driver.close();
        }
        const build = await newestBuild(new URL(url), identity);
        const served = new Map<string, Bytes>();
        for (const file of build.manifest.files) {
          served.set(
            file.path,
            new Uint8Array(
              await (await build.file(file.name).blob()).arrayBuffer(),
            ),
          );
        }
        listed.publish(build, deployment, served);
        const address = "cf://" + new URL(url).host + "/" +
          didFromDigest(Uint8Array.fromHex(space)) + "/~root";
        await page.goto(listed.origin + "/");
        await page.locator("body[data-ready=true]").waitFor({
          state: "attached",
        });
        const did = await page.evaluate(() => host.request());
        await page.evaluate(([s, p]) => host.accept(s, p), [
          delegation(owner, did, deployment.identity, 600000n),
          owner.did,
        ]);
        const mount = () =>
          page.evaluate((a) => host.mount("first", a), address);
        await page.route(
          "https://tile.openstreetmap.org/**",
          (route) => route.abort(),
        );
        if (surface === "shell") {
          await exerciseShell(page, address, url, seed);
          return;
        }
        if (surface === "refusal") {
          await exerciseRefusal(page, address);
          return;
        }
        if (surface === "rows") {
          await exerciseNewRow(page, address, url);
          return;
        }
        if (links) {
          const client = await RowDriver.connectDirectory(
            url,
            owner,
            identity,
            space,
          );
          try {
            await exerciseLinks(page, address, url, seed, client);
          } finally {
            await client.close();
          }
          return;
        }
        await mount();
        const frame = page.locator("#first cf-iframe iframe");
        const button = frame.contentFrame().locator("button");
        await button.filter({ hasText: /^0$/ }).waitFor();
        const pin = page.locator('#first cf-map .map-pin[title="Park"]');
        await pin.and(page.locator(".selected")).waitFor();
        const text = (element: Element) =>
          getComputedStyle(element).getPropertyValue("--cf-theme-color-text");
        expect(await pin.evaluate(text)).toBe("#123456");
        expect(await button.evaluate(text)).toBe("#123456");
        await page.evaluate(() => host.restyle("first"));
        await frame.contentFrame().locator('html[data-density="spacious"]')
          .waitFor({ state: "attached" });
        expect(await pin.evaluate(text)).toBe("#654321");
        expect(await button.evaluate(text)).toBe("#654321");
        expect(await frame.getAttribute("sandbox")).toBe("allow-scripts");
        expect(await button.getAttribute("data-popup")).toBe("blocked");
        expect(await button.getAttribute("data-navigation")).toBe("blocked");
        const id = await button.getAttribute("data-viewer");
        expect(id).toMatch(/^[a-f0-9-]{36}$/);
        expect(id).not.toBe(owner.did);
        expect(await button.getAttribute("data-member")).toBe("true");
        await frame.contentFrame().locator("button[data-cursor=cleared]")
          .waitFor();
        await button.click();
        await frame.contentFrame().locator("button[data-outcome=committed]")
          .filter({ hasText: /^2$/ }).waitFor();
        await pin.and(page.locator(".selected")).waitFor({ state: "detached" });
        await page.evaluate(
          (statement) => host.renew(statement),
          delegation(owner, did, deployment.identity, 1_200_000n),
        );
        await frame.contentFrame().locator(
          `button[data-viewer]:not([data-viewer="${id}"])`,
        ).filter({ hasText: /^2$/ }).waitFor();
        const renewed = await button.getAttribute("data-viewer");
        await page.evaluate(() => host.close("first"));
        await frame.waitFor({ state: "detached" });
        await mount();
        await button.filter({ hasText: /^2$/ }).waitFor();
        expect(await button.getAttribute("data-viewer")).not.toBe(renewed);
        expect(await page.evaluate(() => host.errors)).toEqual([]);
        await page.evaluate(() => host.close("first"));
      },
      installBuild("../shell/src/row/start.ts"),
      false,
      {
        host_origins: [listed.origin],
        features: {
          offers: ["base", "presence", "d52-compact"],
          requires: ["base"],
        },
        presence: {
          max_presence_bytes: 1024,
          max_presence_rate_per_sec: 30,
          max_room_entries: 100,
          max_principal_room_entries: 2,
          presence_flush_interval_ms: 16,
        },
        creation: {
          creators: { [owner.did]: 3 },
          invitation_lifetime_ms: 120000,
          invitation_by_secret: true,
        },
      },
      "cf",
    );
  } finally {
    await listed.shutdown();
  }
}

describe("compiled guest", () => {
  it(
    "renders a sandboxed guest across origins and commits its verb before a fresh mount",
    { ignore: noChrome },
    () => chrome((page) => compiledGuest(page)),
  );

  it("draws the guest in the shell under its page policy", {
    ignore: noChrome,
  }, () => chrome((page) => compiledGuest(page, "shell")));

  it("draws the guest in the shell under its page policy in WebKit", {
    ignore: !playwrightInstalled("webkit"),
  }, () => webkit((page) => compiledGuest(page, "shell")));
});

const linkPattern = `
import { handler,pattern,open,UI,TITLE,type PatternState,type Default,type Confidential,type PerUser } from "@commonfabric/pattern-language";
type Room={title:string};
type Private=readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:"${
  new SigningKey().did
}"}];
type State={captured:Default<string,"">;typed:PerUser<Default<string,"">>;secret:Confidential<Default<number,0>,Private>;hidden:Confidential<Default<Room[],[]>,Private>;bookmark:Confidential<Default<string,"https://private.example.test/">,Private>;rooms:Default<Room[],[]>;title:Default<string,"Rooms">;url:Default<string,"">};
const add=handler<void,State>((_,s)=>{
 s.rooms.push({title:s.title});
 const room=s.rooms.at(-1);
 if(room===undefined)throw new Error("Room absent");
 return open(room);
});
const clear=handler<void,State>((_,s)=>{s.title="";});
const save=handler<{value:string},State>((e,s)=>{s.typed=e.value;});
const capture=handler<{value:string},State>((e,s)=>{s.captured=e.value;});
const rename=handler<void,State>((_,s)=>{s.title=s.title==="Updated"?"Again":"Updated";s.url="https://example.test/?title="+s.title;});
export default pattern((s:PatternState<State>)=>({
 add:add(s),[TITLE]:s.title,
 [UI]:<div>
 <button onClick={clear(s)}>Clear title</button>
 <button onClick={add(s)}>Add room</button><button onClick={rename(s)}>Rename</button>
 {s.rooms.map(room=><a href={room}>Room {room.title}</a>)}
 <a href={s.rooms.at(s.secret)}><span>Private room</span></a>
 <a href={s.hidden.at(0)}><span>Private list</span></a>
 <a href={s.bookmark}><span>Private bookmark</span></a>
 <a href={s.rooms.at(0)}><span>First room</span></a><a href={undefined}>Missing</a>
 <a href="https://example.test/constant">Constant</a>
 <a href="mailto:team@example.org">Email</a>
 <a href="tel:+15550123">Call</a>
 <input aria-label="Bookmark URL" onInput={save(s)}/>
 <a href={s.typed}>Typed</a>
 <button onClick={()=>capture(s)({value:"https://example.test/captured/"+s.title})}>Capture</button>
 <a href={s.captured}><span>Captured</span></a>
 <span>Saved {s.captured.length}</span>
 <a href={s.url}><span>Composed</span></a>
 <a href="javascript:alert(1)"><span>Script</span></a><a href="data:text/plain,hi"><span>Data</span></a>
 <a href="blob:bad"><span>Blob</span></a><a href="file:///bad"><span>File</span></a><a href="cf://bad"><span>Address</span></a>
 <a href="https://user@invalid.test"><span>User</span></a><a href="bad"><span>Invalid</span></a>
 </div>
}));
`;

/** Drives the same installed plan in a host page and in the shell. */
async function exerciseLinks(
  page: Page,
  address: string,
  url: string,
  seed: Uint8Array,
  client: RowDriver,
) {
  const initial = await page.evaluate(
    () => [location.href, history.length, document.title],
  );
  const requests: string[] = [];
  const referrers: string[] = [];
  await page.context().route(
    /^https:\/\/(?:private\.)?example\.test\//,
    async (route) => {
      requests.push(route.request().url());
      referrers.push(route.request().headers().referer ?? "");
      await route.fulfill({ contentType: "text/html", body: "Opened" });
    },
  );
  await page.evaluate((a) => host.mount("first", a), address);
  const constant = page.getByRole("link", { name: "Constant" });
  await constant.waitFor();
  const email = page.getByRole("link", { name: "Email" });
  const call = page.getByRole("link", { name: "Call" });
  expect(await page.locator("#first a").count()).toBe(3);
  const hrefs = page.locator(
    '#first a[href][rel="noopener noreferrer"][target="_blank"]',
  );
  expect(
    await hrefs.evaluateAll((all) => all.map((a) => a.getAttribute("href"))),
  ).toEqual([
    "https://example.test/constant",
    "mailto:team@example.org",
    "tel:+15550123",
  ]);
  for (
    const name of [
      "First room",
      "Script",
      "Data",
      "Blob",
      "File",
      "Address",
      "User",
      "Invalid",
    ]
  ) {
    await page.getByText(name, { exact: true }).click();
  }
  expect(await page.evaluate(() => host.addresses)).toEqual([]);
  expect(await page.evaluate(() => host.titles)).toEqual(["Rooms"]);
  for (const link of [constant, email, call]) {
    await link.evaluate((a) => (a as HTMLElement).click());
  }
  expect(await page.evaluate(() => host.urls)).toEqual([]);
  await constant.click();
  await email.click();
  await call.press("Enter");
  const released = [
    "https://example.test/constant",
    "mailto:team@example.org",
    "tel:+15550123",
  ];
  expect(await page.evaluate(() => host.urls)).toEqual(released);
  expect(page.context().pages()).toHaveLength(1);
  await page.getByText("Add room").click();
  await page.waitForFunction(() => host.addresses.length === 1);
  const destination = await page.evaluate(() => host.addresses[0]);
  const room = page.getByRole("link", { name: "Room Rooms" });
  await page.getByRole("link", { name: "First room" }).waitFor();
  for (const name of ["Private room", "Private list", "Private bookmark"]) {
    await page.getByText(name, { exact: true }).click();
    expect(await page.getByRole("link", { name }).count()).toBe(0);
  }
  expect(await room.getAttribute("href")).toBeNull();
  await room.evaluate((element) => (element as HTMLElement).click());
  expect(await page.evaluate(() => host.addresses)).toEqual([destination]);
  await room.click();
  await page.getByText("Rename").click();
  await page.waitForFunction(() => host.titles.at(-1) === "Updated");
  await page.getByText("Composed", { exact: true }).click();
  expect(await page.getByRole("link", { name: "Composed" }).count()).toBe(0);
  expect(await page.evaluate(() => host.urls)).toEqual(released);
  expect(await page.evaluate(() => host.addresses)).toEqual([
    destination,
    destination,
  ]);
  expect(
    await page.evaluate(() => [location.href, history.length, document.title]),
  ).toEqual(initial);
  expect(requests).toEqual([]);
  await page.evaluate(() => host.close("first"));
  const deliveries: string[] = [];
  page.on("websocket", (socket) => {
    socket.on("framereceived", ({ payload }) => {
      if (typeof payload !== "string") {
        deliveries.push(new TextDecoder().decode(browserFrame(payload)));
      }
    });
  });
  const route = rowLocation(new URL(url), { address, embed: false });
  await page.goto(
    route.href + "#k=" +
      seed.toBase64({ alphabet: "base64url", omitPadding: true }),
  );
  await page.getByRole("button", { name: "Sign in", exact: true }).click();
  await constant.waitFor();
  expect(await page.title()).toBe("Updated");
  expect(requests).toEqual([]);
  async function opensTab(activate: () => Promise<void>) {
    const tab = page.context().waitForEvent("page");
    await activate();
    const opened = await tab;
    await opened.getByText("Opened").waitFor();
    expect(await opened.evaluate(() => [opener === null, document.referrer]))
      .toEqual([true, ""]);
    await opened.close();
    expect(page.url()).toBe(route.href);
  }
  await opensTab(() => constant.click());
  const typed = "https://example.test/typed?email=a@b.com";
  await page.getByLabel("Bookmark URL").fill(typed);
  const dialog = page.getByRole("dialog");
  // Only this person may read the address that they typed.
  const own = page.getByRole("link", { name: "Typed" });
  await own.waitFor();
  expect(await own.getAttribute("href")).toBe(typed);
  await opensTab(() => own.click());
  // A press on a control inside a link does not follow the link, also if the
  // control keeps the press from the link. A script cannot follow it either.
  await own.evaluate((link) => {
    const control = document.createElement("button");
    control.textContent = "Inside";
    for (const type of ["click", "auxclick"]) {
      control.addEventListener(type, (event) => event.stopPropagation());
    }
    link.append(control);
    for (const button of [0, 1]) {
      const type = button ? "auxclick" : "click";
      link.dispatchEvent(
        new MouseEvent(type, { button, bubbles: true, cancelable: true }),
      );
    }
  });
  const inside = page.getByRole("button", { name: "Inside" });
  await inside.click();
  await inside.click({ button: "middle" });
  await inside.evaluate((control) => control.remove());
  await page.locator(`a[href="${typed}"]`).waitFor();
  expect(page.context().pages()).toHaveLength(1);
  expect(await dialog.count()).toBe(0);
  expect(requests).toEqual(["https://example.test/constant", typed]);
  expect(referrers).toEqual(["", ""]);
  await page.getByRole("button", { name: "Capture", exact: true }).click();
  const captured = "https://example.test/captured/Updated";
  await page.getByText(`Saved ${captured.length}`, { exact: true }).waitFor();
  for (const name of ["Captured", "Composed"]) {
    expect(await page.getByRole("link", { name }).count()).toBe(0);
    await page.getByText(name, { exact: true }).click();
    expect(await dialog.count()).toBe(0);
  }
  expect(requests).toEqual(["https://example.test/constant", typed]);
  expect(page.context().pages()).toHaveLength(1);
  expect(deliveries.some((frame) => frame.includes(typed))).toBe(true);
  for (
    const withheld of [
      captured,
      "https://example.test/?title=Updated",
    ]
  ) {
    expect(deliveries.some((frame) => frame.includes(withheld))).toBe(false);
  }
  const root = await client.resolve(address);
  if (root.kind !== "found") throw new Error("Missing root");
  const api = await client.describe(root.entity);
  expect(api.exports.some((e) => e.kind === "title")).toBe(true);
  const add = api.exports.find((e) => e.kind === "verb" && e.name === "add");
  if (add?.kind !== "verb") throw new Error("Missing add");
  expect(add.result.kind).toBe("opened");
  const event = client.event(add.id, new Uint8Array(4), undefined, {
    instance: root.entity,
    planHash: api.planHash,
  });
  const receipt = await client.invoke(event);
  expect(receipt.kind).toBe("committed");
  expect("opened" in receipt).toBe(false);
  await page.getByRole("link", { name: "Room Updated" }).waitFor();
  expect(page.url()).toBe(route.href);
  await page.reload();
  await constant.waitFor();
  expect((await client.invoke(event)).kind).toBe("committed");
  await page.evaluate(() => document.body.dataset.mounted = "yes");
  await page.getByText("Rename", { exact: true }).click();
  await page.waitForFunction(() => document.title === "Again");
  expect(await page.locator("body").getAttribute("data-mounted")).toBe("yes");
  expect(page.url()).toBe(route.href);
  const middle = page.context().waitForEvent("page");
  await room.click({ button: "middle" });
  const other = await middle;
  await other.waitForURL(
    rowLocation(new URL(url), { address: destination, embed: false }).href,
  );
  await other.close();
  expect(page.url()).toBe(route.href);
  await room.click();
  await page.waitForURL(
    rowLocation(new URL(url), { address: destination, embed: false }).href,
  );
  await constant.waitFor();
  expect(await page.title()).toBe("Again");
  await page.getByText("Clear title", { exact: true }).click();
  await page.waitForFunction(
    (address) => document.title === address,
    destination,
  );
}

describe("links and title", () => {
  it("T-CLIENT-31 hands requests to an embedder and navigates from the shell", {
    ignore: noChrome,
  }, () => chrome((page) => compiledGuest(page, "links")));

  it("T-CLIENT-31 follows released links in WebKit", {
    ignore: !playwrightInstalled("webkit"),
  }, () => webkit((page) => compiledGuest(page, "links")));
});

const refusalPattern = await Deno.readTextFile(
  new URL("./refusal.fixture.tsx", import.meta.url),
);

/** Refuses actions of views that a scrolled host page mounts. */
async function exerciseRefusal(page: Page, address: string) {
  const alert = page.getByRole("alert");
  const dismiss = page.getByRole("button", { name: "Dismiss" });
  const buy = (id: string) =>
    page.locator("#" + id).getByRole("button", { name: "Buy two" });
  const mount = (id: string) =>
    page.evaluate(([i, a]) => host.mount(i, a), [id, address]);
  // The point where the message's text starts, and what a press there meets.
  const place = () =>
    alert.evaluate((message) => {
      const { x, y } = message.getBoundingClientRect();
      const tree = message.getRootNode() as Document | ShadowRoot;
      return {
        y,
        uncovered: message.contains(tree.elementFromPoint(x + 2, y + 2)),
      };
    });

  // The host's own rules reach neither the message nor its column.
  await page.evaluate(() => {
    const bar = document.createElement("header");
    bar.style.cssText = "position:fixed; inset:0 0 auto; height:90px;" +
      "background:Canvas; z-index:1";
    const rules = document.createElement("style");
    rules.textContent = ":root { scroll-padding-top:90px }" +
      "body > div { min-height:100vh } p { display:none }";
    document.body.append(bar);
    document.head.append(rules);
  });
  await mount("first");
  await buy("first").press("Enter");
  await alert.waitFor();
  expect(await page.evaluate(() => scrollY)).toBeGreaterThan(1000);
  expect(await place()).toMatchObject({ uncovered: true });
  const { y } = await place();
  expect(y).toBeGreaterThanOrEqual(90);
  expect(y).toBeLessThan(150);
  expect(
    await page.locator("body > .cf-notices").evaluate((e) =>
      e.getBoundingClientRect().height
    ),
  ).toBeLessThan(120);

  // The keyboard returns to the control that was refused.
  await dismiss.press("Enter");
  await alert.waitFor({ state: "detached" });
  expect(
    await buy("first").evaluate((button) => button === document.activeElement),
  ).toBe(true);
  await page.evaluate(() => host.close("first"));

  // A modal dialog of the host makes the rest of the page inert. This one is
  // in a component's shadow tree and shows the view through a slot. The
  // view's own element has no size.
  await page.evaluate(() => {
    const component = document.createElement("div");
    const dialog = document.createElement("dialog");
    dialog.append(document.createElement("slot"));
    component.attachShadow({ mode: "open" }).append(dialog);
    const second = document.getElementById("second")!;
    second.style.display = "contents";
    component.append(second);
    document.body.append(component);
    dialog.showModal();
  });
  await mount("second");
  await buy("second").click();
  await alert.waitFor();
  expect(await place()).toMatchObject({ uncovered: true });
  await dismiss.click();
  await alert.waitFor({ state: "detached" });

  // A message goes with its view, also when the host leaves the mount open.
  await buy("second").click();
  await alert.waitFor();
  await page.evaluate(() => {
    const second = document.getElementById("second")!;
    second.replaceWith(document.createElement("section"));
  });
  await alert.waitFor({ state: "detached" });
  expect(await page.locator(".cf-notices").count()).toBe(0);
}

describe("refused action", () => {
  it(
    "shows the reason in the window of a scrolled host page and in its dialog",
    {
      ignore: noChrome,
    },
    () => chrome((page) => compiledGuest(page, "refusal")),
  );
});

const rowsPattern = await Deno.readTextFile(
  new URL("./chosen-row.fixture.tsx", import.meta.url),
);

/** Closes a mount while a press in a new row waits for the row's identifier. */
async function exerciseNewRow(page: Page, address: string, server: string) {
  let silent = false;
  let refuses = false;
  let connection: WebSocketRoute | undefined;
  const socket = new URL("/ws", server);
  socket.protocol = "ws:";
  await page.routeWebSocket(socket.href, (route) => {
    connection = route;
    const upstream = route.connectToServer();
    upstream.onMessage((message) => {
      if (silent) return;
      const bytes = browserFrame(message as Buffer);
      const reply = refuses && hasRoute(bytes[5])
        ? decodeServerMessage(bytes)
        : undefined;
      const asked = reply?.kind === "first"
        ? reply
        : reply?.kind === "frame"
        ? reply.deltas.find((d) => d.requestId)
        : undefined;
      if (!reply || !("seq" in reply) || !asked?.requestId) {
        route.send(message);
        return;
      }
      refuses = false;
      route.send(Buffer.from(encodeMessage({
        kind: "refusal",
        seq: reply.seq,
        subId: asked.subId,
        requestId: asked.requestId,
        reason: "refused",
      })));
    });
    route.onClose(() => upstream.close());
  });
  const first = page.locator("#first");
  const press = (name: string) =>
    first.getByRole("button", { name, exact: true }).click();
  const mount = () => page.evaluate((a) => host.mount("first", a), address);
  const close = async () => {
    await page.evaluate(() => host.close("first"));
    await page.locator("#first[data-ended=closed]").waitFor({
      state: "attached",
    });
    return await first.getAttribute("data-lost");
  };

  await mount();
  await press("Plant");
  await press("Choose");
  await first.getByRole("button", { name: "Choose", pressed: true }).waitFor();
  await page.evaluate(() => host.settled());
  expect(await close()).toBe("");

  await mount();
  await first.getByRole("button", { name: "Choose" }).waitFor();
  silent = true;
  await press("Plant");
  await first.getByRole("button", { name: "Choose" }).nth(1).click();
  await press("Water");
  expect(await close()).toBe("Plant,Choose,Water");
  expect(await first.getAttribute("data-sent")).toBe("Plant");
  expect(await page.evaluate(() => host.errors)).toEqual([]);

  // The next session refuses the view, and the page opens the address again.
  // The mount still names the presses that waited in the refused view.
  silent = false;
  await mount();
  const chooses = first.getByRole("button", { name: "Choose" });
  await chooses.nth(1).waitFor();
  silent = true;
  await press("Plant");
  await chooses.nth(2).click();
  await press("Water");
  silent = false;
  refuses = true;
  await connection!.close();
  await page.waitForFunction(() => host.errors.length > 0);
  await chooses.nth(2).waitFor();
  await page.evaluate(() => host.settled());
  expect(refuses).toBe(false);
  expect(await close()).toBe("Choose,Water");
  expect(await first.getAttribute("data-sent")).toBe("");
}

describe("press in a new row", () => {
  it("is named when the host closes the mount before the server answers", {
    ignore: noChrome,
  }, () => chrome((page) => compiledGuest(page, "rows")));
});
