// First, so that the document it installs is there when Lit loads.
import { mount } from "../../test-utils/dom.ts";

import { expect } from "@std/expect";

import { afterEach, describe, it } from "@commonfabric/test-support/test";

import { CFInput } from "../cf-input/index.ts";
import { CFShelf } from "./index.ts";

/** A mounted Shelf with `properties` set. */
const mountShelf = (properties: Partial<CFShelf> = {}): Promise<CFShelf> =>
  mount(Object.assign(new CFShelf(), properties));

/** The chip of `shelf`, or `null` where it draws none. */
const chipOf = (shelf: CFShelf) =>
  shelf.shadowRoot!.querySelector<HTMLButtonElement>("button.chip");

/** The detail line of `shelf`. */
const detailOf = (shelf: CFShelf) =>
  shelf.shadowRoot!.querySelector<HTMLElement>(".detail")!;

/** `text` with each run of white space as one space, and none at its ends. */
const squeezed = (text: string | null | undefined) =>
  (text ?? "").replace(/\s+/g, " ").trim();

describe("CFShelf", () => {
  afterEach(() => document.body.replaceChildren());

  it("registers the custom element", () => {
    expect(customElements.get("cf-shelf")).toBe(CFShelf);
  });

  it("is a group named as private", async () => {
    const shelf = await mountShelf();

    expect(shelf.getAttribute("role")).toBe("group");
    expect(shelf.getAttribute("aria-label")).toBe(
      "Private. Only you can see this.",
    );
  });

  it("ends with words a screen reader announces on the way out", async () => {
    const shelf = await mountShelf();

    expect(shelf.shadowRoot!.querySelector(".end")!.textContent).toBe(
      "End of private",
    );
  });

  describe("the chip", () => {
    it("is a closed button holding a lock, the words `Only you` and a chevron", async () => {
      const chip = chipOf(await mountShelf())!;

      expect(chip.getAttribute("type")).toBe("button");
      expect(chip.getAttribute("aria-expanded")).toBe("false");
      expect(chip.querySelector("svg.glyph")).not.toBeNull();
      expect(chip.querySelector("svg.caret")).not.toBeNull();
      expect(squeezed(chip.textContent)).toBe("Only you");
    });

    it("shows one line of explanation when it is pressed, and hides it when pressed again", async () => {
      const shelf = await mountShelf();
      const chip = chipOf(shelf)!;
      expect(detailOf(shelf).hidden).toBe(true);

      chip.click();
      await shelf.updateComplete;

      expect(chip.getAttribute("aria-expanded")).toBe("true");
      expect(detailOf(shelf).hidden).toBe(false);
      expect(squeezed(detailOf(shelf).textContent)).toBe(
        "Only you can see this. Each person here sees their own.",
      );
      expect(chip.getAttribute("aria-controls")).toBe(detailOf(shelf).id);

      chip.click();
      await shelf.updateComplete;

      expect(chip.getAttribute("aria-expanded")).toBe("false");
      expect(detailOf(shelf).hidden).toBe(true);
    });

    it("draws the lock alone at the `row` density, with the words as its name", async () => {
      const chip = chipOf(await mountShelf({ density: "row" }))!;

      expect(chip.querySelector("svg.glyph")).not.toBeNull();
      expect(chip.querySelector("svg.caret")).toBeNull();
      expect(squeezed(chip.textContent)).toBe("");
      expect(chip.getAttribute("aria-label")).toBe("Only you");
      expect(chip.getAttribute("title")).toBe("Only you");
    });
  });

  it("is one line led by the words, with nothing to press, at the `inline` density", async () => {
    const shelf = await mountShelf({ density: "inline" });

    expect(chipOf(shelf)).toBeNull();
    expect(shelf.shadowRoot!.querySelector(".lead svg.glyph")).not.toBeNull();
    expect(squeezed(shelf.shadowRoot!.textContent)).toBe("Only you ·");
    expect(shelf.shadowRoot!.querySelector("button")).toBeNull();
    expect(shelf.shadowRoot!.querySelector("slot")).not.toBeNull();
  });

  describe("while the renderer has refused a value inside it", () => {
    /** The status line of `shelf`. */
    const blockedOf = (shelf: CFShelf) =>
      shelf.shadowRoot!.querySelector<HTMLElement>('[role="status"]')!;

    it("holds an empty status line while nothing is refused", async () => {
      expect(squeezed(blockedOf(await mountShelf()).textContent)).toBe("");
    });

    for (const density of ["panel", "row", "inline"] as const) {
      it(`reflects \`blocked-inside\`, and says that a part is not shown, at the \`${density}\` density`, async () => {
        const shelf = await mountShelf({ density, blockedInside: true });

        expect(shelf.hasAttribute("blocked-inside")).toBe(true);
        expect(squeezed(blockedOf(shelf).textContent)).toBe(
          "A part that isn't private is not shown here.",
        );
      });
    }

    it("drops both once nothing is refused", async () => {
      const shelf = await mountShelf({ blockedInside: true });
      shelf.blockedInside = false;
      await shelf.updateComplete;

      expect(shelf.hasAttribute("blocked-inside")).toBe(false);
      expect(squeezed(blockedOf(shelf).textContent)).toBe("");
    });
  });

  describe("the Shelf mark on a field", () => {
    it("reflects `shelf-mark` and describes the field as private", async () => {
      const field = await mount(
        Object.assign(new CFInput(), { shelfMark: true }),
      );

      expect(field.hasAttribute("shelf-mark")).toBe(true);
      expect(field.getAttribute("aria-description")).toBe(
        "Private, only you can see this",
      );
    });

    it("leaves a description the field already carries, and takes its own away with the mark", async () => {
      const described = new CFInput();
      described.setAttribute("aria-description", "Allergies");
      await mount(Object.assign(described, { shelfMark: true }));
      const marked = await mount(
        Object.assign(new CFInput(), { shelfMark: true }),
      );

      marked.shelfMark = false;
      await marked.updateComplete;

      expect(described.getAttribute("aria-description")).toBe("Allergies");
      expect(marked.hasAttribute("shelf-mark")).toBe(false);
      expect(marked.hasAttribute("aria-description")).toBe(false);
    });

    it("describes the field again when a description an author set is taken away", async () => {
      const field = new CFInput();
      field.setAttribute("aria-description", "Allergies");
      await mount(Object.assign(field, { shelfMark: true }));

      field.removeAttribute("aria-description");

      expect(field.getAttribute("aria-description")).toBe(
        "Private, only you can see this",
      );
    });

    it("describes the native control inside the field, and takes that away with the mark", async () => {
      const field = await mount(
        Object.assign(new CFInput(), { shelfMark: true }),
      );
      const control = field.shadowRoot!.querySelector("input")!;
      const marked = control.getAttribute("aria-description");

      field.shelfMark = false;
      await field.updateComplete;

      expect(marked).toBe("Private, only you can see this");
      expect(control.hasAttribute("aria-description")).toBe(false);
    });

    it("describes a field marked before it is connected, which has no control yet", () => {
      const field = new CFInput();

      field.setAttribute("shelf-mark", "");

      expect(field.getAttribute("aria-description")).toBe(
        "Private, only you can see this",
      );
    });

    it("leaves a control with no `aria-describedby` once its other descriptions are gone and the mark is taken away", async () => {
      const field = await mount(new CFInput());
      const control = field.shadowRoot!.querySelector("input")!;
      control.setAttribute("aria-describedby", "hint");
      field.shelfMark = true;
      await field.updateComplete;

      control.setAttribute("aria-describedby", "cf-shelf-mark-note");
      field.shelfMark = false;
      await field.updateComplete;

      expect(control.hasAttribute("aria-describedby")).toBe(false);
    });

    it("gives a control that names its description by id a note to name as well", async () => {
      const field = await mount(new CFInput());
      const control = field.shadowRoot!.querySelector("input")!;
      control.setAttribute("aria-describedby", "hint");

      field.shelfMark = true;
      await field.updateComplete;
      const note = field.shadowRoot!.getElementById("cf-shelf-mark-note");
      const marked = control.getAttribute("aria-describedby");
      field.shelfMark = false;
      await field.updateComplete;

      expect(marked).toBe("hint cf-shelf-mark-note");
      expect(note?.textContent).toBe("Private, only you can see this");
      expect(control.hasAttribute("aria-description")).toBe(false);
      expect(control.getAttribute("aria-describedby")).toBe("hint");
      expect(field.shadowRoot!.getElementById("cf-shelf-mark-note")).toBeNull();
    });
  });
});
