/** Checks the address reader and writer against the core's shared vectors. */

import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import vectors from "../../../core/abi/vectors/addresses.json" with {
  type: "json",
};
import {
  encodeAddressComponent,
  formatAddress,
  parseAddressLenient,
  parseAddressStrict,
} from "./mod.ts";

describe("address", () => {
  for (const vector of vectors) {
    const description = vector.refusal ? "refuses" : "reads and writes";
    it(`${description} ${vector.case} in ${vector.mode} mode (${vector.test})`, () => {
      const base = vector.base === undefined
        ? undefined
        : parseAddressStrict(vector.base);
      expect(vector.mode).toBe(base ? "lenient" : "strict");
      const parse = () =>
        base
          ? parseAddressLenient(vector.input, base)
          : parseAddressStrict(vector.input);
      if (vector.refusal !== undefined) {
        expect(parse).toThrow(new TypeError(vector.refusal));
        return;
      }
      const address = parse();
      const entity = address.entity;
      expect({
        ...address,
        entity: entity?.kind === "row"
          ? { kind: "row", id: entity.id.toHex() }
          : entity,
      }).toEqual(vector.parts);
      expect(formatAddress(address)).toBe(vector.canonical);
      expect(parseAddressStrict(formatAddress(address))).toEqual(address);
      expect(encodeAddressComponent(address)).toBe(vector.component);
    });
  }

  describe("parseAddressLenient()", () => {
    it("requires a base only for relative input", () => {
      expect(parseAddressLenient("CF://HOST:443")).toEqual(
        parseAddressStrict("cf://host"),
      );
      expect(() => parseAddressLenient("add")).toThrow("not an address");
    });
  });

  describe("formatAddress()", () => {
    it("normalizes the deployment and escapes a decoded field as one token", () => {
      const space = "did:peer:3zQmYbQGZykuLvpX3kv1JUkSmhb2uf4eEHqzbN7m4uQnXJiL";
      expect(formatAddress({
        authority: { host: "HOST", port: 443 },
        space,
        entity: { kind: "root" },
        tokens: ["a/b"],
      })).toBe("cf://host/" + space + "/~root/a%2Fb");
    });

    it("throws for inconsistent or invalid decoded parts", () => {
      const deployment = parseAddressStrict("cf://host");
      expect(() => formatAddress({ ...deployment, entity: { kind: "root" } }))
        .toThrow("not an address");
      expect(() => formatAddress({ ...deployment, tokens: ["field"] }))
        .toThrow("not an address");
      const space = parseAddressStrict(
        "cf://host/did:peer:3zQmYbQGZykuLvpX3kv1JUkSmhb2uf4eEHqzbN7m4uQnXJiL",
      );
      expect(() =>
        formatAddress({ ...space, entity: { kind: "name", name: "~root" } })
      )
        .toThrow("not an address");
      expect(() =>
        formatAddress({
          ...space,
          entity: { kind: "row", id: new Uint8Array(31) },
        })
      )
        .toThrow("not an address");
    });
  });
});
