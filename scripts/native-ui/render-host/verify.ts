/** Exercises the bundled renderer in a fresh browser without a Fabric server. */

import { installChannel } from "./test-channel.ts";
import { expect } from "@std/expect";
import { resolve, toFileUrl } from "@std/path";

import { sha256 } from "@commonfabric/content-hash";

import {
  chrome,
  type Page,
  webkit,
} from "../../../runtime/client/integration/browser.ts";
import { FrameWriter } from "../../../runtime/client/src/protocol/binary.ts";
import { browserCoreCodec } from "../../../runtime/core/abi/browser-codec.ts";

import { binding, button, mount } from "./fixture.ts";
import { services } from "./services.ts";

const files = new Map([
  ["guest.html", "<section>Frame</section>"],
  [
    "guest.js",
    `addEventListener("message", ({ports,data})=>{
      if (data?.kind !== "guest-port") return;
      const port = ports[0];
      port.onmessage = ({data})=>{
        if(data.kind === "init") port.postMessage({kind:"call",name:"save",call:1});
      };
      port.postMessage({kind:"hello",version:1});
    });`,
  ],
].map(([name, value]) => [name, new TextEncoder().encode(value)] as const));

function guest() {
  return mount((w) => {
    w.u8(9);
    w.u32(1);
    for (const [path, bytes] of files) {
      w.text(path);
      w.text(path);
      w.bytes(new Uint8Array(sha256(bytes)));
      w.u32(bytes.length);
      w.text(path.endsWith(".js") ? "text/javascript" : "text/html");
    }
    w.u32(0);
    w.u32(0);
    w.u32(1);
    w.text("empty");
    w.text("save");
    w.bool(false);
    w.text("");
    w.text("undefined");
    w.u32(0);
    binding(w, "save");
  });
}

async function checkUploads() {
  function unexpected(): never {
    throw new Error("Unexpected upload");
  }
  const host = services(unexpected, unexpected, () => false, unexpected);
  const controller = new AbortController();
  const file = new File([], "empty");
  Object.defineProperty(file, "arrayBuffer", { value: unexpected });
  Object.defineProperty(file, "size", {
    value: 4 * 1024 * 1024 + 1,
    configurable: true,
  });
  expect(await host.files.upload(file, controller.signal)).toBe(
    "File is too large.",
  );
  Object.defineProperty(file, "size", { value: 0 });
  controller.abort();
  expect(await host.files.upload(file, controller.signal)).toBe(
    "Upload refused",
  );
  host.close();
}

await checkUploads();
const pagePath = resolve(Deno.args[0]);
const original = await Deno.readTextFile(pagePath);
const nonce = crypto.getRandomValues(new Uint8Array(18)).toBase64();
const temp = await Deno.makeTempFile({ suffix: ".html" });
await Deno.writeTextFile(
  temp,
  original.replace("; style-src", " 'nonce-" + nonce + "'; style-src"),
);
const file = toFileUrl(pagePath).href;
const guestFile = toFileUrl(temp).href;
const tick = Deno.args[1] && Deno.args[1] !== "--webkit"
  ? (await Deno.readTextFile(Deno.args[1])).trim()
  : undefined;
async function exercise(page: Page) {
  const requests: string[] = [];
  const errors: string[] = [];
  page.on("request", (request) => {
    if (request.url() !== file) requests.push(request.url());
  });
  page.on("pageerror", (error) => errors.push(error.message));
  await page.clock.install();
  await installChannel(page);
  const receive = async () =>
    JSON.parse(
      await page.evaluate(() => document.defaultView!.bridgeTest.next()),
    );
  const send = (message: object) =>
    page.evaluate(
      (json) => document.defaultView!.bridgeTest.send(json),
      JSON.stringify(message),
    );
  for (
    const mode of Deno.args.includes("--webkit")
      ? ["webkit"]
      : ["port", "webkit"]
  ) {
    await page.goto("about:blank");
    await page.goto(file + "#" + mode);
    expect(await page.evaluate(() => !!customElements.get("cf-button"))).toBe(
      true,
    );
    expect(await receive()).toEqual({ kind: "ready", visible: true });
    await send({ kind: "configure", features: ["review"] });
    const outcome = "<b>Action refused</b>";
    await send({ kind: "notice", text: outcome });
    const frame = { kind: "changes", seq: 1, data: button(mode === "webkit") };
    if (mode === "webkit") {
      await page.evaluate((json) => {
        document.defaultView!.bridgeTest.send(json);
        document.querySelector<HTMLElement>("cf-button")!.click();
      }, JSON.stringify(frame));
    } else {
      await send(frame);
    }
    expect(await receive()).toEqual({ kind: "applied", seq: 1 });
    expect(await page.locator("cf-button").textContent()).toBe("Choose");
    expect(await page.locator("body > aside").textContent()).toBe(outcome);
    expect(await page.locator("main aside, aside b").count()).toBe(0);
    await send({ kind: "notice", text: null });
    expect(await page.evaluate(() => !!customElements.get("cf-button"))).toBe(
      true,
    );
    await page.locator("cf-button").click();
    const event = await receive();
    expect(event.data).toBe(
      browserCoreCodec.encodeGesture({
        instance: 11,
        bindingIndex: 0,
        eventType: "click",
        handles: {},
      }).toBase64(),
    );
    if (mode === "webkit") {
      expect(event.kind).toBe("review");
      await send({ kind: "cancelled", id: event.id, seq: 1 });
      await page.locator("cf-button").click();
      const retried = await receive();
      expect(retried).toEqual({ ...event, id: event.id + 1 });
      expect(await page.locator("dialog").count()).toBe(0);
    } else {
      expect(event.kind).toBe("gesture");
    }
    await send({ kind: "visibility", visible: false });
    expect(await receive()).toEqual({ kind: "visibility", visible: false });
    expect(await page.locator("aside").count()).toBe(0);
    await page.locator("cf-button").click();
    await send({ kind: "visibility", visible: true });
    expect(await receive()).toEqual({ kind: "visibility", visible: true });
    await page.evaluate(() => {
      Object.defineProperty(document, "hidden", {
        value: true,
        configurable: true,
      });
      document.dispatchEvent(new Event("visibilitychange"));
    });
    expect(await receive()).toEqual({ kind: "visibility", visible: false });
    const empty = new FrameWriter();
    empty.u8(0);
    empty.u32(0);
    empty.u32(0);
    await send({ kind: "changes", seq: 2, data: empty.finish().toBase64() });
    await page.evaluate(() =>
      new Promise<void>((resolve) =>
        requestAnimationFrame(() =>
          requestAnimationFrame(() => {
            Object.defineProperty(document, "hidden", {
              value: false,
              configurable: true,
            });
            document.dispatchEvent(new Event("visibilitychange"));
            resolve();
          })
        )
      )
    );
    expect(await receive()).toEqual({ kind: "visibility", visible: true });
    expect(await receive()).toEqual({ kind: "applied", seq: 2 });
    await send({ kind: "visibility", visible: false });
    expect(await receive()).toEqual({ kind: "visibility", visible: false });
    await send({ kind: "changes", seq: 3, data: empty.finish().toBase64() });
    await send({ kind: "reset" });
    expect(await receive()).toEqual({ kind: "ready", visible: false });
    expect(await page.locator("main").textContent()).toBe("");
    const notice = "<button>Offline</button>";
    const storeNotice = async () =>
      send({
        kind: "stored",
        expires: await page.evaluate(() => Date.now() + 60000),
        text: notice,
      });
    // MessagePort delivery is asynchronous. Wait for the next ordered reply.
    const delivered = async () => {
      await send({ kind: "visibility", visible: false });
      expect(await receive()).toEqual({ kind: "visibility", visible: false });
    };
    await storeNotice();
    await delivered();
    expect(await page.locator("main aside").textContent()).toBe(
      "Stored · read only",
    );
    expect(await page.locator("main div").textContent()).toBe(notice);
    expect(await page.locator("button, cf-button, iframe").count()).toBe(0);
    await page.clock.fastForward(61000);
    expect(await page.locator("main").textContent()).toBe("");
    await send({ kind: "reset" });
    expect(await receive()).toEqual({ kind: "ready", visible: false });
    await send({
      kind: "stored",
      expires: await page.evaluate(() => Date.now() - 1),
      text: notice,
    });
    await delivered();
    expect(await page.locator("main").textContent()).toBe("");
    await send({ kind: "reset" });
    expect(await receive()).toEqual({ kind: "ready", visible: false });
    await storeNotice();
    await send({ kind: "reset" });
    expect(await receive()).toEqual({ kind: "ready", visible: false });
    await send({ kind: "configure", features: [] });
    await send({ kind: "visibility", visible: true });
    expect(await receive()).toEqual({ kind: "visibility", visible: true });
    await send({ kind: "changes", seq: 1, data: button(false) });
    expect(await receive()).toEqual({ kind: "applied", seq: 1 });
    // Expiry for the retired page cannot clear a replacement live frame.
    await page.clock.fastForward(61000);
    expect(await page.locator("cf-button").textContent()).toBe("Choose");
    await page.locator("cf-button").click();
    expect((await receive()).kind).toBe("gesture");
    await send({ kind: "changes", seq: 1, data: button(false) });
    expect(await receive()).toEqual({ kind: "error", reason: "sequence" });
    expect(await page.locator("main").textContent()).toBe("");
    console.log("Passed " + mode + " gesture and sequence checks");
  }
  if (tick) {
    await page.reload();
    expect(await page.evaluate(() => !!customElements.get("cf-button"))).toBe(
      true,
    );
    expect(await receive()).toEqual({ kind: "ready", visible: true });
    await send({ kind: "changes", seq: 1, data: tick });
    expect(await receive()).toEqual({ kind: "applied", seq: 1 });
    const text = await page.locator("main").textContent();
    expect(text?.length).toBeGreaterThan(0);
    console.log("Mounted recorded tick (" + text?.length + " characters)");
  }
  for (const mode of ["readOnly", "corrupt", "active"]) {
    const corrupt = mode === "corrupt";
    await page.goto("about:blank");
    await page.goto(guestFile);
    expect(await page.evaluate(() => !!customElements.get("cf-button"))).toBe(
      true,
    );
    expect(await receive()).toEqual({ kind: "ready", visible: true });
    await send({
      kind: "configure",
      features: [],
      guests: {
        viewer: "did:example:alice",
        readOnly: mode === "readOnly",
        bounds: {
          eventsPerSecond: 10,
          queuedEvents: 16,
          window: 50,
          presenceBytes: 0,
          presencePerSecond: 1,
        },
      },
    });
    await send({ kind: "changes", seq: 1, data: guest() });
    if (mode === "readOnly") {
      expect(await receive()).toEqual({ kind: "applied", seq: 1 });
      expect(await page.locator("iframe").count()).toBe(0);
      console.log("Refused event bindings on a read-only mount");
      continue;
    }
    let applied = false;
    const paths = new Set<string>();
    while (true) {
      const message = await receive();
      if (message.kind === "applied") {
        applied = true;
      } else if (message.kind === "asset") {
        expect(message.seq).toBe(1);
        expect(message.plan).toBe("2a".repeat(32));
        const bytes = files.get(message.specifier)!;
        paths.add(message.specifier);
        await send({
          kind: "result",
          id: message.id,
          data: corrupt ? "AA==" : bytes.toBase64(),
        });
      } else if (corrupt) {
        expect(message).toEqual({ kind: "error", reason: "guest" });
        expect(await page.locator("iframe").count()).toBe(0);
        break;
      } else {
        expect(message.kind).toBe("guest");
        expect(message.seq).toBe(1);
        expect(message.frame).toEqual({
          plan: "2a".repeat(32),
          instance: 11,
          firstBinding: 0,
        });
        expect(message.data).toBe(
          browserCoreCodec.encodeGesture({
            instance: 11,
            bindingIndex: 0,
            eventType: "save",
            handles: {},
          }).toBase64(),
        );
        await send({ kind: "result", id: message.id, status: "committed" });
        if (!applied) {
          expect(await receive()).toEqual({ kind: "applied", seq: 1 });
        }
        break;
      }
    }
    expect(paths.size).toBe(2);
    console.log(
      corrupt
        ? "Refused mismatched guest files"
        : "Guest gesture retained its frame",
    );
  }
  expect(
    requests.filter((r) =>
      r.split("#")[0] !== file && r !== guestFile && !r.startsWith("about:")
    ),
  ).toEqual([]);
  expect(errors).toEqual([]);
}
try {
  await (Deno.args.includes("--webkit") ? webkit : chrome)(exercise);
} finally {
  await Deno.remove(temp);
}
