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

import {
  createPlanLock,
  serializePlanLock,
} from "@commonfabric/pattern-compiler/plan";
import {
  type Bytes,
  type Control,
  decodeControl,
  encodeControl,
  spaceArguments,
} from "@commonfabric/row-client/protocol";
import { describe, it } from "@commonfabric/test-support/test";

import {
  chrome,
  type Page,
  playwrightInstalled,
  webkit,
  type WebSocketRoute,
} from "../../row-client/integration/browser.ts";
import {
  createSpace,
  instantiate,
} from "../../row-client/integration/directory.ts";
import { newestBuild } from "../../row-client/src/boot/reload.ts";
import { RowDriver } from "../../row-client/src/driver/mod.ts";
import {
  didFromDigest,
  encodeDelegation,
  encodeRevocation,
  fullScope,
  issueDelegation,
  SigningKey,
  signRevocation,
} from "../../row-client/src/identity/mod.ts";
import {
  installBuild,
  seedCounter,
  withDirectory,
} from "./row-shell-directory.ts";

/** What the host page offers the test, defined by its inline module. */
interface HostPage {
  request(): string;
  accept(statement: string, principal: string): Promise<string[]>;
  renew(statement: string): Promise<string>;
  restore(): Promise<string[] | undefined>;
  mount(id: string, address: string): Promise<void>;
  failure(id: string, address: string): Promise<string>;
  close(id: string): Promise<void>;
  readable(path: string): Promise<number | string>;
  errors: string[];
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
const assets = { worker, wasm };
const mounts = new Map();
let request, device;
const describe = (d) => [d.principal, d.did, String(d.expires)];
globalThis.host = {
  errors: [],
  request() {
    request = row.DeviceIdentity.request(localStorage);
    return request.did;
  },
  async accept(hex, principal) {
    device = await request.accept(Uint8Array.fromHex(hex), principal);
    return describe(device);
  },
  async renew(hex) {
    await device.accept(Uint8Array.fromHex(hex));
    return String(device.expires);
  },
  async restore() {
    device = await row.DeviceIdentity.restore(localStorage);
    return device && describe(device);
  },
  async mount(id, address) {
    const element = document.getElementById(id);
    delete element.dataset.ended;
    const mount = await row.mountAddress(
      element,
      address,
      { deployment, device, assets, onError: (e) => host.errors.push(String(e)) },
    );
    mounts.set(id, mount);
    mount.ended.then((end) => {
      const reason = end.message?.reason;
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
function delegation(person: SigningKey, delegate: string, lifetimeMs: bigint) {
  const notBefore = BigInt(Date.now()) - 1000n;
  return encodeDelegation(issueDelegation(person, {
    kind: "represents",
    delegate,
    scope: fullScope,
    notBefore,
    expires: notBefore + lifetimeMs,
  })).toHex();
}

/** One session socket of the page, as its route saw it. */
interface Session {
  /** `row` for a directory session, `engine` for a pattern's. */
  kind: string;

  /** The hex of the delegation the session opened with. */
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
async function routeSessions(page: Page, server: string) {
  const sessions: Session[] = [];
  const socket = new URL("/ws", server);
  socket.protocol = "ws:";
  await page.routeWebSocket(socket.href, (route) => {
    const upstream = route.connectToServer();
    const session: Session = { kind: "", chain: "", open: true, page: route };
    sessions.push(session);
    const closed = () => {
      if (!session.open) return;
      session.open = false;
      const count = sessions.filter((s) => !s.open).length;
      page.evaluate((n) => {
        document.body.dataset.closed = String(n);
      }, count).catch(() => {});
    };
    route.onMessage((message) => {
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
      upstream.send(message);
    });
    upstream.onMessage((message) => route.send(message));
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
        unlisted.publish(build, deployment, served);
        const sessions = await routeSessions(page, deployment.url);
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
        // Waits for both views drawn again, then marks what they drew.
        const redrawn = async (count: number) => {
          await Promise.all(
            ["first", "second"].map((id) =>
              counter(id, count).and(page.locator(":not([data-stale])"))
                .waitFor()
            ),
          );
          await stale(count);
        };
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
          sessions.filter((s) => s.kind === "engine" && s.chain === chain);

        expect((await page.goto(listed.origin + "/"))?.status()).toBe(200);
        await ready();
        const before = await page.evaluate(
          () => [location.href, String(history.length), document.title],
        );

        // The page gives out only its key's identifier, and the host signs
        // for it where the person's key is.
        const did = await page.evaluate(() => host.request());
        const first = delegation(owner, did, 600_000n);
        expect(
          await page.evaluate(
            ([s, p]) => host.accept(s, p),
            [first, owner.did],
          ),
        ).toEqual([owner.did, did, expect.any(String)]);
        await mount("first");
        await mount("second");
        await both(1);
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

        // A renewal moves both views onto sessions under the newer
        // statement without drawing them again: the elements, and the focus
        // in one of them, stay.
        await stale(2);
        await counter("first", 2).focus();
        const closedBefore = sessions.filter((s) => !s.open).length;
        const newer = delegation(owner, did, 1_200_000n);
        await page.evaluate((s) => host.renew(s), newer);
        await closedAt(closedBefore + 2);
        expect(engines(newer)).toHaveLength(2);
        expect(engines(first).map((s) => s.open)).toEqual([false, false]);
        expect(
          sessions.filter((s) => s.kind === "row" && s.chain === newer),
        ).toEqual([]);
        expect(
          await page.evaluate(() =>
            document.activeElement instanceof HTMLElement
              ? document.activeElement.dataset.stale
              : undefined
          ),
        ).toBe("true");
        await counter("second", 2).click();
        await both(3);

        // A lost connection opens the address again and draws it again.
        await stale(3);
        const lost = sessions.filter((s) => s.open);
        expect(lost.map((s) => s.kind)).toEqual(["engine", "engine"]);
        for (const session of lost) session.page.close();
        await redrawn(3);
        await counter("first", 3).click();
        await both(4);
        await stale(4);

        // So does the server's notice of a restart, after the interval it
        // states.
        for (const session of sessions.filter((s) => s.open)) {
          session.page.send(Buffer.from(encodeControl({
            kind: "closing",
            reason: "restart",
            retryAfterMs: 200,
          })));
          session.page.close();
        }
        await redrawn(4);
        await counter("second", 4).click();
        await both(5);

        // After a reload the page restores the renewed device.
        await page.reload();
        await ready();
        const restored = await page.evaluate(() => host.restore());
        expect(restored?.slice(0, 2)).toEqual([owner.did, did]);
        await mount("first");
        await counter("first", 5).waitFor();

        // A revocation ends the mount, and the host learns why.
        await revoke(deployment, owner, home, did);
        await endedAs("first", "ended authority");
        expect(await page.locator("#first").innerHTML()).toBe("");

        // A delegation that is not renewed ends the mount when it expires.
        const brief = await page.evaluate(() => host.request());
        await page.evaluate(
          ([s, p]) => host.accept(s, p),
          [delegation(owner, brief, 15_000n), owner.did],
        );
        await mount("third");
        await counter("third", 5).waitFor();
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
          [delegation(owner, stranger, 600_000n), owner.did],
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
});

/** Installs the pattern and the exact script that speaks the v1 port protocol. */
async function compiledGuest(page: Page) {
  const owner = new SigningKey();
  const listed = hostServer();
  try {
    await withDirectory(
      owner,
      owner.did,
      async (deployment) => {
        const { url, identity } = deployment;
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
            encode(`
import { guest, handler, pattern, UI, type Default, type Presence } from "@commonfabric/pattern-language";
interface State { count: Default<number,0>; cursor:Presence<number> }
interface Contract { inputs: {count:number}; verbs:{increment:{by:number}}; presence:{cursor:number}; self:{}; participants:{} }
const Board=guest<Contract>({document:"./index.html",script:"./guest.js", assets:"./assets"});
const increment=handler<{by:number},State>((e,s)=>{s.count=s.count+e.by;});
export default pattern<State,{}>((s)=>({[UI]:<Board count={s.count} onIncrement={increment(s)} cursor={s.cursor} self participants title="Board"/>}));
`),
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
        try {
          const lock = encode(serializePlanLock(createPlanLock(lineage)));
          const preview = await driver.save(
            { entry: "main.tsx", modules, lock },
            "update",
            undefined,
            { check: true, condition: { kind: "first" } },
          );
          expect(preview.guests).toHaveLength(1);
          expect(preview.guests![0]).toContain("input count");
          expect(preview.guests![0]).toContain("verb increment");
          expect(preview.guests![0]).toContain("grants []");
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
          delegation(owner, did, 600000n),
          owner.did,
        ]);
        const mount = () =>
          page.evaluate((a) => host.mount("first", a), address);
        await mount();
        const frame = page.locator("#first cf-iframe iframe");
        const button = frame.contentFrame().locator("button");
        await button.filter({ hasText: /^0$/ }).waitFor();
        expect(await frame.getAttribute("sandbox")).toBe("allow-scripts");
        const id = await button.getAttribute("data-viewer");
        expect(id).toMatch(/^[a-f0-9-]{36}$/);
        expect(id).not.toBe(owner.did);
        expect(await button.getAttribute("data-member")).toBe("true");
        await frame.contentFrame().locator("button[data-cursor=cleared]")
          .waitFor();
        await button.click();
        await frame.contentFrame().locator("button[data-outcome=committed]")
          .filter({ hasText: /^2$/ }).waitFor();
        await page.evaluate(
          (statement) => host.renew(statement),
          delegation(owner, did, 1_200_000n),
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
        features: { offers: ["base", "presence"], requires: ["base"] },
        presence: {
          max_presence_bytes: 1024,
          max_presence_rate_per_sec: 30,
          max_room_entries: 100,
          max_principal_room_entries: 2,
          presence_flush_interval_ms: 16,
        },
        creation: {
          creators: { [owner.did]: 2 },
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
    () => chrome(compiledGuest),
  );
});
