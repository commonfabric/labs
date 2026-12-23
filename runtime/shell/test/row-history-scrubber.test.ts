/** Exercises the owner toolbar in Chrome against a signed native directory. */

import { expect } from "@std/expect";
import { dirname, join } from "@std/path";

import { didFromDigest } from "@commonfabric/lib-shell/row";
import { parseAddressStrict } from "@commonfabric/client/address";
import {
  decodeRows,
  type EventOutcome,
  invitationKey,
  type RowDelivery,
  spaceArguments,
  spaceVerbs,
  type StructuralType,
} from "@commonfabric/client/protocol";
import { withStuckNet } from "@commonfabric/test-support/stuck-net";
import { describe, it } from "@commonfabric/test-support/test";

import { chrome, run } from "../../client/integration/browser.ts";
import { instantiate } from "../../client/integration/directory.ts";
import {
  type MergeOutcome,
  RowDriver,
  RowUnavailable,
  type SpaceBranch,
} from "../../client/src/driver/mod.ts";
import { parseDid, SigningKey } from "../../client/src/identity/mod.ts";
import { rowLocation } from "../src/row/location.ts";
import { HistoryScrubberController, type HistoryView } from "../src/row/mod.ts";
import { outputText } from "../src/row/projected-rows.ts";
import { invite, withDirectory } from "./row-shell-directory.ts";

/** Builds a history on a second instance and opens it through the product shell. */
async function withHistoryShell(
  visit: (fixture: {
    url: URL;
    key: string;
    reader: RowDriver;
    instance: string;
    view: number;
  }) => Promise<void>,
) {
  const seed = crypto.getRandomValues(new Uint8Array(32));
  const owner = new SigningKey(seed);
  await withDirectory(owner, owner.did, async (server, _, dir) => {
    const key = join(dirname(dir), "owner.key");
    await Deno.writeFile(key, seed, { mode: 0o600 });
    const { space, identity } = server;
    const reader = await RowDriver.connectDirectory(
      server.url,
      owner,
      identity,
      space,
    );
    try {
      const entry = "main.tsx";
      const source = `
import { pattern, handler, type Default, type PatternState } from "@commonfabric/pattern-language";

type Poll = { ballots: Default<{ choice: string }[], []> };
const tacos = handler<{}, Poll>((_, s) => { s.ballots.push({ choice: "Tacos" }); });
const ramen = handler<{}, Poll>((_, s) => { s.ballots.push({ choice: "Ramen" }); });
const pizza = handler<{}, Poll>((_, s) => { s.ballots.push({ choice: "Pizza" }); });

export const PollHistory = pattern((s: PatternState<Poll>) => ({
  votes: s.ballots.map((b) => b.choice),
  Tacos: tacos(s), Ramen: ramen(s), Pizza: pizza(s),
}));
`;
      const { result } = await reader.save(
        {
          entry,
          modules: new Map([[entry, new TextEncoder().encode(source)]]),
        },
        "init",
        undefined,
        {
          condition: { kind: "first" },
          clientEventId: crypto.getRandomValues(new Uint8Array(32)).toHex(),
        },
      );
      if (result.kind !== "accepted" || result.outcome.kind !== "committed") {
        throw new Error("Could not install history fixture");
      }
      const { lineage } = JSON.parse(new TextDecoder().decode(result.lock));
      const instance = await instantiate(reader, lineage, false);
      const api = await reader.describe(instance);
      for (const name of ["Tacos", "Pizza", "Tacos", "Ramen"]) {
        const verb = api.exports.find((e) =>
          e.kind === "verb" && e.name === name
        )!;
        const outcome = await reader.call(verb.id, spaceArguments(new Map()), {
          instance,
          planHash: api.planHash,
        });
        expect(outcome.kind).toBe("committed");
      }
      const view = api.exports.find((e) => e.name === "votes")!.id;
      const base = new URL(server.url);
      const did = didFromDigest(Uint8Array.fromHex(space));
      const url = rowLocation(base, {
        address: `cf://${base.host}/${did}/cfrow1:${instance}/votes`,
        panel: "history",
        embed: false,
      });
      await visit({ url, key, reader, instance, view });
    } finally {
      await reader.close();
    }
  }, async (dir) => {
    await run(Deno.execPath(), ["task", "row-assets", "--out", dir]);
    return JSON.parse(
      await Deno.readTextFile(join(dir, "build-manifest.json")),
    );
  });
}

/** Captures the binding handed to the app at each subscription change. */
function fixture() {
  const saved = new Map<bigint, SpaceBranch>();
  const views: (bigint | undefined | "closed")[] = [];
  const calls: (bigint | undefined)[] = [];
  const report: MergeOutcome[] = [{ ingress: 1n, status: "committed" }, {
    ingress: 2n,
    status: "refused",
    reason: 5,
  }, { ingress: 3n, status: "undisclosed" }];
  let next = 10n;
  let invoke: Parameters<HistoryView["show"]>[1];
  const client = {
    history: () =>
      Promise.resolve(
        [1n, 3n, 8n].map((position) => ({
          position,
          timeMs: position * 1000n,
        })),
      ),
    branches: () => Promise.resolve([...saved.values()]),
    branch(basePosition: bigint) {
      const id = ++next;
      saved.set(id, { id, basePosition, principal: "owner", events: 0n });
      return Promise.resolve(id);
    },
    discard(id: bigint) {
      expect(saved.delete(id)).toBe(true);
      return Promise.resolve();
    },
    merge(id: bigint) {
      expect(saved.delete(id)).toBe(true);
      return Promise.resolve(report);
    },
    recover: () => Promise.resolve(false),
    call(
      _handler: number,
      _args: Uint8Array,
      { branch }: { branch?: bigint } = {},
    ): Promise<EventOutcome> {
      calls.push(branch);
      if (branch !== undefined) saved.get(branch)!.events++;
      return Promise.resolve({
        kind: "committed",
        clientEventId: "ff",
        result: { kind: "value", value: { kind: "unit" } },
        positions: { space: 1n },
        generation: 1n,
        minted: [],
      });
    },
  };
  const view: HistoryView = {
    show(id, action) {
      views.push(id);
      invoke = action;
      return Promise.resolve();
    },
    close() {
      views.push("closed");
    },
  };
  const controller = new HistoryScrubberController(client, view);
  return {
    client,
    controller,
    view,
    views,
    calls,
    saved,
    report,
    click: () =>
      invoke(1, new Uint8Array(), { instance: "app", planHash: "plan" }),
  };
}

/** Extracts the text rows released by the server for the demo export. */
function choices(rows: RowDelivery) {
  return rows.edits.flatMap((edit) => {
    if (edit.kind !== "update") return [];
    return [...edit.fields.values()].map((field) => {
      if (field?.value?.kind !== "text") throw new Error("Expected text row");
      return field.value.value;
    });
  });
}

describe("outputText()", () => {
  it("preserves decimal precision and bounds the length of large scales", () => {
    const format = (coefficient: bigint, scale: number) =>
      outputText({ kind: "scalar", name: "decimal" }, {
        kind: "decimal",
        coefficient,
        scale,
      });
    expect(format(-5n, 2)).toBe("-0.05");
    expect(format(1234567890123456780n, 2)).toBe("12345678901234567.80");
    expect(format(3n, 0)).toBe("3");
    expect(format(7n, 1000000)).toBe("7e-1000000");
  });

  it("shows named choices and their released payloads in history", () => {
    const type: StructuralType = {
      kind: "union",
      fields: [
        {
          id: 3,
          name: "Available",
          label: "",
          optional: false,
          type: { kind: "scalar", name: "unit" },
        },
        {
          id: 7,
          name: "Held",
          label: "",
          optional: false,
          type: { kind: "scalar", name: "string" },
        },
      ],
    };
    expect(outputText(type, { kind: "enum", value: 3 })).toBe("Available");
    expect(
      outputText(type, {
        kind: "union",
        tag: 7,
        value: { kind: "text", value: "Ada" },
      }),
    ).toBe("Held · Ada");
    expect(outputText(type, { kind: "union", tag: 3 })).toBe("Available");
  });

  it("shows `null` and the value of a nullable field without a case name", () => {
    const type: StructuralType = {
      kind: "union",
      fields: ["null", "string"].map((name, id) => ({
        id,
        name: String(id),
        label: "",
        optional: false,
        type: { kind: "scalar", name },
      })),
    };
    expect(outputText(type, { kind: "union", tag: 0, value: { kind: "unit" } }))
      .toBe("null");
    expect(
      outputText(type, {
        kind: "union",
        tag: 1,
        value: { kind: "text", value: "2026-01-02" },
      }),
    ).toBe("2026-01-02");
  });
});

describe("HistoryScrubberController", () => {
  it("replaces untouched previews and releases the last one on disconnect", async () => {
    const { controller, views, saved } = fixture();
    await controller.connect();
    await controller.scrub(1n);
    await controller.scrub(3n);
    expect(views).toEqual([undefined, "closed", 11n, 12n]);
    expect([...saved.keys()]).toEqual([12n]);
    await controller.live();
    expect(saved.size).toBe(0);
    await controller.scrub(1n);
    await controller.disconnect();
    expect(saved.size).toBe(0);
  });

  it("sends the discard before waiting for view teardown", async () => {
    const { controller, view, saved } = fixture();
    await controller.connect();
    await controller.scrub(1n);
    const closing = Promise.withResolvers<void>();
    view.close = () => closing.promise;
    const disconnecting = controller.disconnect();
    expect(saved.size).toBe(0);
    closing.resolve();
    await disconnecting;
  });

  it("discards an untouched preview when unsubscribe throws", async () => {
    const { controller, view, saved } = fixture();
    await controller.connect();
    await controller.scrub(1n);
    view.close = () => {
      throw new Error("Session expired");
    };
    await expect(controller.disconnect()).rejects.toThrow("Session expired");
    expect(saved.size).toBe(0);
  });

  it("retries Live after both closing and restoring the pattern fail", async () => {
    const { controller, view, views, saved } = fixture();
    await controller.connect();
    const { close, show } = view;
    view.close = () => {
      close();
      throw new Error("Close failed");
    };
    view.show = () => Promise.reject(new Error("Restore failed"));
    await expect(controller.scrub(1n)).rejects.toThrow("Restore failed");
    expect(views.at(-1)).toBe("closed");
    expect(saved.size).toBe(0);
    view.show = show;
    view.close = close;
    await controller.live();
    await controller.live();
    expect(views).toEqual([undefined, "closed", undefined]);
    await controller.disconnect();
  });

  it("routes edits to the preview and preserves it across scrubs and remounts", async () => {
    const { controller, click, saved, calls, report } = fixture();
    await controller.connect();
    await controller.scrub(3n);
    await click();
    expect(controller.state.active).toMatchObject({
      preview: false,
      events: 1n,
    });
    await controller.scrub(1n);
    await controller.live();
    expect([...saved.keys()]).toEqual([11n]);
    await controller.resume(11n);
    await controller.merge();
    expect(controller.state.outcomes).toEqual(report);
    expect(controller.state.active).toBeUndefined();
    expect(saved.size).toBe(0);
    await click();
    expect(calls).toEqual([11n, undefined]);
    await controller.scrub(3n);
    await click();
    await controller.disconnect();
    expect([...saved.keys()]).toEqual([13n]);
  });

  it("keeps the selected branch editable after declining recovery", async () => {
    const { controller, click, calls, views, saved } = fixture();
    await controller.connect();
    await controller.scrub(3n);
    await controller.recover(() => false);
    expect(views).toEqual([undefined, "closed", 11n]);
    await click();
    expect(calls).toEqual([11n]);
    await controller.disconnect();
    expect([...saved.keys()]).toEqual([11n]);
  });

  it("keeps main active and hides controls on a refused history read", async () => {
    const { controller, client, views } = fixture();
    client.history = () => Promise.reject(new RowUnavailable("not-found"));
    await controller.connect();
    expect(controller.state.owner).toBe(false);
    expect(controller.state.error).toBe("");
    expect(views).toEqual([undefined]);
    await controller.disconnect();
  });

  it("hides owner history for a signed writer who can read the space", async () => {
    const owner = new SigningKey(), writer = new SigningKey();
    await withDirectory(owner, writer.did, async (deployment) => {
      const invitation = await invite(deployment, owner);
      const address = parseAddressStrict(
        invitation.searchParams.get("address")!,
      );
      const space = parseDid(address.space!)!.toHex();
      const secret = Uint8Array.fromBase64(invitation.hash.slice(1), {
        alphabet: "base64url",
      });
      const instance = invitation.searchParams.get("instance")!;
      const driver = await RowDriver.connectDirectory(
        deployment.url,
        writer,
        deployment.identity,
        space,
      );
      try {
        const id = Uint8Array.fromHex(invitation.searchParams.get("invite")!);
        const joined = await driver.call(
          spaceVerbs.redeem,
          invitationKey(id, secret),
          { instance },
        );
        expect(joined.kind).toBe("committed");
        let readable = false;
        const controller = new HistoryScrubberController(driver, {
          async show() {
            readable = (await driver.read(1, { instance })).edits.some((e) =>
              e.kind === "place"
            );
          },
          close() {},
        });
        await controller.connect();
        expect(readable).toBe(true);
        expect(controller.state.owner).toBe(false);
        expect(controller.state.error).toBe("");
        await controller.disconnect();
      } finally {
        await driver.close();
      }
    });
  });

  it("keeps failed merges available for explicit discard", async () => {
    const { controller, client, click, saved } = fixture();
    await controller.connect();
    await controller.scrub(1n);
    await click();
    client.merge = () => Promise.reject(new Error("Merge refused"));
    await expect(controller.merge()).rejects.toThrow("Merge refused");
    expect(controller.state.active?.id).toBe(11n);
    await controller.discard();
    expect(controller.state.active).toBeUndefined();
    expect(saved.size).toBe(0);
    await controller.disconnect();
  });

  it("returns to Live when the owner closes History during a fork", async () => {
    const { controller, saved, views } = fixture();
    await controller.connect();
    const scrub = controller.scrub(1n);
    expect(controller.state.busy).toBe(true);
    await Promise.all([scrub, controller.live()]);
    expect(controller.state.active).toBeUndefined();
    expect(views.at(-1)).toBeUndefined();
    expect(saved.size).toBe(0);
    await controller.disconnect();
  });

  it("finishes a pending fork before disconnecting", async () => {
    const { controller, client, saved } = fixture();
    const pending = Promise.withResolvers<void>();
    const branch = client.branch;
    client.branch = async (position) => {
      await pending.promise;
      return branch(position);
    };
    await controller.connect();
    const scrub = controller.scrub(1n);
    const close = controller.disconnect();
    pending.resolve();
    await Promise.all([scrub, close]);
    expect(saved.size).toBe(0);
  });

  it("rewinds, replays, discards and reviews recovery in real headless Chrome", async () => {
    await withHistoryShell(async ({ url, key, reader, instance, view }) => {
      const ticks = await reader.history();
      expect(ticks.length).toBeGreaterThanOrEqual(6);
      const description = await reader.describe(instance);
      const main = async () =>
        choices(await reader.read(view, { instance }, description));
      const original = ["Tacos", "Pizza", "Tacos", "Ramen"];
      expect(await main()).toEqual(original);
      const live = await reader.subscribe(1, undefined, { instance, view });
      expect(live.kind).toBe("first");
      await chrome(async (page) => {
        const errors: string[] = [];
        page.on("pageerror", (error) => errors.push(error.message));
        page.on("console", (message) => {
          if (message.type() === "error") errors.push(message.text());
        });
        page.setDefaultTimeout(10000);
        await page.goto(url.href);
        await page.getByLabel("Identity key file").setInputFiles(key);
        const panel = page.locator('fieldset[aria-busy="false"]');
        const liveHead = panel.getByText("Live (head)", { exact: true });
        const slider = panel.getByRole("slider");
        const button = (name: string) =>
          panel.getByRole("button", { name, exact: true });
        const visible = () => page.locator("main li").allTextContents();
        const back = async () => {
          await button("Step back").click();
          await panel.getByText(/Preview #/).waitFor();
        };
        await liveHead.waitFor();
        expect(await slider.getAttribute("max")).toBe(String(ticks.length - 1));
        expect(await slider.inputValue()).toBe(String(ticks.length - 1));
        expect(await visible()).toEqual(original);
        await back();
        expect(await visible()).toEqual(original.slice(0, 3));
        expect(await main()).toEqual(original);
        await slider.press("ArrowLeft");
        await panel.getByText(`Preview #${ticks.at(-3)!.position}`, {
          exact: false,
        }).waitFor();
        expect(await visible()).toEqual(original.slice(0, 2));
        const [preview] = await reader.branches();
        expect(preview.basePosition).toBe(ticks.at(-3)!.position);
        expect(await reader.branches()).toHaveLength(1);
        await page.getByRole("button", { name: "Pizza", exact: true }).click();
        await panel.getByText(/1 local change · effects paused/).waitFor();
        expect(await visible()).toEqual(["Tacos", "Pizza", "Pizza"]);
        expect(await main()).toEqual(original);
        await button("Return to Live").click();
        await liveHead.waitFor();
        expect(await visible()).toEqual(original);
        expect((await reader.branches()).map((b) => b.id)).toEqual([
          preview.id,
        ]);
        await panel.getByRole("combobox").selectOption(String(preview.id));
        await panel.getByText(/1 local change/).waitFor();
        expect(await visible()).toEqual(["Tacos", "Pizza", "Pizza"]);
        const index = reader.messages.length;
        await button("Merge to Main").click();
        await liveHead.waitFor();
        await panel.getByText("Merge · 1 committed · 0 refused").waitFor();
        await panel.getByText(/Event #\d+ · committed/).waitFor();
        const merged = [...original, "Pizza"];
        expect(await visible()).toEqual(merged);
        expect(await main()).toEqual(merged);
        const frame = reader.messages.slice(index).find((m) =>
          m.kind === "frame" && m.deltas.some((d) => d.subId === 1)
        );
        if (frame?.kind !== "frame") {
          throw new Error("Missing live merge delta");
        }
        expect(choices(decodeRows(frame, 1, description))).toEqual(["Pizza"]);
        expect(await reader.branches()).toEqual([]);
        await back();
        await page.getByRole("button", { name: "Ramen", exact: true }).click();
        await panel.getByText(/1 local change/).waitFor();
        await button("Discard Branch").click();
        await liveHead.waitFor();
        expect(await visible()).toEqual(merged);
        expect(await main()).toEqual(merged);
        expect(await reader.branches()).toEqual([]);
        // Branch administration also advances history. Choose the last
        // application position before the merge for a distinct ballot.
        await slider.fill(String(ticks.length - 1));
        await panel.getByText(`Preview #${ticks.at(-1)!.position}`, {
          exact: false,
        }).waitFor();
        const base = await visible();
        expect(base).toEqual(original);
        const [branch] = await reader.branches();
        const recover = button("Recover to This Point");
        await recover.click();
        const dialog = page.getByRole("dialog");
        await dialog.getByRole("button", { name: "Cancel" }).click();
        await panel.getByText(/Preview #/).waitFor();
        expect(await main()).toEqual(merged);
        await recover.click();
        await dialog.waitFor();
        const prompt = await dialog.innerText();
        await dialog.getByRole("button", { name: "Recover main" }).click();
        await liveHead.waitFor();
        expect(prompt).toContain("position #" + branch.basePosition);
        expect(await main()).toEqual(base);
        expect(await visible()).toEqual(base);
        expect(await reader.branches()).toEqual([]);

        await back();
        const [external] = await reader.branches();
        const verb = description.exports.find((e) =>
          e.kind === "verb" && e.name === "Tacos"
        )!;
        const edit = await reader.call(verb.id, spaceArguments(new Map()), {
          instance,
          planHash: description.planHash,
          branch: external.id,
        });
        expect(edit.kind).toBe("committed");
        await panel.getByText(/1 local change/).waitFor();
        await button("Return to Live").click();
        await liveHead.waitFor();
        expect((await reader.branches()).map((b) => b.id)).toEqual([
          external.id,
        ]);
        await reader.discard(external.id);
        await back();
        const reserved = await reader.spaceInstance();
        const listing = await reader.subscribe(2, undefined, {
          instance: reserved,
          view: 11,
        });
        expect(listing.kind).toBe("first");
        const next = reader.receive();
        await page.goto("about:blank");
        const cleanup = await withStuckNet(next, "Discard on page exit");
        expect(
          cleanup.kind === "frame" && cleanup.deltas.some((d) => d.subId === 2),
        ).toBe(true);
        reader.unsubscribe(2);
        expect(await reader.branches()).toEqual([]);
        expect(errors).toEqual([]);
      });
      reader.unsubscribe(1);
    });
  });
});
