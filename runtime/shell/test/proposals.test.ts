/**
 * Home decides proposals only in an instance whose plan the server supplies,
 * and shows each action as the target's server describes it.
 */

import { expect } from "@std/expect";
import { stub } from "@std/testing/mock";
import { FakeTime } from "@std/testing/time";

import { formatAddress } from "@commonfabric/client/address";
import {
  type DeviceConnection,
  type DeviceIdentity,
  didFromDigest,
  RowDisconnected,
  SETTLE_BUDGET_MS,
  spaceDigest,
} from "@commonfabric/lib-shell/row";
import {
  type Bytes,
  type EventMessage,
  FrameWriter,
  type ResultValue,
  spaceArguments,
} from "@commonfabric/client/protocol";
import { describe, it } from "@commonfabric/test-support/test";

import { DirectoryBusy, RowUnavailable } from "../../client/src/driver/mod.ts";
import { writeValue } from "../../client/src/protocol/outcome.ts";
import { proposalsPanel } from "../src/row/proposals.ts";
import { installGlobals } from "./browser-globals.ts";

const lineage =
  "51e241fe1c433173f66345bc3cb36b86a3e9ae292d673ada08ac82734337d415";
const column = 2;
const view = 7;
const plan = "c3".repeat(32);
const bakery = didFromDigest(new Uint8Array(32).fill(5));
/** An instance that provides an action to the bakery's shop. */
const provider = "07".repeat(32);
const verbs = [
  { id: 11, name: "approve", inputs: ["plan", "proposalId", "settlement"] },
  { id: 12, name: "reject", inputs: ["proposalId", "settlement"] },
  { id: 13, name: "cancel", inputs: ["proposalId", "settlement"] },
];

function shopAddress(host: string, id = "06".repeat(32)) {
  return formatAddress({
    authority: { host, port: null },
    space: bakery,
    entity: { kind: "row", id: Uint8Array.fromHex(id) },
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

  constructor(readonly tag = "main") {}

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

interface Row {
  args: string;
  decidedAt: number;
  delegate: string;
  plan: string;
  proposalId: string;
  settlement: string;
  status: string;
  summary: string;
  target: string;
  verb: string;
}

const proposal: Row = {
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

/** A first delivery of proposals, or a later frame, as the server encodes it. */
function delivery(
  subId: number,
  home: Installed,
  list: Row[],
  later = false,
) {
  const { instance, planHash } = home;
  const identifiers = new FrameWriter("payload");
  identifiers.u32(subId);
  identifiers.bytes(Uint8Array.fromHex(instance));
  identifiers.bytes(Uint8Array.fromHex(planHash));
  identifiers.u32(view);
  identifiers.bool(false);
  const items = list.map((row): ResultValue => ({
    kind: "record",
    fields: new Map(
      fieldNames(home).map((name, id) => {
        const value = row[name as keyof Row];
        return [
          id,
          typeof value === "number"
            ? { kind: "number", value }
            : { kind: "text", value },
        ];
      }),
    ),
  }));
  const rows = new FrameWriter("payload");
  if (later) {
    rows.u32(1); // one confirmed projection
    rows.u8(3);
  } else rows.u32(0); // no prediction rows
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
  writeValue(rows, { kind: "array", items });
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

/** The fields that hold a number, unless a release has another type. */
const numbers = ["count", "decidedAt"];

/** A record type. A name that ends with "?" is optional. */
function record(names: readonly string[], type = "string") {
  return {
    kind: "record",
    fields: names.map((name, id) => ({
      id,
      name: name.replace("?", ""),
      optional: name.endsWith("?"),
      type: { kind: "scalar", name: numbers.includes(name) ? "number" : type },
    })),
  };
}

/** Declares that an instance releases a title, which `text` holds here. */
function titled(text: string) {
  return {
    kind: "title",
    name: text,
    id: 20,
    parameters: [],
    rows: record(["title"]),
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

/** Lets the bakery's action take other values. */
function taking(event: object): Targets {
  const [order] = shop().exports;
  return { shop: () => ({ ...shop(), exports: [{ ...order, event }] }) };
}

/** How the bakery's server answers. */
interface Targets {
  /** Delays or refuses a further session. */
  open?: () => Promise<void>;

  /** Answers instead of a resolved instance, or ends the session. */
  resolve?: (address: string, end: () => void) => unknown;
  shop?: (instance: string) => object;

  /** Gives the title of the space, if its root has one. */
  title?: () => string;
}

/** The result for an address that names an instance. */
function found(entity = "shop", canonical = shopAddress("host")) {
  return {
    kind: "found",
    space: "bakery",
    entity,
    canonical,
    target: { kind: "instance" },
  };
}

/** Shows proposals in Home for the listed instances. */
async function show(
  installed: Installed[],
  rows: Partial<Row> | Partial<Row>[] = {},
  targets: Targets = {},
) {
  const signed: Record<string, unknown>[] = [];
  const confirmed: string[][] = [];
  const sent: EventMessage[] = [];
  const frames = new Set<(frame: object) => void>();
  const requests = { open: 0, most: 0, resolved: [] as string[] };
  const sessions = { open: 0, opening: 0, mostOpening: 0, all: 0 };
  let list = complete(rows);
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
        ...verbs.filter(({ name }) => !home.earlier || name !== "cancel").map((
          { inputs, ...verb },
        ) => ({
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
  const describeTarget = (instance: string) =>
    instance === "root"
      ? { exports: [titled(targets.title!())] }
      : (targets.shop ?? shop)(instance);
  /** Opens a session that answers one request about a target at a time. */
  async function open() {
    sessions.mostOpening = Math.max(sessions.mostOpening, ++sessions.opening);
    try {
      await (targets.open?.() ?? Promise.resolve());
    } finally {
      sessions.opening--;
    }
    sessions.all++;
    sessions.open++;
    const ended = Promise.withResolvers<never>();
    ended.promise.catch(() => {});
    let live = true;
    const close = () => {
      if (live) sessions.open--;
      live = false;
      ended.reject(new RowDisconnected("Row session closed"));
    };
    let asking = false;
    /** Counts the request until it is answered or the session ends. */
    async function counted(answer: () => unknown) {
      if (asking) throw new Error("Another request is not answered yet");
      asking = true;
      requests.most = Math.max(requests.most, ++requests.open);
      try {
        await Promise.resolve();
        return await Promise.race([ended.promise, live && answer()]);
      } finally {
        requests.open--;
        asking = false;
      }
    }
    const driver = {
      resolve: (address: string) =>
        counted(() => {
          if (address.endsWith("/~root")) {
            return targets.title === undefined
              ? { kind: "notFound" }
              : { ...found("root"), space: spaceDigest(bakery) };
          }
          requests.resolved.push(address);
          return targets.resolve ? targets.resolve(address, close) : found();
        }),
      describe: (instance: string) => counted(() => describeTarget(instance)),
      read: (id: number, _: unknown, api: object) =>
        counted(() => {
          const { exports } = api as { exports: ReturnType<typeof titled>[] };
          const { name } = exports.find((e) => e.id === id)!;
          const value = { kind: "text", value: name };
          return {
            edits: [
              { kind: "update", id: "r", fields: new Map([[0, { value }]]) },
              { kind: "place", id: "r", at: 0 },
            ],
          };
        }),
    };
    return { driver, socket: { close } } as unknown as DeviceConnection;
  }
  // This session is never asked about a target, whose server can end it.
  const driver = {
    spaceInstance: () => Promise.resolve("space"),
    describe: async (instance: string) =>
      await (instance === "space" ? {} : describeHome(instance)),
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
      Promise.resolve(delivery(subId, find(options.instance), list)),
    onFrame(listener: (frame: object) => void) {
      frames.add(listener);
      return () => frames.delete(listener);
    },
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
          decision: {
            title: string;
            values: Record<string, string>;
            details: { label: string; values: string[] }[];
          };
        } & Record<string, unknown>;
      const payload = {
        ...review,
        user_inputs: decision.values,
        gesture_time: 1,
      };
      signed.push(payload);
      confirmed.push([
        decision.title,
        ...decision.details.flatMap(({ label, values }) => [label, ...values]),
      ]);
      return { payload: JSON.stringify(payload) };
    },
  };
  const restore = installGlobals({
    document: { createElement: (tag: string) => new FakeElement(tag) },
    location: { host: "host" },
  });
  const page = new FakeElement();
  const socket = new EventTarget();
  const drawing = new AbortController();
  await proposalsPanel(
    page as unknown as HTMLElement,
    device as unknown as DeviceIdentity,
    { driver, socket } as unknown as DeviceConnection,
    open,
    drawing.signal,
  );
  const texts = (within = page) =>
    within.all().map((node) => node.textContent).filter(Boolean);
  const cards = () => page.all().filter((node) => node.tag === "article");
  return {
    cards: () => cards().map((card) => texts(card)),
    confirmed,
    page,
    requests,
    sent,
    sessions,
    signed,
    texts: () => texts(),

    /** Ends Home's connection. */
    disconnect() {
      socket.dispatchEvent(new Event("close"));
    },

    /** Shows something else in place of Home. */
    leave() {
      drawing.abort();
    },

    /** Changes what the server has, without a delivery. */
    change(rows: Partial<Row> | Partial<Row>[]) {
      list = complete(rows);
    },

    /** Sends what the server has to the page. */
    deliver() {
      for (const listener of frames) {
        const { rows: delta, ...frame } = delivery(
          0x7fff_fff0,
          installed.find((item) => item.system)!,
          list,
          true,
        );
        const { subId, positions } = frame;
        listener({
          ...frame,
          kind: "frame",
          deltas: [{ subId, positions, delta }],
        });
      }
    },

    /** Presses the first button with this label, which reports `message`. */
    async press(label: string, message = "") {
      const nodes = page.all();
      const at = nodes.findIndex((node) => node.textContent === label);
      const button = nodes[at];
      if (!button?.onclick) throw new Error("Missing button");
      const status = nodes[at + 1];
      expect(status.tag).toBe("output");
      await button.onclick({ isTrusted: true });
      expect(status.textContent).toBe(message);
    },
    [Symbol.dispose]: restore,
  };
}

function complete(rows: Partial<Row> | Partial<Row>[]): Row[] {
  return [rows].flat().map((row) => ({ ...proposal, ...row }));
}

/** Lets every request that has an answer continue. */
function settled() {
  return new Promise((resolve) => setTimeout(resolve));
}

/** Shows proposals, and waits until the targets have answered. */
async function showRead(...args: Parameters<typeof show>) {
  const page = await show(...args);
  await settled();
  return page;
}

describe("proposalsPanel()", () => {
  // The shell knows none of the plan hashes in these cases.
  const supplied: Installed = {
    instance: hash("a1"),
    planHash: hash("b1"),
    system: true,
  };

  const heading = "Proposals of your agents";
  const wants = "Your agent wants to run an action";
  const approvedTitle = "You approved an action for your agent";
  const notRead = "The target has not been read yet.";
  const cannotRead = "The target cannot be read now.";

  it("shows the action as the target's server describes it", async () => {
    using page = await showRead([supplied], { summary: "Look at the menu" }, {
      title: () => "Bakery",
      shop: () => ({ ...shop(), exports: [...shop().exports, titled("Team")] }),
    });
    const details = [
      ...["Space", '"Bakery"', bakery],
      ...["Runs on", '"Team"', shopAddress("host")],
      ...["Action", '"order"'],
      "What the pattern says about the action",
      '"Orders loaves for tomorrow."',
      ...["Values", '"kind": "rye"', '"count": 2'],
      ...["Proposed by the agent", '"agent"'],
      ...["Summary in the proposal", '"Look at the menu"'],
    ];
    expect(page.texts()).toEqual([
      heading,
      wants,
      ...details,
      "Reject",
      "Approve",
    ]);
    await page.press("Approve");
    expect(page.confirmed).toEqual([["Approve: " + wants, ...details]]);
  });

  it("draws each value alone and escapes what leaves no mark", async () => {
    const line = "Action: " + '"cancel"';
    using page = await showRead([supplied], {
      args: JSON.stringify({
        kind: "rye" + " ".repeat(600) + line,
        note: "a\u3164b\u115fc\uffa0d\u034fe\u3000f\u2800g\u202eh\ni",
      }),
    }, taking(record(["kind", "note"])));
    const values = page.page.all().filter((node) => node.tag === "dd")
      .map((node) => node.textContent);
    expect(values).toContain(
      '"kind": "rye ' + "\\u{20}".repeat(599) + 'Action: \\"cancel\\""',
    );
    expect(values).toContain(
      '"note": "a\\u{3164}b\\u{115f}c\\u{ffa0}d\\u{34f}e\\u{3000}f' +
        '\\u{2800}g\\u{202e}h\\ni"',
    );
  });

  it("shows a number as it is stored", async () => {
    const { fields } = record(["count", "loaves"]);
    const [count, loaves] = fields;
    const type = { kind: "array", element: count.type };
    const event = { kind: "record", fields: [count, { ...loaves, type }] };
    using page = await showRead([supplied], {
      args: '{"count":1e2,"loaves":[9007199254740993,-0]}',
    }, taking(event));
    expect(page.texts()).toContain('"count": 1e2');
    expect(page.texts()).toContain('"loaves": [9007199254740993,-0]');
  });

  it("names an optional value that the proposal leaves out", async () => {
    const event = record(["kind", "count", "note?"]);
    using page = await showRead([supplied], {}, taking(event));
    expect(page.texts()).toContain('"note" not set');
    expect(page.texts()).toContain("Approve");
  });

  it("tells two instances of one pattern apart", async () => {
    const boards = [["0a", "Team"], ["0b", "Archive"]].map(([id, title]) => ({
      title,
      address: shopAddress("host", id.repeat(32)),
    }));
    using page = await showRead(
      [supplied],
      boards.map(({ address }, i) => ({
        proposalId: "p" + i,
        target: address,
      })),
      {
        resolve: (address) => found(address, address),
        shop(instance) {
          const { title } = boards.find((b) => b.address === instance)!;
          return { ...shop(), exports: [...shop().exports, titled(title)] };
        },
      },
    );
    expect(
      page.cards().map((card) =>
        card.slice(card.indexOf("Runs on")).slice(1, 3)
      ),
    ).toEqual(boards.map(({ title, address }) => [`"${title}"`, address]));
  });

  it("approves the plan of the instance that provides the action", async () => {
    using page = await showRead([supplied], {}, {
      shop() {
        const [order] = shop().exports;
        const origin = { instance: provider, planHash: hash("c5") };
        return { ...shop(), exports: [{ ...order, origin }] };
      },
    });
    const texts = page.texts();
    const address = texts.indexOf("Target") + 1;
    expect(texts.slice(address, address + 3)).toEqual([
      shopAddress("host"),
      ...["Runs on", shopAddress("host", provider)],
    ]);
    await page.press("Approve");
    expect(page.signed).toMatchObject([{ user_inputs: { plan: hash("c5") } }]);
  });

  it("sends an approval that names both plans the person saw", async () => {
    using page = await showRead([supplied]);
    await page.press("Approve");
    const { settlement } = page.signed[0].user_inputs as Row;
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

  describe("with a target that changes before the approval", () => {
    const changed = "The target changed. Review the proposal again.";

    it("asks again for another plan", async () => {
      let planHash = plan;
      using page = await showRead([supplied], {}, {
        shop: () => ({ ...shop(), planHash }),
      });
      planHash = hash("c4");
      await page.press("Approve");
      expect(page.sent).toEqual([]);
      expect(page.texts()).toContain(changed);
      await page.press("Approve");
      expect(page.signed).toMatchObject([{ user_inputs: { plan: planHash } }]);
      expect(page.sent.length).toBe(1);
    });

    it("asks again for another description under the same plan", async () => {
      let description = "Orders loaves for tomorrow.";
      using page = await showRead([supplied], {}, {
        shop() {
          const [order] = shop().exports;
          return { ...shop(), exports: [{ ...order, description }] };
        },
      });
      description = "Orders loaves for every day.";
      await page.press("Approve");
      expect(page.sent).toEqual([]);
      expect(page.texts()).toContain(changed);
      expect(page.texts()).toContain(JSON.stringify(description));
    });

    it("asks again when the name has another instance", async () => {
      let id = "06".repeat(32);
      using page = await showRead([supplied], {}, {
        resolve: () => found(id, shopAddress("host", id)),
      });
      id = "0a".repeat(32);
      await page.press("Approve");
      expect(page.sent).toEqual([]);
      expect(page.texts()).toContain(changed);
      expect(page.texts()).toContain(shopAddress("host", id));
    });

    it("shows another title in the confirmation", async () => {
      let title = "Bakery";
      using page = await showRead([supplied], {}, { title: () => title });
      title = "Closed bakery";
      await page.press("Approve");
      expect(page.sent.length).toBe(1);
      expect(page.confirmed[0]).toContain('"Closed bakery"');
      expect(page.texts()).toContain('"Closed bakery"');
      expect(page.texts()).not.toContain('"Bakery"');
    });

    it("sends nothing when the target ends the session", async () => {
      let ends = false;
      using page = await showRead([supplied], {}, {
        resolve(_, end) {
          if (ends) end();
          return found();
        },
      });
      ends = true;
      await page.press("Approve", cannotRead);
      expect(page.sent).toEqual([]);
      ends = false;
      await page.press("Approve");
      expect(page.sent.length).toBe(1);
      expect(page.sessions.open).toBe(0);
    });

    it("keeps the approval available while the server is busy", async () => {
      using time = new FakeTime();
      let busy = false;
      const showing = show([supplied], {}, {
        resolve() {
          if (busy) throw new DirectoryBusy();
          return found();
        },
      });
      using page = await showing;
      await time.runMicrotasks();
      busy = true;
      const pressed = page.press("Approve", cannotRead);
      await time.tickAsync(SETTLE_BUDGET_MS);
      await pressed;
      expect(page.sent).toEqual([]);
      busy = false;
      await page.press("Approve");
      expect(page.sent.length).toBe(1);
    });
  });

  it("sends nothing for a proposal that changed on the server", async () => {
    using page = await showRead([supplied]);
    page.change({ status: "rejected", settlement: hash("d1") });
    await page.press("Approve", "Proposal changed");
    await page.press("Reject", "Proposal changed");
    expect(page.signed).toEqual([]);
    expect(page.sent).toEqual([]);
  });

  describe("with many proposals", () => {
    const slow = shopAddress("host", "0f".repeat(32));
    const many = Array.from({ length: 40 }, (_, i) => ({
      proposalId: "p" + i,
      summary: "Order " + i,
      target: i === 1 ? slow : proposal.target,
    }));

    it("reads four targets at a time and waits for none", async () => {
      const answer = Promise.withResolvers<void>();
      using page = await showRead([supplied], many, {
        async resolve(address) {
          await (address === slow ? new Promise(() => {}) : answer.promise);
          return found();
        },
      });
      // Every proposal can be refused before any target has answered.
      expect(page.cards().length).toBe(40);
      for (const card of page.cards()) {
        expect(card).toContain(notRead);
        expect(card).toContain("Reject");
        expect(card).not.toContain("Approve");
      }
      expect(page.requests.open).toBe(4);
      answer.resolve();
      await settled();
      expect(page.requests).toMatchObject({ open: 1, most: 4 });
      expect(page.sessions).toMatchObject({ open: 1, all: 4, mostOpening: 1 });
      const unread = page.cards().filter((card) => !card.includes("Approve"));
      expect(unread.length).toBe(1);
      expect(unread[0]).toContain('"Order 1"');
      expect(unread[0]).toContain("Reject");
    });

    it("reads the others when a target ends its session", async () => {
      using page = await showRead([supplied], many, {
        resolve(address, end) {
          if (address === slow) end();
          return found();
        },
      });
      expect(page.cards().filter((c) => c.includes("Approve")).length).toBe(39);
      const times = () =>
        page.requests.resolved.filter((address) => address === slow).length;
      expect(page.cards()[1]).toContain(cannotRead);
      expect(page.cards()[1]).toContain("Reject");
      // Only the person asks for the target again.
      page.deliver();
      await settled();
      expect(times()).toBe(1);
      await page.press("Read the target again");
      await settled();
      expect(times()).toBe(2);
      expect(page.cards()[1]).toContain(cannotRead);
      expect(page.sessions.open).toBe(0);
      await page.press("Reject");
      expect(page.sent).toMatchObject([{ handler: 12 }]);
    });

    it("reads the next target once a waiting proposal is gone", async () => {
      const rows = many.slice(0, 5).map((row, i) => ({
        ...row,
        target: i < 4 ? slow : proposal.target,
      }));
      using page = await showRead([supplied], rows, {
        resolve: (address) =>
          address === slow ? new Promise(() => {}) : found(),
      });
      expect(page.cards()[4]).toContain(notRead);
      page.change(rows.slice(1));
      page.deliver();
      await settled();
      expect(page.cards()[3]).toContain("Approve");
      expect(page.requests.open).toBe(3);
      expect(page.sessions.open).toBe(3);
      page.change([]);
      page.deliver();
      await settled();
      expect(page.sessions.open).toBe(0);
    });

    it("ends a session that opens after its proposal is gone", async () => {
      const opened = Promise.withResolvers<void>();
      using page = await showRead([supplied], {}, {
        open: () => opened.promise,
      });
      page.change([]);
      page.deliver();
      opened.resolve();
      await settled();
      expect(page.sessions).toMatchObject({ open: 0, all: 1 });
      expect(page.requests.open).toBe(0);
    });

    it("tries each target once while no session can open", async () => {
      let opens = 0;
      using page = await showRead([supplied], many, {
        open() {
          opens++;
          return Promise.reject(new Error("Session ended (restart)"));
        },
      });
      expect(opens).toBe(40);
      for (const card of page.cards()) expect(card).toContain(cannotRead);
    });

    it("reads only the targets of the latest delivery", async () => {
      const answers: (() => void)[] = [];
      using page = await showRead([supplied], many, {
        resolve: (address) =>
          new Promise((resolve) => answers.push(() => resolve(found()))).then(
            () => found("shop", address),
          ),
      });
      const others = ["0b", "0c"].map((id, i) => ({
        proposalId: "q" + i,
        target: shopAddress("host", id.repeat(32)),
      }));
      // The first proposal stays, and its target is being read.
      page.change([many[0], ...others]);
      page.deliver();
      await settled();
      expect(page.requests.open).toBe(3);
      expect(page.sessions.open).toBe(3);
      expect(page.cards().length).toBe(3);
      while (answers.length) {
        answers.splice(0).forEach((answer) => answer());
        await settled();
      }
      expect(page.requests.resolved.slice(4)).toEqual(
        others.map(({ target }) => target),
      );
      for (const card of page.cards()) expect(card).toContain("Approve");
    });

    it("keeps what it read about an unchanged proposal", async () => {
      using page = await showRead([supplied], many.slice(2, 4));
      expect(page.requests.resolved.length).toBe(2);
      page.change(many.slice(3, 4));
      page.deliver();
      expect(page.cards().length).toBe(1);
      expect(page.cards()[0]).toContain("Approve");
      await settled();
      expect(page.requests.resolved.length).toBe(2);
    });

    for (const [cause, leaves] of [["connection", false], ["page", true]]) {
      it(`ends its sessions with the ${cause}`, async () => {
        const answer = Promise.withResolvers<void>();
        using page = await showRead([supplied], many, {
          resolve: () => answer.promise.then(() => found()),
        });
        expect(page.sessions.open).toBe(4);
        if (leaves) page.leave();
        else page.disconnect();
        await settled();
        expect(page.sessions.open).toBe(0);
        answer.resolve();
        page.change([]);
        page.deliver();
        await settled();
        expect(page.requests.resolved.length).toBe(4);
        expect(page.cards().length).toBe(40);
        await page.press("Read the target again");
        await settled();
        expect(page.sessions).toMatchObject({ open: 0, all: 4 });
      });
    }
  });

  it("ends the session of an approval with the page", async () => {
    let answers = true;
    using page = await showRead([supplied], {}, {
      resolve: () => answers ? found() : new Promise(() => {}),
    });
    answers = false;
    const approval = page.press("Approve", cannotRead);
    await settled();
    expect(page.sessions.open).toBe(1);
    page.leave();
    await approval;
    expect(page.sessions.open).toBe(0);
    expect(page.sent).toEqual([]);
  });

  it("waits while the target's space is not available", async () => {
    using time = new FakeTime();
    let waking = true;
    const showing = show([supplied], {}, {
      resolve: () =>
        waking ? { kind: "unavailable", retryAfterMs: 100 } : found(),
    });
    using page = await showing;
    await time.tickAsync(50);
    expect(page.texts()).toContain(notRead);
    waking = false;
    await time.tickAsync(100);
    await time.runMicrotasks();
    expect(page.texts()).toContain("Approve");
  });

  it("reads a target again that was busy for long", async () => {
    using time = new FakeTime();
    let busy = true;
    const showing = show([supplied], {}, {
      resolve: () => busy ? { kind: "unavailable", retryAfterMs: 0 } : found(),
    });
    using page = await showing;
    await time.tickAsync(SETTLE_BUDGET_MS);
    await time.runMicrotasks();
    expect(page.texts()).toContain(cannotRead);
    expect(page.texts()).toContain("Reject");
    expect(page.texts()).not.toContain("Approve");
    busy = false;
    await page.press("Read the target again");
    await time.runMicrotasks();
    expect(page.texts()).not.toContain("Read the target again");
    expect(page.texts()).toContain("Approve");
  });

  for (
    const [state, Reason] of [
      ["a busy server", DirectoryBusy],
      ["an ended session", RowDisconnected],
    ] as const
  ) {
    it(`does not take ${state} for a space without a title`, async () => {
      let fails = true;
      using page = await showRead([supplied], {}, {
        title() {
          if (fails) throw new Reason();
          return "Bakery";
        },
      });
      expect(page.texts()).toContain(cannotRead);
      fails = false;
      await page.press("Read the target again");
      await settled();
      expect(page.texts()).toContain('"Bakery"');
      expect(page.texts()).toContain("Approve");
    });
  }

  it("reads a target once for two presses", async () => {
    let fails = true;
    using page = await showRead([supplied], {}, {
      resolve() {
        if (fails) throw new RowDisconnected();
        return found();
      },
    });
    const again = page.page.all().find((node) =>
      node.textContent === "Read the target again"
    )!;
    fails = false;
    await again.onclick!({ isTrusted: true });
    await again.onclick!({ isTrusted: true });
    await settled();
    expect(page.requests.resolved.length).toBe(2);
  });

  describe("in a browser that cannot show numbers exactly", () => {
    const reason =
      "This browser cannot show the proposed values exactly. Update it to approve the action.";

    /** Checks the panel while `JSON` lacks a part. */
    async function expectReason() {
      using page = await showRead([supplied]);
      expect(page.texts()).toContain(reason);
      expect(page.texts()).toContain("Reject");
      expect(page.texts()).not.toContain("Approve");
    }

    it("names the browser when it cannot write a number's text", async () => {
      const rawJSON = Object.getOwnPropertyDescriptor(JSON, "rawJSON")!;
      Reflect.deleteProperty(JSON, "rawJSON");
      try {
        await expectReason();
      } finally {
        Object.defineProperty(JSON, "rawJSON", rawJSON);
      }
    });

    it("names the browser when it does not give a number's text", async () => {
      const parse = JSON.parse;
      using _ = stub(
        JSON,
        "parse",
        (text, reviver) =>
          parse(text, reviver && ((key, value) => reviver(key, value))),
      );
      await expectReason();
    });
  });

  const cannotOpen = "You cannot open the target.";
  const wrongValues = "The action does not take the proposed values.";
  const noInstance = "The target address does not name a pattern's instance.";
  const refusals: {
    name: string;
    reason: string;
    row?: Partial<Row>;
    targets?: Targets;
  }[] = [
    {
      name: "a target that is not an address",
      reason: "The target is not an address.",
      row: { target: "shop" },
    },
    {
      name: "a target on another server",
      reason: "This page reads only targets on its own server.",
      row: { target: shopAddress("other") },
    },
    {
      name: "a target that the server does not find",
      reason: cannotOpen,
      targets: { resolve: () => ({ kind: "notFound" }) },
    },
    {
      name: "an address that names the action",
      reason: noInstance,
      row: { target: proposal.target + "/order" },
      targets: { resolve: () => ({ ...found(), target: { kind: "export" } }) },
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
      name: "a value of another type",
      reason: wrongValues,
      row: { args: '{"kind":"rye","count":"2"}' },
    },
    {
      name: "values that are not a record",
      reason: wrongValues,
      row: { args: "rye" },
    },
    {
      name: "a number in place of the values",
      reason: wrongValues,
      row: { args: "2" },
    },
  ];
  for (const { name, reason, row, targets } of refusals) {
    it("offers only a rejection for " + name, async () => {
      using page = await showRead([supplied], row, targets);
      const { args, target, verb } = { ...proposal, ...row };
      const details = [
        reason,
        ...["Proposed target", JSON.stringify(target)],
        ...["Proposed action", JSON.stringify(verb)],
        ...["Proposed values", JSON.stringify(args)],
        ...["Proposed by the agent", '"agent"'],
        ...["Summary in the proposal", '"Order bread"'],
      ];
      expect(page.texts()).toEqual([heading, wants, ...details, "Reject"]);
      await page.press("Reject");
      expect(page.confirmed).toEqual([["Reject: " + wants, ...details]]);
      expect(page.sent).toMatchObject([{ handler: 12 }]);
    });
  }

  describe("with an approved proposal", () => {
    const settlement = hash("d1");
    const approved = { status: "approved", settlement, decidedAt: 1000, plan };

    it("cancels the approval at any later time", async () => {
      using page = await showRead([supplied], approved);
      expect(page.texts().slice(0, 2)).toEqual([heading, approvedTitle]);
      expect(page.texts()).not.toContain("Approve");
      expect(page.texts()).toContain(
        "Approved " + new Date(1_000_000).toLocaleString(),
      );
      await page.press("Cancel approval");
      expect(page.confirmed[0][0]).toBe("Cancel approval: " + approvedTitle);
      expect(page.signed).toMatchObject([{
        user_inputs: { proposalId: "p1", settlement },
      }]);
      expect(page.sent).toMatchObject([{ handler: 13 }]);
      // The server would take the approval's ID as a retry of the approval.
      expect(page.sent[0].clientEventId).not.toBe(settlement);
    });

    it("says when the target has another plan now", async () => {
      const note = "The target's pattern changed after the approval.";
      using page = await showRead([supplied], [
        approved,
        { ...approved, proposalId: "p2", plan: hash("c4") },
        // An earlier release stored neither the plan nor the time.
        { ...approved, proposalId: "p3", plan: "", decidedAt: 0 },
      ]);
      expect(page.cards().map((card) => card.includes(note))).toEqual([
        false,
        true,
        false,
      ]);
      expect(page.cards()[2]).toContain("Approved");
    });

    it("lists it after the proposals that wait for a decision", async () => {
      using page = await showRead([supplied], [
        approved,
        { proposalId: "p2" },
      ]);
      expect(page.cards().map(([title]) => title)).toEqual([
        wants,
        approvedTitle,
      ]);
    });

    it("shows nothing in a release that cannot cancel it", async () => {
      using page = await showRead([{ ...supplied, earlier: true }], approved);
      expect(page.texts()).toEqual([]);
    });
  });

  it("shows no proposal that is decided for good", async () => {
    using page = await showRead(
      [supplied],
      ["rejected", "expired", "canceled"].map((status) => ({
        proposalId: status,
        status,
      })),
    );
    expect(page.texts()).toEqual([]);
  });

  it("decides in an earlier release without the later fields", async () => {
    using page = await showRead([{ ...supplied, earlier: true }]);
    await page.press("Approve");
    expect(Object.keys(page.signed[0].user_inputs as object)).toEqual([
      "proposalId",
      "settlement",
    ]);
    expect(page.sent).toMatchObject([{ handler: 11 }]);
  });

  it("numbers the arguments as the release does", async () => {
    using page = await showRead([{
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
      using page = await showRead([{ ...supplied, ...installed }]);
      expect(page.texts()).toContain("Proposals of your agents");
      expect(page.texts()).not.toContain("Approve");
      expect(page.texts()).not.toContain("Reject");
    });
  }

  it("shows nothing of a pattern with another lineage", async () => {
    using page = await showRead([{ ...supplied, lineage: hash("c1") }]);
    expect(page.texts()).toEqual([]);
  });

  it("offers no decision in a pattern that the server does not supply", async () => {
    using page = await showRead([{
      instance: hash("a2"),
      planHash: hash("b2"),
    }]);
    expect(page.texts()).toEqual(["Proposals unavailable"]);
  });

  it("finds the server's pattern behind others of its lineage", async () => {
    using page = await showRead([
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
