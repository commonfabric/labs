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
import { dismissLeave } from "../src/row/leave.ts";
import { showSpaceAct } from "../src/row/space-act.ts";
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

/** A page of one person with one space. The person is a member while `entry` is set. */
function page(entry: string | undefined, listed = true) {
  const state = {
    entry,
    reachable: true,
    spaces: listed
      ? [{ did, name: "Orders", membershipId: membership, role: "writer" }]
      : [],
    runs: [] as Awaited<ReturnType<PersonalDirectory["pending"]>>,
    /** Steps of the interrupted action that Home has recorded. */
    steps: [] as string[],
    leaves: 0,
    reviews: 0,
    reloads: 0,
  };
  const committed = { kind: "committed" } as const;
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
    event: (handler: number) => ({ handler }),
    invoke({ handler }: { handler: number }) {
      expect(handler).toBe(spaceVerbs.leave);
      state.leaves++;
      state.entry = undefined;
      return committed;
    },
  };
  const begin = (kind: "join" | "leave", membershipId: string) => {
    const id = "07".repeat(32);
    state.runs.push({
      kind,
      did,
      instance,
      membershipId,
      id,
      invitationId: "",
      needsSecret: false,
    });
    return Promise.resolve(id);
  };
  const end = (id: string) => {
    state.runs = state.runs.filter((run) => run.id !== id);
    return Promise.resolve(committed);
  };
  const home = {
    principal,
    spaces: () => Promise.resolve(state.spaces),
    pending: () => Promise.resolve(state.runs),
    receipts: () => Promise.resolve(new Set(state.steps)),
    acknowledge(_run: string, step: string) {
      state.steps.push(step);
      return Promise.resolve(committed);
    },
    leave: () => begin("leave", membership),
    join: () => begin("join", ""),
    remove(run: { id: string }) {
      state.spaces = [];
      return end(run.id);
    },
    record(run: { id: string }, entry: { membershipId: string; role: string }) {
      state.spaces = [{ did, name: "", ...entry }];
      return end(run.id);
    },
  } as unknown as PersonalDirectory;
  const device = {
    principal,
    reviewBatch() {
      state.reviews++;
      return [];
    },
  } as unknown as DeviceIdentity;
  const connect = () =>
    Promise.resolve({ driver } as unknown as DeviceConnection);

  const window = {};
  function createElement() {
    const node = {
      textContent: "",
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
    location: { host: "shell.invalid", reload: () => state.reloads++ },
    document: { createElement },
  });
  const messages = createElement();
  return {
    state,
    home,
    connect,
    messages,
    show: (stored = proposal) =>
      showSpaceAct(
        messages as unknown as HTMLElement,
        device,
        connect,
        home,
        { runId, proposal: stored },
      ),
    press: (label: string) =>
      messages.children[0]!.children.find((c) => c.textContent === label)!
        .onclick!({ isTrusted: true }),
    [Symbol.dispose]: restore,
  };
}

describe("interrupted space actions", () => {
  for (const listed of [true, false]) {
    it(`finishes a Leave without asking again when Home ${listed ? "lists" : "does not list"} the space`, async () => {
      using shown = page(membership, listed);
      const { state, messages } = shown;
      await shown.show();
      expect(messages.children).toHaveLength(1);
      expect(state.leaves).toBe(0);

      await shown.press("Finish leaving");

      expect(state).toMatchObject({
        entry: undefined,
        spaces: [],
        runs: [],
        steps: ["complete"],
        leaves: 1,
        reviews: 0,
        reloads: 1,
      });
    });
  }

  for (
    const [state, entry] of [
      ["has left", undefined],
      ["has joined again since", "08".repeat(16)],
    ] as const
  ) {
    it(`shows no notice of a Leave when the person ${state}`, async () => {
      using shown = page(entry);
      await shown.show();
      expect(shown.messages.children).toEqual([]);
      expect(shown.state).toMatchObject({
        entry,
        steps: ["complete"],
        leaves: 0,
        reviews: 0,
      });
    });
  }

  for (
    const [name, stored, reachable] of [
      ["Leave", proposal, true],
      ["Leave of a space that cannot be reached", proposal, false],
      ["proposal that cannot be read", "{", true],
    ] as const
  ) {
    it(`dismisses a ${name}`, async () => {
      using shown = page(membership);
      const { state, messages } = shown;
      state.reachable = reachable;
      await shown.show(stored);
      await shown.press("Dismiss");
      expect(messages.children).toEqual([]);
      expect(state).toMatchObject({
        entry: membership,
        steps: ["complete"],
        leaves: 0,
        reviews: 0,
      });
    });
  }
});

describe("dismissLeave()", () => {
  it("ends the run and lists a space that the person has not left", async () => {
    using shown = page(membership);
    const { state, home } = shown;
    await home.leave(did, instance, membership);
    const [run] = state.runs;

    await dismissLeave(home, run!, () =>
      Promise.resolve({
        principal,
        did,
        instance,
        me: () => Promise.resolve({ membershipId: membership, role: "writer" }),
        send() {
          throw new Error("Unexpected leave");
        },
      }));

    expect(state.runs).toEqual([]);
    expect(state.spaces).toEqual([
      { did, name: "", membershipId: membership, role: "writer" },
    ]);
  });

  it("ends the run when the space cannot be reached", async () => {
    using shown = page(membership);
    const { state, home } = shown;
    await home.leave(did, instance, membership);
    await dismissLeave(
      home,
      state.runs[0]!,
      () => Promise.reject(new Error("Connection lost")),
    );
    expect(state.runs).toEqual([]);
  });
});
