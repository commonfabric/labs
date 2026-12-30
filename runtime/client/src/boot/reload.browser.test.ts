import { expect } from "@std/expect";
import { fromFileUrl } from "@std/path";

import { sha256 } from "@commonfabric/content-hash";
import { describe, it } from "@commonfabric/test-support/test";

import { chrome, unitOnly, withShell } from "../../integration/browser.ts";
import { build } from "../../scripts/build-browser.ts";
import { descriptionStatement, SigningKey } from "../identity/mod.ts";
import {
  decodeClientMessage,
  decodeOutcomeQuery,
  encodeControl,
  joseToBeSigned,
  jws,
  outcomeQuery,
} from "../protocol/mod.ts";
import { assetPath, type BuildManifest } from "./manifest.ts";

describe("reload", { ignore: unitOnly }, () => {
  it("settles three gestures in Chrome across an engine update", async () => {
    // The development shell supplies a real first screen, worker and server.
    // Supply the deployment description and an update before admission.

    const dir = await Deno.makeTempDir();
    try {
      const args = await build(
        fromFileUrl(new URL("../../integration/fixture.tsx", import.meta.url)),
        dir,
        "127.0.0.1:0",
      );
      const bytes = await Deno.readFile(dir + "/public/build-manifest.json");
      const manifest: BuildManifest = JSON.parse(
        new TextDecoder().decode(bytes),
      );
      const path = assetPath("build-manifest.json", sha256(bytes).toHex());
      await withShell(args, (authority) =>
        chrome(async (page) => {
          const key = new SigningKey();
          const { files, ...info } = manifest;
          const description = {
            builds: [{ ...info, manifest: path }],
            identity: key.did,
            requires: ["base", "next"],
          };
          const signature = key.sign(
            joseToBeSigned(descriptionStatement(authority, description)),
          );
          await page.route("**/.well-known/cf-server", (route) =>
            route.fulfill({
              json: { ...description, ...jws(signature, key.publicKey) },
            }));
          const reads: string[] = [];
          await page.route("**/assets/*/*", (route) => {
            const name = new URL(route.request().url()).pathname;
            reads.push(name);
            const file = files.find((f) => f.path === name);
            if (!file && name !== path) return route.abort();
            return route.fulfill({
              path: dir + "/public" + name,
              contentType: file?.contentType ?? "application/json",
            });
          });
          const failures = Promise.withResolvers<never>();
          page.on("pageerror", failures.reject);
          const sent: string[] = [];
          page.on("websocket", (ws) =>
            ws.on("framesent", ({ payload }) => {
              if (typeof payload !== "string") {
                sent.push(new Uint8Array(payload).toBase64());
              }
            }));
          await page.addInitScript(({ closing, refused }) => {
            if (sessionStorage.getItem("attempts")) return;
            const quota = location.search.includes("quota");
            if (quota) {
              const write = IDBObjectStore.prototype.put;
              IDBObjectStore.prototype.put = function (value, key) {
                if (typeof key === "string" && key.startsWith("cf.pending.")) {
                  throw new DOMException("Full", "QuotaExceededError");
                }
                return write.call(this, value, key);
              };
            }
            const attempts: string[] = [];
            const send = WebSocket.prototype.send;
            WebSocket.prototype.send = function (data) {
              if (!(data instanceof Uint8Array) || data[5] !== 3) {
                return send.call(this, data);
              }
              attempts.push(data.toBase64());
              if (attempts.length === 3) {
                sessionStorage.setItem("attempts", JSON.stringify(attempts));
                this.dispatchEvent(
                  new MessageEvent("message", {
                    data:
                      Uint8Array.fromBase64(quota ? refused : closing).buffer,
                  }),
                );
              }
            };
          }, {
            closing: encodeControl({ kind: "closing", reason: "features" })
              .toBase64(),
            refused: encodeControl({
              kind: "refused",
              reason: "update-required",
              features: ["next"],
            }).toBase64(),
          });
          await page.goto("http://" + authority + "/?viewer=0");
          const ready = page.locator("body[data-ready]");
          await ready.waitFor();
          const activated = page.waitForRequest("**/.well-known/cf-server");
          const button = page.getByText("Increment", { exact: true });
          for (let i = 0; i < 3; i++) await button.click();
          await Promise.race([activated, failures.promise]);
          await Promise.race([
            page.locator("strong").getByText("3", { exact: true }).waitFor(),
            failures.promise,
          ]);
          expect(files.map((file) => file.name)).toContain("map.js");
          const startup = files.filter((file) => file.name !== "map.js");
          expect([...reads].sort()).toEqual(
            [path, ...startup.map((file) => file.path)].sort(),
          );
          const original: string[] = await page.evaluate(() =>
            JSON.parse(sessionStorage.getItem("attempts")!)
          );
          expect(original).toHaveLength(3);
          // CALL-10 checks every uncertain key before replaying the missed calls.
          for (const [index, bytes] of original.entries()) {
            const frame = Uint8Array.fromBase64(bytes);
            const event = decodeClientMessage(frame);
            if (event.kind !== "event") throw new Error("Expected event");
            const query = decodeOutcomeQuery(
              Uint8Array.fromBase64(sent[index]),
            );
            expect(query).toEqual(await outcomeQuery(query.requestId, event));

            // CLIENT-140 scopes the shown delivery to the old connection.
            // Every other byte must survive the update.
            if (!event.statement) throw new Error("Missing event statement");
            const delivery = new DataView(
              frame.buffer,
              event.statement.byteOffset,
              8,
            );
            expect(delivery.getBigUint64(0, true)).not.toBe(0n);
            delivery.setBigUint64(0, 0n, true);
            expect(sent[index + 3]).toBe(frame.toBase64());
          }
          expect(sent).toHaveLength(6);
          expect(
            await page.evaluate(() =>
              new Promise<string[]>((resolve, reject) => {
                const open = indexedDB.open("cf.row");
                open.onerror = () => reject(open.error);
                open.onsuccess = () => {
                  const db = open.result;
                  const keys = db.transaction("records").objectStore("records")
                    .getAllKeys();
                  db.close();
                  keys.onerror = () => reject(keys.error);
                  keys.onsuccess = () =>
                    resolve(
                      keys.result.map(String).filter((key) =>
                        key.startsWith("cf.pending.")
                      ),
                    );
                };
              })
            ),
          ).toEqual([]);
          await page.reload();
          await ready.waitFor();
          expect(await page.locator("strong").innerText()).toBe("3");
          expect(sent).toHaveLength(6);

          // On the same build a failed write must leave all three actions visible.
          await page.evaluate(() => sessionStorage.removeItem("attempts"));
          await page.goto("http://" + authority + "/?viewer=0&quota");
          await ready.waitFor();
          for (let i = 0; i < 3; i++) await button.click();
          const reload = page.getByText("Reload without saving", {
            exact: true,
          });
          await Promise.race([reload.waitFor(), failures.promise]);
          const attempts: string[] = await page.evaluate(() =>
            JSON.parse(sessionStorage.getItem("attempts")!)
          );
          expect(attempts).toHaveLength(3);
          expect(await page.locator('[role="alert"] li').allTextContents())
            .toEqual(attempts.map((bytes) => {
              const event = decodeClientMessage(Uint8Array.fromBase64(bytes));
              if (event.kind !== "event") throw new Error("Expected event");
              return "Increment (" + event.clientEventId + ")";
            }));
          expect(await page.evaluate(() => history.state.cfUpdate))
            .toBeUndefined();
          const chosen = page.waitForRequest("**/.well-known/cf-server");
          await reload.click();
          await Promise.race([chosen, failures.promise]);
          await ready.waitFor();
          expect(sent).toHaveLength(6);
        }));
    } finally {
      await Deno.remove(dir, { recursive: true });
    }
  });
});
