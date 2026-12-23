/**
 * Home decides proposals only in an instance whose plan the server supplies,
 * and shows each action as the target's server describes it.
 */

import { expect } from "@std/expect";

import { formatAddress } from "@commonfabric/client/address";
import {
  type DeviceConnection,
  type DeviceIdentity,
  didFromDigest,
} from "@commonfabric/lib-shell/row";
import {
  type Bytes,
  type EventMessage,
  FrameWriter,
  type ResultValue,
  spaceArguments,
} from "@commonfabric/client/protocol";
import { describe, it } from "@commonfabric/test-support/test";

import { RowUnavailable } from "../../client/src/driver/mod.ts";
import { writeValue } from "../../client/src/protocol/outcome.ts";
import { proposalsPanel } from "../src/row/proposals.ts";
import { installGlobals } from "./browser-globals.ts";

const lineage =
  "51e241fe1c433173f66345bc3cb36b86a3e9ae292d673ada08ac82734337d415";
const column = 2;
const view = 7;
const plan = "c3".repeat(32);
const bakery = didFromDigest(new Uint8Array(32).fill(5));
const verbs = [
  { id: 11, name: "approve", inputs: ["plan", "proposalId", "settlement"] },
  { id: 12, name: "reject", inputs: ["proposalId", "settlement"] },
  { id: 13, name: "cancel", inputs: ["proposalId", "settlement"] },
];

function shopAddress(host: string) {
  return formatAddress({
    authority: { host, port: null },
    space: bakery,
    entity: { kind: "row", id: new Uint8Array(32).fill(6) },
    tokens: [],
  });
}

interface Installed {
  instance: string;
  lineage?: string;
  planHash: string;
  system?: true;
  /** The instance is still listed, but the server has none. */
  removed?: true;
  /** A release whose proposals hold no plan and no time. */
  earlier?: true;
  /** The arguments of every decision, for a release with others. */
  inputs?: readonly string[];
  /** The type of these arguments, if it is not text. */
  inputType?: string;
}

/** An element that records its text, children and click handler. */
class FakeElement {
  children: FakeElement[] = [];
  disabled = false;
  onclick?: (event: { isTrusted: boolean }) => Promise<void>;
  style = {};
  textContent = "";

  append(...children: FakeElement[]) {
    this.children = [...this.children, ...children];
  }

  replaceChildren(...children: FakeElement[]) {
    this.children = children;
  }

  /** Returns this element and everything below it. */
  all(): FakeElement[] {
    return [this, ...this.children.flatMap((child) => child.all())];
  }
}

function hash(byte: string) {
  return byte.repeat(32);
}

const proposal = {
  args: '{"kind":"rye","count":2}',
  decidedAt: 0,
  delegate: "agent",
  plan: "",
  proposalId: "p1",
  settlement: "",
  status: "pending",
  summary: "Order bread",
  target: shopAddress("host"),
  verb: "order",
};

/** A release numbers the fields of a row in the order of their names. */
function fieldNames({ earlier }: Installed) {
  return Object.keys(proposal).filter((name) =>
    !earlier || name !== "plan" && name !== "decidedAt"
  );
}

/** The delivery of one proposal, as the server encodes it. */
function delivery(subId: number, home: Installed, row: typeof proposal) {
  const { instance, planHash } = home;
  const identifiers = new FrameWriter("payload");
  identifiers.u32(subId);
  identifiers.bytes(Uint8Array.fromHex(instance));
  identifiers.bytes(Uint8Array.fromHex(planHash));
  identifiers.u32(view);
  identifiers.bool(false);
  const fields = new Map<number, ResultValue>(
    fieldNames(home).map((name, id) => {
      const value = row[name as keyof typeof row];
      return [
        id,
        typeof value === "number"
          ? { kind: "number", value }
          : { kind: "text", value },
      ];
    }),
  );
  const rows = new FrameWriter("payload");
  rows.u32(0); // no prediction rows
  rows.u32(1); // one window
  rows.u32(view);
  rows.u32(0);
  rows.u32(1); // one edit
  rows.u8(2);
  rows.bytes(Uint8Array.fromHex(instance));
  rows.bool(false);
  rows.u32(1); // one column
  rows.u32(column);
  rows.bool(true);
  rows.bool(false);
  rows.bool(true);
  writeValue(rows, { kind: "array", items: [{ kind: "record", fields }] });
  rows.u32(0);
  rows.u32(0);
  return {
    kind: "first",
    seq: 5n,
    subId,
    positions: { space: 9n },
    identifiers: identifiers.finish(),
    rows: rows.finish(),
  };
}

function record(names: readonly string[], type = "string") {
  return {
    kind: "record",
    fields: names.map((name, id) => ({
      id,
      name,
      type: { kind: "scalar", name: name === "decidedAt" ? "number" : type },
    })),
  };
}

/** The bakery as its server describes it. */
function shop() {
  return {
    planHash: plan,
    exports: [{
      kind: "verb",
      id: 1,
      name: "order",
      description: "Orders loaves for tomorrow.",
      callable: "meets",
      event: record(["kind", "count"]),
    }],
  };
}

/** Shows one proposal in Home for the listed instances. */
async function show(
  installed: Installed[],
  row: Partial<typeof proposal> = {},
  targets: { resolved?: string; shop?: () => object } = {},
) {
  const signed: Record<string, unknown>[] = [];
  const confirmed: string[] = [];
  const sent: EventMessage[] = [];
  const find = (instance?: string) => {
    const found = installed.find((item) => item.instance === instance);
    if (!found) throw new Error("Unknown instance");
    return found;
  };
  const describeHome = (instance: string) => {
    const home = find(instance);
    if (home.removed) throw new RowUnavailable("Request refused");
    const rows = {
      kind: "record",
      fields: [{
        id: column,
        name: "proposals",
        type: { kind: "array", element: record(fieldNames(home)) },
      }],
    };
    return {
      ...home,
      exports: [
        { kind: "output", name: "proposals", id: view, rows },
        ...verbs.map(({ inputs, ...verb }) => ({
          ...verb,
          kind: "verb",
          event: record(
            home.inputs ??
              inputs.filter((name) => !home.earlier || name !== "plan"),
            home.inputType,
          ),
          needsPerson: true,
          callable: "meets",
        })),
      ],
    };
  };
  const driver = {
    spaceInstance: () => Promise.resolve("space"),
    resolve: (address: string) =>
      Promise.resolve(
        address.endsWith("/~root") ? { kind: "notFound" } : {
          kind: targets.resolved ?? "found",
          space: "bakery",
          entity: "shop",
          target: { kind: "instance" },
        },
      ),
    describe: async (instance: string, { space }: { space?: string } = {}) =>
      await Promise.resolve(
        space === "bakery"
          ? (targets.shop ?? shop)()
          : instance === "space"
          ? {}
          : describeHome(instance),
      ),
    read: () =>
      Promise.resolve({
        edits: installed.map((item) => ({
          kind: "update",
          id: item.instance,
          fields: new Map(
            [item.instance, item.lineage ?? lineage].map((hex, i) => [
              i + 1,
              { value: { kind: "bytes", value: Uint8Array.fromHex(hex) } },
            ]),
          ),
        })),
      }),
    subscribe: (subId: number, _: unknown, options: { instance: string }) =>
      Promise.resolve(
        delivery(subId, find(options.instance), { ...proposal, ...row }),
      ),
    onFrame: () => () => {},
    event: (handler: number, args: Bytes, id: string, options: object) => ({
      handler,
      arguments: args,
      clientEventId: id,
      ...options,
    }),
    invoke(event: EventMessage) {
      sent.push(event);
      return Promise.resolve({ kind: "committed" });
    },
  };
  const device = {
    async reviewPattern(fetch: () => Promise<Record<string, unknown>>) {
      const { decision, disclosed_bindings: _, inputs: __, ...review } =
        await fetch() as {
          decision: { values: Record<string, string>; details: string };
        } & Record<string, unknown>;
      const payload = {
        ...review,
        user_inputs: decision.values,
        gesture_time: 1,
      };
      signed.push(payload);
      confirmed.push(decision.details);
      return { payload: JSON.stringify(payload) };
    },
  };
  const restore = installGlobals({
    document: { createElement: () => new FakeElement() },
    location: { host: "host" },
  });
  const page = new FakeElement();
  await proposalsPanel(
    page as unknown as HTMLElement,
    device as unknown as DeviceIdentity,
    { driver, socket: new EventTarget() } as unknown as DeviceConnection,
  );
  // The panel reads the targets after it has returned.
  await new Promise((resolve) => setTimeout(resolve));
  const texts = () =>
    page.all().map((node) => node.textContent).filter(Boolean);
  return {
    confirmed,
    sent,
    signed,
    texts,
    async press(label: string) {
      const button = page.all().find((node) => node.textContent === label);
      if (!button?.onclick) throw new Error("Missing button");
      await button.onclick({ isTrusted: true });
      expect(texts()).not.toContain("Action failed");
    },
    [Symbol.dispose]: restore,
  };
}

describe("proposalsPanel()", () => {
  // The shell knows none of the plan hashes in these cases.
  const supplied: Installed = {
    instance: hash("a1"),
    planHash: hash("b1"),
    system: true,
  };

  it("shows the action as the target's server describes it", async () => {
    using page = await show([supplied], {
      summary: "Look at the menu\nAction: \u202ewohs",
    });
    const details = [
      "Space: " + bakery,
      'Action: "order"',
      'What the pattern says about it: "Orders loaves for tomorrow."',
      '  "kind": "rye"',
      '  "count": 2',
      'Agent: "agent"',
      "The agent's explanation: " +
      '"Look at the menu\\nAction: \\u{202e}wohs"',
    ].join("\n");
    expect(page.texts()).toEqual([
      "Proposals of your agents",
      "Your agent wants to run an action in " + bakery,
      details,
      "Approve",
      "Reject",
    ]);
    await page.press("Approve");
    expect(page.confirmed).toEqual([details]);
  });

  it("sends an approval that names both plans the person saw", async () => {
    using page = await show([supplied]);
    await page.press("Approve");
    const { settlement } = page.signed[0].user_inputs as typeof proposal;
    expect(page.signed).toMatchObject([{
      plan_hash: supplied.planHash,
      template_hash: supplied.planHash,
      instance: supplied.instance,
      user_inputs: { proposalId: "p1", settlement, plan },
    }]);
    expect(page.sent).toMatchObject([{
      handler: 11,
      clientEventId: settlement,
      instance: supplied.instance,
      planHash: supplied.planHash,
    }]);
  });

  it("asks again when the target has another plan than it showed", async () => {
    let planHash = plan;
    using page = await show([supplied], {}, {
      shop: () => ({ ...shop(), planHash }),
    });
    planHash = hash("c4");
    await page.press("Approve");
    expect(page.sent).toEqual([]);
    expect(page.texts()).toContain(
      "The target changed. Review the proposal again.",
    );
    await page.press("Approve");
    expect(page.signed).toMatchObject([{ user_inputs: { plan: planHash } }]);
  });

  const cannotOpen = "You cannot open the target.";
  const wrongValues = "The action does not take the proposed values.";
  const refusals: {
    name: string;
    reason: string;
    row?: Partial<typeof proposal>;
    targets?: Parameters<typeof show>[2];
  }[] = [
    {
      name: "a target that is not an address",
      reason: "The target is not an address.",
      row: { target: "shop" },
    },
    {
      name: "a target on another server",
      reason: "The target is on another server.",
      row: { target: shopAddress("other") },
    },
    {
      name: "a target that the server does not find",
      reason: cannotOpen,
      targets: { resolved: "notFound" },
    },
    {
      name: "a target that is busy",
      reason: "The target cannot be read now.",
      targets: { resolved: "unavailable" },
    },
    {
      name: "a target whose description is refused",
      reason: cannotOpen,
      targets: {
        shop() {
          throw new RowUnavailable("Request refused");
        },
      },
    },
    {
      name: "an action that the target does not have",
      reason: "The target does not have this action.",
      row: { verb: "bake" },
    },
    {
      name: "an action that the person's role does not allow",
      reason: "Your role in the space does not allow this action.",
      targets: {
        shop() {
          const [order] = shop().exports;
          return { exports: [{ ...order, callable: "doesNotMeet" }] };
        },
      },
    },
    {
      name: "a missing value",
      reason: wrongValues,
      row: { args: '{"kind":"rye"}' },
    },
    {
      name: "a value that the action does not take",
      reason: wrongValues,
      row: { args: '{"kind":"rye","count":2,"price":1}' },
    },
    {
      name: "values that are not a record",
      reason: wrongValues,
      row: { args: "rye" },
    },
  ];
  for (const { name, reason, row, targets } of refusals) {
    it("offers only a rejection for " + name, async () => {
      using page = await show([supplied], row, targets);
      const [, title, details, ...buttons] = page.texts();
      expect(title).toBe("Your agent wants to run an action");
      expect(details.split("\n")[0]).toBe(reason);
      expect(buttons).toEqual(["Reject"]);
      await page.press("Reject");
      expect(page.sent).toMatchObject([{ handler: 12 }]);
    });
  }

  it("withdraws an approval that can still be used", async () => {
    const settlement = hash("d1");
    const decidedAt = Math.floor(Date.now() / 1000) - 1;
    using page = await show([supplied], {
      status: "approved",
      settlement,
      decidedAt,
      plan,
    });
    expect(page.texts()).not.toContain("Approve");
    expect(page.texts()).toContain(
      "Approved " + new Date(decidedAt * 1000).toLocaleString(),
    );
    await page.press("Cancel approval");
    expect(page.signed).toMatchObject([{
      user_inputs: { proposalId: "p1", settlement },
    }]);
    expect(page.sent).toMatchObject([{ handler: 13 }]);
    // The server would take the approval's ID as a retry of the approval.
    expect(page.sent[0].clientEventId).not.toBe(settlement);
  });

  it("no longer shows an approval after the retry window", async () => {
    using page = await show([supplied], {
      status: "approved",
      settlement: hash("d1"),
      decidedAt: Math.floor(Date.now() / 1000) - 24 * 60 * 60,
    });
    expect(page.texts()).toEqual([]);
  });

  it("decides in an earlier release without the later fields", async () => {
    using page = await show([{ ...supplied, earlier: true }]);
    await page.press("Approve");
    expect(Object.keys(page.signed[0].user_inputs as object)).toEqual([
      "proposalId",
      "settlement",
    ]);
    expect(page.sent).toMatchObject([{ handler: 11 }]);
  });

  it("numbers the arguments as the release does", async () => {
    using page = await show([{
      ...supplied,
      inputs: ["settlement", "proposalId"],
    }]);
    await page.press("Reject");
    const [{ arguments: args, clientEventId }] = page.sent;
    expect(args).toEqual(spaceArguments(
      new Map([
        [0, { kind: "text", value: clientEventId }],
        [1, { kind: "text", value: proposal.proposalId }],
      ]),
    ));
  });

  for (
    const [taken, installed] of [
      ["an unknown argument", {
        inputs: ["note", "proposalId", "settlement"],
      }],
      ["fewer arguments", { inputs: ["proposalId"] }],
      ["arguments that are not text", { inputType: "number" }],
    ] as const
  ) {
    it(`offers no decision that takes ${taken}`, async () => {
      using page = await show([{ ...supplied, ...installed }]);
      expect(page.texts()).toContain("Proposals of your agents");
      expect(page.texts()).not.toContain("Approve");
      expect(page.texts()).not.toContain("Reject");
    });
  }

  it("shows nothing of a pattern with another lineage", async () => {
    using page = await show([{ ...supplied, lineage: hash("c1") }]);
    expect(page.texts()).toEqual([]);
  });

  it("offers no decision in a pattern that the server does not supply", async () => {
    using page = await show([{
      instance: hash("a2"),
      planHash: hash("b2"),
    }]);
    expect(page.texts()).toEqual(["Proposals unavailable"]);
  });

  it("finds the server's pattern behind others of its lineage", async () => {
    using page = await show([
      { instance: hash("a2"), planHash: hash("b2") },
      { instance: hash("a3"), planHash: hash("b3"), removed: true },
      supplied,
    ]);
    await page.press("Reject");
    expect(page.sent).toMatchObject([{
      handler: 12,
      instance: supplied.instance,
      planHash: supplied.planHash,
    }]);
  });
});
