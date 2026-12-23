/** Drives the native WebView ABI on an isolated, application-owned lease. */

import { expect } from "@std/expect";
import { resolve, toFileUrl } from "@std/path";
import { sha256 } from "@commonfabric/content-hash";
import type { Page } from "../../../runtime/client/integration/browser.ts";

export function openRenderer(
  here: string,
  assets = "target",
  log = console.log,
) {
  const library = Deno.dlopen(resolve("target/debug/libfabric_ui_host.dylib"), {
    ui_session_open: { parameters: ["buffer"], result: "pointer" },
    ui_session_close: { parameters: ["pointer"], result: "void" },
    ui_web_open: { parameters: ["pointer", "buffer"], result: "pointer" },
    ui_event: { parameters: ["pointer", "buffer", "usize"], result: "bool" },
    ui_web_decide: {
      parameters: ["pointer", "u64", "u64", "bool"],
      result: "bool",
    },
    ui_next: { parameters: ["pointer"], result: "pointer", nonblocking: true },
    ui_release: { parameters: ["pointer"], result: "void" },
    ui_stop: { parameters: ["pointer"], result: "void" },
    ui_surface_close: { parameters: ["pointer"], result: "void" },
    ui_request_open: {
      parameters: ["pointer", "buffer", "usize"],
      result: "pointer",
    },
    ui_receive: {
      parameters: ["pointer"],
      result: "pointer",
      nonblocking: true,
    },
    ui_cancel: { parameters: ["pointer"], result: "void" },
    ui_feed_close: { parameters: ["pointer"], result: "void" },
  });
  const ffi = library.symbols;
  const encode = (s: string) => new TextEncoder().encode(s + "\0");
  const session = ffi.ui_session_open(encode(here));
  if (!session) throw new Error("No native session");
  const bytes = Deno.readFileSync(resolve(assets, "render.html"));
  expect(sha256(bytes).toHex()).toBe(
    Deno.readTextFileSync(resolve(assets, "render.sha256")).trim(),
  );
  const html = new TextDecoder().decode(bytes);

  async function mount(page: Page, address: string, expectedFiles = 0) {
    const files: {
      kind: string;
      id: number;
      seq: number;
      plan: string;
      specifier: string;
    }[] = [];
    const host = ffi.ui_web_open(session, encode(address));
    if (!host) throw new Error("No native mount");
    const send = (value: object) => {
      const bytes = new TextEncoder().encode(JSON.stringify(value));
      return ffi.ui_event(host, bytes, BigInt(bytes.length));
    };
    const next = async () => {
      const timer = setTimeout(() => ffi.ui_stop(host), 30000);
      const ptr = await ffi.ui_next(host);
      clearTimeout(timer);
      if (!ptr) throw new Error("No native reply");
      try {
        const packet = JSON.parse(new Deno.UnsafePointerView(ptr).getCString());
        log("host", packet.kind, packet.seq ?? "");
        return packet;
      } finally {
        ffi.ui_release(ptr);
      }
    };
    const receive = async () => {
      const v = JSON.parse(
        await page.evaluate(() => document.defaultView!.bridgeTest.next()),
      );
      log("page", v.kind, v.seq ?? "");
      return v;
    };
    const show = async (
      value: Record<string, unknown>,
      kind: string,
      ...displays: ("start" | "ended")[]
    ) => {
      expect(value.kind).toBe(kind);
      expect(Object.keys(value).sort()).toEqual(
        (kind === "changes" || kind === "display"
          ? [
            "kind",
            "seq",
            ...displays,
            ...(kind === "changes" ? ["data"] : []),
          ]
          : kind === "configure"
          ? ["features", "kind", "guests"]
          : ["id", "kind", "seq"]).sort(),
      );
      await page.evaluate(
        (s) => document.defaultView!.bridgeTest.send(s),
        JSON.stringify(value),
      );
    };
    const deliver = async (
      kind: string,
      ...displays: ("start" | "ended")[]
    ) => {
      const value = await next();
      await show(value, kind, ...displays);
      if (kind === "changes") {
        let applied = false;
        while (!applied || files.length < expectedFiles) {
          const message = await receive();
          if (message.kind === "asset") {
            expect(files.length).toBeLessThan(expectedFiles);
            files.push(message);
            expect(send(message)).toBe(true);
            const reply = await next();
            expect(reply.kind).toBe("result");
            expect(reply.id).toBe(message.id);
            expect(typeof reply.data).toBe("string");
            await page.evaluate(
              (s) => document.defaultView!.bridgeTest.send(s),
              JSON.stringify(reply),
            );
          } else {
            expect(message).toEqual({ kind: "applied", seq: value.seq });
            expect(send(message)).toBe(true);
            applied = true;
          }
        }
      }
      return value;
    };
    const click = async (text: string) => {
      await page.getByRole("button", { name: text, exact: true }).click({
        timeout: 12000,
      });
      return await receive();
    };
    const close = () => {
      ffi.ui_stop(host);
      ffi.ui_surface_close(host);
    };
    try {
      const nonce = crypto.getRandomValues(new Uint8Array(18)).toBase64();
      const path = await Deno.makeTempFile({ suffix: ".html" });
      try {
        await Deno.writeTextFile(
          path,
          html.replace("; style-src", " 'nonce-" + nonce + "'; style-src"),
        );
        await page.goto(toFileUrl(path).href);
      } finally {
        await Deno.remove(path);
      }
      expect(send(await receive())).toBe(true);
      await deliver("configure");
      await deliver("changes");
      return { host, send, click, deliver, next, close, files, receive, show };
    } catch (error) {
      close();
      throw error;
    }
  }
  return { ffi, session, mount };
}
