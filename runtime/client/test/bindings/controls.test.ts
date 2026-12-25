import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { rowPath } from "../../src/address/mod.ts";
import { avatarSource, linkPath } from "../../src/bindings/controls.ts";
import { componentBindings } from "../../src/bindings/mod.ts";
import { didFromDigest } from "@commonfabric/identity/peer";
import { makeWriter } from "../../src/render/sinks.ts";
import { testDom } from "../dom.ts";
import { fixture, key, mount, setHole, template } from "../fixtures.ts";

const digest = "12".repeat(32);
const did = didFromDigest(Uint8Array.fromHex(digest));
const handle = "34".repeat(32);
const origin = "https://shop.example";
const base = "cf://shop.example/" + did;
const page = new URL(rowPath(base + "/~root", false, "shop.example"), origin);

describe("controls", () => {
  it("applies and resets clipboard text, profile records and instance handles", () => {
    const { root, renderer } = fixture({ components: componentBindings });
    const properties = [
      ["cf-copy-button", "text", "text", "one", ""],
      ["cf-profile-badge", "profile", "profile", { name: "Ada" }, undefined],
      ["cf-profile-badge", "$profile", "profile", "Grace", undefined],
      ["cf-profile-badge", "person", "person", {
        address: "ada@example.com",
      }, undefined],
      ["cf-cell-link", "$cell", "cell", { handle }, undefined],
      ["cf-cell-link", "link", "link", base + "/~root", undefined],
    ] as const;
    for (
      const [index, [component, property, name, value, reset]] of properties
        .entries()
    ) {
      const id = index + 1;
      renderer.registerTemplate(
        key(id),
        template({
          kind: "Component",
          component,
          properties: new Map([[property, { kind: "Hole", hole: 0 }]]),
          children: [],
          events: new Map(),
        }, [{ kind: "ComponentProperty", property }]),
      );
      expect(renderer.apply([mount(id, id), setHole(id, 0, value)])).toEqual(
        [],
      );
      const node = root.elements(component).at(-1)!;
      expect(Reflect.get(node, name)).toEqual(value);
      expect(renderer.apply([setHole(id, 0, undefined)])).toEqual([]);
      expect(Reflect.get(node, name)).toBe(reset);
    }
  });

  it("keeps the profile data binding separate from HTML and URL sinks", () => {
    const { document } = testDom();
    for (const tag of ["cf-profile-badge", "cf-cell-link", "cf-copy-button"]) {
      const node = document.createElement(tag);
      for (const property of ["innerHTML", "onclick", "src", "href"]) {
        expect(
          makeWriter(
            node,
            property,
            { kind: "ComponentProperty", property },
            componentBindings,
            true,
          )
            .write("javascript:bad"),
        ).toBe(false);
      }
      expect(
        makeWriter(
          node,
          "profile",
          { kind: "Attribute" },
          componentBindings,
          true,
        )
          .write("javascript:bad"),
      ).toBe(false);
      expect(
        makeWriter(
          node,
          "profile",
          { kind: "ComponentProperty", property: "profile" },
          undefined,
          true,
        )
          .write({ name: "invalid" }),
      ).toBe(false);
    }
  });

  it("accepts HTTPS and local images and refuses active or ambiguous sources", () => {
    expect(avatarSource("/faces/one.png")).toBe("/faces/one.png");
    expect(avatarSource(origin + "/face")).toBe(origin + "/face");
    for (
      const src of [
        "",
        "data:image/svg+xml,<svg/>",
        "javascript:bad",
        "https://user@shop.example/image",
        "https:///shop.example",
        "//other.example",
        "/\\bad",
        "/bad\ninput",
      ]
    ) {
      expect(avatarSource(src)).toBeUndefined();
    }
  });

  it("resolves addresses and handles on the current deployment and preserves embedding", () => {
    const address = base + "/cfrow1:" + handle;
    for (
      const target of [
        address,
        "/space/" + did + "/cfrow1:" + handle,
        { address },
        { handle },
        { space: digest, instance: handle },
        "cfrow1:" + handle,
      ]
    ) {
      for (const path of [page.pathname, "/" + encodeURIComponent(address)]) {
        expect(linkPath(target, "", new URL(path, origin)))
          .toBe("/" + did + "/cfrow1:" + handle);
      }
    }
    expect(linkPath(handle, did, new URL("/.embed/", origin))).toBe(
      "/.embed/" + did + "/cfrow1:" + handle,
    );
    for (
      const target of [
        "javascript:bad",
        "https://shop.example/",
        "//shop.example",
        "cf://elsewhere.example/" + did + "/~root",
        base + "/../~root",
        base + "/~root?x",
        base + "/~root/path",
        "/space/" + did + "/%2e%2e",
        { handle: "bad" },
        {
          get address(): string {
            throw new Error("Accessor read");
          },
        },
      ]
    ) {
      expect(linkPath(target, "", page)).toBeUndefined();
    }
  });
});
