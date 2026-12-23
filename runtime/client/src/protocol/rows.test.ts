/** A list has the same items in each form in which a pattern delivers it. */

import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import {
  listItems,
  type ResultValue,
  type RowColumns,
  type StructuralType,
} from "./mod.ts";

const text = (value: string): ResultValue => ({ kind: "text", value });
const number = (value: number): ResultValue => ({ kind: "number", value });
const scalar = (name: string): StructuralType => ({ kind: "scalar", name });

function field(id: number, name: string, type: StructuralType) {
  return { id, name, optional: false, label: "", type };
}

/** One row with these column values. */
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
    const rows = [row({ 9: { kind: "array", items } })];
    const array: StructuralType = { kind: "array", element: item };
    expect(listItems("list", list(array), rows)).toEqual(items);
    const optional: StructuralType = { kind: "optional", element: array };
    expect(listItems("list", list(optional), rows)).toEqual(items);
  });

  it("reads a row per item with the item in its only column", () => {
    expect(
      listItems("list", list(item), items.map((value) => row({ 9: value }))),
    )
      .toEqual(items);
    expect(listItems("list", list(scalar("string")), [row({ 9: text("one") })]))
      .toEqual([text("one")]);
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
    const rows = [
      row({ 40: text("one"), 50: number(1) }),
      row({ 40: undefined, 50: number(2) }),
    ];
    expect(listItems("list", columns, rows)).toEqual(items);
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
      expect(listItems("list", item, [row({ 40: value })])).toEqual([
        { kind: "record", fields: new Map([[0, value]]) },
      ]);
    }
  });

  it("refuses an array that is missing or repeated", () => {
    const array: StructuralType = { kind: "array", element: scalar("number") };
    const one = row({ 9: { kind: "array", items: [] } });
    for (const rows of [[], [one, one], [row({ 9: undefined })]]) {
      expect(() => listItems("list", list(array), rows)).toThrow("one row");
    }
    expect(() => listItems("list", scalar("string"), [])).toThrow(
      "exported list",
    );
  });
});
