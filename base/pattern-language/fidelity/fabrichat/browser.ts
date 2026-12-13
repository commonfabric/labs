/** Exercises the compiled conversation through two authenticated row clients. */

import { expect } from "@std/expect";

import {
  chrome,
  withShell,
} from "../../../../runtime/row-client/integration/browser.ts";
import { commitGesture } from "../../../../runtime/row-client/scripts/browser-transfers.ts";
import type {
  SeedRow,
  Sessions,
} from "../../../../runtime/row-client/scripts/fabrichat-browser.ts";
import { linkTool } from "../../../../runtime/row-client/scripts/native-fixture.ts";
import { decodeServerMessage } from "../../../../runtime/row-client/src/protocol/mod.ts";

const actor = { principal: true };
const room = "studio";
const rows: SeedRow[] = [
  {
    relation: "rooms",
    id: "studio",
    fields: {
      key: room,
      owner: actor,
      place: { tag: 0, payload: { 0: "group", 1: "Design studio" } },
    },
  },
  {
    relation: "rooms",
    id: "dm",
    fields: {
      key: "dm",
      owner: actor,
      place: { tag: 1, payload: { 0: "direct", 1: "Amara" } },
    },
  },
  {
    relation: "rooms",
    id: "garden",
    fields: {
      key: "garden",
      owner: actor,
      place: { tag: 2, payload: { 0: "Greenhouse", 1: "shared" } },
    },
  },
  { relation: "members", id: "anna", fields: { room, name: "Anna", actor } },
];
const cards = [
  ["file", "Plan.pdf", "PDF · 248 KB"],
  ["invite", "Garden club", "Greenhouse"],
  ["link", "Reference", "https://example.org/"],
  ["note", "Field notes", "Meet at the north gate."],
  ["poll", "Best day?", "Saturday or Sunday"],
];
const implementations = new Map([["note", "Note"], ["poll", "Poll"], [
  "link",
  "LinkCard",
]]);
for (const [kind, title, value] of cards) {
  rows.push({
    relation: "cards",
    id: kind,
    fields: {
      room,
      title,
      kind,
      value,
      pinChanges: 0,
      item: implementations.has(kind) ? { ref: kind } : undefined,
    },
  });
}

const first = "Remember to bring the samples.";
for (let i = 0; i < 32; i++) {
  const text = i === 0
    ? first
    : i === 25
    ? "**Review sketches**"
    : i === 30
    ? "When can we meet?"
    : i === 31
    ? "Sunday at noon."
    : "Sketch " + i;
  rows.push({
    relation: "bodies",
    id: "body" + i,
    fields: { text, name: "Anna", author: actor },
  });
  rows.push({
    relation: "messages",
    id: "m" + i,
    fields: {
      room,
      body: { ref: "body" + i },
      stamp: "10:" + String(i).padStart(2, "0"),
      sent: i,
      replies: i === 30 ? 1 : 0,
      edited: false,

      status: "live",
      card: i >= 26 && i <= 30 ? { ref: cards[i - 26][0] } : undefined,
      root: i === 31 ? { ref: "m30" } : undefined,
      quote: i === 30 ? { ref: "m0" } : undefined,
    },
  });
}

async function check(
  sessions: Pick<Sessions, "connections" | "frames" | "pages">,
  pin: () => Promise<void>,
) {
  const [alice, bob] = sessions.pages;
  const button = (name: string) =>
    alice.getByRole("button", { name, exact: true });
  const other = (name: string) =>
    bob.getByRole("button", { name, exact: true });
  const gesture = (fn: () => Promise<void>) =>
    commitGesture(sessions.connections[0], fn);
  const second = (fn: () => Promise<void>) =>
    commitGesture(sessions.connections[1], fn);
  const draft = alice.locator("footer cf-textarea textarea");
  for (const page of sessions.pages) {
    expect(await page.locator("nav").getByText("Mira", { exact: true }).count())
      .toBe(1);
  }
  const last = alice.locator("article").last();
  const scenario = Deno.env.get("CHAT_CASE") ?? "read";
  for (const page of sessions.pages) {
    expect(await page.locator("nav svg path").count()).toBe(2);
    const badges = ["Link", "Note", "Poll"];
    const headers = await page.locator("nav strong").allTextContents();
    expect(headers.map((value) => value.trim()).sort()).toEqual(badges);
    for (const [index, badge] of badges.entries()) {
      const title = cards[index + 2][1];
      const pair = page.locator("nav div").filter({ hasText: title }).filter({
        hasText: badge,
      });
      expect(await pair.locator("strong").getAttribute("title")).toBe(title);
      await page.locator("section > div").getByText(badge, { exact: true })
        .first().waitFor();
    }
    await page.locator("article cf-markdown strong").filter({
      hasText: "Review sketches",
    }).waitFor();
    const link = page.locator('section a[target="_blank"]');
    expect(await link.getAttribute("href")).toBe("https://example.org/");
    expect(await link.getAttribute("rel")).toContain("noopener");
    const bubble = await page.locator("article cf-markdown").first().evaluate(
      (el) => getComputedStyle(el.parentElement!).backgroundColor,
    );
    expect(bubble).toBe(
      page === alice ? "rgb(225, 234, 255)" : "rgb(241, 244, 248)",
    );
    expect(
      await page.locator("footer").evaluate((el) =>
        getComputedStyle(el).boxShadow
      ),
    ).not.toBe("none");
    expect(
      await page.getByRole("button", { name: "Send", exact: true }).evaluate(
        (el) => getComputedStyle(el).backgroundColor,
      ),
    ).toBe("rgb(49, 92, 200)");
    expect(await page.locator("article").count()).toBe(30);
    await page.locator("blockquote").getByText(first).waitFor();
    expect(await page.getByText(first, { exact: true }).count()).toBe(1);
    for (const [, title, value] of cards) {
      await page.locator("section").getByText(title).first()
        .waitFor();
      await page.getByText(value).first().waitFor();
    }
  }
  expect(await other("Edit").count()).toBe(0);
  expect(await other("Delete").count()).toBe(0);
  expect(await other("Obliterate").count()).toBe(0);
  console.log(
    "Two initial windows, five cards, off-window quote and actor controls passed.",
  );
  if (scenario === "pin") return await pin();
  if (scenario === "read") {
    await gesture(() => button("Show earlier messages").click());
    await alice.locator("article").nth(30).waitFor();
    expect(await bob.locator("article").count()).toBe(30);
    await gesture(() => button("1 reply").click());
    await alice.locator("aside").getByText("Sunday at noon.").waitFor();
    expect(await bob.locator("aside").count()).toBe(0);
    await alice.locator("aside").getByText("Poll", { exact: true }).waitFor();
    await gesture(() => button("Close thread").click());
    await alice.locator("aside").waitFor({ state: "detached" });
    await gesture(() => button("● Amara").click());
    await alice.getByRole("heading", { name: "Amara" }).waitFor();
    expect(await alice.locator("article").count()).toBe(0);
    await gesture(() => button("# Design studio").click());
    await alice.locator("article").nth(29).waitFor();
    const secret = "Unsent " + crypto.randomUUID();
    await gesture(() => draft.fill(secret));
    expect(await draft.inputValue()).toBe(secret);
    expect(await bob.locator("body").innerHTML()).not.toContain(secret);
    expect(await bob.locator("footer textarea").inputValue()).toBe("");
    for (const bytes of sessions.frames[1]) {
      expect(new TextDecoder().decode(bytes)).not.toContain(secret);
      expect(new TextDecoder("utf-16le").decode(bytes)).not.toContain(secret);
    }
    return;
  }
  if (scenario === "offers") {
    await second(() => other("👍 0").last().click());
    await alice.getByText("● Mira").waitFor();
    await gesture(() => button("↗ Greenhouse").click());
    await alice.getByRole("heading", { name: "Greenhouse" }).waitFor();
    await alice.getByText("Invite people").click();
    await gesture(() => button("Invite Mira").click());
    await second(() => other("↗ Greenhouse").click());
    await second(() => other("Accept invitation").click());
    await alice.getByText("● Mira").waitFor();
    expect(await other("Accept invitation").count()).toBe(0);
    return;
  }
  if (scenario === "react") {
    await gesture(() => button("👍 0").last().click());
    await other("👍 1").waitFor();
    const selected = await button("👍 1 ✓").evaluate(async (el) => {
      await Promise.all(el.getAnimations().map((a) => a.finished));
      const css = getComputedStyle(el);
      return [
        css.backgroundColor,
        css.cursor,
        css.borderTopStyle,
        css.boxShadow !== "none",
        css.transitionProperty,
        css.fontFamily,
      ];
    });
    expect(selected).toEqual([
      "rgb(49, 92, 200)",
      "pointer",
      "solid",
      true,
      "box-shadow",
      "system-ui",
    ]);
    expect(
      await other("👍 1").evaluate((el) =>
        getComputedStyle(el).backgroundColor
      ),
    ).toBe("rgb(241, 245, 250)");
    await second(() => other("👍 1").click());
    await button("👍 2 ✓").waitFor();
    await gesture(() => button("👍 2 ✓").click());
    await other("👍 1 ✓").waitFor();
    await second(() => other("👍 1 ✓").click());
    await button("👍 1").waitFor({ state: "detached" });
    expect(await button("👍 0").count()).toBe(30);
    return;
  }
  if (scenario === "obliterate" || scenario === "lifecycle") {
    await second(() => bob.locator("footer textarea").fill("For moderation"));
    await second(() => other("Send").click());
    await last.getByText("For moderation").waitFor();
    expect(await last.innerText()).toContain("Mira");
    expect(await bob.locator("article").last().innerText()).toContain("You");
    if (scenario === "lifecycle") {
      await second(() => other("Edit").click());
      await second(() =>
        bob.locator("footer textarea").fill("Author revision")
      );
      await second(() => other("Save").click());
      await last.getByText("Author revision").waitFor();
      await second(() => other("Delete").click());
      await second(() => other("Confirm removal").click());
      await last.getByText("Message deleted").waitFor();
      expect(await last.innerText()).toContain("Mira");
      expect(await bob.locator("article").last().innerText()).toContain("You");
    }
    await gesture(() => button("Obliterate").last().click());
    await gesture(() => button("Confirm removal").click());
    await bob.getByText("Message deleted").waitFor();
    await last.getByText("Mira").waitFor({ state: "detached" });
    await bob.locator("article").last().getByText("You").waitFor({
      state: "detached",
    });
    expect(await last.innerText()).not.toContain("Mira");
    expect(await bob.locator("article").last().innerText()).not.toContain(
      "You",
    );
    expect(await other("Edit").count()).toBe(0);
    return;
  }
  if (scenario === "thread") {
    await gesture(() => button("1 reply").click());
    await gesture(() => alice.locator("aside textarea").fill("At the gate"));
    await gesture(() => button("Reply in thread").click());
    await other("2 replies").waitFor();
    await alice.locator("aside").getByText("At the gate").waitFor();
    expect(await alice.locator("aside textarea").inputValue()).toBe("");
    expect(await bob.getByText("At the gate").count()).toBe(0);
    return;
  }
  if (scenario !== "post") throw new Error("Unknown CHAT_CASE");
  await gesture(() => button("Quote").last().click());
  await alice.locator("footer summary").click();
  await gesture(() =>
    alice.locator("footer").getByRole("button", { name: /Field notes/ }).click()
  );
  await gesture(() => draft.fill("Hello"));
  await gesture(() => button("Send").click());
  await bob.getByText("Hello", { exact: true }).waitFor();
  await last.locator("blockquote").getByText("When can we meet?").waitFor();
  expect(await draft.inputValue()).toBe("");
  expect(
    await bob.locator("section").getByText("Meet at the north gate.").count(),
  ).toBe(2);
  expect(
    await bob.locator("section > div").getByText("Note", { exact: true })
      .count(),
  ).toBe(2);
  await gesture(() => button("Edit").last().click());
  await gesture(() => draft.fill("Corrected"));
  await gesture(() => button("Save").click());
  await bob.getByText("Corrected", { exact: true }).waitFor();
  await gesture(() => button("Delete").last().click());
  await gesture(() => button("Confirm removal").click());
  await bob.getByText("Message deleted").waitFor();
  expect(await last.innerText()).toContain("You");
  expect(
    await bob.locator("section").getByText("Meet at the north gate.").count(),
  ).toBe(1);
}

const base = import.meta.dirname!;
const work = base + "/.work";

/** Builds the conversation with three live attachment providers. */
export async function buildConversation(dir: string, bind = false) {
  await Deno.mkdir(dir, { recursive: true });
  const members = bind ? work + "/members" : dir + "/members";
  const compiler = bind
    ? work + "/target/debug/commonfabric-compiler"
    : await linkTool(base + "/members.rs", members, "commonfabric-compiler", [
      "--offline",
      "-p",
      "commonfabric-core-server",
      "-p",
      "commonfabric-core-compiler",
    ]);
  // Keep collection ordinals stable when adding a standalone input.
  const overrides = bind
    ? [{
      relation: "/PerUser",
      fields: { profile: { 0: "Mira", 1: { context: "principal" } } },
      attest: ["profile"],
    }]
    : [];
  const seed = dir + "/seed.json";
  await Deno.writeTextFile(
    seed,
    JSON.stringify({
      rows: [
        ...rows.map((row) => ({ ...row, singleton: false })),
        ...overrides,
      ],
    }),
  );
  const client = base + "/../../../../runtime/row-client";
  const build = new Deno.Command(Deno.execPath(), {
    args: [
      "run",
      "--frozen",
      "-A",
      client + "/scripts/build-browser.ts",
      base + "/main.tsx",
      dir,
      "--compiler=rust",
      "--bootstrap",
      seed,
    ],
  });
  if (!(await build.spawn().status).success) {
    throw new Error("Native browser build failed.");
  }
  const config = dir + "/server.json";
  const settings = JSON.parse(await Deno.readTextFile(config));
  const lock = JSON.parse(await Deno.readTextFile(dir + "/instance.lock"));
  // Use the collection populated by the provider installer.
  const input = lock.exports.active["input:entry#FabriChat.attachments"];
  expect(typeof input).toBe("number");
  settings.bootstrap.members = {
    [input]: { collection: Array(32).fill(8), order: 0 },
  };
  if (!bind) settings.fixture_template = settings.database;
  const { plans } = JSON.parse(
    await Deno.readTextFile(dir + "/manifest.json"),
  );
  // An imported child shares the chat lineage and cannot own durable state.
  // Replay the reserved IDs under one fresh lineage per installed provider.
  // The compiler emits all exports, including the three independent leaves.
  const providers: {
    plan: { file: string; hash: string };
    ordinal: number;
    index: number;
  }[] = [];
  for (const [kind, name] of implementations) {
    const root = "pieces.tsx#" + name;
    const relation = lock.relations.active[root + "/PerSpace"];
    const inputs = [];
    for (const [field, id] of Object.entries(lock.fields[relation].active)) {
      for (const prefix of ["input", "state"]) {
        const key = prefix + ":" + root + "." + field;
        inputs.push([lock.exports.active[key], relation, id]);
      }
    }
    for (const input of inputs) settings.bootstrap.inputs.push(input);
    const rootViewId = lock.views.active[root + ".[UI]"];
    const ordinal = rows.findIndex((r) => r.id === kind);
    const output = dir + "/" + name;
    const reserved = output + ".lock";
    await Deno.writeTextFile(
      reserved,
      JSON.stringify({
        ...lock,
        lineage: crypto.getRandomValues(new Uint8Array(32)).toHex(),
      }),
    );
    const build = new Deno.Command(
      compiler,
      {
        stderr: "inherit",
        args: [
          "--compile",
          base + "/main.tsx",
          "--check-lock",
          reserved,
          "--out-dir",
          output,
        ],
      },
    );
    if (!(await build.output()).success) {
      throw new Error("Provider compilation failed");
    }
    const { links } = JSON.parse(
      await Deno.readTextFile(output + "/manifest.json"),
    );
    const provider = links.find((p: { root: string }) => p.root === root);
    if (!provider) throw new Error("Missing provider " + name);
    const file = name + "/" + provider.plan;
    settings.plans.push(dir + "/" + file);
    const plan = {
      name: root,
      inputs,
      rootViewId,
      links: [],
      hash: String(provider.planHash),
      file,
    };
    const index = plans.length;
    plans.push(plan);
    providers.push({ plan, ordinal, index });
  }
  await Deno.writeTextFile(
    dir + "/manifest.json",
    JSON.stringify({ root: plans[0].hash, plans }),
  );
  console.log("Native browser plans", plans.length, plans[0].hash);
  const args = providers.flatMap((
    { plan, ordinal },
  ) => [
    plan.file,
    String(rows[ordinal].fields.title),
    String(settings.bootstrap.rows[ordinal].relation),
    String(ordinal),
  ]);
  const result = await new Deno.Command(members, {
    cwd: dir,
    args,
    stderr: "inherit",
  }).output();
  if (!result.success) throw new Error("Member installation failed.");

  settings.listen = "127.0.0.1:0";
  await Deno.writeTextFile(config, JSON.stringify(settings));
  const ids: number[][] = JSON.parse(new TextDecoder().decode(result.stdout));
  const pairs = providers.map(({ plan }, i) =>
    Uint8Array.from(ids[i]).toHex() + plan.hash
  ).sort();
  return { config, pairs, providers };
}

async function run() {
  const dir = await Deno.makeTempDir({ dir: work });
  try {
    const { config, pairs, providers } = await buildConversation(dir, true);
    const fixture = work + "/fixture";
    await withShell(
      ["runtime/row-client/demo/serve.ts", "--dev-principals", "2", config],
      (address) =>
        chrome(async (alice) => {
          const browser = alice.context().browser()!;
          const pages = [alice, await (await browser.newContext()).newPage()];
          const failed = Promise.withResolvers<never>();
          const closed = () => failed.reject(new Error("Connection closed."));
          const refreshes = [0, 0];

          /** Checks the three instance-to-plan pairs at the end of a stock table. */
          function checkBindings(bytes: Uint8Array) {
            const stride = 64;
            const table = bytes.slice(-(4 + pairs.length * stride));
            expect(new DataView(table.buffer).getUint32(0, true)).toBe(
              pairs.length,
            );
            const actual = pairs.map((_, i) => {
              const start = 4 + i * stride;
              return table.slice(start, start + stride).toHex();
            });
            expect(actual.sort()).toEqual(pairs);
          }

          const frames: Uint8Array<ArrayBuffer>[][] = [[], []];
          const connections: Sessions["connections"] = [];

          /** Fails on a transport, page or server fault in any observed tab. */
          function monitor(
            page: Sessions["pages"][number],
            i: number,
            chat: boolean,
          ) {
            page.setDefaultTimeout(10000);
            page.on("pageerror", failed.reject);
            page.on("console", (m) => {
              if (m.type() === "error") failed.reject(new Error(m.text()));
            });
            page.on("websocket", (socket) => {
              if (chat) connections[i] = socket;
              socket.on("socketerror", failed.reject);
              socket.on("close", closed);
              socket.on("framereceived", ({ payload }) => {
                if (typeof payload === "string") {
                  return failed.reject(new Error("Expected binary delivery"));
                }
                const bytes = new Uint8Array(payload);
                if (chat) frames[i].push(bytes);
                const msg = decodeServerMessage(bytes);
                if (msg.kind === "frame") {
                  if (chat && msg.identifiers.length) {
                    checkBindings(msg.identifiers);
                    refreshes[i]++;
                  }
                  for (const outcome of msg.outcomes) {
                    if (outcome.kind !== "committed") {
                      failed.reject(new Error(JSON.stringify(outcome)));
                    }
                  }
                }
              });
            });
          }

          const start = async (page: Sessions["pages"][number], i: number) => {
            monitor(page, i, true);
            const response = await page.goto(
              "http://" + address + "/?viewer=" + i,
            );
            if (response?.status() !== 200) {
              throw new Error(await page.locator("body").innerText());
            }
            await page.locator('body[data-ready="true"]').waitFor();
            const first = JSON.parse(
              (await page.locator("#first").textContent())!,
            );
            frames[i].unshift(Uint8Array.fromBase64(first.state.first));
            const initial = decodeServerMessage(frames[i][0]);
            if (initial.kind !== "first") {
              throw new Error("Missing first delivery");
            }
            checkBindings(initial.identifiers);
            return page.getByLabel("Development identity").inputValue();
          };

          /** Observes the actual provider roots independently of the chat receipt. */
          async function pin() {
            for (const { ordinal, index } of providers) {
              const title = String(rows[ordinal].fields.title);
              const tabs = await Promise.all(pages.map(async (chat, i) => {
                const page = await chat.context().newPage();
                monitor(page, i, false);
                const connected = page.waitForEvent("websocket");
                const response = await page.goto(
                  chat.url() + "&instance=" + index,
                );
                expect(response?.status()).toBe(200);
                await page.locator('body[data-ready="true"]').waitFor();
                const badge = page.locator("main strong");
                expect(await badge.getAttribute("title")).toBe(title);
                const label = await badge.innerText();
                expect(label).not.toContain("Pinned");
                return { page, socket: await connected, label };
              }));
              const toggle = (i: number) =>
                commitGesture(connections[i], () =>
                  pages[i].getByRole("button", {
                    name: "Toggle pin · " + title,
                    exact: true,
                  }).click());
              const changes = async (count: number) => {
                for (const page of pages) {
                  await page.locator("section span").filter({
                    has: page.getByRole("button", {
                      name: "Toggle pin · " + title,
                      exact: true,
                    }),
                  }).getByText("Pin changes · " + count, { exact: true })
                    .first().waitFor();
                }
              };
              await toggle(0);
              await changes(1);
              for (const { page, label } of tabs) {
                await page.locator("main").getByText(
                  label + " · Pinned",
                  { exact: true },
                ).waitFor();
              }
              const peer = tabs[1];
              peer.socket.off("close", closed);
              expect((await peer.page.reload())?.status()).toBe(200);
              await peer.page.locator('body[data-ready="true"]').waitFor();
              expect(await peer.page.locator("main strong").innerText()).toBe(
                peer.label + " · Pinned",
              );
              console.log(
                "Embedded badge after provider reload",
                await pages[1].locator("nav strong").filter({
                  hasText: peer.label,
                }).innerText(),
              );
              await toggle(1);
              await changes(2);
              for (const { page, label } of tabs) {
                await page.locator("main").getByText(label, {
                  exact: true,
                }).waitFor();
              }
              console.log(title, "pinned live, reloaded and unpinned by peer");
            }
          }

          const viewers = await Promise.race([
            Promise.all(pages.map(start)),
            failed.promise,
          ]);
          expect(new Set(viewers).size).toBe(2);
          console.log(
            "Chrome",
            browser.version(),
            "two viewers",
            frames.map((list) => list[0].length),
          );
          await Promise.race([
            check({ pages, frames, connections }, pin),
            failed.promise,
          ]);
          expect(refreshes[0] + refreshes[1]).toBeGreaterThan(0);
          for (const page of pages) {
            expect(await page.locator("nav strong[title]").count()).toBe(3);
          }
          console.log(
            "Chrome verification passed. Identifier refreshes",
            refreshes,
          );
        }),
      { ROW_FIXTURE_SERVER: fixture },
    );
  } finally {
    await Deno.remove(dir, { recursive: true });
  }
}
if (import.meta.main) await run();
