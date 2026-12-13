/** Exercises the compiled conversation through two authenticated row clients. */

import { expect } from "@std/expect";
import { withMembers } from "./shell.ts";
import { chrome } from "../../../../runtime/row-client/integration/browser.ts";

import { commitGesture } from "../../../../runtime/row-client/scripts/browser-transfers.ts";
import type {
  SeedRow,
  Sessions,
} from "../../../../runtime/row-client/scripts/fabrichat-browser.ts";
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
  const profile = alice.locator("cf-input input");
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
      await pair.first().waitFor();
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
    await second(() => bob.locator("cf-input input").fill("Mira"));
    await second(() => other("👍 0").last().click());
    await alice.getByText("● Mira").waitFor();
    await button("↗ Greenhouse").click();
    await alice.getByRole("heading", { name: "Greenhouse" }).waitFor();
    await alice.getByText("Invite people").click();
    await gesture(() => button("Invite Mira").click());
    await other("↗ Greenhouse").click();
    await second(() => other("Accept invitation").click());
    await alice.getByText("● Mira").waitFor();
    expect(await other("Accept invitation").count()).toBe(0);
    return;
  }
  await gesture(() => profile.fill("Anna"));
  if (scenario === "react") {
    await gesture(() => button("👍 0").last().click());
    await other("👍 1").waitFor();
    expect(
      await button("👍 1 ✓").evaluate((el) =>
        getComputedStyle(el).backgroundColor
      ),
    ).toBe("rgb(49, 92, 200)");
    expect(
      await other("👍 1").evaluate((el) =>
        getComputedStyle(el).backgroundColor
      ),
    ).toBe("rgb(241, 245, 250)");
    await second(() => bob.locator("cf-input input").fill("Anna"));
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
    await second(() => bob.locator("cf-input input").fill("Mira"));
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

async function run() {
  const dir = await Deno.makeTempDir({ dir: work });
  try {
    const seed = dir + "/seed.json";
    await Deno.writeTextFile(
      seed,
      JSON.stringify({
        rows: rows.map((row) => ({ ...row, singleton: false })),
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
    // A Members input is supplied by a collection. Drop its placeholder
    // singleton aliases before installing the public collection from members.rs.
    const input = lock.exports.active["input:entry#FabriChat.attachments"];
    expect(typeof input).toBe("number");
    settings.bootstrap.members = {
      [input]: { collection: Array(32).fill(8), order: 0 },
    };
    settings.bootstrap.inputs = settings.bootstrap.inputs.filter((
      [id]: number[],
    ) =>
      id !== input &&
      id !== lock.exports.active["state:entry#FabriChat.attachments"]
    );
    const { plans } = JSON.parse(
      await Deno.readTextFile(dir + "/manifest.json"),
    );
    console.log("Native browser plans", plans.length, plans[0].hash);
    const providers = Array.from(implementations, ([kind, name]) => {
      const plan = plans.find((p: { name: string }) =>
        p.name === "pieces.tsx#" + name
      );
      if (!plan) throw new Error("Missing provider " + name);
      const ordinal = rows.findIndex((r) => r.id === kind);
      return { plan, ordinal };
    });
    const args = providers.flatMap((
      { plan, ordinal },
    ) => [
      plan.file,
      String(rows[ordinal].fields.title),
      String(settings.bootstrap.rows[ordinal].relation),
      String(ordinal),
    ]);
    const result = await new Deno.Command(work + "/members", {
      cwd: dir,
      args,
      stderr: "inherit",
    }).output();
    if (!result.success) throw new Error("Member installation failed.");
    const ids = JSON.parse(new TextDecoder().decode(result.stdout));
    settings.listen = "127.0.0.1:0";
    await Deno.writeTextFile(config, JSON.stringify(settings));
    const fixture = work + "/fixture";
    await withMembers(
      dir,
      fixture,
      plans,
      providers.map(({ plan }, i) => ({ ...plan, id: ids[i] })),
      (address) =>
        chrome(async (alice) => {
          const pages = [alice, await alice.context().browser()!.newPage()];
          const frames: Uint8Array[][] = [[], []];
          const connections: Sessions["connections"] = [];
          const failed = Promise.withResolvers<never>();
          const start = async (page: Sessions["pages"][number], i: number) => {
            page.setDefaultTimeout(10000);
            page.on("pageerror", failed.reject);
            page.on("console", (m) => {
              if (m.type() === "error") failed.reject(new Error(m.text()));
            });
            page.on("websocket", (socket) => {
              connections[i] = socket;
              socket.on("socketerror", failed.reject);
              socket.on(
                "close",
                () => failed.reject(new Error("Connection closed.")),
              );
              socket.on("framereceived", ({ payload }) => {
                if (typeof payload === "string") return;
                const bytes = new Uint8Array(payload);
                frames[i].push(bytes);
                const msg = decodeServerMessage(bytes);
                if (msg.kind === "frame") {
                  for (const outcome of msg.outcomes) {
                    if (outcome.kind !== "committed") {
                      failed.reject(new Error(JSON.stringify(outcome)));
                    }
                  }
                }
              });
            });
            const response = await page.goto(address + "/?viewer=" + i);
            if (response?.status() !== 200) {
              throw new Error(await page.locator("body").innerText());
            }
            await page.locator('body[data-ready="true"]').waitFor();
            const first = JSON.parse(
              (await page.locator("#first").textContent())!,
            );
            frames[i].unshift(Uint8Array.fromBase64(first.state.first));
            return page.getByLabel("Development identity").inputValue();
          };
          const viewers = await Promise.race([
            Promise.all(pages.map(start)),
            failed.promise,
          ]);
          expect(new Set(viewers).size).toBe(2);
          console.log("Two viewers", frames.map((list) => list[0].length));
          await Promise.race([
            check({ pages, frames, connections }),
            failed.promise,
          ]);
          console.log("Chrome verification passed.");
        }),
    );
  } finally {
    await Deno.remove(dir, { recursive: true });
  }
}
await run();
