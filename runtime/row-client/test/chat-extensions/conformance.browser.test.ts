/// <reference path="./page.ts" />

/** Drives Module 16 through authenticated browser sessions and records blocked steps. */

import { expect } from "@std/expect";

import type { Page } from "playwright-core";

import { describe, it } from "@commonfabric/test-support/test";

import { chrome, run, unitOnly } from "../../integration/browser.ts";
import { decodeServerMessage, FrameReader } from "../../src/protocol/mod.ts";
import {
  bindings,
  extensions,
  install,
  type Plan,
  provision,
} from "./catalog.ts";
import { editorControl } from "./editor.ts";
import { reviewControl } from "./review.ts";
import { deployment, type Person } from "./server.ts";

/** Loads the browser driver before the first signed deployment request. */
async function open(
  page: Page,
  person: Person,
  identity: string,
  space: string,
  bundle: string,
) {
  const errors: string[] = [];
  const received: Uint8Array<ArrayBuffer>[] = [];
  let navigations = 0;
  let connections = 0;
  page.on("pageerror", (e) => errors.push(e.message));
  page.on("framenavigated", (frame) => {
    if (frame === page.mainFrame()) navigations++;
  });
  page.on("websocket", (socket) => {
    connections++;
    socket.on("socketerror", (e) => errors.push(String(e)));
    socket.on("framereceived", ({ payload }) => {
      if (typeof payload === "string") errors.push("Unexpected text frame");
      else received.push(new Uint8Array(payload));
    });
  });
  const url = person.origin + "/probe.js";
  await page.route(
    url,
    (route) => route.fulfill({ contentType: "text/javascript", body: bundle }),
  );
  await page.goto(person.origin + "/.well-known/cf-server");
  await page.setContent(
    '<!doctype html><main></main><script type=module src="/probe.js"></script>',
  );
  const did = await page.evaluate(
    ({ seed, identity, space }) =>
      document.chatProbe.connect(seed, identity, space),
    { seed: person.seed, identity, space },
  );
  expect(did).toBe(person.key.did);
  return {
    page,
    did,
    received,
    catalog: (view: number) =>
      page.evaluate((view) => document.chatProbe.catalog(view), view),
    create: (
      plan: Plan,
      name: string,
      values: Parameters<typeof bindings>[2],
      root = false,
    ) =>
      page.evaluate(
        ({ lineage, fields, root }) =>
          document.chatProbe.create(lineage, fields, root),
        {
          lineage: plan.lock.lineage,
          fields: [...bindings(plan, name, values)],
          root,
        },
      ),
    read: (instance: string, name: string) =>
      page.evaluate(
        ({ instance, name }) => document.chatProbe.read(instance, name),
        { instance, name },
      ),
    async finish() {
      await page.evaluate(() => document.chatProbe.close());
      expect(errors).toEqual([]);
      expect(navigations).toBe(1);
      expect(connections).toBe(2);
      let plans = 0;
      let firstRowBytes = 0;
      let deltaBytes = 0;
      for (const frame of received) {
        if (frame[5] !== 4 && frame[5] !== 5) continue;
        const message = decodeServerMessage(frame);
        if (message.kind === "first") firstRowBytes += message.rows.length;
        if (message.kind === "frame") {
          for (const d of message.deltas) deltaBytes += d.delta.length;
        }
        if (
          (message.kind === "frame" || message.kind === "first") &&
          message.plans.length
        ) {
          plans += new FrameReader(message.plans, "payload").u32();
        }
      }
      return {
        viewer: person.name,
        did,
        plans,
        firstRowBytes,
        deltaBytes,
        frames: received.length,
        bytes: received.reduce((n, b) => n + b.length, 0),
      };
    },
  };
}

/** Checks literal canaries in binary and UTF-16 payloads at either byte alignment. */
function contains(frame: Uint8Array, canary: string) {
  return ["utf-8", "utf-16le", "utf-16be"].some((encoding) =>
    [0, 1].some((offset) =>
      new TextDecoder(encoding).decode(frame.subarray(offset)).includes(canary)
    )
  );
}

/** Runs independent default deployments after each requested profile is refused. */
async function profile(enabled: boolean) {
  const bundle = await run(Deno.execPath(), [
    "bundle",
    "--platform",
    "browser",
    "runtime/row-client/test/chat-extensions/page.ts",
  ]);
  await deployment(enabled, async (url, identity, people, grant, wasm) => {
    const { space, driver, plan } = await provision(
      url,
      identity,
      people[0].key,
      "chat",
      people[1].key.did,
    );
    try {
      await grant(space, people[2]);
      await grant(space, people[3]);
      await chrome(async (first) => {
        const peers: Awaited<ReturnType<typeof open>>[] = [];
        for (const person of people) {
          const page = peers.length
            ? await (await first.context().browser()!.newContext()).newPage()
            : first;
          peers.push(await open(page, person, identity, space, bundle));
        }
        const [ada, bea, cy] = peers;
        const everyone = peers.map((p) => p.did);
        expect(new Set(everyone).size).toBe(4);
        const participants = everyone.slice(0, 3);
        const before = await ada.catalog(8);
        expect(before).toEqual([[plan.lock.lineage, plan.hash]]);
        expect(plan.links).toHaveLength(2);
        expect(
          Object.keys(plan.lock.relations.active).every((k) =>
            k.startsWith("entry#")
          ),
        ).toBe(true);
        const lunch = await ada.create(plan, "Chat", {
          participants,
          installers: [ada.did],
        }, true);
        const garden = await ada.create(plan, "Chat", {
          participants: everyone,
          installers: [bea.did],
        });
        const invalid = { status: "rejected", reason: "invalid" };
        expect(lunch).toEqual(invalid);
        expect(garden).toEqual(invalid);
        expect(
          await ada.create(plan, "Chat", {
            participants,
            installers: [ada.did],
            destinations: [],
          }, true),
        ).toEqual(invalid);
        for (const peer of peers) {
          expect(
            await peer.page.evaluate(
              (space) => document.chatProbe.bootstrap(space),
              space,
            ),
          ).toEqual({ status: 404, bytes: 0 });
        }
        expect(await ada.catalog(9)).toEqual([]);
        const plans = [plan];
        const instances = new Map<string, string>();
        const reads = [];
        const hidden = "Gift for Cy " + crypto.randomUUID();
        const taskNote = crypto.randomUUID();
        const bodies: Record<string, [string, Parameters<typeof bindings>[2]]> =
          {
            text: ["Text", {
              participants,
              summary: "Lunch on Friday",
              activity: 42,
            }],
            task: ["Task", {
              participants,
              title: "Book a table",
              note: taskNote,
              assignee: ada.did,
              activity: 42,
            }],
            note: ["Note", { readers: participants }],
            document: ["Document", {
              editors: participants,
              title: "Lunch",
              activity: 42,
            }],
            secret: ["Secret", {
              sender: ada.did,
              recipient: bea.did,
              content: hidden,
              activity: 42,
            }],
            image: ["Image", {
              participants,
              caption: "Lunch on Friday",
              source: "/lunch.png",
              activity: 42,
            }],
            sticker: ["Sticker", {
              participants,
              summary: "Lunch",
              glyph: "★",
              activity: 42,
            }],
          };
        let control;
        for (const name of extensions) {
          if (name === "note") people[1].slow();
          const entry = await install(driver, name);
          plans.push(entry);
          expect(plan.links).not.toContain(entry.hash);
          if (name === "poll") {
            for (const voters of [participants.slice(0, 2), [ada.did]]) {
              const readers = voters.length === 1 ? voters : participants;
              expect(
                await ada.create(entry, "Poll", {
                  readers,
                  voters,
                  activity: 1,
                }),
              ).toEqual(invalid);
            }
          }
          if (name === "planner" || name === "installer") {
            expect(entry.links).toHaveLength(1);
            expect(entry.files).toContain(
              name === "planner" ? "poll.tsx" : "offer-help.tsx",
            );
          }
          if (name === "co-sign") {
            expect(await ada.catalog(9)).toHaveLength(instances.size);
            await reviewControl(bea.page, bea.did, plan.hash);
            await reviewControl(cy.page, cy.did, plan.hash);
            expect(await ada.catalog(9)).toHaveLength(instances.size);
          }
          if (name === "quote") {
            control = await editorControl(url, identity, people, [
              ada.page,
              bea.page,
            ], wasm);
            expect(
              await cy.page.evaluate(
                (id) => document.chatProbe.bootstrap(id),
                control.space,
              ),
            ).toEqual({ status: 404, bytes: 0 });
          }
          if (!(name in bodies)) continue;
          const [declaration, values] = bodies[name];
          const variants = [values];
          if (name === "task") {
            variants.push({ ...values, title: "Bring napkins" });
          }
          if (name === "note") {
            variants.push({ readers: participants.slice(0, 2) });
            expect(
              await ada.create(entry, "Note", {
                ...values,
                text: "Picnic on Sunday",
              }),
            ).toEqual(invalid);
          }
          for (const inputs of variants) {
            const created = await (name === "text" ? bea : ada).create(
              entry,
              declaration,
              inputs,
            );
            if (!created.instance) {
              throw new Error(name + " creation " + created.status);
            }
            const id = created.instance;
            expect(instances.has(id)).toBe(false);
            instances.set(id, entry.lock.lineage);
            if (name === "document") {
              const title = {
                hash: entry.hash,
                kind: "first",
                values: [{ kind: "text", value: "Lunch" }],
              };
              expect(await bea.read(id, "title")).toEqual(title);
              expect(
                await ada.page.evaluate(
                  (id) => document.chatProbe.rename(id, "Lunch plans"),
                  id,
                ),
              ).toBe("committed");
              const after = await bea.read(id, "title");
              // W3 finding. The fresh subscription still returns the literal input.
              expect(after).toEqual(title);
              reads.push({ name, id, rename: "Lunch plans", after });
              continue;
            }
            const view = name === "text" || name === "secret"
              ? "summary"
              : "[UI]";
            for (const peer of [ada, bea, cy]) {
              const result = await peer.read(id, view);
              expect(result).toEqual({
                hash: entry.hash,
                kind: "refusal",
                reason: "not-found",
              });
              reads.push({ name, id, viewer: peer.did, view, result });
            }
            const verbs = name === "task"
              ? ["finish"]
              : name === "note"
              ? ["stamp", "comment"]
              : [];
            for (const verb of verbs) {
              const actor = verb === "comment" ? bea : cy;
              const result = await actor.read(id, verb);
              expect(result).toEqual({
                hash: entry.hash,
                kind: "rejected",
                reason: { class: "not-found" },
              });
              reads.push({ name, id, viewer: actor.did, verb, result });
            }
          }
        }
        expect(control).toBeDefined();
        const after = new Map(await ada.catalog(8));
        expect(after.size).toBe(20);
        expect(new Set(plans.map((p) => p.hash)).size).toBe(20);
        for (const p of plans) expect(after.get(p.lock.lineage)).toBe(p.hash);
        expect(new Map(await ada.catalog(9))).toEqual(instances);
        expect(instances.size).toBe(9);
        expect(new Set(people[1].samples).size).toBe(4);
        const transfers = await Promise.all(peers.map((peer) => peer.finish()));
        for (const word of [hidden, taskNote, "I have two"]) {
          expect(cy.received.some((frame) => contains(frame, word))).toBe(
            false,
          );
        }
        expect(transfers.every((t) => t.plans === 0)).toBe(true);
        const { compiler, serverBuild } =
          await (await fetch(url + "/.well-known/cf-server")).json();
        console.log(JSON.stringify({
          suite: "M8.10",
          test: "T-VERIFY-5",
          conformant: false,
          revision: (await run("git", ["rev-parse", "HEAD"])).trim(),
          compiler,
          serverBuild,
          requested: {
            release_by_gesture: enabled,
            skip_for_integrity: enabled,
          },
          settings: "unknown fields, probes use server defaults",
          effectiveSettings: null,
          checked: [
            "independent signed installs",
            "Chat imports and concrete names",
            "catalog identity",
            "four continuous sessions",
            "root and body receipts",
            "Cy frame canaries",
          ],
          inferredPasses: [],
          mocks: ["R4 review disclosure and issuer"],
          proposedLanguageAdditions: [],
          space,
          chat_before: before[0][1],
          chat_after: after.get(plan.lock.lineage),
          plans: plans.map(({ name, hash, links, lock }) => ({
            name,
            hash,
            links,
            lineage: lock.lineage,
          })),
          instances: [...instances],
          lunch,
          garden,
          reads,
          transfers,
          catalogRows: { before: before.length, after: after.size },
          delayMs: [...new Set(people[1].samples)],
          isolated: {
            review: "fixture disclosure, signed by Bea and Cy",
            sharedNote: control,
          },
          blocked: {
            K: "K1-K4 no Chat or Poll collection binding",
            R: "R1-R5 no published reaction or destination",
            S: "S1-S5 no mounted Note",
            W: "W0-W6 no message window",
          },
          windowCounts: {
            planEvaluations: null,
            rowsRead: null,
            rowsSent: null,
            plansSent: null,
            bindingLookups: null,
            viewRebuilds: null,
          },
          storedRowsAndBytesPerEdit: null,
        }));
      });
    } finally {
      await driver.close();
    }
  });
}

describe("T-VERIFY-5 browser boundaries", { ignore: unitOnly }, () => {
  for (const enabled of [false, true]) {
    it(
      "probes the signed directory with both settings requested " +
        (enabled ? "on" : "off"),
      () => profile(enabled),
    );
  }
});
