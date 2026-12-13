import { expect } from "@std/expect";

import {
  formatAddress,
  parseAddressStrict,
} from "@commonfabric/row-client/address";
import {
  FrameReader,
  type InterfaceExport,
} from "@commonfabric/row-client/protocol";
import { describe, it } from "@commonfabric/test-support/test";

import {
  didFromDigest,
  SigningKey,
} from "../../../row-client/src/identity/mod.ts";
import { deployment, rowAddress, rowName } from "./address.ts";
import { detectServerKind } from "./client.ts";
import { argumentsFor } from "./operations.ts";

const space = didFromDigest(new Uint8Array(32));
const base = rowAddress("CF://EXAMPLE.org:443/" + space + "/");

describe("client", () => {
  it("selects only a valid signature for the requested authority and socket", async () => {
    const key = new SigningKey();
    let mode = "ok";
    const server = Deno.serve(
      { hostname: "127.0.0.1", port: 0, onListen() {} },
      (req) => {
        const host = new URL(req.url).host;
        if (
          new URL(req.url).pathname !== "/.well-known/cf-server" ||
          req.headers.has("authorization")
        ) {
          return new Response(null, { status: 400 });
        }
        if (mode === "missing") return new Response(null, { status: 404 });
        if (mode === "html") return new Response("<html>");
        const body = {
          identity: key.did,
          socket: mode === "remote" ? "https://example.org/ws" : "/ws",
          offers: ["base"],
          requires: ["base"],
        };
        const authority = mode === "wrong" ? "example.org" : host;
        const signature = key.sign(
          new TextEncoder().encode(
            "cf-row/description\0" + authority + "\0" + JSON.stringify(body),
          ),
        ).toHex();
        return Response.json({
          ...body,
          signature: mode === "bad" ? "00" : signature,
        });
      },
    );
    try {
      const origin = "http://127.0.0.1:" + server.addr.port;
      expect((await detectServerKind(origin)).kind).toBe("compiled-row");
      for (mode of ["missing", "html", "bad", "wrong", "remote"]) {
        expect(await detectServerKind(origin)).toEqual({ kind: "legacy" });
      }
    } finally {
      await server.shutdown();
    }
  });

  it("prints canonical bytes for lenient addresses and refuses named spaces", () => {
    const name = rowName(base, "01".repeat(32), ["title/text"]);
    const typed =
      name.replace("cf://example.org", "CF://EXAMPLE.ORG:443").replace(
        "title%2F",
        "./title%2f",
      ) + "/";
    expect(formatAddress(rowAddress(typed))).toBe(name);
    expect(parseAddressStrict(name)).toEqual(rowAddress(typed));
    expect(() => rowAddress("cf://example.org/lunch")).toThrow("Named spaces");
    expect(() => deployment(base, "https://elsewhere.org")).toThrow();
    expect(() => deployment(base, "http://example.org")).toThrow();
  });

  it("encodes an address as text or a reference solely by its declared field type", () => {
    const entry: InterfaceExport = {
      kind: "verb",
      id: 2,
      name: "record",
      event: {
        kind: "record",
        fields: [
          {
            id: 2,
            name: "label",
            type: { kind: "scalar", name: "string" },
            optional: false,
            label: "dynamic",
          },
          {
            id: 3,
            name: "ref",
            type: { kind: "reference", rowType: 1 },
            optional: false,
            label: "dynamic",
          },
        ],
      },
      result: { kind: "scalar", name: "unit" },
      parameters: [],
      effects: [],
      requirements: [],
      callable: "meets",
      work: {
        rowsReturned: false,
        changesSinceRead: false,
        relationsScanned: [],
        referenceHops: 0,
        otherSpaces: 0,
        firstResultRoundTrips: 0,
      },
    };
    const id = "01".repeat(32);
    const label = rowName(base, id).replace("cf:", "CF:");
    const { bytes, references } = argumentsFor(
      entry,
      { ref: label, label },
      base,
    );
    expect(references).toEqual([id]);
    const r = new FrameReader(bytes, "payload");
    expect([
      r.u32(),
      r.u32(),
      r.u8(),
      r.text(),
      r.u32(),
      r.u8(),
      r.bytes(32).toHex(),
    ]).toEqual([2, 2, 4, label, 3, 22, id]);
    r.end();
    expect(() =>
      argumentsFor(entry, {
        label,
        ref: label.replace("example.org", "other.org"),
      }, base)
    ).toThrow("target space");
    expect(() => argumentsFor(entry, { label }, base)).toThrow();
    expect(() => argumentsFor(entry, { label, ref: label, extra: true }, base))
      .toThrow();
  });
});
