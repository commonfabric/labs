/// <reference path="./page.ts" />

/** Installs the Module 16 catalog and probes mounted gestures in Chrome. */

import { chrome, run } from "../../integration/browser.ts";
import { fromFileUrl } from "@std/path";
import { parseArgs } from "@std/cli/parse-args";

import { browserSupport } from "../../src/boot/manifest.ts";
import { authenticateSocket, sessionSocket } from "../../src/host/transport.ts";
import {
  decodeClientMessage,
  encodeMessage,
  type ResultValue,
  spaceArguments,
} from "../../src/protocol/mod.ts";
import { invoke, visible } from "./actions.ts";
import { RowDriver } from "../../src/driver/mod.ts";
import { parseDid, SigningKey } from "../../src/identity/mod.ts";
import {
  bindings,
  extensions,
  install,
  type Plan,
  provision,
  spaceAddress,
} from "./catalog.ts";
import { instantiatePlan } from "./instantiate.ts";

/** Accepts the same raw seed or hex file as the native client. */
async function owner(path: string) {
  const bytes = await Deno.readFile(path);
  const seed = bytes.length === 32
    ? bytes
    : Uint8Array.fromHex(new TextDecoder().decode(bytes).trim());
  return new SigningKey(seed);
}

/** Creates a new owner-only space, keeping the signing key on the caller's machine. */
async function deploy(server: string, path: string) {
  const url = new URL(server);
  if (url.protocol === "ws:") url.protocol = "http:";
  if (url.protocol === "wss:") url.protocol = "https:";
  if (
    !["https:", "http:"].includes(url.protocol) || url.username ||
    url.password || url.search || url.hash || url.pathname !== "/"
  ) throw new Error("Expected a deployment origin");
  const response = await fetch(new URL("/.well-known/cf-server", url), {
    redirect: "error",
  });
  if (!response.ok) throw new Error("Deployment discovery failed");
  const { identity } = await response.json();
  const pin = Deno.env.get("CF_ROW_DEPLOYMENT");
  if (!parseDid(identity) || (pin && pin !== identity)) {
    throw new Error("Unexpected deployment identity");
  }
  const assets = Deno.env.get("ROW_ASSETS");
  const wasm = assets ? assets + "/commonfabric_core_wasm.wasm" : fromFileUrl(
    new URL(
      "../../../core/target/row-assets/commonfabric_core_wasm.wasm",
      import.meta.url,
    ),
  );
  const bundle = await run(Deno.execPath(), [
    "bundle",
    "--platform",
    "browser",
    "runtime/row-client/test/chat-extensions/page.ts",
  ]);
  const key = await owner(path);
  const { space, driver, plan } = await provision(url.origin, identity, key);
  try {
    const address = spaceAddress(url, space);
    console.log(JSON.stringify({ address, identity, owner: key.did }));
    const plans = [plan];
    for (const entry of [...extensions, "helpers", "publisher"]) {
      plans.push(await install(driver, entry));
    }
    const catalog = plans.map(({ name, hash, lock }) => ({
      name,
      hash,
      lineage: lock.lineage,
    }));
    const room = await instantiatePlan(
      driver,
      plan.lock.lineage,
      bindings(plan, "Chat", {
        participants: [key.did],
        installers: [key.did],
      }),
      true,
    );
    if (!room.instance) {
      throw new Error("Chat creation " + JSON.stringify(room));
    }
    const socket = await sessionSocket(url.origin, identity);
    await authenticateSocket(socket, { key, identity, core: browserSupport });
    const engine = RowDriver.directory(socket, space, key);
    try {
      await chrome(async (page) => {
        // A local, intercepted page receives only checked frames. The owner
        // signing key and authenticated socket stay in this process.
        const origin = "http://127.0.0.1:8389";
        await page.route(origin + "/**", (route) => {
          switch (new URL(route.request().url()).pathname) {
            case "/probe.js":
              return route.fulfill({
                contentType: "text/javascript",
                body: bundle,
              });
            case "/probe.wasm":
              return route.fulfill({
                contentType: "application/wasm",
                path: wasm,
              });
            case "/":
              return route.fulfill({
                contentType: "text/html",
                body:
                  '<!doctype html><main></main><script type=module src="/probe.js"></script>',
              });
            default:
              return route.abort();
          }
        });
        await page.goto(origin);
        let sub = 0;
        const view = async (instance: string) => {
          const desc = await engine.describe(instance);
          const ui = desc.exports.find((e) => e.name === "[UI]");
          if (!ui) throw new Error("Missing UI");
          const result = await engine.subscribe(++sub, undefined, {
            instance,
            view: ui.id,
            includeChanges: true,
          });
          if (result.kind !== "first") {
            throw new Error("UI subscription " + result.kind);
          }
          const dom = await page.evaluate(
            (hex) => document.chatProbe.preview(hex),
            encodeMessage(result).toHex(),
          );
          return {
            dom,
            wasmEdits: dom.wasmEdits,
            paintBytes: result.changes?.length ?? 0,
            ...visible(result.rows),
          };
        };
        const create = async (
          name: string,
          values: Parameters<typeof bindings>[2],
          refs: Record<string, string>,
          choices?: string[],
        ) => {
          const entry = plans.find((p) => p.name === name.toLowerCase())!;
          const fields = bindings(entry, name, values);
          const slot = (k: string) =>
            entry.lock.exports.active["input:entry#" + name + "." + k];
          for (const [k, value] of Object.entries(refs)) {
            fields.set(slot(k), { kind: "ref", value });
          }
          if (choices) {
            const field =
              entry.lock.fields[relation(entry, "choices")].active.name;
            fields.set(slot("choices"), {
              kind: "array",
              items: choices.map((value) => ({
                kind: "record",
                fields: new Map<number, ResultValue>([[field, {
                  kind: "text",
                  value,
                }]]),
              })),
            });
          }
          const result = await instantiatePlan(
            driver,
            entry.lock.lineage,
            fields,
            false,
          );
          if (!result.instance) {
            throw new Error(name + " " + JSON.stringify(result));
          }
          return result.instance;
        };
        const relation = (entry: Plan, name: string) => {
          return entry.lock.relations.active["entry#Planner." + name];
        };
        const empty = await view(room.instance);
        const helpers = await create("Helpers", {
          name: "Helpers",
          members: [key.did],
        }, {});
        const installer = await create("Installer", {}, {
          chat: room.instance,
          team: helpers,
        });
        const target = await driver.describe(installer);
        const installed = await driver.call(
          target.exports.find((e) => e.name === "install")!.id,
          spaceArguments(new Map()),
          { instance: installer, planHash: target.planHash },
        );
        if (installed.kind !== "committed") {
          throw new Error("Offer help " + installed.kind);
        }
        const publisher = await create("Publisher", {}, {
          chat: room.instance,
        });
        const source = await driver.describe(publisher);
        const reactions = ["Offer help"];
        for (
          const [verb, name] of [["petition", "Co-sign"], ["cite", "Quote"]]
        ) {
          const result = await driver.call(
            source.exports.find((e) => e.name === verb)!.id,
            spaceArguments(new Map()),
            { instance: publisher, planHash: source.planHash },
          );
          if (result.kind !== "committed") {
            throw new Error(name + " " + result.kind);
          }
          reactions.push(name);
        }
        const planner = await create(
          "Planner",
          { readers: [key.did], voters: [key.did] },
          { chat: room.instance },
          ["Soup", "Salad"],
        );
        const start = await view(planner);
        const spawn = await invoke(driver, planner, "create", false);
        const occurrence = spawn.minted?.[0]?.id;
        if (!occurrence) {
          throw new Error("Planner.create " + JSON.stringify(spawn));
        }
        const list = await view(planner);
        const poll = list.refs.find((r) => r !== occurrence);
        if (!poll) throw new Error("No live Poll");
        const click = async (name: string, target: string) => {
          await page.getByRole("button", { name, exact: true }).click({
            timeout: 4000,
          });
          const event = decodeClientMessage(
            Uint8Array.fromHex(
              await page.evaluate(() => document.chatProbe.gesture()),
            ),
          );
          if (event.kind !== "event" || event.instance !== target) {
            throw new Error("Unexpected destination for " + name);
          }
          return await engine.invoke(event);
        };
        const vote = await click("Vote for Soup", poll);
        const ballot = await view(poll);
        const entry = plans.find((p) => p.name === "planner")!;
        const post = await invoke(engine, planner, "post", {
          row: occurrence,
          relation: relation(entry, "polls"),
        });
        const chat = await view(room.instance);
        const picker = [];
        for (const name of reactions) {
          const opened = await click(name, room.instance);
          const draft = await view(room.instance);
          const cancelled = await click("Cancel", room.instance);
          const closed = await view(room.instance);
          picker.push({
            name,
            opened: opened.kind,
            buttons: draft.dom.buttons,
            cancelled: cancelled.kind,
            closed: !closed.dom.buttons.includes("Cancel"),
          });
        }
        const playable = vote.kind === "committed" &&
          post.kind === "committed" &&
          picker.every((r) =>
            r.opened === "committed" && r.cancelled === "committed" &&
            r.closed && r.buttons.includes("Cancel")
          ) &&
          chat.dom.text.includes("Soup leads, 1 to 0") &&
          reactions.every((name) => chat.dom.buttons.includes(name)) &&
          [list, ballot, chat].every((v) =>
            v.dom.buttons.includes("Vote for Salad")
          ) &&
          [empty, start, list, ballot, chat].every((v) =>
            v.paintBytes > 0 && (v.wasmEdits ?? 0) > 0
          );
        console.log(JSON.stringify({
          chrome: page.context().browser()!.version(),
          plannerDom: list.dom,
          pollDom: ballot.dom,
          address,
          catalog,
          room,
          helpers,
          installer,
          installed: installed.kind,
          publisher,
          reactions,
          picker,
          planner,
          poll,
          vote: vote.kind,
          post: post.kind,
          wasm: Object.fromEntries(
            Object.entries({ empty, start, planner: list, poll: ballot, chat })
              .map(([name, v]) => [name, v.wasmEdits]),
          ),
          paintBytes: {
            empty: empty.paintBytes,
            start: start.paintBytes,
            planner: list.paintBytes,
            poll: ballot.paintBytes,
            chat: chat.paintBytes,
          },
          chat,
          playable,
        }));
        if (!playable) Deno.exitCode = 1;
      });
    } finally {
      await engine.close();
    }
  } finally {
    await driver.close();
  }
}

if (import.meta.main) {
  const { server, key } = parseArgs(Deno.args, { string: ["server", "key"] });
  if (!server || !key) {
    throw new Error("Usage: deploy-demo.ts --server <url> --key <owner.key>");
  }
  await deploy(server, key);
}
