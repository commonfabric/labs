// First, so that the document it installs is there when Lit loads.
import { mount } from "../../test-utils/dom.ts";

import { expect } from "@std/expect";

import { afterEach, describe, it } from "@commonfabric/test-support/test";

import { createMockCellHandle } from "../../test-utils/mock-cell-handle.ts";
import { CFSharedFrom } from "./index.ts";

/** A profile handle, as a `$profile` binding hands the element one. */
const profileHandle = () => createMockCellHandle({ name: "Pat" });

/** A mounted element with `properties` set. */
const mountMark = (
  properties: Partial<CFSharedFrom> = {},
): Promise<CFSharedFrom> =>
  mount(Object.assign(new CFSharedFrom(), properties));

/** `text` with each run of white space as one space, and none at its ends. */
const squeezed = (text: string | null | undefined) =>
  (text ?? "").replace(/\s+/g, " ").trim();

/** The chip of `mark`, or `null` where it draws none. */
const chipOf = (mark: CFSharedFrom) =>
  mark.shadowRoot!.querySelector<HTMLElement>(".chip");

describe("CFSharedFrom", () => {
  afterEach(() => document.body.replaceChildren());

  it("registers the custom element", () => {
    expect(customElements.get("cf-shared-from")).toBe(CFSharedFrom);
  });

  it("draws its content and no mark until it is told whose share it holds", async () => {
    const mark = await mountMark({
      profile: profileHandle(),
      profileVerified: true,
    });

    expect(chipOf(mark)).toBeNull();
    expect(squeezed(mark.shadowRoot!.textContent)).toBe("");
    expect(mark.shadowRoot!.querySelector("slot")).not.toBeNull();
  });

  it("draws no mark for a state it does not know", async () => {
    const mark = await mountMark({
      shareState: "verified" as CFSharedFrom["shareState"],
    });

    expect(chipOf(mark)).toBeNull();
  });

  it("reads `Shared` to the person who shared, with a glyph and no profile", async () => {
    const mark = await mountMark({
      shareState: "mine",
      profile: profileHandle(),
      profileVerified: true,
    });

    expect(squeezed(chipOf(mark)!.textContent)).toBe("Shared");
    expect(chipOf(mark)!.querySelector("svg.glyph")).not.toBeNull();
    expect(mark.shadowRoot!.querySelector("cf-profile-badge")).toBeNull();
  });

  describe("to someone else", () => {
    it("reads `From someone here` while no profile is verified", async () => {
      const unverified = await mountMark({
        shareState: "theirs",
        profile: profileHandle(),
      });
      const none = await mountMark({
        shareState: "theirs",
        profileVerified: true,
      });

      for (const mark of [unverified, none]) {
        expect(squeezed(chipOf(mark)!.textContent)).toBe("From someone here");
        expect(mark.shadowRoot!.querySelector("cf-profile-badge")).toBeNull();
      }
    });

    it("reads `From` and the profile's badge once the profile is verified", async () => {
      const profile = profileHandle();
      const mark = await mountMark({
        shareState: "theirs",
        profile,
        profileVerified: true,
      });
      const badge = mark.shadowRoot!.querySelector<
        HTMLElement & { profile: unknown }
      >("cf-profile-badge")!;

      expect(squeezed(chipOf(mark)!.textContent)).toBe("From");
      expect(badge.profile).toBe(profile);
    });
  });

  it("is one line led by its words at the `inline` density", async () => {
    const mark = await mountMark({ shareState: "mine", density: "inline" });

    expect(chipOf(mark)).toBeNull();
    expect(squeezed(mark.shadowRoot!.textContent)).toBe("Shared ·");
  });
});
