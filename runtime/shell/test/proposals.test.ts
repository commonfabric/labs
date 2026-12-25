/** Home decides proposals only in an instance whose plan the server supplies. */

import { expect } from "@std/expect";

import type {
  DeviceConnection,
  DeviceIdentity,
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
const verbs = [{ id: 11, name: "approve" }, { id: 12, name: "reject" }];
const proposal = {
  args: "{}",
  category: "bread",
  delegate: "agent",
  proposalId: "p1",
  settlement: "",
  status: "pending",
  summary: "Order rye",
  target: "shop",
  verb: "order",
};

interface Installed {
  instance: string;
  lineage?: string;
  planHash: string;
  system?: true;
  /** The instance is still listed, but the server has none. */
  removed?: true;
  /** The arguments of a decision, for a release with others. */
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

/** The delivery of one pending proposal, as the server encodes it. */
function delivery(subId: number, { instance, planHash }: Installed) {
  const identifiers = new FrameWriter("payload");
  identifiers.u32(subId);
  identifiers.bytes(Uint8Array.fromHex(instance));
  identifiers.bytes(Uint8Array.fromHex(planHash));
  identifiers.u32(view);
  identifiers.bool(false);
  const fields = new Map<number, ResultValue>(
    Object.values(proposal).map((value, id) => [id, { kind: "text", value }]),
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
      type: { kind: "scalar", name: type },
    })),
  };
}

/** Shows Home's proposals for the listed instances. */
async function show(installed: Installed[]) {
  const signed: { plan_hash: string; instance: string }[] = [];
  const sent: EventMessage[] = [];
  const find = (instance?: string) => {
    const found = installed.find((item) => item.instance === instance);
    if (!found) throw new Error("Unknown instance");
    return found;
  };
  const driver = {
    spaceInstance: () => Promise.resolve("space"),
    describe: async (instance: string) => {
      if (instance !== "space" && find(instance).removed) {
        throw new RowUnavailable("Request refused");
      }
      return await Promise.resolve(
        instance === "space" ? {} : {
          ...find(instance),
          exports: [
            {
              kind: "output",
              name: "proposals",
              id: view,
              rows: {
                kind: "record",
                fields: [{
                  id: column,
                  name: "proposals",
                  type: {
                    kind: "array",
                    element: record(Object.keys(proposal)),
                  },
                }],
              },
            },
            ...verbs.map((verb) => ({
              ...verb,
              kind: "verb",
              event: record(
                find(instance).inputs ?? ["proposalId", "settlement"],
                find(instance).inputType,
              ),
              needsPerson: true,
              callable: "meets",
            })),
          ],
        },
      );
    },
    read: () =>
      Promise.resolve({
        edits: installed.flatMap((item, at) => [
          { kind: "place", id: item.instance, at },
          {
            kind: "update",
            id: item.instance,
            fields: new Map(
              [item.instance, item.lineage ?? lineage].map((hex, i) => [
                i + 1,
                { value: { kind: "bytes", value: Uint8Array.fromHex(hex) } },
              ]),
            ),
          },
        ]),
      }),
    subscribe: (subId: number, _: unknown, options: { instance: string }) =>
      Promise.resolve(delivery(subId, find(options.instance))),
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
          decision: { values: Record<string, string> };
          plan_hash: string;
          instance: string;
        } & Record<string, unknown>;
      signed.push(review);
      return {
        payload: JSON.stringify({
          ...review,
          user_inputs: decision.values,
          gesture_time: 1,
        }),
      };
    },
  };
  const restore = installGlobals({
    document: { createElement: () => new FakeElement() },
  });
  try {
    const page = new FakeElement();
    await proposalsPanel(
      page as unknown as HTMLElement,
      device as unknown as DeviceIdentity,
      { driver, socket: new EventTarget() } as unknown as DeviceConnection,
    );
    const texts = () => page.all().map((node) => node.textContent);
    return {
      sent,
      signed,
      texts,
      async press(label: string) {
        const button = page.all().find((node) => node.textContent === label);
        if (!button?.onclick) throw new Error("Missing button");
        await button.onclick({ isTrusted: true });
        expect(texts()).not.toContain("Action failed");
      },
    };
  } finally {
    // The panel creates no element after it is shown.
    restore();
  }
}

describe("proposalsPanel()", () => {
  // The shell knows none of the plan hashes in these cases.
  const supplied: Installed = {
    instance: hash("a1"),
    planHash: hash("b1"),
    system: true,
  };

  it("sends a decision that names the plan the person saw", async () => {
    const page = await show([supplied]);
    expect(page.texts()).toContain("Order rye");
    await page.press("Approve");
    expect(page.signed).toMatchObject([{
      plan_hash: supplied.planHash,
      template_hash: supplied.planHash,
      instance: supplied.instance,
    }]);
    expect(page.sent).toMatchObject([{
      handler: 11,
      instance: supplied.instance,
      planHash: supplied.planHash,
    }]);
  });

  it("numbers the arguments as the release does", async () => {
    const page = await show([{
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
      const page = await show([{ ...supplied, ...installed }]);
      expect(page.texts()).toContain("Order rye");
      expect(page.texts()).not.toContain("Approve");
      expect(page.texts()).not.toContain("Reject");
    });
  }

  it("shows nothing of a pattern with another lineage", async () => {
    const page = await show([{ ...supplied, lineage: hash("c1") }]);
    expect(page.texts().filter(Boolean)).toEqual([]);
  });

  it("offers no decision in a pattern that the server does not supply", async () => {
    const page = await show([{
      instance: hash("a2"),
      planHash: hash("b2"),
    }]);
    expect(page.texts().filter(Boolean)).toEqual(["Proposals unavailable"]);
  });

  it("finds the server's pattern behind others of its lineage", async () => {
    const page = await show([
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
