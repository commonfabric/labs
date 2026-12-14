/** Exercises the packaged shell on the native directory without an HTTP relay. */

import { expect } from "@std/expect";
import { fromFileUrl, join } from "@std/path";

import { sha256 } from "@commonfabric/content-hash";
import { spaceDigest, verifiedBuild } from "@commonfabric/lib-shell/row";
import {
  type BuildManifest,
  decodeServerMessage,
} from "@commonfabric/row-client";
import { withStuckNet } from "@commonfabric/test-support/stuck-net";
import { describe, it } from "@commonfabric/test-support/test";

import {
  chrome,
  root,
  run,
  withServer,
} from "../../row-client/integration/browser.ts";
import { buildFixture } from "../../row-client/scripts/native-fixture.ts";
import { compileRust } from "../../row-client/scripts/rust-compiler.ts";
import { spaceDatabase } from "../../row-client/scripts/space-path.ts";
import { rowLocation } from "../src/row/location.ts";
import { publishFiles } from "./row-shell-directory.ts";

const entry = "patterns-row/system/home/main.tsx";

type MountedRowPage = typeof globalThis & {
  commonfabric: { viewSettled(): Promise<void> };
};

/** Installs the compiler's column bindings and the owner's initial directory row. */
async function seed(
  dir: string,
  owner: string,
  compiled: Awaited<ReturnType<typeof compileRust>>,
) {
  const { fixture } = await buildFixture(
    dir,
    fromFileUrl(new URL("../../row-client/demo/fixtures.rs", import.meta.url)),
  );
  const { lock, plans } = compiled;
  const state = lock.relations.active["entry#Home/PerSpace"];
  const directory = lock.relations.active["entry#Home.directory"];
  const bootstrap = {
    inputs: plans.flatMap((p) => p.inputs),
    rows: [{
      relation: state,
      subject: owner,
      fields: { [lock.fields[state].active.owner]: { context: "principal" } },
    }, {
      relation: directory,
      fields: { [lock.fields[directory].active.label]: "My home" },
    }],
  };
  await run(fixture, [], root, [
    spaceDatabase(dir, spaceDigest(owner)),
    plans.map((p) => join(dir, p.file)),
    [],
    [owner],
    bootstrap,
    true,
  ]);
}

/** Checks both the decoded entity and the encoding selected by the listener. */
async function checkAssets(origin: string, manifest: BuildManifest) {
  const listing = await fetch(origin + "/build-manifest.json", {
    headers: { "accept-encoding": "gzip" },
  });
  expect(listing.headers.get("content-encoding")).toBe("gzip");
  expect(listing.headers.get("cache-control")).toBe("no-store");
  expect(await listing.json()).toEqual(manifest);
  for (const file of manifest.files) {
    for (const path of [file.path, "/" + file.name]) {
      const response = await fetch(origin + path, {
        headers: { "accept-encoding": "gzip" },
      });
      expect(response.headers.get("content-encoding")).toBe("gzip");
      expect(response.headers.get("content-type")).toBe(file.contentType);
      expect(response.headers.get("cache-control")).toContain(
        path === file.path ? "immutable" : "no-store",
      );
      expect(sha256(await response.bytes()).toHex()).toBe(file.sha256);
    }
  }
  const index = manifest.files.find((f) => f.name === "index.html")!;
  for (
    const path of [
      "/",
      "/row/test",
      "/.embed/row/test",
      "/spaces/test",
      "/another",
    ]
  ) {
    const response = await fetch(origin + path, {
      headers: { accept: "text/html", "accept-encoding": "gzip;q=0, *;q=1" },
    });
    expect(response.headers.get("content-encoding")).toBeNull();
    expect(sha256(await response.bytes()).toHex()).toBe(index.sha256);
  }
  for (
    const path of [
      "/dev/sign",
      "/auth/dev/1",
      "/api/missing",
      "/spaces/test/api/no",
      "/assets/retained.json",
      "/operator/unknown",
    ]
  ) {
    const response = await fetch(origin + path, {
      headers: { accept: "text/html" },
    });
    await response.body?.cancel();
    expect(response.status).toBe(404);
    const post = await fetch(origin + path, { method: "POST" });
    await post.body?.cancel();
    expect(post.status).toBe(path.startsWith("/assets/") ? 405 : 404);
  }
}

describe("row-assets", () => {
  it("runs the compiled Home in Chrome and retains its build across a live publication", async () => {
    const dir = await Deno.makeTempDir();
    try {
      const assets = join(dir, "public");
      await run(Deno.execPath(), ["task", "row-assets", "--out", assets]);
      const manifest: BuildManifest = JSON.parse(
        await Deno.readTextFile(join(assets, "build-manifest.json")),
      );
      const compiled = await compileRust(entry, dir);
      const core = new URL("runtime/core/", root);
      await run("cargo", [
        "build",
        "--locked",
        "--bin",
        "cf-row",
        "--bin",
        "commonfabric-row-server",
        "--bin",
        "commonfabric-compiler",
      ], core);
      const binary = (name: string) =>
        fromFileUrl(new URL("target/debug/" + name, core));
      const key = join(dir, "owner.key");
      const { did } = JSON.parse(await run(binary("cf-row"), ["keygen", key]));
      const config = join(dir, "server.json");
      const signing = join(dir, "deployment.seed");
      await Deno.writeFile(
        signing,
        crypto.getRandomValues(new Uint8Array(32)),
        { mode: 0o600 },
      );
      await Deno.writeTextFile(
        join(dir, "creation.json"),
        JSON.stringify({
          creators: { [did]: 1 },
          invitation_lifetime_ms: 120000,
        }),
      );
      await Deno.writeTextFile(
        config,
        JSON.stringify({
          listen: "127.0.0.1:0",
          static_dir: assets,
          data_dir: dir,
        }),
      );
      const serve = (dev: boolean, visit: (host: string) => Promise<void>) =>
        withServer(binary("commonfabric-row-server"), [config], visit, {
          CF_ROW_SIGNING_SEED_FILE: signing,
          CF_ROW_DEV_RELOAD: String(dev),
        });
      const publish = async () =>
        publishFiles(assets, {
          "main.js": await Deno.readFile(join(assets, "main.js")),
          "worker.js": await Deno.readFile(join(assets, "worker.js")),
          "commonfabric_core_wasm.wasm": await Deno.readFile(
            join(assets, "commonfabric_core_wasm.wasm"),
          ),
          "index.html": new TextEncoder().encode("<main>Updated</main>"),
        });
      await serve(false, async (host) => {
        const cli = async (...args: string[]) =>
          JSON.parse(
            await run(binary("cf-row"), [
              "--server",
              "ws://" + host,
              "--key",
              key,
              "--journal-dir",
              join(dir, "journal"),
              ...args,
            ]),
          );
        const { lineage } = compiled.lock;
        const { address } = await cli("create", "--home", "--root", lineage);
        const saved = await cli("save", address, entry, "--first");
        expect(saved.status).toBe("committed");
        expect(saved.plan_hash).toBe(compiled.plans[0].hash);
        expect((await cli("instantiate", address, lineage, "--root")).status)
          .toBe("committed");
        const path = join(assets, "build-manifest.json");
        const bytes = await Deno.readFile(path);
        await publish();
        expect(
          await (await fetch("http://" + host + "/build-manifest.json")).json(),
        ).toEqual(manifest);
        await Deno.writeFile(path, bytes);
      });
      await seed(dir, did, compiled);
      await serve(true, async (host) => {
        const base = new URL("http://" + host);
        const origin = base.origin;
        const describeServer = async () =>
          await (await fetch(origin + "/.well-known/cf-server")).json();
        const before = await describeServer();
        expect(before.builds[0].identifier).toBe(manifest.identifier);
        expect(before.plans).toEqual({
          formats: manifest.formats,
          profiles: manifest.profiles,
        });
        const path = join(assets, "build-manifest.json");
        const bytes = await Deno.readFile(path);
        await Deno.writeTextFile(path, "{}");
        expect(await describeServer()).toMatchObject({ builds: before.builds });
        await Deno.writeFile(path, bytes);
        await checkAssets(origin, manifest);
        await chrome(async (page) => {
          const route = rowLocation(base, {
            address: "cf://" + host + "/" + did + "/~root",
            embed: false,
          });
          const requests = new Set<string>();
          const errors: string[] = [];
          page.on("pageerror", (error) => errors.push(error.message));
          page.on("request", (request) => requests.add(request.url()));
          const receipt = Promise.withResolvers<void>();
          const release = Promise.withResolvers<void>();
          let hold = false;
          await page.routeWebSocket("**/*", (socket) => {
            const server = socket.connectToServer();
            server.onMessage(async (bytes) => {
              if (hold && typeof bytes !== "string") {
                const message = decodeServerMessage(new Uint8Array(bytes));
                if (message.kind === "frame" && message.outcomes.length) {
                  receipt.resolve();
                  await release.promise;
                }
              }
              socket.send(bytes);
            });
          });
          await page.goto(route.href);
          await page.getByLabel("Identity key file").setInputFiles(key);
          const app = page.locator("main");
          await app.getByRole("heading", { name: "My Spaces" }).waitFor();
          await page.evaluate(() =>
            (globalThis as MountedRowPage).commonfabric.viewSettled()
          );
          hold = true;
          await app.getByRole("button", { name: "Profile", exact: true })
            .click();
          await withStuckNet(receipt.promise, "Profile action receipt");
          const check = await page.evaluateHandle(() => {
            const api = (globalThis as MountedRowPage).commonfabric;
            performance.clearMarks("row-tick");
            const settled: Promise<void> = api.viewSettled();
            return {
              result: settled.then(() => ({
                text: document.querySelector("#home-profile-summary")
                  ?.textContent,
                ticks: performance.getEntriesByName("row-tick").length,
              })),
            };
          });
          try {
            expect(
              await check.evaluate(({ result }) =>
                Promise.race([
                  result.then(() => "early"),
                  new Promise((resolve) =>
                    requestAnimationFrame(() =>
                      requestAnimationFrame(() => resolve("waiting"))
                    )
                  ),
                ])
              ),
            ).toBe("waiting");
          } finally {
            hold = false;
            release.resolve();
          }
          const settled = await withStuckNet(
            check.evaluate(({ result }) => result),
            "Profile render",
          );
          await check.dispose();
          expect(settled.ticks).toBeGreaterThan(0);
          expect(settled.text).toContain("No profiles yet.");
          await app.getByText("No profiles yet.", { exact: true }).waitFor();
          expect(await page.getByRole("link", { name: "Inspector" }).count())
            .toBe(1);
          for (const file of manifest.files) {
            if (file.name !== "index.html") {
              expect(requests.has(origin + file.path)).toBe(true);
            }
          }
          await page.goto(origin);
          await app.getByRole("heading", { name: "My Spaces" }).waitFor();
          expect(page.url()).toBe(route.href);
          expect(errors).toEqual([]);
        });
        const next = await publish();
        const after = await describeServer();
        expect(after.builds[0].identifier).toBe(next.identifier);
        expect(after.builds).toContainEqual(before.builds[0]);
        expect(
          (await verifiedBuild({ base, identity: before.identity })).manifest,
        ).toEqual(next);
        expect(await (await fetch(origin + "/row/test")).text()).toBe(
          "<main>Updated</main>",
        );
        const old = manifest.files.find((f) => f.name === "index.html")!;
        expect(sha256(await (await fetch(origin + old.path)).bytes()).toHex())
          .toBe(old.sha256);
      });
    } finally {
      await Deno.remove(dir, { recursive: true });
    }
  });
});
