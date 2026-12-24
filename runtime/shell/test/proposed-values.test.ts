/** Home offers an approval only for values that the agent can send. */

import { expect } from "@std/expect";

import {
  formatAddress,
  parseAddressStrict,
} from "@commonfabric/client/address";
import type { StructuralType } from "@commonfabric/client/protocol";
import { didFromDigest } from "@commonfabric/lib-shell/row";
import { describe, it } from "@commonfabric/test-support/test";

import { proposedValues } from "../src/row/proposed-values.ts";

const scalar = (name: string): StructuralType => ({ kind: "scalar", name });

/** A field of a record, or a case of a union. */
function field(name: string, type: StructuralType, optional = false) {
  return { id: 0, name, type, optional, label: "" };
}

function did(byte: number) {
  return didFromDigest(new Uint8Array(32).fill(byte));
}

/** An address of a row, or of a space's root for no row. */
function address(id?: string, space = did(5), host = "host") {
  return formatAddress({
    authority: { host, port: null },
    space,
    entity: id === undefined
      ? { kind: "root" }
      : { kind: "row", id: Uint8Array.fromHex(id) },
    tokens: [],
  });
}

const id = "06".repeat(32);
const row = address(id);
const target = parseAddressStrict(row);
const text = JSON.stringify;

const unit = field("open", scalar("unit"));
const closed: StructuralType = {
  kind: "record",
  fields: [field("by", scalar("string")), field("at", scalar("time"), true)],
};
const nothing = field("none", scalar("null"));
const status: StructuralType = {
  kind: "union",
  fields: [unit, field("closed", closed)],
};
const label: StructuralType = {
  kind: "union",
  fields: [nothing, field("some", scalar("string"))],
};

const cases: {
  type: string;
  of: StructuralType;
  takes: string[];
  refuses: string[];
}[] = [
  {
    type: "a text",
    of: scalar("string"),
    takes: ['"rye"', '""', '{"utf16":[55296,97]}'],
    refuses: ["1", "null", '["rye"]', '{"utf16":[97]}', '{"utf16":[65536]}'],
  },
  {
    type: "a truth value",
    of: scalar("bool"),
    takes: ["true", "false"],
    refuses: ["0", '"true"', "null"],
  },
  {
    type: "a number",
    of: scalar("number"),
    takes: ["2", "-0", "2.5", "1e2", '{"/SpecialNumber@1":"NaN"}'],
    refuses: ['"2"', "1e400", '{"/SpecialNumber@1":"1"}', '{"rawJSON":"2"}'],
  },
  {
    type: "a whole number",
    of: scalar("int"),
    takes: ["0", "-9223372036854775808", "9223372036854775807"],
    refuses: ["1.5", "2.0", "1e2", "-0", "9223372036854775808", '"2"'],
  },
  {
    type: "a decimal number",
    of: scalar("decimal(2)"),
    takes: ['{"coefficient":250,"scale":2}'],
    refuses: ['{"coefficient":250,"scale":3}', "2.5", '"2.50"'],
  },
  {
    type: "bytes",
    of: scalar("bytes"),
    takes: ['""', '"0aFF"'],
    refuses: ['"0a0"', '"zz"', "10"],
  },
  {
    type: "a stored file",
    of: scalar("blob"),
    takes: [
      text({ hash: id, receipt: "00", mediaType: "image/png", size: 5 }),
    ],
    refuses: [
      text({ hash: "00", receipt: "00", mediaType: "image/png", size: 5 }),
      text({ hash: id, receipt: "00", mediaType: "image/png", size: -5 }),
      text({ hash: id, mediaType: "image/png", size: 5 }),
    ],
  },
  {
    type: "a person",
    of: scalar("principal"),
    takes: [text(did(9))],
    refuses: ['"Ada"', text(did(9) + "1"), "null"],
  },
  {
    type: "nothing",
    of: scalar("null"),
    takes: ["null"],
    refuses: ["0", '""', "{}"],
  },
  {
    type: "a type that JSON cannot write",
    of: scalar("vector"),
    takes: [],
    refuses: ['"00"', "null", "{}", '{"coefficient":1,"scale":2}'],
  },
  {
    type: "a list",
    of: { kind: "array", element: scalar("int") },
    takes: ["[]", "[1,2]"],
    refuses: ["1", '[1,"2"]', "[null]", '{"0":1}'],
  },
  {
    type: "a record",
    of: closed,
    takes: ['{"by":"Ada"}', '{"by":"Ada","at":3}'],
    refuses: ["{}", '{"by":3}', '{"by":"Ada","at":"3"}', '{"by":"","to":1}'],
  },
  {
    type: "an optional value",
    of: { kind: "optional", element: scalar("int") },
    takes: ["1", "null"],
    refuses: ['"1"'],
  },
  {
    type: "one of several cases",
    of: status,
    takes: ['"open"', '{"open":null}', '{"closed":{"by":"Ada"}}'],
    refuses: [
      ...['"closed"', '"other"', "null", "{}", '{"closed":{"by":1}}'],
      '{"open":null,"closed":{"by":"Ada"}}',
    ],
  },
  {
    type: "a value or null",
    of: label,
    takes: ["null", '"some"', '"new"'],
    refuses: ["1", '{"some":"new"}'],
  },
  {
    type: "a row",
    of: { kind: "reference", rowType: 1 },
    takes: [text(row), text({ address: row, relation: 3 })],
    refuses: [
      ...['"shop"', "null", text({ address: row, relation: -1 })],
      ...[text(address()), text(row + "/title")],
      ...[text(address(id, did(7))), text(address(id, did(5), "other"))],
    ],
  },
  {
    type: "an instance",
    of: { kind: "instance", interfaceId: 1 },
    takes: [
      ...[text(row), text(address()), text(id), text("cfrow1:" + id)],
      text(address(id, did(7))),
    ],
    refuses: [
      ...['"shop"', "null", text(row + "/title"), '"cf://host"'],
      text(address(id, did(5), "other")),
    ],
  },
];

describe("proposedValues()", () => {
  for (const { type, of, takes, refuses } of cases) {
    it("checks " + type, () => {
      const read = (value: string) =>
        proposedValues([field("value", of)], `{"value":${value}}`, target);
      expect(takes.filter((value) => !read(value))).toEqual([]);
      expect(refuses.filter((value) => read(value))).toEqual([]);
    });
  }

  it("keeps the text of each number", () => {
    const fields = [field("count", scalar("number"))];
    const values = proposedValues(fields, '{"count":1.50}', target)!;
    expect(JSON.stringify(values.get("count"))).toBe("1.50");
  });
});
