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
  readRowPath,
  rowPath,
} from "./mod.ts";

const space = "did:peer:3zQmYbQGZykuLvpX3kv1JUkSmhb2uf4eEHqzbN7m4uQnXJiL";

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

  describe("rowPath()", () => {
    it("leaves out the deployment only when it is the page's own", () => {
      const path = space + "/~root/a%2Fb";
      const full = "/" + encodeURIComponent("cf://host:8443/" + path);
      const address = "cf://host:8443/" + path;
      expect(rowPath(address, false, "host:8443")).toBe("/" + path);
      expect(rowPath(address, true, "host:8443")).toBe("/.embed/" + path);
      for (const host of ["host", "host:844", "other:8443"]) {
        expect(rowPath(address, false, host)).toBe(full);
        expect(rowPath(address, true, host)).toBe("/.embed" + full);
      }
    });

    it("keeps the deployment of an address that names no space", () => {
      expect(rowPath("cf://host", false, "host")).toBe("/cf%3A%2F%2Fhost");
    });

    it("throws for an address that is not canonical", () => {
      expect(() => rowPath("cf://HOST/" + space, false, "host"))
        .toThrow("not an address");
    });
  });

  describe("readRowPath()", () => {
    it("reads both forms of every canonical address", () => {
      for (const { canonical } of vectors) {
        if (canonical === undefined) continue;
        const own = canonical.split("/")[2];
        for (const host of [own, "elsewhere.example"]) {
          for (const embed of [true, false]) {
            const { pathname } = new URL(
              rowPath(canonical, embed, host),
              "https://shell.invalid",
            );
            expect(readRowPath(pathname, host)).toEqual({
              address: canonical,
              embed,
            });
          }
        }
      }
    });

    it("reads a component escaped more than the writer escapes it", () => {
      const address = "cf://host/" + space + "/~root/a%2Fb";
      for (
        const path of [
          encodeURIComponent(space) + "/%7Eroot/%61%2fb",
          encodeURIComponent(address).replace("~", "%7E"),
        ]
      ) expect(readRowPath("/" + path, "host").address).toBe(address);
    });

    it("throws for a path that is not one address", () => {
      const full = encodeURIComponent("cf://host/" + space);
      for (
        const path of [
          "",
          "join",
          "~root",
          "did:key:z6Mk",
          space + "/",
          space + "//~root",
          space + "/~root/",
          space + "/~root/%2E",
          space + "/~root/%",
          space + "/Upper",
          "/" + space,
          encodeURIComponent(space + "/~root"),
          full + "/~root",
          encodeURIComponent("cf://HOST/" + space),
          "cf://host/" + space,
        ]
      ) {
        for (const prefix of ["/", "/.embed/"]) {
          expect(() => readRowPath(prefix + path, "host"), path)
            .toThrow("not an address");
        }
      }
    });
  });

  describe("formatAddress()", () => {
    it("normalizes the deployment and escapes a decoded field as one token", () => {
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
