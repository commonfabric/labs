/** Runs signed requests inside each Chrome context using its own session key. */

import { browserCoreCodec } from "../../../core/abi/browser-codec.ts";
import { Renderer } from "../../src/render/mod.ts";
import { browserSupport } from "../../src/boot/manifest.ts";
import { RowDriver } from "../../src/driver/mod.ts";
import { authenticateSocket, sessionSocket } from "../../src/host/transport.ts";
import { SigningKey } from "../../src/identity/mod.ts";
import {
  decodeClientMessage,
  decodeRows,
  decodeServerMessage,
  encodeMessage,
  type FirstMessage,
  type ResultValue,
  spaceArguments,
} from "../../src/protocol/mod.ts";
import { confirmAction, type Review } from "../../src/trusted/mod.ts";

import { type Argument, coldPaint, invoke, visible } from "./actions.ts";
import { instantiatePlan } from "./instantiate.ts";

let driver: RowDriver;
let engine: RowDriver;
let ensureEngine: () => Promise<void>;
let renewals = 0;
let key: SigningKey;
let sub = 0;
let active = 0;
let observed: Promise<ResultValue[] | undefined> | undefined;
let token: string;

let screen: Renderer | undefined;
let wasm: Promise<WebAssembly.Module> | undefined;

let click: Promise<string> | undefined;
/** Replay a checked frame and keep its core alive for mounted gestures. */
async function paint(first: FirstMessage) {
  click = undefined;
  wasm ??= WebAssembly.compileStreaming(fetch("/probe.wasm"));
  const { bytes, edits, submit, failure } = await coldPaint(first, await wasm);
  if (!bytes || !submit) throw new Error(failure);
  screen?.dispose();
  screen = undefined;
  const root = document.querySelector("main")!;
  root.replaceChildren();

  const batch = browserCoreCodec.decodeChanges(bytes);
  screen = new Renderer(document, root, {
    onEvent(event) {
      click = submit(event).then((message) => encodeMessage(message).toHex());
      click.catch(() => {});
    },
  });
  for (const { key, definition, constants } of batch.templates ?? []) {
    screen.registerTemplate(key, definition, constants);
  }
  const issues = screen.apply(batch.changes);
  if (issues.length) {
    throw new Error("Rejected browser render " + JSON.stringify(issues));
  }
  return {
    wasmEdits: edits,
    text: root.innerText,
    buttons: [...root.querySelectorAll("button")].map((b) => b.innerText),
  };
}

const probe = {
  preview(hex: string) {
    const first = decodeServerMessage(Uint8Array.fromHex(hex));
    if (first.kind !== "first") throw new Error("Expected first");
    return paint(first);
  },
  async gesture() {
    if (!click) throw new Error("Missing gesture");
    return await click;
  },
  async clicked() {
    const msg = decodeClientMessage(Uint8Array.fromHex(await probe.gesture()));
    if (msg.kind !== "event") throw new Error("Missing event");
    const result = await engine.invoke(msg);
    return {
      instance: msg.instance,
      kind: result.kind,
      reason: "reason" in result ? result.reason : undefined,
    };
  },
  async connect(seed: string, identity: string, space: string) {
    key = new SigningKey(Uint8Array.fromHex(seed));
    driver = await RowDriver.connectDirectory(
      location.origin,
      key,
      identity,
      space,
    );
    let socket: WebSocket;
    ensureEngine = async () => {
      if (socket?.readyState === WebSocket.OPEN) return;
      const next = await sessionSocket(location.origin, identity);
      const welcome = await authenticateSocket(next, {
        key,
        identity,
        core: browserSupport,
      });
      if (welcome.principal !== driver.principal) {
        next.close();
        throw new Error("Wrong engine identity");
      }
      token = welcome.token.toHex();
      if (socket) renewals++;
      engine = RowDriver.directory(next, space, key);
      socket = next;
      active = 0;
    };
    await ensureEngine();
    return driver.principal;
  },
  async bootstrap(space: string) {
    const response = await fetch("/spaces/" + space + "/api/bootstrap", {
      headers: { authorization: "Bearer " + token },
      cache: "no-store",
    });
    return {
      status: response.status,
      bytes: (await response.arrayBuffer()).byteLength,
    };
  },
  async create(
    lineage: string,
    fields: [number, ResultValue][],
    root: boolean,
    choices?: { slot: number; field: number; names: string[] },
    destination?: { slot: number; name: number; chat: number; id: string },
  ) {
    const input = new Map(fields);
    if (destination) {
      input.set(destination.slot, {
        kind: "array",
        items: [{
          kind: "record",
          fields: new Map<number, ResultValue>([[destination.name, {
            kind: "text",
            value: "Garden",
          }], [destination.chat, { kind: "ref", value: destination.id }]]),
        }],
      });
    }
    if (choices) {
      input.set(choices.slot, {
        kind: "array",
        items: choices.names.map((value) => ({
          kind: "record",
          fields: new Map([[choices.field, { kind: "text", value }]]),
        })),
      });
    }
    return await instantiatePlan(driver, lineage, input, root);
  },
  async catalog(view: number) {
    const instance = await driver.spaceInstance();
    const rows = await driver.read(view, { instance });
    if (rows.hasMore) throw new Error("Incomplete catalog");
    return rows.edits.flatMap((item) => {
      if (item.kind !== "update") return [];
      const id = item.fields.get(1)?.value;
      const value = item.fields.get(2)?.value;
      if (id?.kind !== "bytes" || value?.kind !== "bytes") {
        throw new Error("Invalid catalog");
      }
      return [[id.value.toHex(), value.value.toHex()] as const];
    });
  },
  async read(instance: string, name: string) {
    const desc = await driver.describe(instance);
    const declaration = desc.exports.find((e) => e.name === name);
    if (!declaration) throw new Error("Missing export " + name);
    // Installing another extension can retire the previous engine. Open a
    // session for the next mount without replaying gestures from the old one.
    if (name === "[UI]") await ensureEngine();
    const session = name === "[UI]" ? engine : driver;
    if (session === engine && active) {
      engine.unsubscribe(active);
      active = 0;
    }
    const result = declaration.kind === "verb"
      ? await driver.call(declaration.id, spaceArguments(new Map()), {
        instance,
        planHash: desc.planHash,
      })
      : await session.subscribe(++sub, undefined, {
        instance,
        view: declaration.id,
        includeChanges: name === "[UI]",
      });
    if (result.kind === "first") {
      if (name === "[UI]") {
        active = sub;
        const dom = await paint(result);
        return {
          hash: desc.planHash,
          kind: result.kind,
          ui: visible(result.rows),
          paintBytes: result.changes?.length ?? 0,
          dom,
          wasmEdits: dom.wasmEdits,
        };
      }
      const rows = decodeRows(result, sub, desc);
      return {
        hash: desc.planHash,
        kind: result.kind,
        values: rows.edits.flatMap((e) =>
          e.kind === "update" ? [...e.fields.values()].map((v) => v?.value) : []
        ),
      };
    }
    return {
      hash: desc.planHash,
      kind: result.kind,
      reason: "code" in result
        ? result.code
        : "reason" in result
        ? result.reason
        : undefined,
    };
  },
  invoke(instance: string, name: string, arg: Argument) {
    return invoke(
      typeof arg === "object" && "row" in arg ? engine : driver,
      instance,
      name,
      arg,
    );
  },
  async watch(instance: string, name: string) {
    const desc = await driver.describe(instance);
    const view = desc.exports.find((e) => e.name === name);
    if (!view || view.kind === "verb") throw new Error("Missing view");
    const id = ++sub;
    const baseline = await driver.subscribe(id, undefined, {
      instance,
      view: view.id,
    });
    if (baseline.kind !== "first") throw new Error("Missing baseline");
    observed = new Promise((resolve) => {
      const timer = setTimeout(() => {
        stop();
        resolve(undefined);
      }, 12000);
      const stop = driver.onFrame((frame) => {
        if (!frame.deltas.some((d) => d.subId === id)) return;
        clearTimeout(timer);
        stop();
        const rows = decodeRows(frame, id, desc);
        resolve(
          rows.edits.flatMap((e) =>
            e.kind === "update"
              ? [...e.fields.values()].flatMap((v) => v?.value ? [v.value] : [])
              : []
          ),
        );
      });
    });
  },
  changed() {
    return observed;
  },
  async rename(instance: string, title: string) {
    const desc = await driver.describe(instance);
    const rename = desc.exports.find((e) => e.name === "rename");
    if (rename?.kind !== "verb" || rename.event.kind !== "record") {
      throw new Error("Expected Document.rename");
    }
    const args = spaceArguments(
      new Map([[rename.event.fields[0].id, { kind: "text", value: title }]]),
    );
    const reply = await driver.call(rename.id, args, {
      instance,
      planHash: desc.planHash,
    });
    return reply.kind;
  },
  confirm(review: Review) {
    return confirmAction(review, key).catch((error) => {
      if (error.message !== "Review canceled or changed") throw error;
      return null;
    });
  },
  async close() {
    screen?.dispose();
    await Promise.all([driver.close(), engine.close()]);
    return renewals;
  },
};
declare global {
  interface Document {
    /** Browser-side directory and review controls. */
    chatProbe: typeof probe;
  }
}
document.chatProbe = probe;
