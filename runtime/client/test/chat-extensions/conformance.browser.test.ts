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
import type { Argument } from "./actions.ts";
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
  wasm: string,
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
  await page.route(
    person.origin + "/probe.wasm",
    (route) => route.fulfill({ contentType: "application/wasm", path: wasm }),
  );
  // Start on the deployment's discovery page and await module evaluation
  // before using the authenticated probe on each new document.
  const load = async () => {
    await page.setContent("<!doctype html><main></main>");
    await page.evaluate(async (url) => {
      await import(url);
    }, url);
  };
  await page.goto(person.origin + "/.well-known/cf-server");
  await load();
  let reloads = 0;
  let renewals = 0;
  const close = async () => {
    renewals += await page.evaluate(() => document.chatProbe.close());
  };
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
      references: Record<string, string> = {},
      choices?: string[],
      destination?: string,
    ) =>
      page.evaluate(
        ({ lineage, fields, root, choices, destination }) =>
          document.chatProbe.create(
            lineage,
            fields,
            root,
            choices,
            destination,
          ),
        {
          lineage: plan.lock.lineage,
          fields: [
            ...bindings(plan, name, values),
            ...Object.entries(references).map(([k, value]) =>
              [plan.lock.exports.active["input:entry#" + name + "." + k], {
                kind: "ref",
                value,
              }] as [number, { kind: "ref"; value: string }]
            ),
          ],
          destination: destination
            ? {
              slot: plan.lock.exports.active["input:entry#Chat.destinations"],
              name: plan.lock
                .fields[plan.lock.relations.active["entry#Chat.destinations"]]
                .active.name,
              chat: plan.lock
                .fields[plan.lock.relations.active["entry#Chat.destinations"]]
                .active.chat,
              id: destination,
            }
            : undefined,
          choices: choices
            ? {
              names: choices,
              slot: plan.lock.exports
                .active[
                  "input:entry#" + name +
                  (name === "Checklist" ? ".items" : ".choices")
                ],
              field: plan.lock
                .fields[
                  plan.lock.relations
                    .active[
                      "entry#" + name +
                      (name === "Checklist" ? ".items" : ".choices")
                    ]
                ].active[name === "Checklist" ? "title" : "name"],
            }
            : undefined,
          root,
        },
      ),
    async click(name: string, index = 0) {
      await page.getByRole("button", { name, exact: true }).nth(index).click({
        timeout: 4000,
      });
      return page.evaluate(() => document.chatProbe.clicked());
    },
    read: (instance: string, name: string) =>
      page.evaluate(
        ({ instance, name }) => document.chatProbe.read(instance, name),
        { instance, name },
      ),
    invoke: (instance: string, name: string, arg: Argument) =>
      page.evaluate(
        ({ instance, name, arg }) =>
          document.chatProbe.invoke(instance, name, arg),
        { instance, name, arg },
      ),
    async reload() {
      await close();
      await page.reload();
      await load();
      reloads++;
      expect(
        await page.evaluate(
          ({ seed, identity, space }) =>
            document.chatProbe.connect(seed, identity, space),
          {
            seed: person.seed,
            identity,
            space,
          },
        ),
      ).toBe(did);
    },
    async finish() {
      await close();
      expect(errors).toEqual([]);
      expect(navigations).toBe(1 + reloads);
      expect(connections).toBe(2 + 2 * reloads + renewals);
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

/** Runs each policy profile in a separate deployment. */
async function profile(enabled: boolean) {
  const bundle = await run(Deno.execPath(), [
    "bundle",
    "--platform",
    "browser",
    "runtime/client/test/chat-extensions/page.ts",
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
          peers.push(await open(page, person, identity, space, bundle, wasm));
        }
        const [ada, bea, cy, dan] = peers;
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
        const garden = await ada.create(plan, "Chat", {
          participants: everyone,
          installers: [bea.did],
        });
        if (!garden.instance) throw new Error("Missing Garden");
        const lunch = await ada.create(
          plan,
          "Chat",
          {
            participants,
            installers: [ada.did],
          },
          true,
          {},
          undefined,
          garden.instance,
        );
        const invalid = { status: "rejected", reason: "invalid" };
        if (!lunch.instance || !garden.instance) {
          throw new Error("Chat instances missing");
        }
        const plans = [plan];
        const instances = new Map([[lunch.instance, plan.lock.lineage], [
          garden.instance,
          plan.lock.lineage,
        ]]);
        const ids: Record<string, string> = { chat: lunch.instance };
        const choices = ["Soup", "Salad"];
        const reads: Record<string, unknown>[] = [];
        for (const peer of peers) {
          const rooms = peer === dan ? ["garden"] : ["chat", "garden"];
          for (const name of rooms) {
            const ui = await peer.read(
              name === "garden" ? garden.instance : ids.chat,
              "[UI]",
            );
            expect(ui.dom?.text).toContain("Weekly count 0");
            expect(ui.wasmEdits).toBeGreaterThan(0);
            reads.push({ name, viewer: peer.did, ui });
          }
        }
        const helper = await install(driver, "helpers");
        plans.push(helper);
        const group = await ada.create(helper, "Helpers", {
          name: "Helpers",
          members: [bea.did, cy.did],
        });
        if (!group.instance) throw new Error("Missing Helpers");
        instances.set(group.instance, helper.lock.lineage);
        expect((await bea.read(group.instance, "name")).values).toEqual([{
          kind: "text",
          value: "Helpers",
        }]);
        const hidden = "Gift for Cy " + crypto.randomUUID();
        const taskNote = crypto.randomUUID();
        const bodies: Record<string, [string, Parameters<typeof bindings>[2]]> =
          {
            checklist: ["Checklist", { participants, activity: 42 }],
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
          const entry = await install(driver, name);
          plans.push(entry);
          expect(plan.links).not.toContain(entry.hash);
          if (
            name === "poll" || name === "planner" || name === "restricted-poll"
          ) {
            const declaration = name === "poll"
              ? "Poll"
              : name === "planner"
              ? "Planner"
              : "RestrictedPoll";
            const created = await ada.create(
              entry,
              declaration,
              {
                readers: participants,
                voters: participants.slice(0, 2),
                ...(name === "planner" ? {} : { activity: 1 }),
              },
              false,
              name === "planner" ? { chat: ids.chat } : {},
              choices,
            );
            if (!created.instance) {
              throw new Error(name + JSON.stringify(created));
            }
            const id = ids[name] = created.instance;
            instances.set(id, entry.lock.lineage);
            const ui = await ada.read(id, "[UI]");
            reads.push({ name, ui });
            if (name === "planner") {
              const create = await ada.invoke(id, "create", false);
              expect(create.kind).toBe("committed");
              const occurrence = create.minted![0].id;
              const parent = await ada.read(id, "[UI]");
              const linked = parent.ui?.refs.find((r) => r !== occurrence);
              if (!linked) throw new Error("Missing Poll handle");
              expect(parent.ui?.rows).toContain(occurrence);
              instances.set(linked, entry.lock.lineage);
              const child = await ada.read(linked, "[UI]");
              expect(child.ui?.text).toContain("Soup");
              expect(child.dom?.buttons).toEqual([
                "Vote for Soup",
                "Vote for Salad",
              ]);
              const choice = child.ui!.refs[0];
              expect(parent.dom?.buttons).toContain("Vote for Soup");
              await ada.read(id, "[UI]");
              const vote = await ada.click("Vote for Soup");
              expect(vote.kind).toBe("committed");
              expect(vote.instance).toBe(linked);
              const posted = await ada.invoke(id, "post", {
                row: occurrence,
                relation: entry.lock.relations.active["entry#Planner.polls"],
              });
              expect(posted.kind).toBe("committed");
              const again = await ada.invoke(id, "post", {
                row: occurrence,
                relation: entry.lock.relations.active["entry#Planner.polls"],
              });
              expect(again.kind).toBe("committed");
              const result = await bea.read(ids.chat, "[UI]");
              if (enabled) {
                expect(result.ui?.text).toContain("Soup leads, 1 to 0");
              } else expect(result.kind).toBe("refusal");
              const ballot = await bea.read(linked, "[UI]");
              const second = ballot.ui?.refs.find((r) => r !== choice);
              if (!second) throw new Error("Missing Salad");
              if (enabled) {
                expect(
                  result.dom?.buttons.filter((b) => b === "Vote for Salad"),
                ).toHaveLength(2);
                await bea.read(ids.chat, "[UI]");
              }
              const answer = enabled
                ? await bea.click("Vote for Salad")
                : await bea.invoke(linked, "vote", {
                  row: second,
                  relation:
                    entry.lock.relations.active["entry#Planner.choices"],
                });
              expect(answer.kind).toBe("committed");
              const tally = await ada.read(id, "[UI]");
              expect(tally.dom?.text).toContain("Soup 1");
              expect(tally.dom?.text).toContain("Salad 1");
              const updated = await ada.read(ids.chat, "[UI]");
              if (enabled) {
                if ("instance" in answer) expect(answer.instance).toBe(linked);
                // Check each body independently of the repeated list summaries.
                expect(updated.dom?.text.match(/Soup 1 Vote for Soup/g))
                  .toHaveLength(2);
                expect(updated.dom?.text.match(/Salad 1 Vote for Salad/g))
                  .toHaveLength(2);
                expect(updated.ui?.text.filter((t) => t === "Tied at 1").length)
                  .toBeGreaterThanOrEqual(2);
              }
              const privatePoll = await ada.invoke(id, "create", true);
              expect(privatePoll.kind).toBe("committed");
              const privateRow = privatePoll.minted![0].id;
              const refreshed = await ada.read(id, "[UI]");
              const personal = refreshed.ui?.refs.find((r) =>
                ![occurrence, linked, privateRow].includes(r)
              );
              if (!personal) throw new Error("Missing private Poll");
              instances.set(personal, entry.lock.lineage);
              const denied = await cy.read(personal, "summary");
              expect(denied.kind).toBe("refusal");
              ids.private = privateRow;
              ids.planner = id;
              reads.push({
                name,
                vote: vote.kind,
                voteVia: "Planner",
                answerVia: enabled ? "Chat" : "Poll verb",
                create: create.kind,
                linked,
                occurrence,
                parent,
                child,
                posted: posted.kind,
                again: again.kind,
                chat: result,
                answer: answer.kind,
                voteTarget: vote.instance,
                answerTarget: "instance" in answer ? answer.instance : linked,
                tally,
                updated,
                personal,
                denied,
              });
            } else if (name === "poll") {
              expect(ui.ui?.text).toContain("Soup");
              expect(ui.ui?.text).toContain("Salad");
              const relation =
                entry.lock.relations.active["entry#Poll.choices"];
              const row = ui.ui!.refs[0];
              expect((await ada.invoke(id, "vote", { row, relation })).kind)
                .toBe("committed");
              const tally = await bea.read(id, "summary");
              expect(tally.values).toEqual([{
                kind: "text",
                value: "Soup leads, 1 to 0",
              }]);
              const voter = await bea.read(id, "[UI]");
              const refs = [...new Set(voter.ui!.refs)];
              expect(refs).toContain(row);
              expect(
                (await bea.invoke(id, "vote", {
                  row: refs.find((r) => r !== row)!,
                  relation,
                })).kind,
              ).toBe("committed");
              expect((await ada.read(id, "summary")).values).toEqual([{
                kind: "text",
                value: "Tied at 1",
              }]);
              const viewer = await cy.read(id, "[UI]");
              expect(viewer.dom?.buttons).toEqual([]);
              const refused = await cy.invoke(id, "vote", { row, relation });
              expect(refused.kind).not.toBe("committed");
              const shared = {
                readers: participants,
                voters: participants.slice(0, 2),
                activity: 42,
              };
              expect(
                await ada.create(entry, "Poll", shared, false, {
                  choices: ids.chat,
                }),
              ).toEqual(invalid);
              expect(
                await ada.create(
                  entry,
                  "Poll",
                  { ...shared, readers: everyone },
                  false,
                  { choices: id },
                ),
              ).toEqual(invalid);
              const second = await ada.create(entry, "Poll", shared, false, {
                choices: id,
              });
              if (!second.instance) {
                throw new Error("Collection reuse " + JSON.stringify(second));
              }
              instances.set(second.instance, entry.lock.lineage);
              const borrowed = await bea.read(second.instance, "[UI]");
              expect(borrowed.ui?.refs).toEqual(voter.ui?.refs);
              expect(borrowed.dom?.text).toContain("Soup 0");
              expect(borrowed.dom?.text).toContain("Salad 0");
              reads.push({ name, tally, viewer, refused, borrowed });
            }
          }
          if (name === "installer") {
            expect(
              await ada.create(entry, "Installer", {}, false, {
                chat: ids.chat,
                team: ids.poll,
              }),
            ).toEqual(invalid);
            const installer = await ada.create(entry, "Installer", {}, false, {
              chat: ids.chat,
              team: group.instance,
            });
            if (!installer.instance) throw new Error("Missing installer");
            instances.set(installer.instance, entry.lock.lineage);
            const refused = await bea.read(installer.instance, "install");
            expect(refused.kind).not.toBe("committed");
            const first = await ada.read(installer.instance, "install");
            expect(first.kind).toBe("committed");
            const repeated = await ada.read(installer.instance, "install");
            expect(repeated.kind).toBe("committed");
            reads.push({ name, first, repeated, refused });
          }
          if (name === "link") {
            const created = await ada.create(entry, "Link", {}, false, {
              document: ids.document,
            });
            if (!created.instance) throw new Error("Missing Link");
            instances.set(created.instance, entry.lock.lineage);
            ids.link = created.instance;
            const result = await bea.read(created.instance, "summary");
            expect(result.values).toEqual([{
              kind: "text",
              value: "Lunch plans",
            }]);
            await bea.page.evaluate(
              (id) => document.chatProbe.watch(id, "summary"),
              ids.link,
            );
            expect(
              await ada.page.evaluate(
                (id) => document.chatProbe.rename(id, "Friday lunch plans"),
                ids.document,
              ),
            ).toBe("committed");
            const delta = await bea.page.evaluate(() =>
              document.chatProbe.changed()
            );
            expect(delta).toEqual([{
              kind: "text",
              value: "Friday lunch plans",
            }]);
            reads.push({ name, result, delta });
          }
          if (name === "planner" || name === "installer") {
            expect(entry.links).toHaveLength(1);
            expect(entry.files).toContain(
              name === "planner" ? "poll.tsx" : "offer-help.tsx",
            );
          }
          if (name === "co-sign") {
            const source = await install(driver, "publisher");
            plans.push(source);
            const publisher = await ada.create(source, "Publisher", {}, false, {
              chat: ids.chat,
            });
            if (!publisher.instance) {
              throw new Error("Missing reaction publisher");
            }
            instances.set(publisher.instance, source.lock.lineage);
            for (const verb of ["petition", "cite"]) {
              const result = await ada.read(publisher.instance, verb);
              reads.push({ name: "publisher", verb, result });
              expect(result.kind).toBe("committed");
            }
            expect(await ada.catalog(9)).toHaveLength(instances.size);
            await reviewControl(bea.page, bea.did, plan.hash);
            await reviewControl(cy.page, cy.did, plan.hash);
            expect(await ada.catalog(9)).toHaveLength(instances.size);
          }
          if (name === "quote") {
            people[1].slow();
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
          if (
            [
              "co-sign",
              "offer-help",
              "quote",
              "announcement",
              "task-list",
              "whisper",
            ].includes(name)
          ) {
            const decl = name.split("-").map((w) =>
              w[0].toUpperCase() + w.slice(1)
            ).join("");
            const fields: Parameters<typeof bindings>[2] =
              name === "announcement"
                ? { participants, summary: "Lunch", activity: 42 }
                : name === "whisper"
                ? { recipient: bea.did }
                : name === "task-list"
                ? { tasks: [] }
                : {};
            const refs: Record<string, string> = name === "whisper"
              ? { chat: ids.chat }
              : name === "offer-help"
              ? { team: group.instance }
              : {};
            const created = await ada.create(
              entry,
              name === "whisper" ? "WhisperSender" : decl,
              fields,
              false,
              refs,
            );
            if (["whisper", "task-list", "announcement"].includes(name)) {
              expect(created.status, name).toBe("committed");
            }
            if (created.instance) {
              instances.set(created.instance, entry.lock.lineage);

              if (name === "whisper") {
                const result = await ada.invoke(
                  created.instance,
                  "sendWhisper",
                  hidden,
                );
                reads.push({ name, created, result });
                continue;
              }
              const view = name === "announcement" ? "summary" : "[UI]";
              const result = await ada.read(created.instance, view);
              if (name === "task-list") {
                expect(result.dom?.buttons).toEqual([
                  "Earliest first",
                  "Latest first",
                  "By note",
                ]);
              }
              reads.push({ name, created, view, result });
            } else reads.push({ name, created });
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
              false,
              {},
              name === "checklist" ? ["Plates", "Cups"] : undefined,
            );
            if (!created.instance) {
              throw new Error(name + " creation " + created.status);
            }
            const id = created.instance;
            expect(instances.has(id)).toBe(false);
            if (name === "task" && ids.task) {
              const untouched = await bea.read(id, "done");
              expect(untouched.values).toEqual([{
                kind: "bool",
                value: false,
              }]);
              expect((await bea.read(ids.task, "done")).values).toEqual([{
                kind: "bool",
                value: true,
              }]);
              reads.push({ name, untouched });
              ids.secondTask = id;
            }
            ids[name] ??= id;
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
              const renamed = {
                ...title,
                values: [{ kind: "text", value: "Lunch plans" }],
              };
              expect(after).toEqual(renamed);
              await bea.reload();
              const reload = await bea.read(id, "title");
              expect(reload).toEqual(renamed);
              reads.push({ name, id, after, reload });
              continue;
            }
            const view = name === "text" || name === "secret"
              ? "summary"
              : "[UI]";
            for (const peer of [ada, bea, cy]) {
              const result = await peer.read(id, view);
              if (
                name === "text" || name === "sticker" ||
                name === "task" && peer === ada
              ) expect(result.kind, name).toBe("first");
              if (name === "note") {
                if (id !== ids.note && peer === cy) {
                  expect(result.kind).toBe("first");
                  expect(result.dom?.text).toBe("Unavailable");
                  expect(result.dom?.buttons).toEqual([]);
                } else {expect(result.dom?.buttons).toEqual([
                    "Comment",
                    "Stamp",
                  ]);}
              }
              if (name === "secret" && peer === cy) {
                expect(result.kind).toBe("refusal");
              }
              if (name === "sticker") expect(result.dom?.text).toBe("★");
              if (name === "task" && peer === ada) {
                expect(result.dom?.buttons).toEqual(["Mark done"]);
              }
              reads.push({ name, id, viewer: peer.did, view, result });
            }
            if (name === "checklist") {
              const check = await ada.read(id, "[UI]");
              if (!check.ui?.refs.length) {
                throw new Error("Missing checklist item");
              }
              const toggle = await ada.invoke(id, "toggle", {
                row: check.ui.refs[0],
                relation: entry.lock.relations.active["entry#Checklist.items"],
              });
              expect(toggle.kind).toBe("committed");
              const summary = await bea.read(id, "summary");
              expect(summary.values).toEqual([{
                kind: "text",
                value: "1 of 2 done",
              }]);
              reads.push({ name, toggle: toggle.kind, summary });
            }
            const verbs = name === "task" && id === ids.task
              ? ["finish"]
              : name === "note"
              ? ["stamp", "comment"]
              : [];
            for (const verb of verbs) {
              const actor = verb === "comment" ? bea : cy;
              const result = await actor.read(id, verb);
              if (verb === "finish") {
                expect(result.kind).toBe("committed");
                expect((await bea.read(id, "done")).values).toEqual([{
                  kind: "bool",
                  value: true,
                }]);
              }
              if (verb === "stamp") {
                expect(result.kind).toBe(
                  id === ids.note ? "committed" : "refused",
                );
                const activity = await bea.read(id, "activity");
                expect(activity.values).toEqual([{
                  kind: "number",
                  value: id === ids.note ? 1 : 0,
                }]);
                reads.push({ name, id, activity });
              }
              if (verb === "comment") expect(result.kind).not.toBe("committed");
              reads.push({ name, id, viewer: actor.did, verb, result });
            }
          }
        }
        const outsider = await dan.invoke(ids.chat, "post", {
          instance: ids.text,
        });
        expect(outsider.kind).not.toBe("committed");
        reads.push({ name: "chat", viewer: dan.did, outsider });
        for (
          const name of [
            "text",
            "poll",
            "task",
            "secondTask",
            "sticker",
            "image",
            "link",
            "checklist",
          ]
        ) {
          const post = await (name === "text" ? bea : ada).invoke(
            ids.chat,
            "post",
            { instance: ids[name] },
          );
          expect(post.kind, name).toBe("committed");
          const result = await ada.read(ids.chat, "[UI]");
          reads.push({ name, post: post.kind, ui: result });
          if (enabled) {
            expect(result.kind, name).toBe("first");
            expect(result.wasmEdits, name).toBeGreaterThan(0);
            expect(result.paintBytes, name).toBeGreaterThan(0);
            if (name === "text") {
              expect(result.dom?.text).toContain("Lunch on Friday");
              for (const button of ["Offer help", "Co-sign", "Quote"]) {
                expect(result.dom!.buttons.filter((b) => b === button))
                  .toHaveLength(3);
              }
            }
            if (name === "secondTask") {
              expect(result.dom?.text).toContain("Book a table");
              expect(result.dom?.text).toContain("Bring napkins");
              expect(result.dom?.text).toContain("Done");
              expect(result.dom?.buttons).toContain("Mark done");
              const finish = await ada.click("Mark done");
              expect(finish.kind).toBe("committed");
              expect(finish.instance).toBe(ids.secondTask);
              const done = await bea.read(ids.secondTask, "done");
              expect(done.values).toEqual([{ kind: "bool", value: true }]);
              reads.push({ name, finish, via: "Chat", done });
            }
            if (name === "sticker") expect(result.dom?.text).toContain("★");
            if (name === "checklist") {
              expect(result.dom?.buttons).toContain("○ Cups");
            }
          }
          if (enabled && name === "poll") {
            expect(result.ui?.text).toContain("Tied at 1");
          }
        }
        expect(control).toBeDefined();
        const after = new Map(await ada.catalog(8));
        expect(after.size).toBe(22);
        expect(new Set(plans.map((p) => p.hash)).size).toBe(22);
        for (const p of plans) expect(after.get(p.lock.lineage)).toBe(p.hash);
        expect(new Map(await ada.catalog(9))).toEqual(instances);

        if (enabled) {
          const seen = new Set(instances.keys());
          for (
            const button of ["Co-sign", "Offer help", "Offer help", "Quote"]
          ) {
            const before = await ada.read(ids.chat, "[UI]");
            expect(before.dom?.buttons).toContain(button);
            const drafts = before.dom!.buttons.filter((b) =>
              b === "Cancel"
            ).length;
            const opened = await ada.click(button);
            expect(opened.kind, button).toBe("committed");
            expect(opened.instance).toBe(ids.chat);
            const draft = await ada.read(ids.chat, "[UI]");
            expect(draft.dom?.buttons.filter((b) => b === "Cancel"))
              .toHaveLength(drafts + 1);
            const other = await bea.read(ids.chat, "[UI]");
            expect(other.kind).toBe("first");
            expect(other.dom?.buttons).not.toContain("Cancel");
            expect(other.dom?.buttons).not.toContain("Sign");
            const created = (await ada.catalog(9)).filter(([id]) =>
              !seen.has(id)
            );
            expect(created).toHaveLength(1);
            seen.add(created[0][0]);
            reads.push({
              name: "picker",
              button,
              opened,
              draft,
              created: created[0],
              other: other.kind,
              otherControls: other.dom?.buttons,
            });
            if (button === "Co-sign") {
              expect(draft.dom?.buttons).toContain("Sign");
              const result = await ada.click("Sign");
              expect(result.instance).toBe(created[0][0]);
              reads.push({ name: "publish", result });
              await ada.read(ids.chat, "[UI]");
            }
            // A refused cancellation keeps its occurrence. Target the new
            // draft independently of any previous refusal.
            const cancel = await ada.click("Cancel", drafts);
            expect(cancel.instance).toBe(ids.chat);
            const after = await ada.read(ids.chat, "[UI]");
            expect(after.kind).toBe("first");
            const remaining = after.dom!.buttons.filter((b) =>
              b === "Cancel"
            ).length;
            expect(remaining).toBe(
              cancel.kind === "committed" ? drafts : drafts + 1,
            );
            reads.push({ name: "cancel", button, cancel, remaining });
          }
        }
        const notePost = await ada.invoke(ids.chat, "post", {
          instance: ids.note,
        });
        expect(notePost.kind).toBe("committed");
        reads.push({
          name: "note",
          post: notePost.kind,
          ui: await ada.read(ids.chat, "[UI]"),
        });
        const planner = plans.find((p) => p.name === "planner")!;
        // Later installations can retire the original browser session.
        // Observe the row on the session that will submit it.
        const current = await ada.read(ids.planner, "[UI]");
        expect(current.ui?.rows).toContain(ids.private);
        const personalPost = await ada.invoke(ids.planner, "post", {
          row: ids.private,
          relation: planner.lock.relations.active["entry#Planner.polls"],
        });
        expect(personalPost.kind).toBe("committed");
        reads.push({
          name: "private",
          post: personalPost.kind,
          cy: await cy.read(ids.chat, "[UI]"),
        });
        expect(new Set(people[1].samples).size).toBe(4);
        const transfers = await Promise.all(peers.map((peer) => peer.finish()));
        for (const word of [hidden, taskNote, "I have two"]) {
          expect(cy.received.some((frame) => contains(frame, word))).toBe(
            false,
          );
        }
        expect(transfers[0].plans).toBeGreaterThan(0);
        const { compiler, serverBuild } =
          await (await fetch(url + "/.well-known/cf-server")).json();
        console.log(JSON.stringify({
          suite: "M8.10",
          test: "T-VERIFY-5",
          conformant: false,
          chrome: first.context().browser()!.version(),
          revision: (await run("git", ["rev-parse", "HEAD"])).trim(),
          modified: (await run("git", [
            "status",
            "--porcelain",
            "--",
            "runtime/core",
            "runtime/client/test/chat-extensions",
          ])).trim().length > 0,
          compiler,
          serverBuild,
          requested: {
            release_by_gesture: enabled,
            skip_for_integrity: enabled,
          },
          effectiveSettings:
            await (await fetch(url + "/api/composition-policy")).json(),
          checked: [
            "independent signed installs",
            "Chat imports and concrete names",
            "catalog identity",
            "four signed Chrome contexts and Bea reload",
            "root and body receipts",
            "Cy frame canaries",
            "Planner child identity, two posts, mounted votes and private summary refusal",
            "new and borrowed collection rows, role mismatch rejection",
            "Offer help, Co-sign and Quote installation receipts",
            "Task state isolation, Checklist toggle, Note stamp activity",
            "Bea title before rename, fresh subscription, reload and Link",
            "Wasm cold paints and checked browser DOM",
            ...(enabled
              ? [
                "Repeated Poll vote through Chat, mounted Task completion and Sticker",
                "Picker creation, private controls, Sign and Cancel attempts",
              ]
              : []),
          ],
          gesture_release_exercised: false,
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
            K: enabled
              ? "Partial viewer controls and restricted bodies"
              : "Strict provider blocks populated Chat",
            R: "Publication and adoption incomplete",
            S: "Standalone Note controls, no shared editor in Chat",
            W: "Mixed window incomplete, scale and counters unavailable",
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
