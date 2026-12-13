/** Drives the compiled row shell and its Wasm core in a fresh Chrome profile. */

import { expect } from "@std/expect";
import { existsSync } from "@std/fs/exists";
import { dirname } from "@std/path";

import { parseAddressStrict } from "@commonfabric/row-client/address";
import {
  decodeServerMessage,
  encodeMessage,
  FrameReader,
} from "@commonfabric/row-client/protocol";
import { describe, it } from "@commonfabric/test-support/test";

import {
  addArguments,
  committed,
} from "../../row-client/conformance/matrix.ts";
import { chrome, run } from "../../row-client/integration/browser.ts";
import { commitGesture } from "../../row-client/scripts/browser-transfers.ts";
import { buildShell } from "../../row-client/src/boot/assets.ts";
import { authenticateSocket } from "../../row-client/src/host/transport.ts";
import {
  decodeDelegation,
  parseDid,
  SigningKey,
} from "../../row-client/src/identity/mod.ts";
import { rowLocation } from "../src/row/mod.ts";
import { invite, publishFiles, withDirectory } from "./row-shell-directory.ts";
import {
  connect,
  type Deployment,
  receipt,
  resolveRoot,
} from "./row-shell-wire.ts";

/** Builds the browser entry and the dedicated worker against the same checkout. */
async function install(dir: string, identity: string) {
  await Deno.mkdir(dir);
  const wasm = "commonfabric_core_wasm.wasm";
  const [{ js, worker }] = await Promise.all([
    buildShell("../shell/test/row-shell-page.ts"),
    run("bash", ["runtime/core/wasm/build-browser.sh", dir + "/" + wasm]),
  ]);
  const files = {
    "index.html": new TextEncoder().encode(
      `<!doctype html><meta charset=utf-8><link rel="icon" href="data:,">` +
        `<meta name="server" content="${identity}"><main></main>` +
        '<script type="module" src="/main.js"></script>',
    ),
    "main.js": js,
    "worker.js": worker,
    [wasm]: await Deno.readFile(dir + "/" + wasm),
  };
  for (const [name, bytes] of Object.entries(files)) {
    if (name !== wasm) await Deno.writeFile(dir + "/" + name, bytes);
  }
  return publishFiles(dir, files);
}

/** The grouped template renders one button for each key already present. */
async function seedCounter(
  deployment: Deployment,
  key: SigningKey,
  address: string,
) {
  await using owner = await connect(deployment);
  const { socket } = owner;
  await authenticateSocket(socket, { key, identity: deployment.identity });
  const space = parseDid(parseAddressStrict(address).space!)!.toHex();
  const root = await resolveRoot(socket, { space, address });
  const event = {
    kind: "event" as const,
    space,
    instance: root.instance,
    handler: root.handler,
    planHash: root.description.planHash,
    clientEventId: crypto.getRandomValues(new Uint8Array(32)).toHex(),
    createdAtMs: Date.now(),
    dependencies: [],
    sessionValues: new Uint8Array(),
    arguments: addArguments(7),
  };
  socket.send(encodeMessage(event));
  committed(event, (await receipt(socket)).outcomes[0]);
  return root;
}

// Playwright's stable Chrome channel on headless Linux images.
const unavailable = Deno.build.os === "linux" &&
  !existsSync("/opt/google/chrome/chrome");

describe("row-shell-browser", { ignore: unavailable }, () => {
  it("joins with a linked device and renders committed clicks across a Chrome reload", async () => {
    const owner = new SigningKey();
    const seed = crypto.getRandomValues(new Uint8Array(32));
    const principal = new SigningKey(seed).did;
    await chrome(async (page) => {
      await withDirectory(
        owner,
        principal,
        async (deployment, _manifest, dir) => {
          const link = await invite(deployment, owner);
          const address = link.searchParams.get("address")!.replace(
            /~space$/,
            "~root",
          );
          const root = rowLocation(link, { address, embed: false });
          const { space, instance } = await seedCounter(
            deployment,
            owner,
            address,
          );
          // The native static server resolves each decoded route to its HTML file.
          for (const url of [link, root]) {
            const path = dir + decodeURIComponent(url.pathname);
            await Deno.mkdir(dirname(path), { recursive: true });
            await Deno.symlink(dir + "/index.html", path);
          }

          const errors: string[] = [];
          page.on("pageerror", (e) => errors.push(e.message));
          page.on("console", (msg) => {
            if (msg.type() === "error") errors.push(msg.text());
          });
          const records: string[] = [];
          let prompts = 0;
          await page.exposeFunction("promptRoot", () => {
            if (++prompts !== 1) throw new Error("Unexpected second prompt");
            return seed.toHex();
          });
          await page.exposeFunction(
            "recordLink",
            (verb: string, statement: string) => {
              expect(verb).toBe("record-delegation");
              records.push(statement);
            },
          );
          const firsts: {
            principal: string;
            space: string;
            instance: string;
            position: bigint;
          }[] = [];
          page.on("websocket", (socket) => {
            socket.on("socketerror", (e) => errors.push(String(e)));
            socket.on("framereceived", ({ payload }) => {
              if (typeof payload === "string") return;
              const msg = decodeServerMessage(new Uint8Array(payload));
              if (msg.kind !== "first") return;
              const ids = new FrameReader(msg.identifiers, "payload");
              ids.identifier(); // Session ID changes across reload.
              firsts.push({
                principal: ids.text(),
                space: ids.identifier(),
                instance: ids.identifier(),
                position: msg.positions.space,
              });
            });
          });
          expect((await page.goto(link.href))?.status()).toBe(200);
          expect(
            await page.evaluate(
              () => [
                document.body.dataset.fragmentCleared,
                location.hash,
                location.href,
              ],
            ),
          )
            .toEqual(["true", "", link.origin + "/row/join"]);
          expect(prompts).toBe(0);
          await page.getByRole("button", { name: "Join", exact: true }).click();
          await page.getByText(/^(Joined|Invitation unavailable)$/).waitFor();
          expect(await page.locator("pre").textContent()).toBe("Joined");
          expect(records).toHaveLength(1);
          const delegation = decodeDelegation(
            Uint8Array.fromBase64(records[0]),
          );
          expect(delegation.kind).toBe("represents");
          expect(delegation.issuer).toBe(principal);
          expect(delegation.delegate).not.toBe(principal);
          const storage = () =>
            page.evaluate(async () => ({
              local: { ...localStorage },
              session: { ...sessionStorage },
              databases: await indexedDB.databases(),
            }));
          const saved = await storage();
          const device = JSON.parse(saved.local["cf.row.device.v1"]);
          expect(new SigningKey(Uint8Array.fromHex(device.deviceSeed)).did)
            .toBe(delegation.delegate);
          expect(Object.keys(saved.local)).toEqual(["cf.row.device.v1"]);
          expect(saved.session).toEqual({});
          expect(saved.databases).toEqual([]);
          expect(device).toEqual({
            principal,
            deviceSeed: device.deviceSeed,
            chain: records,
          });
          for (
            const secret of [seed.toHex(), seed.toBase64(), link.hash.slice(1)]
          ) {
            expect(JSON.stringify(saved)).not.toContain(secret);
          }
          seed.fill(0);

          const counter = (count: number) =>
            page.getByRole("button", { name: String(count), exact: true });
          return {
            space,
            visit: async () => {
              const [socket] = await Promise.all([
                page.waitForEvent("websocket"),
                page.goto(root.href),
              ]);
              await counter(1).waitFor();

              expect(firsts).toHaveLength(1);
              expect(firsts[0]).toMatchObject({ principal, space, instance });
              const tab = await page.evaluate(() => history.state.cfTab);
              expect(tab).toBeTruthy();
              for (const count of [1, 2, 3]) {
                await commitGesture(socket, () => counter(count).click());
                await counter(count + 1).waitFor();
              }
              await page.reload();
              await counter(4).waitFor();
              expect(firsts).toEqual([
                firsts[0],
                {
                  principal,
                  space,
                  instance,
                  position: firsts[0].position + 3n,
                },
              ]);
              expect(await page.evaluate(() => history.state.cfTab)).toBe(tab);
              expect(await storage()).toEqual(saved);
              expect(prompts).toBe(1);
              await page.close();
              expect(errors).toEqual([]);
            },
          };
        },
        install,
      );
    }, ["--disable-updater-scheduler"]);
  });
});
