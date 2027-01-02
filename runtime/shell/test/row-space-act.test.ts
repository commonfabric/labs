import { expect } from "@std/expect";

import type { ResultValue } from "@commonfabric/client/protocol";
import { FrameReader, spaceVerbs } from "@commonfabric/client/protocol";
import {
  type DeviceConnection,
  type DeviceIdentity,
  didFromDigest,
  newSpace,
  spaceDigest,
} from "@commonfabric/lib-shell/row";
import { describe, it } from "@commonfabric/test-support/test";

import type { PersonalDirectory } from "../src/row/directory.ts";
import {
  endDismissal,
  reconcileMembership,
  resumeInterrupted,
  resumeSpaceAct,
} from "../src/row/space-act.ts";
import { membershipTarget } from "../src/row/membership.ts";
import { installGlobals } from "./browser-globals.ts";

const principal = didFromDigest(new Uint8Array(32).fill(1));
const did = didFromDigest(new Uint8Array(32).fill(2));
const instance = "03".repeat(32);
const membership = "04".repeat(16);
const runId = "05".repeat(32);
const planHash = "06".repeat(32);

/** Handler of the verb that a control names for its result. */
const told = 9;
const root = `cf://shell.invalid/${did}/~root`;
const proposal = JSON.stringify({
  act: "leave",
  origin: { address: root, instance, planHash, verb: "left" },
  did,
  subject: principal,
  role: "writer",
  membership,
});

type Node = {
  textContent: string;
  children: Node[];
  onclick?: (event: { isTrusted: boolean }) => Promise<void>;
};

type Runs = Awaited<ReturnType<PersonalDirectory["pending"]>>;
type Outcome = { kind: string; minted?: { id: string }[] };

/**
 * One person with one space, whose Leave was interrupted. The person is a
 * member while `entry` is set. Home and the space answer a repeated event with
 * the outcome that they recorded for it.
 */
function interruptedLeave() {
  const state = {
    entry: membership as string | undefined,
    reachable: true,
    unavailable: false,
    /** Whether the space refuses a leave, as for its last owner. */
    refuses: false,
    /** Whether the verb that a control names for its result can be reached. */
    listening: true,
    /** Whether the pattern still has that verb in the space itself. */
    hasVerb: false,
    /** The step of Home at which the page goes away. */
    stopsAt: "",
    /** Whether the space leaves every question without an answer. */
    silent: false,
    /** Whether the page goes away before the answer to a leave arrives. */
    losesAnswer: false,
    /** Runs before the space answers a leave. */
    onLeave: undefined as (() => Promise<unknown>) | undefined,
    /** Runs while the verb that a control names for its result is at work. */
    onTold: undefined as (() => Promise<unknown>) | undefined,
    spaces: [
      { did, name: "Orders", membershipId: membership, role: "writer" },
    ],
    runs: [] as Runs,
    /** The interrupted actions that Home has not completed. */
    acts: [{ runId, proposal }],
    /** What happened, in order. */
    log: [] as string[],
  };
  const outcomes = new Map<string, Outcome>();
  function once(id: string, act: () => Outcome) {
    const outcome = outcomes.get(id) ?? act();
    outcomes.set(id, outcome);
    return Promise.resolve(outcome);
  }
  const committed = { kind: "committed" };
  const driver = {
    resolve(address: string) {
      if (state.silent) return new Promise(() => {});
      if (!state.reachable) throw new Error("Connection lost");
      if (state.unavailable) return { kind: "unavailable", retryAfterMs: 10 };
      if (address.endsWith("~root") && !state.hasVerb) {
        return { kind: "notFound" };
      }
      // Nobody outside a space learns whether it exists.
      return state.entry
        ? {
          kind: "found",
          space: spaceDigest(did),
          entity: instance,
          target: { kind: "instance" },
        }
        : { kind: "notFound" };
    },
    read() {
      const values: [number, ResultValue][] = [
        [1, { kind: "enum", value: 2 }],
        [2, { kind: "bool", value: true }],
        [3, { kind: "bytes", value: Uint8Array.fromHex(state.entry!) }],
      ];
      const fields = new Map(values.map(([id, value]) => [id, { value }]));
      return {
        hasMore: false,
        edits: [{ kind: "place", id: "me" }, {
          kind: "update",
          id: "me",
          fields,
        }],
      };
    },
    describe: () => ({
      planHash,
      exports: [{
        kind: "verb",
        name: "left",
        id: told,
        event: { kind: "record", fields: [] },
      }],
    }),
    event: (handler: number, _args: unknown, id: string) => ({ handler, id }),
    async invoke({ handler, id }: { handler: number; id: string }) {
      await (handler === told ? state.onTold : state.onLeave)?.();
      return await once(id, () => {
        if (handler === told) {
          state.log.push(state.entry ? "told as a member" : "told too late");
          return committed;
        }
        expect(handler).toBe(spaceVerbs.leave);
        if (state.refuses) return { kind: "refused" };
        state.log.push("left");
        state.entry = undefined;
        if (state.losesAnswer) state.reachable = false;
        return committed;
      });
    },
  };
  const outside = {
    resolve() {
      if (!state.listening) throw new Error("Connection lost");
      return { kind: "notFound" };
    },
  };
  let count = 0;
  async function begin(
    kind: "join" | "leave",
    membershipId: string,
    eventId: string = crypto.randomUUID(),
  ) {
    stop(kind);
    if (kind === "leave" && state.spaces[0]?.membershipId !== membershipId) {
      throw new Error("Membership changed");
    }
    const { minted } = await once(eventId, () => {
      const id = (++count).toString(16).padStart(64, "0");
      state.runs.push({
        kind,
        did,
        instance,
        membershipId,
        id,
        invitationId: "",
        needsSecret: false,
      });
      return { kind: "committed", minted: [{ id }] };
    });
    const run = state.runs.find((run) => run.id === minted![0]!.id);
    if (!run) throw new Error("Missing run identifier");
    return run.id;
  }
  const end = (run: { id: string }) =>
    state.runs = state.runs.filter(({ id }) => id !== run.id);
  /** Fails as the page's connection does once the page is gone. */
  function stop(step: string) {
    if (state.stopsAt === step) throw new Error("Page closed");
  }
  const steps = new Map<string, Set<string>>();
  const stepsOf = (run: string) => {
    if (!steps.has(run)) steps.set(run, new Set());
    return steps.get(run)!;
  };
  const home = {
    principal,
    spaces: () => Promise.resolve([...state.spaces]),
    pending: () => Promise.resolve([...state.runs]),
    pendingSpaceActs: () => Promise.resolve([...state.acts]),
    receipts: (run: string) => Promise.resolve(new Set(stepsOf(run))),
    acknowledge(run: string, step: string) {
      stepsOf(run).add(step);
      if (step === "complete") {
        state.acts = state.acts.filter((act) => act.runId !== run);
      }
      return Promise.resolve(committed);
    },
    leave: (_did: string, _instance: string, id: string, event?: string) =>
      begin("leave", id, event),
    join: () => begin("join", state.spaces[0]?.membershipId ?? ""),
    remove: (run: Runs[number], id: string) => {
      stop("remove");
      return once(id, () => {
        state.spaces = state.spaces.filter((space) =>
          space.membershipId !== run.membershipId
        );
        end(run);
        return committed;
      });
    },
    record: (
      run: Runs[number],
      { membershipId, role }: { membershipId: string; role: string },
      id: string,
    ) => {
      stop("record");
      return once(id, () => {
        const name = state.spaces[0]?.name ?? "";
        state.spaces = [{ did, name, membershipId, role }];
        end(run);
        return committed;
      });
    },
    rename(_did: string, name: string) {
      state.spaces[0]!.name = name;
      return Promise.resolve(committed);
    },
  } as unknown as PersonalDirectory;
  const device = {
    principal,
    reviewBatch() {
      state.log.push("asked again");
      return [];
    },
  } as unknown as DeviceIdentity;
  const connect = (target: string) =>
    Promise.resolve(
      {
        driver: target === did ? driver : outside,
      } as unknown as DeviceConnection,
    );

  const window = {};
  function createElement() {
    const node = {
      textContent: "",
      isConnected: true,
      children: [] as Node[],
      parent: undefined as { children: Node[] } | undefined,
      append(...children: (Node & { parent?: unknown })[]) {
        for (const child of children) child.parent = node;
        node.children = node.children.concat(children);
      },
      remove() {
        const { parent } = node;
        if (parent) parent.children = parent.children.filter((c) => c !== node);
      },
    };
    return node;
  }
  const restore = installGlobals({
    self: window,
    top: window,
    location: { host: "shell.invalid", reload: () => {} },
    document: { createElement },
  });
  let messages = createElement();
  return {
    state,
    home,
    connect,

    /** Has Home begin to carry out the Leave, as the first attempt did. */
    begin: (attempt = "first attempt") =>
      home.leave(did, instance, membership, attempt),

    /** Opens a page and returns the text of its notices. */
    async open(showActs = true) {
      messages = createElement();
      const { shown } = await resumeInterrupted(
        messages as unknown as HTMLElement,
        device,
        connect,
        home,
        (did, instance) =>
          Promise.resolve(
            membershipTarget(
              driver as unknown as DeviceConnection["driver"],
              principal,
              "shell.invalid",
              did,
              instance,
            ),
          ),
        showActs,
      );
      await shown;
      return messages.children.map((notice) => notice.textContent);
    },

    /** The page that was opened last. */
    page: () => messages,

    /** Presses a button of the only notice, and returns how many remain. */
    async press(label: string, page = messages) {
      const messages = page;
      expect(messages.children).toHaveLength(1);
      const { children } = messages.children[0]!;
      const button = children.findIndex((c) => c.textContent === label);
      await children[button]!.onclick!({ isTrusted: true });
      // A button that fails says why beside itself.
      expect(children[button + 1]?.textContent ?? "").toBe("");
      return messages.children.length;
    },
    [Symbol.dispose]: restore,
  };
}

const notice = `Leaving a space was interrupted · ${did} `;
const listed = [
  { did, name: "Orders", membershipId: membership, role: "writer" },
];

describe("reconcileMembership()", () => {
  it("removes a departed membership without sending another leave", async () => {
    using page = interruptedLeave();
    page.state.acts = [];
    page.state.entry = undefined;
    expect(await reconcileMembership(page.connect, page.home, did)).toBe(true);
    expect(page.state).toMatchObject({ spaces: [], runs: [], log: [] });
  });

  it("keeps a membership on view withdrawal or a connection failure", async () => {
    using page = interruptedLeave();
    expect(await reconcileMembership(page.connect, page.home, did)).toBe(false);
    page.state.reachable = false;
    await expect(reconcileMembership(page.connect, page.home, did)).rejects
      .toThrow();
    expect(page.state).toMatchObject({ spaces: listed, runs: [], log: [] });
  });

  it("keeps the listing while the space is unavailable", async () => {
    using page = interruptedLeave();
    page.state.unavailable = true;
    await expect(reconcileMembership(page.connect, page.home, did)).rejects
      .toThrow("Space unavailable");
    expect(page.state).toMatchObject({ spaces: listed, runs: [], log: [] });
  });

  it("retains the name and new membership after rejoining", async () => {
    using page = interruptedLeave();
    const later = "08".repeat(16);
    page.state.entry = later;
    expect(await reconcileMembership(page.connect, page.home, did)).toBe(true);
    expect(page.state).toMatchObject({
      spaces: [{ ...listed[0], membershipId: later }],
      runs: [],
      log: [],
    });
  });
});

describe("resumeInterrupted()", () => {
  it("finishes a Leave that Home did not begin with one press", async () => {
    using page = interruptedLeave();
    const { state } = page;
    expect(await page.open()).toEqual([notice]);
    expect(state.log).toEqual([]);

    await page.press("Finish leaving");

    expect(state.log).toEqual(["left"]);
    expect(state).toMatchObject({ spaces: [], runs: [], acts: [] });
  });

  it("finishes a Leave that Home began without a notice", async () => {
    using page = interruptedLeave();
    const { state } = page;
    await page.begin();

    expect(await page.open()).toEqual([]);

    expect(state.log).toEqual(["left"]);
    expect(state).toMatchObject({ spaces: [], runs: [], acts: [] });
  });

  for (
    const [name, entry, began] of [
      ["has left", undefined, false],
      ["has left and Home began the Leave", undefined, true],
    ] as const
  ) {
    it(`cleans up without a notice when the person ${name}`, async () => {
      using page = interruptedLeave();
      const { state } = page;
      state.entry = entry;
      if (began) await page.begin();

      expect(await page.open()).toEqual([]);

      expect(state.log).toEqual([]);
      expect(state).toMatchObject({ entry, spaces: [], runs: [], acts: [] });
    });
  }

  it("keeps a later membership and lists it under the name of the space", async () => {
    using page = interruptedLeave();
    const { state } = page;
    const later = "08".repeat(16);
    await page.begin();
    state.entry = later;

    expect(await page.open()).toEqual([]);

    expect(state.log).toEqual([]);
    expect(state).toMatchObject({
      entry: later,
      spaces: [{ ...listed[0], membershipId: later }],
      runs: [],
      acts: [],
    });
  });

  it("finishes the run of Home in a page that shows no actions", async () => {
    using page = interruptedLeave();
    const { state } = page;
    await page.begin();
    expect(await page.open(false)).toEqual([]);
    expect(state.log).toEqual(["left"]);
    expect(state).toMatchObject({ spaces: [], runs: [] });
  });

  it("tells the control in the space before the person leaves", async () => {
    using page = interruptedLeave();
    const { state } = page;
    state.hasVerb = true;
    await page.begin();
    expect(await page.open()).toEqual([]);
    expect(state.log).toEqual(["told as a member", "left"]);
  });

  it("shows one notice for two attempts, and ends both", async () => {
    using page = interruptedLeave();
    const { state } = page;
    state.acts.push({ runId: "0a".repeat(32), proposal });
    await page.begin();
    await page.begin("second attempt");
    state.reachable = false;
    expect(await page.open()).toEqual([notice]);

    expect(await page.press("Dismiss")).toBe(0);

    state.reachable = true;
    expect(await page.open()).toEqual([]);
    expect(state.log).toEqual([]);
    expect(state).toMatchObject({ spaces: listed, runs: [], acts: [] });
  });

  it("ends a run that another tab began after the notice appeared", async () => {
    using page = interruptedLeave();
    const { state } = page;
    expect(await page.open()).toEqual([notice]);
    await page.begin();

    expect(await page.press("Dismiss")).toBe(0);

    expect(await page.open()).toEqual([]);
    expect(state.log).toEqual([]);
    expect(state).toMatchObject({ spaces: listed, runs: [], acts: [] });
  });

  for (const step of ["join", "record"]) {
    it(`never leaves after a dismissal that stops before "${step}"`, async () => {
      using page = interruptedLeave();
      const { state } = page;
      await page.begin();
      state.reachable = false;
      await page.open();
      state.stopsAt = step;
      await expect(page.press("Dismiss")).rejects.toThrow();

      state.stopsAt = "";
      state.reachable = true;
      expect(await page.open()).toEqual([]);
      expect(state.log).toEqual([]);
      expect(state).toMatchObject({
        entry: membership,
        spaces: step === "join" ? [] : [{ ...listed[0], name: "" }],
        runs: [],
        acts: [],
      });
    });
  }

  for (const began of [false, true]) {
    it(`keeps a person in the space who dismisses a Leave that Home ${began ? "began" : "did not begin"}`, async () => {
      using page = interruptedLeave();
      const { state } = page;
      if (began) await page.begin();
      state.reachable = false;
      expect(await page.open()).toEqual([notice]);

      expect(await page.press("Dismiss")).toBe(0);

      state.reachable = true;
      expect(await page.open()).toEqual([]);
      expect(state.log).toEqual([]);
      expect(state).toMatchObject({
        entry: membership,
        spaces: listed,
        runs: [],
        acts: [],
      });
    });
  }

  it("does not carry out a leave that another page dismisses meanwhile", async () => {
    using page = interruptedLeave();
    const { state } = page;
    await page.begin();
    state.reachable = false;
    expect(await page.open()).toEqual([notice]);
    const other = page.page();

    state.reachable = true;
    state.hasVerb = true;
    state.onTold = () => page.press("Dismiss", other);
    expect(await page.open()).toEqual([]);

    expect(state.log).toEqual(["told as a member"]);
    expect(state).toMatchObject({ spaces: listed, runs: [], acts: [] });
  });

  for (const controlled of [true, false]) {
    it(`lists no space that the person has left before they dismiss ${controlled ? "the action" : "the run of Home"}`, async () => {
      using page = interruptedLeave();
      const { state } = page;
      if (!controlled) state.acts = [];
      await page.begin();
      state.losesAnswer = true;
      expect(await page.open()).toHaveLength(1);
      expect(state.log).toEqual(["left"]);

      state.reachable = true;
      expect(await page.press("Dismiss")).toBe(0);
      // The answer of the space arrives after the notice has gone.
      await new Promise((resolve) => setTimeout(resolve));

      expect(state).toMatchObject({ spaces: [], runs: [], acts: [] });
    });

    it(`dismisses ${controlled ? "the action" : "the run of Home"} when the space never answers`, async () => {
      using page = interruptedLeave();
      const { state } = page;
      if (!controlled) state.acts = [];
      await page.begin();
      state.reachable = false;
      expect(await page.open()).toHaveLength(1);

      state.silent = true;
      expect(await page.press("Dismiss")).toBe(0);
      expect(state).toMatchObject({ spaces: listed, runs: [], acts: [] });
    });
  }

  it("does not leave later when the person dismisses a leave that waits for its refusal", async () => {
    using page = interruptedLeave();
    const { state } = page;
    await page.begin();
    state.refuses = true;
    expect(await page.open()).toEqual([notice]);

    // The space repeats its refusal, and would admit a new request.
    state.refuses = false;
    state.onLeave = async () => {
      state.onLeave = undefined;
      expect(await page.press("Dismiss")).toBe(0);
    };
    await expect(page.press("Finish leaving")).rejects.toThrow();
    expect(state).toMatchObject({ spaces: listed, runs: [], acts: [] });

    expect(await page.open()).toEqual([]);
    expect(state.log).toEqual([]);
    expect(state).toMatchObject({ entry: membership, spaces: listed });
  });

  it("does not end a new Leave that begins while an old dismissal goes on", async () => {
    using page = interruptedLeave();
    const { state, home } = page;
    await page.begin();
    state.reachable = false;
    await page.open();
    state.stopsAt = "remove";
    await expect(page.press("Dismiss")).rejects.toThrow();
    state.stopsAt = "";

    const next = "0a".repeat(32);
    const { pendingSpaceActs } = home;
    let reads = 0;
    home.pendingSpaceActs = async () => {
      const acts = await pendingSpaceActs();
      // The first read looks for notices, and the second one is of this leave.
      if (++reads === 2) {
        await endDismissal(home, { did, membership });
        state.acts.push({ runId: next, proposal });
      }
      return acts;
    };
    await page.open();
    expect(state.acts).toMatchObject([{ runId: next }]);
    expect(await home.receipts(next)).toEqual(new Set());
  });

  it("does not take a new Leave for one that was dismissed before", async () => {
    using page = interruptedLeave();
    const { state, home } = page;
    state.reachable = false;
    await page.begin();
    await page.open();
    state.stopsAt = "remove";
    await expect(page.press("Dismiss")).rejects.toThrow();
    state.stopsAt = "";

    await endDismissal(home, { did, membership });
    state.acts.push({ runId: "0a".repeat(32), proposal });
    await page.begin("second attempt");
    expect(await page.open()).toEqual([notice]);

    state.reachable = true;
    expect(await page.open()).toEqual([]);
    expect(state.log).toEqual(["left"]);
    expect(state).toMatchObject({ spaces: [], runs: [], acts: [] });
  });

  for (const showActs of [true, false]) {
    it(`never leaves after a dismissal that stopped before Home ended the run, in a page that shows ${showActs ? "" : "no "}actions`, async () => {
      using page = interruptedLeave();
      const { state } = page;
      await page.begin();
      await page.begin("second attempt");
      state.reachable = false;
      await page.open();
      state.stopsAt = "remove";
      await expect(page.press("Dismiss")).rejects.toThrow();

      state.stopsAt = "";
      state.reachable = true;
      expect(await page.open(showActs)).toEqual([]);
      expect(state.log).toEqual([]);
      expect(await page.open()).toEqual([]);
      expect(state.log).toEqual([]);
      expect(state).toMatchObject({ spaces: listed, runs: [], acts: [] });
    });
  }

  it("finishes a refused Leave of a space that Home does not list", async () => {
    using page = interruptedLeave();
    const { state } = page;
    state.spaces = [];
    state.refuses = true;
    expect(await page.open()).toEqual([notice]);
    await expect(page.press("Finish leaving")).rejects.toThrow();

    state.refuses = false;
    await page.press("Finish leaving");
    expect(state.log).toEqual(["left"]);
    expect(state.acts).toEqual([]);
  });

  it("finishes a Leave that the space refused before", async () => {
    using page = interruptedLeave();
    const { state } = page;
    await page.begin();
    state.refuses = true;
    expect(await page.open()).toEqual([notice]);

    state.refuses = false;
    await page.press("Finish leaving");

    expect(state.log).toEqual(["left"]);
    expect(state).toMatchObject({ spaces: [], runs: [], acts: [] });
  });

  it("dismisses a leave from the sidebar and keeps the name of the space", async () => {
    using page = interruptedLeave();
    const { state } = page;
    state.acts = [];
    await page.begin();
    state.refuses = true;
    expect(await page.open()).toEqual([
      "leave pending · Error: Leave unconfirmed (refused) ",
    ]);

    expect(await page.press("Dismiss")).toBe(0);

    expect(state).toMatchObject({ spaces: listed, runs: [] });
  });

  it("dismisses an action that it cannot read", async () => {
    using page = interruptedLeave();
    page.state.acts = [{ runId, proposal: "{" }];
    expect(await page.open()).toEqual(["An action was interrupted "]);
    expect(await page.press("Dismiss")).toBe(0);
    expect(page.state.acts).toEqual([]);
  });

  it("keeps a Leave until the result verb in another space can be asked", async () => {
    using page = interruptedLeave();
    const { state } = page;
    const origin = {
      ...JSON.parse(proposal).origin,
      address: `cf://shell.invalid/${principal}/~root`,
    };
    state.entry = undefined;
    state.acts = [{
      runId,
      proposal: JSON.stringify({ ...JSON.parse(proposal), origin }),
    }];
    state.listening = false;

    expect(await page.open()).toEqual([]);
    expect(state.acts).toHaveLength(1);
    expect(state.spaces).toEqual([]);

    state.listening = true;
    expect(await page.open()).toEqual([]);
    expect(state.acts).toEqual([]);
  });
});

const member = didFromDigest(new Uint8Array(32).fill(7));
const lineage = "0b".repeat(32);
const text = { kind: "scalar", name: "string" };
const number = { kind: "scalar", name: "number" };

/** Type of the `texts` that a result verb can ask for. */
const texts = (id: number, value: number) => ({
  kind: "array",
  element: {
    kind: "record",
    fields: [
      { id, name: "id", type: number },
      { id: value, name: "value", type: text },
    ],
  },
});

/** Reads one value of an event as the server does. */
function readArgument(r: FrameReader): unknown {
  const tag = r.u8();
  switch (tag) {
    case 3:
      return r.f64();
    case 4:
      return r.text();
    case 23:
      return { principal: r.text() };
    case 8:
      return r.list(() => readArgument(r));
    case 9:
      return readFields(r);
    case 29:
      return [r.bytes(32).toHex(), r.bytes(32).toHex()];
    default:
      throw new Error("Unexpected tag " + tag);
  }
}

/** Reads the fields of a record, in the order in which they were written. */
const readFields = (r: FrameReader) => r.list(() => [r.u32(), readArgument(r)]);

/**
 * Finishes the creation of a room after a page that did everything except tell
 * the control. Returns the event that the control's verb gets, whose optional
 * fields are `extras`.
 */
async function finishRoom(extras: object[], found = true) {
  const window = {};
  const restore = installGlobals({
    self: window,
    top: window,
    location: { host: "shell.invalid" },
  });
  try {
    const genesis = newSpace(principal, lineage);
    const room = didFromDigest(Uint8Array.fromHex(genesis.space));
    const rows: Record<number, ResultValue[]> = {
      3: [
        { kind: "bytes", value: Uint8Array.fromHex(spaceDigest(member)) },
        { kind: "enum", value: 2 },
      ],
      8: [lineage, planHash].map((hex) => ({
        kind: "bytes",
        value: Uint8Array.fromHex(hex),
      })),
    };
    let asked = 0;
    let event: Uint8Array<ArrayBuffer> | undefined;
    const driver = {
      spaceInstance: () => Promise.resolve(instance),
      resolve(address: string) {
        const space = address.split("/")[3]!;
        // The room is there while it is installed, and can be gone later.
        if (space === room && ++asked > 2 && !found) {
          return { kind: "notFound" };
        }
        return {
          kind: "found",
          space: spaceDigest(space),
          entity: instance,
          target: { kind: "instance" },
        };
      },
      describe: () => ({
        lineage,
        planHash,
        exports: [
          { kind: "rows", id: 3, name: "members" },
          { kind: "rows", id: 8, name: "installed" },
          {
            kind: "verb",
            name: "created",
            id: told,
            event: {
              kind: "record",
              fields: [
                { id: 0, name: "root", type: text },
                {
                  id: 1,
                  name: "subjects",
                  type: {
                    kind: "array",
                    element: {
                      kind: "record",
                      fields: [
                        { id: 0, name: "role", type: text },
                        { id: 1, name: "subject", type: text },
                      ],
                    },
                  },
                },
                ...extras.map((extra) => ({ ...extra, optional: true })),
              ],
            },
          },
        ],
      }),
      read: (view: number) => ({
        hasMore: false,
        edits: [{ kind: "place", id: "row" }, {
          kind: "update",
          id: "row",
          fields: new Map(rows[view]!.map((value, i) => [i + 1, { value }])),
        }],
      }),
      event: (_verb: number, args: Uint8Array<ArrayBuffer>) => event = args,
      invoke: () => Promise.resolve({ kind: "committed" }),
    };
    const done = new Set(["create", "record-space", "offer/" + member]);
    await resumeSpaceAct(
      { principal, reviewBatch: () => [] } as unknown as DeviceIdentity,
      () => Promise.resolve({ driver } as unknown as DeviceConnection),
      {
        principal,
        receipts: () => Promise.resolve(done),
        acknowledge: (_run: string, step: string) =>
          Promise.resolve(done.add(step)),
      } as unknown as PersonalDirectory,
      {
        runId,
        proposal: JSON.stringify({
          act: "create",
          origin: { address: root, instance, planHash, verb: "created" },
          genesis: { ...genesis, createdAtMs: String(genesis.createdAtMs) },
          source: root,
          planHash,
          lineage,
          subjects: [{ subject: member, role: "writer" }],
          bindings: [
            { id: 4, value: "Garden" },
            { id: 5, value: 12 },
            { id: 6, value: "" },
          ],
        }),
      },
    );
    expect(done.has("complete")).toBe(true);
    return {
      fields: readFields(new FrameReader(event!, "payload")),
      known: [
        [0, `cf://shell.invalid/${room}/~root`],
        [1, [[[0, "writer"], [1, member]]]],
      ],
      reference: [genesis.space, instance],
    };
  } finally {
    restore();
  }
}

/**
 * Finishes a change of `member`'s access that the space has made, and that the
 * control has not heard of. Returns the fields of each event that the control's
 * verb gets, whose subject has the type `subject`.
 */
async function finishChange(act: "grant" | "revoke", subject: object) {
  const window = {};
  const restore = installGlobals({
    self: window,
    top: window,
    location: { host: "shell.invalid" },
  });
  try {
    const events: unknown[] = [];
    const driver = {
      resolve: () => ({
        kind: "found",
        space: spaceDigest(did),
        entity: instance,
        target: { kind: "instance" },
      }),
      describe: () => ({
        planHash,
        exports: [{
          kind: "verb",
          name: "changed",
          id: told,
          event: {
            kind: "record",
            fields: [
              { id: 0, name: "role", type: text },
              { id: 1, name: "subject", type: subject },
            ],
          },
        }],
      }),
      event: (_verb: number, args: Uint8Array<ArrayBuffer>) => args,
      invoke(args: Uint8Array<ArrayBuffer>) {
        events.push(readFields(new FrameReader(args, "payload")));
        return Promise.resolve({ kind: "committed" });
      },
    };
    const done = new Set(["change"]);
    await resumeSpaceAct(
      { principal, reviewBatch: () => [] } as unknown as DeviceIdentity,
      () => Promise.resolve({ driver } as unknown as DeviceConnection),
      {
        principal,
        receipts: () => Promise.resolve(done),
        acknowledge: (_run: string, step: string) =>
          Promise.resolve(done.add(step)),
      } as unknown as PersonalDirectory,
      {
        runId,
        proposal: JSON.stringify({
          act,
          origin: { address: root, instance, planHash, verb: "changed" },
          did,
          subject: member,
          role: "reader",
        }),
      },
    );
    expect(done.has("complete")).toBe(true);
    return events;
  } finally {
    restore();
  }
}

describe("resumeSpaceAct()", () => {
  for (const act of ["grant", "revoke"] as const) {
    it(`tells the verb once whose access a finished ${act} changed`, async () => {
      expect(await finishChange(act, text))
        .toEqual([[[0, "reader"], [1, member]]]);
      expect(await finishChange(act, { kind: "scalar", name: "principal" }))
        .toEqual([[[0, "reader"], [1, { principal: member }]]]);
    });
  }

  it("tells the verb the texts that the run gave the new root", async () => {
    const { fields, known } = await finishRoom([
      { id: 2, name: "texts", type: texts(0, 1) },
    ]);
    // The number is not a text, and an empty text is one.
    expect(fields).toEqual([
      ...known,
      [2, [[[0, 4], [1, "Garden"]], [[0, 6], [1, ""]]]],
    ]);
  });

  it("writes the fields that the verb asks for in the order of their numbers", async () => {
    const target = { name: "target", type: { kind: "instance" } };
    const list = [[[0, "Garden"], [1, 4]], [[0, ""], [1, 6]]];
    const before = await finishRoom([
      { id: 2, name: "texts", type: texts(1, 0) },
      { id: 3, ...target },
    ]);
    expect(before.fields).toEqual([
      ...before.known,
      [2, list],
      [3, before.reference],
    ]);

    const after = await finishRoom([
      { id: 2, ...target },
      { id: 3, name: "texts", type: texts(1, 0) },
    ]);
    expect(after.fields).toEqual([
      ...after.known,
      [2, after.reference],
      [3, list],
    ]);
  });

  for (
    const [name, extras] of [
      ["has no such field", []],
      ["asks for a list of another shape", [
        { id: 2, name: "texts", type: { kind: "array", element: text } },
      ]],
      ["asks for fields of other types", [
        {
          id: 2,
          name: "texts",
          type: {
            kind: "array",
            element: {
              kind: "record",
              fields: [
                { id: 0, name: "id", type: text },
                { id: 1, name: "value", type: text },
              ],
            },
          },
        },
      ]],
    ] as const
  ) {
    it(`tells no texts to a verb that ${name}`, async () => {
      const { fields, known } = await finishRoom([...extras]);
      expect(fields).toEqual(known);
    });
  }

  it("does not finish while the verb cannot be given the room that it asks for", async () => {
    await expect(finishRoom([
      { id: 2, name: "target", type: { kind: "instance" } },
    ], false)).rejects.toThrow("Room unavailable");
  });
});
