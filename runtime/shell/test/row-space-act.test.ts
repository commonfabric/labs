import { expect } from "@std/expect";

import type { ResultValue } from "@commonfabric/client/protocol";
import { spaceVerbs } from "@commonfabric/client/protocol";
import {
  type DeviceConnection,
  type DeviceIdentity,
  didFromDigest,
  spaceDigest,
} from "@commonfabric/lib-shell/row";
import { describe, it } from "@commonfabric/test-support/test";

import type { PersonalDirectory } from "../src/row/directory.ts";
import { resumeInterrupted } from "../src/row/space-act.ts";
import { membershipTarget } from "../src/row/membership.ts";
import { installGlobals } from "./browser-globals.ts";

const principal = didFromDigest(new Uint8Array(32).fill(1));
const did = didFromDigest(new Uint8Array(32).fill(2));
const instance = "03".repeat(32);
const membership = "04".repeat(16);
const runId = "05".repeat(32);
const root = `cf://shell.invalid/${did}/~root`;
const proposal = JSON.stringify({
  act: "leave",
  origin: { address: root, instance, planHash: "06".repeat(32), verb: "left" },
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
    /** Whether the space refuses a leave, as for its last owner. */
    refuses: false,
    /** Whether the verb that a control names for its result can be reached. */
    listening: true,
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
      if (!state.reachable) throw new Error("Connection lost");
      // Nobody outside a space learns whether it exists.
      return state.entry && address.endsWith("~space")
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
    event: (handler: number, _args: unknown, id: string) => ({ handler, id }),
    invoke({ handler, id }: { handler: number; id: string }) {
      expect(handler).toBe(spaceVerbs.leave);
      return once(id, () => {
        if (state.refuses) return { kind: "refused" };
        state.log.push("left");
        state.entry = undefined;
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
  const steps = new Set<string>();
  const home = {
    principal,
    spaces: () => Promise.resolve([...state.spaces]),
    pending: () => Promise.resolve([...state.runs]),
    pendingSpaceActs: () => Promise.resolve([...state.acts]),
    receipts: () => Promise.resolve(steps),
    acknowledge(_run: string, step: string) {
      steps.add(step);
      if (step === "complete") state.acts = [];
      return Promise.resolve(committed);
    },
    leave: (_did: string, _instance: string, id: string, event?: string) =>
      begin("leave", id, event),
    join: () => begin("join", state.spaces[0]?.membershipId ?? ""),
    remove: (run: Runs[number], id: string) =>
      once(id, () => {
        state.spaces = state.spaces.filter((space) =>
          space.membershipId !== run.membershipId
        );
        end(run);
        return committed;
      }),
    record: (
      run: Runs[number],
      { membershipId, role }: { membershipId: string; role: string },
      id: string,
    ) =>
      once(id, () => {
        const name = state.spaces[0]?.name ?? "";
        state.spaces = [{ did, name, membershipId, role }];
        end(run);
        return committed;
      }),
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

    /** Has Home begin to carry out the Leave, as the first attempt did. */
    begin: () => home.leave(did, instance, membership, "first attempt"),

    /** Opens a page and returns the text of its notices. */
    async open() {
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
        true,
      );
      await shown;
      return messages.children.map((notice) => notice.textContent);
    },

    /** Presses a button of the only notice, and returns how many remain. */
    async press(label: string) {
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
      ["has joined again since", "08".repeat(16), false],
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
