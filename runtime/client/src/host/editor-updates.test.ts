/** Verifies which open editor gets which update of a message. */

import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import type { EditorAddress, EditorUpdate } from "../protocol/mod.ts";
import { sortUpdates, updatesByEditor } from "./editor-updates.ts";

/** The address of the editor that is mounted as this number in its tab. */
const placed = (mount: number, subId = 1) => ({
  subId,
  view: 2,
  hole: 3,
  at: {
    space: "a1".repeat(32),
    instance: "a2".repeat(32),
    path: [],
    planHash: "a3".repeat(32),
    template: 4,
    mount,
  },
});

/** An open editor, which matches its own address alone. */
function open(name: string, address: EditorAddress, mount = 0) {
  const matches = (other: EditorAddress) =>
    other.subId === address.subId && other.at?.mount === address.at?.mount;
  return { editor: { name, matches }, mount: address.at?.mount ?? mount };
}

const snapshot = { kind: "snapshot", version: 4n, text: "Milk" } as const;
const edit = (version: bigint): EditorUpdate => ({
  kind: "edit",
  version,
  changes: [],
});
const carets = { kind: "presence", admitted: true, peers: [] } as const;
const closed = (reason: "limit" | "withheld") =>
  ({ kind: "editorClosed", reason }) as const;

/** The names of the editors with the updates that each one gets. */
function names(
  ...[editors, updates]: Parameters<
    typeof updatesByEditor<ReturnType<typeof open>["editor"]>
  >
) {
  return Array.from(
    updatesByEditor(editors, updates),
    ([{ name }, update]) => [name, update],
  );
}

describe("updatesByEditor()", () => {
  it("gives each editor its own updates of a message in their order", () => {
    const { now, later } = sortUpdates({
      kind: "editors",
      seq: 1n,
      updates: [
        { update: edit(5n), editors: [placed(7)] },
        { update: edit(6n), editors: [placed(6), placed(7), placed(8)] },
      ],
    });
    const editors = [open("first", placed(6)), open("second", placed(7))];
    expect(names(editors, later)).toEqual([
      ["first", edit(6n)],
      ["second", edit(5n)],
      ["second", edit(6n)],
    ]);
    expect(names(editors, now)).toEqual([]);
  });

  it("ignores an update for an editor of another subscription", () => {
    const { later } = sortUpdates({
      kind: "editors",
      seq: 1n,
      updates: [{ update: snapshot, editors: [placed(6, 2)] }],
    });
    expect(names([open("first", placed(6))], later)).toEqual([]);
  });

  it("finds an editor by an address without a mount", () => {
    const address = { subId: 1, view: 2, hole: 3 };
    const message = { seq: 1n, ...address, ...snapshot };
    const { later } = sortUpdates(message);
    const editors = [open("own", address, 9), open("placed", placed(6))];
    expect(names(editors, later)).toEqual([["own", message]]);
  });
});

describe("sortUpdates()", () => {
  it("applies ends and carets at once and texts in turn", () => {
    const { now, later } = sortUpdates({
      kind: "editors",
      seq: 1n,
      updates: [
        { update: edit(5n), editors: [placed(6)] },
        { update: closed("withheld"), editors: [placed(7)] },
        { update: carets, editors: [placed(6)] },
      ],
    });
    const editors = [open("first", placed(6)), open("second", placed(7))];
    expect(names(editors, now)).toEqual([
      ["first", carets],
      ["second", closed("withheld")],
    ]);
    expect(names(editors, later)).toEqual([["first", edit(5n)]]);
  });

  it("closes an editor past the limit after it has the text", () => {
    const { now, later } = sortUpdates({
      kind: "editors",
      seq: 1n,
      updates: [snapshot, closed("limit")].map((update) => ({
        update,
        editors: [placed(6)],
      })),
    });
    const editors = [open("first", placed(6))];
    expect(names(editors, now)).toEqual([]);
    expect(names(editors, later)).toEqual([
      ["first", snapshot],
      ["first", closed("limit")],
    ]);
  });
});
