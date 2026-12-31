import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";
import type { Page } from "playwright-core";

import {
  chrome,
  run,
  serve,
  unitOnly,
  webkit,
} from "../../integration/browser.ts";
import { playwrightInstalled } from "../../integration/playwright.ts";
import type * as Host from "../host/records.ts";
import type * as Identity from "./device-key.ts";
import { SigningKey, verifyCose } from "./mod.ts";

/** Visits a page on a loopback origin that serves the modules under test. */
async function visit(
  launch: (run: (page: Page) => Promise<void>) => Promise<void>,
  drive: (page: Page) => Promise<void>,
) {
  const bundle = (path: string) =>
    run(Deno.execPath(), [
      "bundle",
      "--platform",
      "browser",
      "--frozen",
      "runtime/client/src/" + path,
    ]);
  const files = new Map([
    ["/device-key.js", await bundle("identity/device-key.ts")],
    ["/records.js", await bundle("host/records.ts")],
  ]);
  await serve((request) => {
    const file = files.get(new URL(request.url).pathname);
    return new Response(file ?? "<!doctype html>", {
      headers: { "content-type": file ? "text/javascript" : "text/html" },
    });
  }, (origin) =>
    launch(async (page) => {
      await page.goto(origin);
      await drive(page);
    }));
}

describe("device-key in a browser", { ignore: unitOnly }, () => {
  it("keeps a key taken from a seed across a reload in Chrome", async () => {
    const seed = crypto.getRandomValues(new Uint8Array(32));
    const statement = new TextEncoder().encode("cf-row/test\0statement");
    await visit(chrome, async (page) => {
      await page.evaluate(async (hex) => {
        const keys: typeof Identity = await import("/device-key.js" as string);
        const { binaryRecords }: typeof Host = await import(
          "/records.js" as string
        );
        const key = await keys.DeviceKey.fromSeed(Uint8Array.fromHex(hex));
        await binaryRecords().write("device", key!.record);
      }, seed.toHex());
      await page.reload();
      const result = await page.evaluate(async (hex) => {
        const keys: typeof Identity = await import("/device-key.js" as string);
        const { binaryRecords }: typeof Host = await import(
          "/records.js" as string
        );
        const key = keys.DeviceKey.restore(
          await binaryRecords().read("device"),
        );
        const exported: string[] = [];
        for (const format of ["raw-seed", "pkcs8", "jwk"]) {
          await crypto.subtle.exportKey(
            format as "raw",
            key.record.privateKey,
          ).then(() => exported.push(format), () => {});
        }
        return {
          did: key.did,
          exported,
          publicKey: key.publicKey.toHex(),
          signature: (await key.signCose(Uint8Array.fromHex(hex))).toHex(),
        };
      }, statement.toHex());
      expect(result.did).toBe(new SigningKey(seed).did);
      expect(result.exported).toEqual([]);
      expect(verifyCose(
        Uint8Array.fromHex(result.publicKey),
        statement,
        Uint8Array.fromHex(result.signature),
      )).toBe(result.did);
    });
  });

  it("changes no record in Chrome where one of the values cannot be stored", async () => {
    await visit(chrome, async (page) => {
      const stored = await page.evaluate(async () => {
        const { binaryRecords }: typeof Host = await import(
          "/records.js" as string
        );
        const records = binaryRecords();
        await records.write("old", 1);
        const failed = await records.updateAll(
          ["old", "new"],
          () => [undefined, () => {}],
        ).then(() => false, () => true);
        const kept = await records.readAll(["old", "new"]);
        await records.updateAll(["old", "new"], ([old]) => [undefined, old]);
        return { failed, kept, moved: await records.readAll(["old", "new"]) };
      });
      expect(stored).toEqual({
        failed: true,
        kept: [1, undefined],
        moved: [undefined, 1],
      });
    });
  });

  it("makes a key in Chrome whose signatures verify", async () => {
    const statement = new TextEncoder().encode("cf-row/test\0statement");
    await visit(chrome, async (page) => {
      const made = await page.evaluate(async (hex) => {
        const { DeviceKey }: typeof Identity = await import(
          "/device-key.js" as string
        );
        const key = (await DeviceKey.generate())!;
        return {
          did: key.did,
          extractable: key.record.privateKey.extractable,
          publicKey: key.publicKey.toHex(),
          signature: (await key.signCose(Uint8Array.fromHex(hex))).toHex(),
        };
      }, statement.toHex());
      expect(made.extractable).toBe(false);
      expect(verifyCose(
        Uint8Array.fromHex(made.publicKey),
        statement,
        Uint8Array.fromHex(made.signature),
      )).toBe(made.did);
    });
  });

  it("makes no key in WebKit, which has no ML-DSA-65", {
    ignore: !playwrightInstalled("webkit"),
  }, async () => {
    await visit(webkit, async (page) => {
      const made = await page.evaluate(async () => {
        const { DeviceKey }: typeof Identity = await import(
          "/device-key.js" as string
        );
        return [
          await DeviceKey.generate() === undefined,
          await DeviceKey.fromSeed(new Uint8Array(32)) === undefined,
        ];
      });
      expect(made).toEqual([true, true]);
    });
  });
});
