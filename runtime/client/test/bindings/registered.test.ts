// First, so that the document it installs is there when Lit loads.
import "../../../ui/src/v2/test-utils/dom.ts";

import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { componentBindings } from "../../src/bindings/mod.ts";
import { registerComponents } from "../../src/boot/components.ts";

const verifier = new URL(
  "../../../core/verify/src/plan/sections.rs",
  import.meta.url,
);

/** Drawn by the binding of its value, into an element without a class. */
const boundAlone = ["cf-code-editor"];

/**
 * Names that the verifier admits and that show nothing but their own content.
 * Take a name out once a component is registered for it, or once the verifier
 * no longer admits it.
 */
const undrawn = [
  "cf-cfc-authorship",
  "cf-cfc-label",
  "cf-cfc-render-boundary",
  "cf-custody-answer",
  "cf-fab",
  "cf-image-input",
  "cf-link-preview",
  "cf-pattern-install",
  "cf-render",
  "cf-tags",
];

/** Returns the component names that a compiled view may contain. */
function admitted() {
  const list = Deno.readTextFileSync(verifier)
    .match(/const COMPONENTS: &str = "([^"]+)"/)?.[1];
  if (!list) throw new Error("Missing component names in the verifier");
  return list.trim().split(/\s+/);
}

describe("registered components", () => {
  it("include every component that the verifier admits, apart from the listed ones", () => {
    componentBindings.register?.();
    registerComponents();
    expect(admitted().filter((name) => !customElements.get(name)).sort())
      .toEqual([...boundAlone, ...undrawn].sort());
  });
});
