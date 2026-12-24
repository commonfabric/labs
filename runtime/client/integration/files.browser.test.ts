/** T-CLIENT-26 exercises a picker and two members on the native row server. */

import { fromFileUrl, join } from "@std/path";
import { expect } from "@std/expect";

import type { Page } from "playwright-core";

import { sha256 } from "@commonfabric/content-hash";
import { describe, it } from "@commonfabric/test-support/test";

import { provision } from "../demo/serve.ts";
import { commitGesture } from "../scripts/browser-transfers.ts";
import { build } from "../scripts/build-browser.ts";
import { buildFixture } from "../scripts/native-fixture.ts";
import { decodeSigned } from "../src/trusted/interaction.ts";
import { FrameReader } from "../src/protocol/mod.ts";
import type * as files from "../src/render/files.ts";
import { chrome, root, run, unitOnly } from "./browser.ts";

// One 16 by 16 red VP8 frame in a WebM container.
const video = Uint8Array.fromBase64(
  "GkXfo59ChoEBQveBAULygQRC84EIQoKEd2VibUKHgQJChYECGFOAZwH/////////EU2bdKtNu4tTq4QVSalmU6yBoU27i1OrhBZUrmtTrIG7TbuMU6uEElTDZ1OsggEI7AEAAAAAAABoAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAVSalmlSrXsYMPQkBNgIRMYXZmV0GETGF2ZhZUrmvIrgEAAAAAAAA/14EBc8WIAAAAAAAAAAGcgQAitZyDdW5kiIEAhoVWX1ZQOIOBASPjg4Q7msoA4JCwgRC6gRCagQJVsIRVuYEBElTDZ6xzc6ljwItjxYgAAAAAAAAAAWfImEWjh0VOQ09ERVJEh4tMYXZjIGxpYnZweB9DtnXC54EAo72BAACA8AIAnQEqEAAQAABHCIWFiJmEiAICAnWqA/gD+gINTe4A/v1u8//kb+PnRv/I4//8Sp7jieP//EaA",
);
const script = '<script>document.title="Script ran"</script>';
const image = new TextEncoder().encode(
  `<svg xmlns="http://www.w3.org/2000/svg" width="12" height="10">${script}<rect width="12" height="10" /></svg>`,
);
const html = new TextEncoder().encode(script);

/** Admits the small files here and refuses one byte more than a kilobyte. */
const uploads = {
  max_file_bytes: 1024,
  max_pending_file_bytes: 4096,
  upload_lifetime_ms: 60000,
  file_retention_ms: 50,
};

/** Gives `page` the numbered viewer's identity before it opens the server. */
async function signIn(
  page: Page,
  origin: string,
  dir: string,
  index: number,
  identity: string,
  space: string,
) {
  await page.addInitScript(({ origin, value }) => {
    if (location.origin === origin) {
      sessionStorage.setItem("row-fixture", value);
    }
  }, {
    origin,
    value: JSON.stringify({
      seed: (await Deno.readFile(join(dir, "viewer-" + index + ".seed")))
        .toHex(),
      identity,
      space,
    }),
  });
}

describe("T-CLIENT-26", { ignore: unitOnly }, () => {
  it("treats an HTML file supplied to an image as inert bytes", async () => {
    const bundle = await run(Deno.execPath(), [
      "bundle",
      "--platform",
      "browser",
      "runtime/client/src/render/files.ts",
    ]);
    await chrome(async (page) => {
      const observed = await page.evaluate(async ({ bundle, script }) => {
        const url = URL.createObjectURL(
          new Blob([bundle], { type: "text/javascript" }),
        );
        const { fileWriter }: typeof files = await import(url);
        URL.revokeObjectURL(url);
        const img = document.createElement("img");
        document.body.append(img);
        const data = new Blob([script], { type: "text/html" });
        const writer = fileWriter(img, "src", {
          upload: () => {
            throw new Error("Unexpected upload");
          },
          add: () => {
            throw new Error("Unexpected address");
          },
          read: () => Promise.resolve(data),
        }, () => ({ view: 1, row: "00".repeat(32), column: 1 }));
        try {
          const failed = new Promise<void>((resolve) =>
            img.onerror = () => resolve()
          );
          writer.write({
            kind: "blob",
            hash: "11".repeat(32),
            space: "22".repeat(32),
            size: BigInt(data.size),
            mediaType: data.type,
          });
          await failed;
          return {
            type: (await (await fetch(img.src)).blob()).type,
            title: document.title,
          };
        } finally {
          writer.dispose?.();
        }
      }, { bundle, script });
      expect(observed).toEqual({ type: "application/octet-stream", title: "" });
    });
  });

  it("shows a profile picture to its owner and another member, and after a reload", async () => {
    await using resources = new AsyncDisposableStack();
    const dir = await Deno.makeTempDir();
    resources.defer(() => Deno.remove(dir, { recursive: true }));
    await build(
      fromFileUrl(new URL("patterns/system/profile/main.tsx", root)),
      dir,
      "127.0.0.1:0",
    );
    const { child, ids, signers } = await provision(
      resources,
      [{ dir }],
      dir,
      undefined,
      undefined,
      uploads,
    );
    const svg = join(dir, "picture.svg");
    await Deno.writeFile(svg, image);
    await chrome(async (owner) => {
      const member = await owner.context().newPage();
      const origin = child.native;
      for (const [index, page] of [owner, member].entries()) {
        await signIn(page, origin, dir, index, signers.identity, ids[0]);
        await page.goto(origin + "/?viewer=" + index);
      }
      const name = '[aria-label="Profile name"] input';
      await owner.locator(name).fill("Ada");
      await owner.getByRole("button", { name: "Save name" }).click();
      await member.locator("cf-avatar").waitFor();
      await owner.locator("cf-file input[type=file]").setInputFiles([svg]);
      const shown = async (page: Page) => {
        const picture = page.locator("img[src^='blob:'][alt='Ada']");
        await picture.waitFor();
        const width = await picture.evaluate(async (el: HTMLImageElement) => {
          await el.decode();
          return el.naturalWidth;
        });
        expect(width).toBe(12);
        await page.getByText("Ada", { exact: true }).waitFor();
      };
      await shown(owner);
      await shown(member);
      // A page opened later receives the picture with its first rows.
      await owner.reload();
      await shown(owner);
    });
  });

  it("sends one event per admitted selection and shows files to another member without navigating", async () => {
    await using resources = new AsyncDisposableStack();
    const dir = await Deno.makeTempDir();
    resources.defer(() => Deno.remove(dir, { recursive: true }));
    await build(
      fromFileUrl(new URL("patterns/system/fabrifile/main.tsx", root)),
      dir,
      "127.0.0.1:0",
    );
    const { child, ids, signers } = await provision(
      resources,
      [{ dir }],
      dir,
      undefined,
      undefined,
      uploads,
    );
    const svg = join(dir, "picture.svg");
    const clip = join(dir, "video.webm");
    const documentPath = join(dir, "page.html");
    const large = join(dir, "large.dat");
    await Deno.writeFile(svg, image);
    await Deno.writeFile(clip, video);
    await Deno.writeFile(documentPath, html);
    await Deno.writeFile(large, new Uint8Array(1025));

    await chrome(async (writer) => {
      const viewer = await writer.context().newPage();
      const protectedValues = [image, video, html].map((v) =>
        sha256(v).toHex()
      );
      const authorizations: Promise<string | null>[] = [];
      const locations: string[] = [];
      const origin = child.native;
      const visit = async (page: Page, index: number) => {
        await signIn(page, origin, dir, index, signers.identity, ids[0]);
        page.on("request", (request) => {
          locations.push(request.url());
          if (!request.url().startsWith(origin + "/api/")) return;
          authorizations.push(request.headerValue("authorization"));
        });
        const ready = page.waitForEvent("websocket");
        await page.goto(origin + "/?viewer=" + index);
        await page.locator("cf-file input[type=file]").waitFor();
        return await ready;
      };
      const socket = await visit(writer, 0);
      await visit(viewer, 1);
      const counts: number[] = [];
      socket.on("framesent", ({ payload }) => {
        if (typeof payload === "string") return;
        if (payload[5] !== 41) return;
        const event = decodeSigned(new Uint8Array(payload));
        if (event.kind !== "event") return;
        const r = new FrameReader(event.arguments, "payload");
        if (r.u32() === 1 && r.u32() === 0 && r.u8() === 8) {
          counts.push(r.u32());
        }
      });
      const picker = writer.locator("cf-file input[type=file]");
      await commitGesture(socket, () => picker.setInputFiles([svg, clip]));
      expect(counts).toEqual([2]);
      const picture = viewer.locator("img[src^='blob:']");
      await picture.waitFor();
      const source = await picture.evaluate(async (el: HTMLImageElement) => {
        await el.decode();
        return { width: el.naturalWidth, url: el.src };
      });
      expect(source.width).toBe(12);
      const media = viewer.locator("video[src^='blob:']");
      await media.waitFor();
      expect(
        await media.evaluate(async (el: HTMLVideoElement) => {
          if (!el.readyState) {
            await new Promise<void>((resolve, reject) => {
              el.onloadedmetadata = () => resolve();
              el.onerror = () => reject(new Error("Video unavailable"));
            });
          }
          return el.videoWidth;
        }),
      ).toBe(16);

      await commitGesture(
        socket,
        () => picker.setInputFiles([documentPath, large]),
      );
      await writer.getByText(/large.dat.*too large/).waitFor();
      await Promise.all([
        writer.waitForResponse((response) =>
          response.url() === origin + "/api/upload" && response.status() === 413
        ),
        picker.setInputFiles([large]),
      ]);
      await writer.getByRole("status").first().filter({ hasText: /^$/ })
        .waitFor({ state: "attached" });
      expect(counts).toEqual([2, 1]);
      for (
        const [name, bytes] of [["page.html", html], [
          "picture.svg",
          image,
        ]] as const
      ) {
        const saved = viewer.waitForEvent("download");
        await viewer.getByRole("button", { name: "Download " + name }).click();
        const download = await saved;
        expect(download.suggestedFilename()).toBe(name);
        expect(await Deno.readFile(await download.path())).toEqual(bytes);
      }
      for (const page of [viewer, writer]) {
        expect(await page.title()).toBe("Row client");
        locations.push(
          await page.content(),
          page.url(),
          await page.evaluate(() => JSON.stringify(history.state)),
        );
        expect(page.frames()).toHaveLength(1);
      }
      for (const token of await Promise.all(authorizations)) {
        if (token?.startsWith("Bearer ")) protectedValues.push(token.slice(7));
      }
      expect(new Set(protectedValues).size).toBeGreaterThanOrEqual(5);
      for (const secret of protectedValues) {
        expect(locations.join("\n")).not.toContain(secret);
      }
      expect(locations.filter((url) => url === origin + "/api/upload"))
        .toHaveLength(5);
      await commitGesture(
        socket,
        () =>
          writer.getByRole("button", { name: "Remove picture.svg" }).click(),
      );
      await picture.waitFor({ state: "detached" });
      expect(
        await viewer.evaluate(
          (url) => fetch(url).then(() => true, () => false),
          source.url,
        ),
      ).toBe(false);
    });
  });

  it("shows a picture held in an optional field to another member", async () => {
    await using resources = new AsyncDisposableStack();
    const dir = await Deno.makeTempDir();
    resources.defer(() => Deno.remove(dir, { recursive: true }));
    await build(
      fromFileUrl(new URL("patterns/examples/image/main.tsx", root)),
      dir,
      "127.0.0.1:0",
    );
    const { child, ids, signers } = await provision(
      resources,
      [{ dir }],
      dir,
      undefined,
      undefined,
      uploads,
    );
    const svg = join(dir, "picture.svg");
    await Deno.writeFile(svg, image);
    await chrome(async (writer) => {
      const viewer = await writer.context().newPage();
      const origin = child.native;
      for (const [index, page] of [writer, viewer].entries()) {
        await signIn(page, origin, dir, index, signers.identity, ids[0]);
        await page.goto(origin + "/?viewer=" + index);
      }
      await writer.locator("cf-file input[type=file]").setInputFiles([svg]);
      const picture = viewer.locator("img[src^='blob:']");
      await picture.waitFor();
      expect(
        await picture.evaluate(async (el: HTMLImageElement) => {
          await el.decode();
          return el.naturalWidth;
        }),
      ).toBe(12);
    });
  });

  it("shows a picture added by its address to another member, whose browser never requests the address", async () => {
    await using resources = new AsyncDisposableStack();
    const dir = await Deno.makeTempDir();
    resources.defer(() => Deno.remove(dir, { recursive: true }));
    const { fixture } = await buildFixture(
      dir,
      fromFileUrl(new URL("./pictures.rs", import.meta.url)),
    );
    await build(
      fromFileUrl(new URL("patterns/examples/image/main.tsx", root)),
      dir,
      "127.0.0.1:0",
    );
    const { child, ids, signers } = await provision(
      resources,
      [{ dir }],
      dir,
      fixture,
      undefined,
      uploads,
    );
    await chrome(async (writer) => {
      const viewer = await writer.context().newPage();
      const origin = child.native;
      const requested: string[] = [];
      for (const [index, page] of [writer, viewer].entries()) {
        page.on("request", (request) => requested.push(request.url()));
        await signIn(page, origin, dir, index, signers.identity, ids[0]);
        await page.goto(origin + "/?viewer=" + index);
      }
      await writer.getByText("Add a picture from the web").click();
      const field = writer.getByLabel("Picture address");
      const add = writer.getByRole("button", { name: "Add picture" });

      await field.fill("http://127.0.0.1/loaf.png");
      await add.click();
      await writer.getByRole("alert")
        .filter({ hasText: "The address could not be loaded." }).waitFor();
      expect(await field.inputValue()).toBe("http://127.0.0.1/loaf.png");

      await field.fill("http://pictures.example/loaf.png");
      await add.click();
      const picture = viewer.locator("img[src^='blob:']");
      await picture.waitFor();
      expect(
        await picture.evaluate(async (el: HTMLImageElement) => {
          await el.decode();
          return [el.naturalWidth, el.naturalHeight];
        }),
      ).toEqual([12, 10]);
      expect(requested.join("\n")).toContain(origin + "/api/upload/address");
      expect(requested.join("\n")).not.toContain("loaf.png");
      expect(await viewer.content()).not.toContain("pictures.example");
    });
  });
});
