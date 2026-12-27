/** A list has the same items in each form in which a pattern delivers it. */

import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import {
  listItems,
  type ResultValue,
  type RowColumns,
  type RowEdit,
  type StructuralType,
} from "./mod.ts";

const text = (value: string): ResultValue => ({ kind: "text", value });
const number = (value: number): ResultValue => ({ kind: "number", value });
const scalar = (name: string): StructuralType => ({ kind: "scalar", name });

function field(id: number, name: string, type: StructuralType) {
  return { id, name, optional: false, label: "", type };
}

/** Rows in this order, each with these column values. */
function baseline(
  ...rows: Record<number, ResultValue | undefined>[]
): RowEdit[] {
  return rows.flatMap((columns, at) => [
    { kind: "place", id: String(at), at },
    { kind: "update", id: String(at), fields: row(columns) },
  ]);
}

function row(columns: Record<number, ResultValue | undefined>): RowColumns {
  return new Map(
    Object.entries(columns).map(([id, value]) => [
      Number(id),
      value &&
      {
        field: field(Number(id), "", scalar("")),
        value,
        wrapped: false,
        labels: [],
      },
    ]),
  );
}

function record(at: number, title?: string): ResultValue {
  return {
    kind: "record",
    fields: new Map([
      [0, number(at)],
      ...(title === undefined ? [] : [[1, text(title)] as const]),
    ]),
  };
}

const item: StructuralType = {
  kind: "record",
  fields: [
    field(0, "at", scalar("number")),
    field(1, "title", scalar("string")),
  ],
};
const list = (type: StructuralType): StructuralType => ({
  kind: "record",
  fields: [field(9, "list", type)],
});

describe("listItems()", () => {
  const items = [record(1, "one"), record(2)];

  it("reads one row with an array", () => {
    const rows = baseline({ 9: { kind: "array", items } });
    const array: StructuralType = { kind: "array", element: item };
    expect(listItems("list", list(array), rows)).toEqual(items);
    const optional: StructuralType = { kind: "optional", element: array };
    expect(listItems("list", list(optional), rows)).toEqual(items);
  });

  it("reads a row per item with the item in its only column", () => {
    const rows = baseline({ 9: items[0] }, { 9: items[1] });
    expect(listItems("list", list(item), rows)).toEqual(items);
    // The place decides, not the order of the edits.
    expect(listItems("list", list(item), rows.toReversed())).toEqual(items);
    const titles = baseline({ 9: text("one") });
    expect(listItems("list", list(scalar("string")), titles)).toEqual([
      text("one"),
    ]);
    expect(listItems("list", list(item), [])).toEqual([]);
  });

  it("numbers the columns of an item in the order of their names", () => {
    const columns: StructuralType = {
      kind: "record",
      fields: [
        field(40, "title", scalar("string")),
        field(50, "at", scalar("number")),
      ],
    };
    const rows = baseline(
      { 40: text("one"), 50: number(1) },
      { 40: undefined, 50: number(2) },
    );
    expect(listItems("list", columns, rows)).toEqual(items);
    // UTF-16 units would put the second name first.
    const han = ["\u{FA0E}", "\u{20000}"];
    const fields = han.map((name, id) => field(id, name, scalar("number")));
    expect(
      listItems(
        "list",
        { kind: "record", fields: fields.toReversed() },
        baseline({ 0: number(1), 1: number(2) }),
      ),
    ).toEqual([
      { kind: "record", fields: new Map([[0, number(1)], [1, number(2)]]) },
    ]);
  });

  it("keeps an item with a single field a record", () => {
    const tags: ResultValue = { kind: "array", items: [text("one")] };
    const array: StructuralType = {
      kind: "array",
      element: scalar("string"),
    };
    for (
      const [type, value] of [
        [scalar("string"), text("one")],
        [array, tags],
      ] as const
    ) {
      const item: StructuralType = {
        kind: "record",
        fields: [field(40, "tags", type)],
      };
      expect(listItems("list", item, baseline({ 40: value }))).toEqual([
        { kind: "record", fields: new Map([[0, value]]) },
      ]);
    }
  });

  it("refuses an array that is missing or repeated", () => {
    const array: StructuralType = { kind: "array", element: scalar("number") };
    const one = { 9: { kind: "array", items: [] } } as const;
    for (
      const rows of [baseline(), baseline(one, one), baseline({ 9: undefined })]
    ) {
      expect(() => listItems("list", list(array), rows)).toThrow("one row");
    }
    expect(() => listItems("list", scalar("string"), [])).toThrow(
      "exported list",
    );
  });

  it("says why a list is unavailable", () => {
    const [place, update] = baseline({ 9: text("one") });
    if (update.kind !== "update") throw new Error("Expected an update");
    const column = update.fields.get(9)!;
    const unavailable = {
      ...update,
      fields: new Map([
        [9, { ...column, value: undefined, unavailable: "pending" as const }],
      ]),
    };
    for (const name of ["list", "title"]) {
      expect(() =>
        listItems(name, list(scalar("string")), [place, unavailable])
      ).toThrow("List unavailable: pending");
    }
    expect(() => listItems("list", list(scalar("string")), [place])).toThrow(
      "without columns",
    );
  });
});
