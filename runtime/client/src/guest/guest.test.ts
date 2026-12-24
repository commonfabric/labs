// deno-lint-ignore no-external-import
import { createContext, runInContext } from "node:vm";

import { expect } from "@std/expect";

import { sha256 } from "@commonfabric/content-hash";
import {
  connect,
  type GuestBridgeMessage,
  type GuestGrant,
  type GuestUpdate,
} from "@commonfabric/pattern-language/guest";
import { describe, it } from "@commonfabric/test-support/test";

import { GUEST_BASE_SHEET } from "../../../ui/src/v2/components/cf-theme/guest-base-sheet.ts";
import { browserFrameScheduler } from "../host/scheduler.ts";
import {
  buildGuestDocument,
  createGuestBridge,
  createGuestDocumentLoader,
  createGuestHandles,
  type GuestEventResult,
  type GuestHost,
  type GuestSnapshot,
  verifyGuestFile,
} from "./mod.ts";

const viewer = "did:example:viewer";
const other = "did:example:other";
const bounds = {
  eventsPerSecond: 100,
  queuedEvents: 2,
  window: 100,
  presencePerSecond: 20,
  presenceBytes: 64,
};
const file = { type: "image/png", bytes: Uint8Array.of(1, 2, 3) };

/** Simulates the receiving window and exposes the same port to SDK and raw tests. */
function mount(options: Partial<GuestHost<number>>) {
  const frames = new Set<() => void>();
  const scheduled = Promise.withResolvers<void>();
  const bridge = createGuestBridge<number>({
    viewer,
    empty: 0,
    join: (a, b) => a | b,
    bounds,
    bindings: { version: 1 },
    read: () => ({ theme: {} }),
    scheduler: {
      ...browserFrameScheduler,
      requestFrame(draw) {
        scheduled.resolve();
        frames.add(draw);
        return () => {
          frames.delete(draw);
        };
      },
    },
    ...options,
  });
  let port: MessagePort;
  const target = {
    postMessage(data: unknown, origin: string, ports: MessagePort[]) {
      expect(data).toEqual({ kind: "guest-port" });
      expect(origin).toBe("*");
      expect(ports.length).toBe(1);
      port = ports[0];
    },
  };
  bridge.attach(target);
  const source = {
    get parent() {
      return port;
    },
    addEventListener(type: "message", receive: (event: MessageEvent) => void) {
      receive(
        new MessageEvent(type, {
          data: { kind: "guest-port" },
          source: port,
          ports: [port],
        }),
      );
    },
    removeEventListener() {},
  };
  return {
    bridge,
    source,
    frames,
    scheduled: scheduled.promise,
    target,
    draw() {
      expect(frames.size).toBe(1);
      const [frame] = frames;
      frames.clear();
      frame();
    },
    send(message: unknown) {
      port.postMessage(message);
    },
    async next<K extends GuestBridgeMessage["kind"]>(kind: K) {
      const message = await new Promise<GuestBridgeMessage>((resolve) => {
        port.onmessage = (event) => resolve(event.data);
      });
      expect(message.kind).toBe(kind);
      expect(JSON.stringify(message)).not.toContain("did:example:");
      return message as Extract<GuestBridgeMessage, { kind: K }>;
    },
    [Symbol.dispose]() {
      bridge.close();
      port.close();
    },
  };
}

describe("guest", () => {
  it("installs the base sheet and setup script before unthemed guest markup", () => {
    const document = "<style>body { color: blue }</style>";
    const { srcdoc } = buildGuestDocument({ document, script: "42" });
    expect(srcdoc).toContain(document);
    const head = srcdoc.slice(0, srcdoc.indexOf(document));
    expect(head).toContain(`<style>${GUEST_BASE_SHEET}</style>`);
    expect(head).toMatch(/<script>.+<\/script>/s);
  });

  it("hashes both inline scripts and embeds only verified local assets", () => {
    const script = 'const tag="</script>";\r\n';
    const document =
      '<html><head><style>p{background:url(cf-asset:i.png)}</style></head><body><img src="cf-asset:i.png"></body></html>';
    const hash = sha256(file.bytes).toHex();
    const assets = new Map([[
      "i.png",
      verifyGuestFile(file, { hash, size: 3 }),
    ]]);
    expect(() => verifyGuestFile(file, { hash: "bad", size: 3 })).toThrow();
    expect(() => verifyGuestFile(file, { hash, size: 4 })).toThrow();
    const { srcdoc, sandbox, allow, csp } = buildGuestDocument({
      document,
      script,
      assets,
    });
    expect(sandbox).toBe("allow-scripts");
    expect(allow).toBe("");
    expect(srcdoc.indexOf(csp)).toBeLessThan(srcdoc.indexOf("<html>"));
    expect(srcdoc.match(/data:image\/png;base64,AQID/g)?.length).toBe(2);
    expect(srcdoc).not.toContain("cf-asset:");
    const scripts = Array.from(
      srcdoc.matchAll(/<script>(.*?)<\/script>/gs),
      (match) => match[1],
    );
    expect(scripts).toHaveLength(2);
    const [setup, inline] = scripts;
    expect(inline.endsWith('const tag="<\\/script>";\n')).toBe(true);
    const digest = (source: string) =>
      sha256(new TextEncoder().encode(source)).toBase64();
    expect(csp).toBe(
      `default-src 'none'; script-src 'sha256-${digest(inline)}' 'sha256-${
        digest(setup)
      }' ` +
        "'wasm-unsafe-eval'; style-src 'unsafe-inline'; worker-src blob:; img-src data: blob:; font-src data: blob:; media-src data: blob:; connect-src 'none'; frame-src 'none'; form-action 'none'; webrtc 'block'",
    );
    expect(() => buildGuestDocument({ document, script })).toThrow();
  });

  it("removes WebRTC before a script whose declarations shadow globals", () => {
    const remains = (script: string) => {
      const { srcdoc } = buildGuestDocument({ document: "", script });
      const text = srcdoc.slice(srcdoc.lastIndexOf("<script>") + 8, -9);
      const context = createContext({
        RTCError: 0,
        RTCPeerConnection: 1,
        other: 2,
      });
      runInContext(text, context);
      return runInContext("typeof RTCPeerConnection + typeof other", context);
    };
    for (
      const script of [
        "42",
        "function globalThis(){}",
        "function Object(){}",
        "var globalThis, Object, self, name",
        "let globalThis, Object",
        "'use strict';class Object{}",
        // Strict code throws on deleting a function it declares.
        "'use strict';function RTCError(){}",
      ]
    ) {
      expect(remains(script), script).toBe("undefinednumber");
    }
  });

  it("keeps the mode a guest script asks to run in", () => {
    const mode = (script: string) => {
      const { srcdoc } = buildGuestDocument({ document: "", script });
      const text = srcdoc.slice(srcdoc.lastIndexOf("<script>") + 8, -9);
      return runInContext(
        text + "\n;(function(){return this===undefined})()",
        createContext({}),
      );
    };
    expect(mode("42")).toBe(false);
    expect(mode("42;'use strict'")).toBe(false);
    expect(mode("'use strict'")).toBe(true);
    expect(mode("/**/".repeat(5000) + "42")).toBe(false);
    expect(mode('// banner\n/* license\n */ "use strict";42')).toBe(true);
    expect(mode("'use other';\"it's\" /**/\n'use strict';42")).toBe(true);
    expect(mode("'it\\'s';\"\\\"\";'use strict';42")).toBe(true);
    expect(mode("'a\\\r\nb';'use strict';42")).toBe(true);
    for (const end of ["\r", "\u2028", "\u2029"]) {
      expect(mode(`// banner${end}'use strict';42`)).toBe(true);
    }
    expect(mode("'use other'+'use strict'")).toBe(false);
    expect(mode("#!/usr/bin/env node\n'use strict'")).toBe(true);
  });

  it("shares verified plan files and retries a mismatched script before mounting", async () => {
    const bytes = new TextEncoder().encode("42");
    const hash = new Uint8Array(await crypto.subtle.digest("SHA-256", bytes))
      .toHex();
    const node = {
      version: 1,
      document: { specifier: "index.html", size: 2, type: "text/html", hash },
      script: { specifier: "main.js", size: 2, type: "text/javascript", hash },
    };
    const reads: string[] = [];
    let valid = false;
    const load = createGuestDocumentLoader("plan", (plan, path) => {
      reads.push(plan + "/" + path);
      return Promise.resolve(
        !valid && path === "main.js" ? Uint8Array.of(1, 2) : bytes,
      );
    });
    await expect(load(node)).rejects.toThrow("does not match");
    valid = true;
    const [first, second] = await Promise.all([load(node), load(node)]);
    expect(first.srcdoc).toBe(second.srcdoc);
    expect(first.srcdoc).toMatch(/42<\/script>$/);
    expect(reads).toEqual(["plan/index.html", "plan/main.js", "plan/main.js"]);
  });

  it("allows only declared grants and refuses unsupported versions", () => {
    const build = (...grants: GuestGrant[]) =>
      buildGuestDocument({ document: "", script: "", grants });
    expect(build("gamepad").sandbox).toBe("allow-scripts");
    expect(build("gamepad").allow).toBe("gamepad *");
    expect(build("pointer-lock").allow).toBe("");
    const all = build("pointer-lock", "gamepad", "autoplay");
    expect(all.sandbox).toBe("allow-scripts allow-pointer-lock");
    expect(all.allow).toBe("gamepad *; autoplay *");
    for (
      const name of [
        "camera",
        "fullscreen",
        "microphone",
        "geolocation",
        "clipboard-read",
        "other",
      ]
    ) {
      expect(() => build(name as GuestGrant)).toThrow();
    }
    expect(() => buildGuestDocument({ document: "", script: "", version: 2 }))
      .toThrow();
    expect(() => mount({ bindings: { version: 2 } })).toThrow();
  });

  it("waits for one complete snapshot and catches up after hidden changes", async () => {
    const first = Promise.withResolvers<void>();
    const snapshot: GuestSnapshot<number> = {
      theme: { mode: "light" },
      inputs: { title: { value: "partial", label: 1 } },
    };
    using frame = mount({
      bindings: { version: 1, inputs: { title: "string", score: "number" } },
      read() {
        first.resolve();
        return snapshot;
      },
    });
    expect(() => frame.bridge.attach(frame.target)).toThrow();
    frame.send({ kind: "hello", version: 2 });
    frame.send({ kind: "hello", version: 1 });
    await first.promise;
    expect(frame.bridge.label).toBe(0);
    snapshot.inputs = {
      title: { value: "ready", label: 2 },
      score: { unavailable: "refused", label: 4 },
    };
    frame.bridge.refresh();
    const init = await frame.next("init");
    expect(init.inputs).toEqual({ title: "ready" });
    expect(init.unavailable).toEqual({ score: "refused" });
    expect(frame.bridge.label).toBe(6);
    frame.send({ kind: "hello", version: 1 });
    snapshot.inputs.title = { value: "discard", label: 8 };
    frame.bridge.refresh();
    frame.bridge.refresh();
    expect(frame.frames.size).toBe(1);
    frame.bridge.setHidden(true);
    snapshot.inputs.title = { value: "hidden", label: 16 };
    frame.bridge.refresh();
    expect(frame.frames.size).toBe(0);
    snapshot.inputs = {
      title: { unavailable: "refused", label: 0 },
      score: { value: 3, label: 32 },
    };
    snapshot.theme.mode = "dark";
    frame.bridge.setHidden(false);
    frame.draw();
    const update = await frame.next("update");
    expect(update.inputs).toEqual({ score: 3 });
    expect(update.unavailable).toEqual({ title: "refused" });
    expect(update.theme).toEqual({ mode: "dark" });
    expect(frame.bridge.label).toBe(38);
    frame.bridge.close();
    expect(frame.bridge.label).toBe(0);
  });

  it("moves a 100-row SDK window and delivers two row edits atomically", async () => {
    const rows = Array.from(
      { length: 10000 },
      (_, i) => ({
        id: String(i),
        fields: { text: { value: String(i), label: 1 } },
        label: 2,
      }),
    );
    using frame = mount({
      bindings: {
        version: 1,
        inputs: { items: { collection: { text: "string" } } },
      },
      read({ items: { cursor, count } }) {
        expect(count).toBe(100);
        return {
          theme: {},
          collections: {
            items: {
              rows: rows.slice(cursor, cursor + count),
              more: cursor + count < rows.length,
              label: 4,
            },
          },
        };
      },
    });
    const guest = await connect<{ inputs: { items: { text: string }[] } }>({
      source: frame.source,
      windows: { items: { cursor: 0, count: 500 } },
    });
    const items = guest.inputs.items!;
    expect(items.length).toBe(100);
    const id = guest.rowId(items[1]);
    const moved = Promise.withResolvers<GuestUpdate>();
    const off = guest.onChange(moved.resolve);
    guest.window(items, 1, 100);
    await frame.scheduled;
    frame.draw();
    expect((await moved.promise).patches?.items.edits.map((e) => e.kind))
      .toEqual(["remove", "add"]);
    off();
    expect(guest.rowId(items[0])).toBe(id);
    expect(items.length).toBe(100);
    const change = Promise.withResolvers<GuestUpdate>();
    guest.onChange(change.resolve);
    rows[1].fields.text.value = "new";
    frame.bridge.refresh();
    rows[2].fields.text.value = "also";
    [rows[1], rows[2]] = [rows[2], rows[1]];
    frame.bridge.refresh();
    frame.draw();
    expect((await change.promise).patches?.items.edits.map((e) => e.kind))
      .toEqual(["move", "change", "change"]);
    expect(items.slice(0, 2)).toEqual([{ text: "also" }, { text: "new" }]);
    expect(guest.rowId(items[1])).toBe(id);
    expect(frame.bridge.label).toBe(7);
    guest.close();
  });

  it("shares opaque identities across rows, profiles, rooms and outcomes within one frame", async () => {
    const profile = {
      principal: viewer,
      label: 8,
      fields: {
        displayName: { value: "Sam", label: 16 },
        color: { value: "red", label: 32 },
        hidden: { value: viewer, label: 1024 },
      },
    };
    const calls: unknown[] = [];
    const writes: unknown[] = [];
    const options: Partial<GuestHost<number>> = {
      bindings: {
        version: 1,
        inputs: {
          writer: "principal",
          card: { row: { owner: "principal" } },
          ref: "ref",
        },
        self: { color: "string" },
        participants: { color: "string" },
        presence: { cursor: "principal" },
        verbs: {
          move: {
            args: {
              record: { row: "ref", writer: "principal", text: "string" },
            },
            result: "principal",
          },
        },
      },
      read: () => ({
        theme: {},
        inputs: {
          writer: { value: viewer, label: 1 },
          ref: { value: "row", label: 0 },
        },
        rows: {
          card: {
            id: "row",
            label: 2,
            fields: {
              owner: { value: viewer, label: 4 },
              secret: { value: viewer, label: 1024 },
            },
          },
        },
        self: profile,
        profiles: [profile, {
          principal: other,
          label: 0,
          fields: { displayName: { value: "Sam", label: 0 } },
        }],
        members: {
          label: 64,
          value: [
            { principal: viewer, role: "owner" },
            { principal: other, role: "writer" },
            { principal: "third", role: "reader" },
            { everyone: true },
          ],
        },
        presence: {
          cursor: {
            label: 128,
            value: [{
              number: 1,
              own: true,
              principal: viewer,
              value: viewer,
              label: 256,
            }],
          },
        },
      }),
      call(_name, args, label) {
        calls.push({ args, label });
        return Promise.resolve({
          kind: "committed",
          result: { value: viewer, label: 512 },
          rows: [{ value: "row", label: 2048 }],
        });
      },
      present(_name, change, label) {
        writes.push({ change, label });
      },
      presenceSize: () => 8,
    };
    using frame = mount(options);
    using second = mount(options);
    frame.send({ kind: "hello", version: 1 });
    second.send({ kind: "hello", version: 1 });
    const init = await frame.next("init");
    const foreign = await second.next("init");
    const id = init.self!.id;
    const row = init.rows.card.id;
    expect(id).not.toBe(foreign.self!.id);
    expect(row).not.toBe(foreign.rows.card.id);
    expect(init.inputs).toEqual({ writer: id, ref: row });
    expect(init.rows.card.fields).toEqual({ owner: id });
    expect(init.presence.cursor[0]).toEqual({
      number: 1,
      own: true,
      principal: id,
      value: id,
    });
    expect(init.participants?.length).toBe(3);
    expect(init.participants![0]).toEqual({ ...init.self, role: "owner" });
    expect(init.participants![1].id).not.toBe(id);
    expect(init.participants![1].displayName).toBe("Sam");
    expect(Object.hasOwn(init.participants![1], "color")).toBe(true);
    expect(Reflect.get(init.participants![1], "color")).toBeUndefined();
    expect(init.participants![2].displayName).toBeUndefined();
    expect(frame.bridge.label).toBe(511);
    const args = { writer: id, row, text: id };
    let call = 0;
    for (
      const bad of [
        { ...args, writer: foreign.self!.id },
        { ...args, row: foreign.rows.card.id },
        { ...args, writer: "fake" },
        { ...args, row: id },
        { ...args, text: 1 },
        { ...args, extra: true },
      ]
    ) {
      frame.send({ kind: "call", name: "move", call: ++call, args: bad });
      expect((await frame.next("outcome")).outcome.kind).toBe("refused");
    }
    frame.send({ kind: "present", name: "cursor", value: "fake" });
    frame.send({ kind: "present", name: "cursor", value: id });
    frame.send({ kind: "call", name: "move", call: ++call, args });
    const result = await frame.next("outcome");
    expect(result.outcome).toEqual({
      kind: "committed",
      result: id,
      rows: [row],
    });
    expect(calls).toEqual([{
      args: { writer: viewer, row: "row", text: id },
      label: 511,
    }]);
    expect(writes).toEqual([{ change: { value: viewer }, label: 511 }]);
    expect(frame.bridge.label).toBe(3071);
  });

  it("keeps viewer and membership opt-ins independent", async () => {
    const read = (): GuestSnapshot<number> => ({
      theme: {},
      members: { value: [{ principal: viewer, role: "reader" }], label: 1 },
      self: {
        principal: other,
        fields: { displayName: { value: "Other", label: 2 } },
        label: 4,
      },
      presence: {
        cursor: {
          label: 0,
          value: [{
            number: 1,
            own: true,
            value: 0,
            principal: viewer,
            label: 0,
          }, { number: 2, own: false, value: 1, principal: other, label: 0 }],
        },
      },
    });
    for (const self of [undefined, {}]) {
      for (const participants of [undefined, {}]) {
        using frame = mount({
          bindings: {
            version: 1,
            self,
            participants,
            presence: { cursor: "number" },
          },
          read,
        });
        frame.send({ kind: "hello", version: 1 });
        const init = await frame.next("init");
        expect(Object.hasOwn(init, "self")).toBe(!!self);
        expect(Object.hasOwn(init, "participants")).toBe(!!participants);
        expect(init.self?.displayName).toBeUndefined();
        expect(Object.hasOwn(init.presence.cursor[0], "principal")).toBe(
          !!self,
        );
        expect(init.presence.cursor[0].principal).toBe(init.self?.id);
        expect(init.presence.cursor[1].principal).toBeDefined();
        expect(frame.bridge.label).toBe(participants ? 1 : 0);
      }
    }
  });

  it("updates membership and labels valid presence writes and clears", async () => {
    const snapshot: GuestSnapshot<number> = {
      theme: {},
      members: { value: [], label: 1 },
      presence: { note: { value: [], label: 2 } },
    };
    const writes: unknown[] = [];
    using frame = mount({
      read: () => snapshot,
      bindings: { version: 1, participants: {}, presence: { note: "string" } },
      present(name, change, label) {
        writes.push({ name, change, label });
      },
      presenceSize: (_name, value) =>
        new TextEncoder().encode(String(value)).length,
    });
    frame.send({ kind: "hello", version: 1 });
    expect((await frame.next("init")).participants).toEqual([]);
    snapshot.members!.value.push({ principal: other, role: "reader" });
    snapshot.profiles = [{
      principal: other,
      label: 4,
      fields: { displayName: { value: "Guest", label: 8 } },
    }];
    snapshot.presence!.note.value.push({
      principal: other,
      own: false,
      number: 1,
      value: "Hello",
      label: 16,
    });
    frame.bridge.refresh();
    frame.draw();
    const update = await frame.next("update");
    const member = update.participants![0];
    expect(member.displayName).toBe("Guest");
    expect(update.presence!.note[0].principal).toBe(member.id);
    frame.send({ kind: "present", name: "note", value: 12 });
    frame.send({ kind: "present", name: "absent", value: "ignored" });
    frame.send({ kind: "present", name: "note", value: "x".repeat(65) });
    frame.send({ kind: "present", name: "note", value: "ok" });
    frame.send({ kind: "present", name: "note" });
    frame.send({ kind: "call", name: "absent", call: 1 });
    expect((await frame.next("outcome")).outcome.kind).toBe("refused");
    expect(writes).toEqual([
      { name: "note", change: { value: "ok" }, label: 31 },
      { name: "note", change: { clear: true }, label: 31 },
    ]);
  });

  it("joins authorized blob bytes and refuses unknown files", async () => {
    const ref = {
      kind: "blob",
      space: "space",
      hash: "digest",
      size: 3n,
      mediaType: file.type,
    };
    let reads = 0;
    using frame = mount({
      bindings: { version: 1, inputs: { icon: "blob" } },
      assets: new Map([["font", file]]),
      read: () => ({ theme: {}, inputs: { icon: { value: ref, label: 1 } } }),
      blob(blob) {
        reads++;
        expect(blob).toEqual(ref);
        return Promise.resolve({ label: 2, value: file });
      },
    });
    frame.send({ kind: "hello", version: 1 });
    const init = await frame.next("init");
    expect(JSON.stringify(init)).not.toContain("digest");
    expect(init.assets).toEqual([{ path: "font", type: file.type, size: 3 }]);
    let request = 0;
    for (
      const asset of ["font", "missing", { blob: "fake" }, init.inputs.icon]
    ) {
      frame.send({ kind: "asset", asset, request: ++request });
      const reply = await frame.next("asset");
      expect("file" in reply && reply.file).toEqual(
        request === 1 || request === 4 ? file : undefined,
      );
      expect(frame.bridge.label).toBe(request === 4 ? 3 : 1);
    }
    expect(reads).toBe(1);
  });

  it("returns busy beyond the queue and closes queued and in-flight calls", async () => {
    const sent: unknown[] = [];
    const unfinished = Promise.withResolvers<GuestEventResult<number>>();
    using frame = mount({
      bindings: { version: 1, verbs: { save: { args: "number" } } },
      bounds: { ...bounds, eventsPerSecond: 1, queuedEvents: 1 },
      clock: { now: () => 0 },
      scheduler: {
        ...browserFrameScheduler,
        delay(_send, ms) {
          expect(ms).toBe(1000);
          return () => {};
        },
      },
      call(_name, args) {
        sent.push(args);
        return unfinished.promise;
      },
    });
    frame.send({ kind: "hello", version: 1 });
    await frame.next("init");
    const outcomes: unknown[] = [];
    const closed = Promise.withResolvers<void>();
    const guestPort = frame.source.parent;
    guestPort.onmessage = ({ data }) => {
      outcomes.push(data);
      if (data.outcome.kind === "busy") frame.bridge.close();
      if (outcomes.length === 3) closed.resolve();
    };
    for (const call of [1, 2, 3]) {
      frame.send({ kind: "call", name: "save", call, args: call });
    }
    await closed.promise;
    expect(outcomes).toEqual(
      [3, 1, 2].map((call) => ({
        kind: "outcome",
        call,
        outcome: { kind: call === 3 ? "busy" : "closed" },
      })),
    );
    expect(sent).toEqual([1]);
    unfinished.resolve({ kind: "committed" });
  });

  it("resumes server busy internally and returns only final outcomes", async () => {
    const sent: unknown[] = [];
    using frame = mount({
      bindings: { version: 1, verbs: { save: { args: "number" } } },
      call(_name, args) {
        sent.push(args);
        if (args === 1) {
          return Promise.resolve({
            kind: "busy",
            retry: () => Promise.resolve({ kind: "committed" }),
          });
        }
        if (args === 2) {
          return Promise.resolve({
            kind: "refused",
            class: "policy",
            reason: "Denied",
            label: 4,
          });
        }
        return Promise.reject(new Error("Private error"));
      },
    });
    const guest = await connect<{ verbs: { save: number } }>({
      source: frame.source,
    });
    expect(await Promise.all([1, 2, 3].map((n) => guest.verbs.save(n))))
      .toEqual([
        { kind: "committed" },
        { kind: "refused", class: "policy", reason: "Denied" },
        { kind: "fault" },
      ]);
    expect(sent).toEqual([1, 2, 3]);
    expect(frame.bridge.label).toBe(4);
    guest.close();
  });

  it("validates nested typed positions and copies only the visible bytes", () => {
    const handles = createGuestHandles();
    const type = {
      record: {
        owners: { array: "principal" },
        count: "bigint",
        amount: "decimal",
        data: "bytes",
        choice: { literal: ["a", "b"] },
        maybe: { optional: "number" },
      },
    } as const;
    const value = {
      owners: [viewer, other],
      count: 4n,
      amount: "1.25",
      data: Uint8Array.of(10, 11, 12).subarray(1, 2),
      choice: "a",
      maybe: undefined,
    };
    const guest = handles.project(type, value) as typeof value;
    expect(guest.owners).toEqual([
      handles.principal(viewer),
      handles.principal(other),
    ]);
    expect(guest.data.buffer.byteLength).toBe(1);
    expect(handles.argument(type, guest)).toEqual(value);
    for (
      const invalid of [{ amount: "x" }, { choice: "c" }, { maybe: NaN }, {
        owners: [viewer],
      }, { count: 4 }]
    ) {
      expect(() => handles.argument(type, { ...guest, ...invalid })).toThrow();
    }
  });
});
