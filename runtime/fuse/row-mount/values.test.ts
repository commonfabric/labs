import { expect } from "@std/expect";

import type {
  InterfaceField,
  ResultValue,
  StructuralType,
} from "@commonfabric/client/protocol";
import { describe, it } from "@commonfabric/test-support/test";

import { argumentsFor, visible } from "./values.ts";

const scalar = (name: string): StructuralType => ({ kind: "scalar", name });
const field = (
  id: number,
  name: string,
  type: StructuralType,
): InterfaceField => ({ id, name, optional: false, label: "public", type });

/** A list of topics, each with a named state. */
const topics: StructuralType = {
  kind: "record",
  fields: [field(7, "topics", {
    kind: "array",
    element: {
      kind: "record",
      fields: [
        field(0, "title", scalar("string")),
        field(1, "state", {
          kind: "union",
          fields: [
            field(3, "open", scalar("unit")),
            field(5, "closed", {
              kind: "record",
              fields: [field(0, "by", scalar("string"))],
            }),
          ],
        }),
      ],
    },
  })],
};

const text = (value: string): ResultValue => ({ kind: "text", value });
const record = (...fields: [number, ResultValue][]): ResultValue => ({
  kind: "record",
  fields: new Map(fields),
});

describe("row file values", () => {
  const file = {
    topics: [
      { title: "Lunch", state: "open" },
      { title: "Rota", state: { closed: { by: "Ada" } } },
    ],
  };

  it("shows nested records and cases by their declared names", () => {
    const closed = record([0, text("Ada")]);
    const value = record([7, {
      kind: "array",
      items: [
        record([0, text("Lunch")], [1, { kind: "enum", value: 3 }]),
        record([0, text("Rota")], [1, {
          kind: "union",
          tag: 5,
          value: closed,
        }]),
      ],
    }]);

    expect(visible(value, topics, (id) => id)).toEqual(file);
  });

  it("accepts an event written with the names a file shows", () => {
    const reordered = {
      topics: file.topics.map(({ title, state }) => ({ state, title })),
    };

    expect(argumentsFor(topics, file)).toEqual(
      argumentsFor(topics, reordered),
    );
  });

  it("refuses an event that names a nested field by its position", () => {
    expect(() =>
      argumentsFor(topics, { topics: [{ "0": "Lunch", "1": "open" }] })
    ).toThrow("Invalid event fields");
  });
});
