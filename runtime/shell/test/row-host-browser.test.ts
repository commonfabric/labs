/**
 * Serves the verified build from a host on another origin than the row
 * server, as a local service does, and drives its page in Chrome: the page
 * makes a device key, the host signs its delegation, and the page mounts the
 * same address twice in elements of its own document.
 */

import { expect } from "@std/expect";
import { existsSync } from "@std/fs/exists";

import {
  type Bytes,
  type Control,
  decodeControl,
} from "@commonfabric/row-client/protocol";
import { describe, it } from "@commonfabric/test-support/test";

import { chrome } from "../../row-client/integration/browser.ts";
import { newestBuild } from "../../row-client/src/boot/reload.ts";
import {
  encodeDelegation,
  fullScope,
  issueDelegation,
  SigningKey,
} from "../../row-client/src/identity/mod.ts";
import {
  installBuild,
  invite,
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
  ended(id: string): Promise<string[]>;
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
    request = new row.DeviceRequest(localStorage);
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
    const mount = await row.mountAddress(
      document.getElementById(id),
      address,
      { deployment, device, assets, onError: (e) => host.errors.push(String(e)) },
    );
    mounts.set(id, mount);
  },
  async failure(id, address) {
    try {
      await host.mount(id, address);
      return "mounted";
    } catch (error) {
      return error.message;
    }
  },
  async ended(id) {
    const end = await mounts.get(id).ended;
    return [end.kind, end.message?.reason ?? ""];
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
          headers: { "content-type": "text/html; charset=utf-8" },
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

// Playwright's stable Chrome channel on headless Linux images.
const unavailable = Deno.build.os === "linux" &&
  !existsSync("/opt/google/chrome/chrome");

describe("row-host-browser", { ignore: unavailable }, () => {
  it("mounts twice in a page on a listed host origin, renews the delegation, and refuses an unlisted origin", async () => {
    const owner = new SigningKey();
    const listed = hostServer();
    const unlisted = hostServer();
    try {
      await chrome(async (page) => {
        await withDirectory(
          owner,
          owner.did,
          async (deployment) => {
            const link = await invite(deployment, owner);
            const address = link.searchParams.get("address")!.replace(
              /~space$/,
              "~root",
            );
            await seedCounter(deployment, owner, address);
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
                  await (await build.file(file.name).blob())
                    .arrayBuffer(),
                ),
              );
            }
            listed.publish(build, deployment, served);
            unlisted.publish(build, deployment, served);

            const sent: { kind: string; chain: string }[] = [];
            const opened = new Set<() => void>();
            page.on("websocket", (socket) => {
              socket.on("framesent", ({ payload }) => {
                if (typeof payload === "string") return;
                let control: Control;
                try {
                  control = decodeControl(new Uint8Array(payload));
                } catch {
                  return;
                }
                if (control.kind !== "open") return;
                sent.push({
                  kind: control.clientKind,
                  chain: control.chain[0]?.toHex() ?? "",
                });
                for (const notify of opened) notify();
              });
            });
            /** Resolves once `count` engine sessions opened with `chain`. */
            const engines = (chain: string, count: number) => {
              const done = Promise.withResolvers<void>();
              const check = () => {
                const n = sent.filter((s) =>
                  s.kind === "engine" && s.chain === chain
                ).length;
                if (n >= count) {
                  opened.delete(check);
                  done.resolve();
                }
              };
              opened.add(check);
              check();
              return done.promise;
            };

            expect((await page.goto(listed.origin + "/"))?.status()).toBe(200);
            await page.locator("body[data-ready=true]").waitFor({
              state: "attached",
            });
            const before = await page.evaluate(
              () => [location.href, String(history.length), document.title],
            );

            // The page gives out only its key's identifier, and the host
            // signs for it where the person's key is.
            const did = await page.evaluate(() => host.request());
            const first = delegation(owner, did, 600_000n);
            expect(
              await page.evaluate(
                ([s, p]) => host.accept(s, p),
                [first, owner.did],
              ),
            ).toEqual([owner.did, did, expect.any(String)]);

            const counter = (id: string, count: number) =>
              page.locator("#" + id).getByRole("button", {
                name: String(count),
                exact: true,
              });
            for (const id of ["first", "second"]) {
              await page.evaluate(([i, a]) => host.mount(i, a), [id, address]);
            }
            await Promise.all([counter("first", 1), counter("second", 1)]
              .map((c) => c.waitFor()));
            await counter("first", 1).click();
            await Promise.all([counter("first", 2), counter("second", 2)]
              .map((c) => c.waitFor()));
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

            // A renewal moves both mounts to sessions under the newer
            // statement, and they stay live.
            const newer = delegation(owner, did, 1_200_000n);
            const reopened = engines(newer, 2);
            await page.evaluate((s) => host.renew(s), newer);
            await reopened;
            expect(sent.filter((s) => s.chain === newer && s.kind === "row"))
              .toHaveLength(2);
            await counter("second", 2).click();
            await Promise.all([counter("first", 3), counter("second", 3)]
              .map((c) => c.waitFor()));

            // After a reload the page restores the renewed device.
            await page.reload();
            await page.locator("body[data-ready=true]").waitFor({
              state: "attached",
            });
            const restored = await page.evaluate(() => host.restore());
            expect(restored?.slice(0, 2)).toEqual([owner.did, did]);
            await page.evaluate(([i, a]) => host.mount(i, a), [
              "first",
              address,
            ]);
            await counter("first", 3).waitFor();
            await page.evaluate(() => host.close("first"));
            expect(await page.evaluate(() => host.ended("first")))
              .toEqual(["closed", ""]);
            expect(await page.locator("#first").innerHTML()).toBe("");

            // A delegation that is not renewed ends the mount when it
            // expires, and the host learns why.
            const brief = await page.evaluate(() => host.request());
            await page.evaluate(
              ([s, p]) => host.accept(s, p),
              [delegation(owner, brief, 6_000n), owner.did],
            );
            await page.evaluate(([i, a]) => host.mount(i, a), [
              "third",
              address,
            ]);
            await counter("third", 3).waitFor();
            expect(await page.evaluate(() => host.ended("third")))
              .toEqual(["ended", "authority"]);
            expect(await page.locator("#third").innerHTML()).toBe("");
            expect(await page.evaluate(() => host.errors)).toEqual([]);

            // The same page on an origin the server does not list can read
            // neither the description nor the build, and cannot mount.
            await page.goto(unlisted.origin + "/");
            await page.locator("body[data-ready=true]").waitFor({
              state: "attached",
            });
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
            expect(await page.locator("#first").innerHTML()).toBe("");
          },
          installBuild("../shell/src/row/start.ts"),
          false,
          { host_origins: [listed.origin] },
        );
      }, ["--disable-updater-scheduler"]);
    } finally {
      await Promise.all([listed.shutdown(), unlisted.shutdown()]);
    }
  });
});
