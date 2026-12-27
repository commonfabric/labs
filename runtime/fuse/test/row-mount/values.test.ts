import { expect } from "@std/expect";

import type {
  InterfaceField,
  ResultValue,
  StructuralType,
} from "@commonfabric/client/protocol";
import { describe, it } from "@commonfabric/test-support/test";

import { argumentsFor, visible } from "../../row-mount/values.ts";

function field(id: number, name: string, type: StructuralType): InterfaceField {
  return { id, name, optional: false, label: "public", type };
}

function scalar(name: string): StructuralType {
  return { kind: "scalar", name };
}

function union(...types: StructuralType[]): StructuralType {
  return {
    kind: "union",
    fields: types.map((type, id) => field(id, String(id), type)),
  };
}

const nullable = union(scalar("null"), scalar("string"));
const longer = union(scalar("null"), scalar("string"), scalar("bool"));

describe("visible()", () => {
  function shown(type: StructuralType, value: ResultValue) {
    return visible(value, type, (id) => id);
  }

  function tagged(tag: number, value: ResultValue): ResultValue {
    return { kind: "union", tag, value };
  }

  const text = { kind: "text", value: "2026-01-02" } as const;

  it("shows `null` and the value of `T | null` without a case name", () => {
    expect(shown(nullable, tagged(0, { kind: "unit" }))).toBe(null);
    expect(shown(nullable, tagged(1, text))).toBe("2026-01-02");
  });

  it("names the case of any other value", () => {
    expect(shown(longer, tagged(0, { kind: "unit" }))).toBe(null);
    expect(shown(longer, tagged(1, text))).toEqual({ "1": "2026-01-02" });
  });
});

describe("argumentsFor()", () => {
  function sent(type: StructuralType, value: unknown) {
    const event = { kind: "record", fields: [field(4, "due", type)] } as const;
    const bytes = argumentsFor(event, { due: value }).toHex();
    // The count of the fields and the number of the only one.
    expect(bytes.slice(0, 16)).toBe("0100000004000000");
    return bytes.slice(16);
  }

  it("takes `null` and the value of `T | null` without a case name", () => {
    expect(sent(nullable, null)).toBe("0c0000000006");
    expect(sent(nullable, "a")).toBe("0c0100000004" + "010000006100");
  });

  it("needs the name of any other case", () => {
    expect(sent(longer, null)).toBe("0c0000000006");
    expect(sent(longer, { "2": true })).toBe("0c020000000101");
    expect(() => sent(longer, true)).toThrow("Invalid event value");
  });

  it("sends `null` for an optional value only if its type includes `null`", () => {
    const optional = (element: StructuralType) =>
      ({ kind: "optional", element }) as const;
    expect(sent(optional(scalar("string")), null)).toBe("00");
    expect(sent(optional(nullable), null)).toBe("1a" + "0c0000000006");
  });

  it("refuses a value of neither type", () => {
    expect(() => sent(nullable, 2)).toThrow("Invalid event value");
    expect(() => sent(union(scalar("string"), scalar("bool")), null))
      .toThrow("Invalid event value");
  });
});
