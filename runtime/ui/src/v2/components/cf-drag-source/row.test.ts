// First, so that the document it installs is there when Lit loads.
import { mount } from "../../test-utils/dom.ts";

import { expect } from "@std/expect";
import { afterEach, describe, it } from "@commonfabric/test-support/test";

import { RowCFDragSource } from "./row.ts";

type DragItem = NonNullable<RowCFDragSource["cell"]>;

const item = {} as DragItem;

customElements.define("cf-drag-source-under-test", RowCFDragSource);

/** Sends a pointer event of `type` at (`x`, `y`) to `target`. */
function point(target: EventTarget, type: string, x: number, y: number) {
  target.dispatchEvent(
    new PointerEvent(type, {
      clientX: x,
      clientY: y,
      pointerId: 1,
      bubbles: true,
      composed: true,
    }),
  );
}

/** Returns the text that a drag draws beside the pointer. */
function preview() {
  return document.body.querySelector<HTMLElement>(":scope > div");
}

describe("RowCFDragSource", () => {
  afterEach(() => {
    point(document, "pointerup", 0, 0);
    document.body.replaceChildren();
  });

  /** Mounts a source and presses the pointer on it at (10, 10). */
  async function pressed(properties: Partial<RowCFDragSource> = {}) {
    const source = await mount(
      Object.assign(new RowCFDragSource(), {
        cell: item,
        type: "note",
        ...properties,
      }),
    );
    const events: string[] = [];
    for (const type of ["cf-drag-start", "cf-drag-end"]) {
      source.addEventListener(type, () => events.push(type));
    }
    const body = source.shadowRoot!.querySelector<HTMLElement>(".drag-body")!;
    // happy-dom captures no pointers.
    body.setPointerCapture = () => {};
    point(body, "pointerdown", 10, 10);
    return { source, events };
  }

  it("draws a marked preview that follows the pointer", async () => {
    const { events } = await pressed();
    point(document, "pointermove", 30, 10);
    const drawn = preview();
    expect(drawn?.textContent).toBe("note");
    expect(drawn?.hasAttribute("data-drag-preview")).toBe(true);
    expect(drawn?.style.pointerEvents).toBe("none");
    point(document, "pointermove", 50, 60);
    expect([drawn?.style.left, drawn?.style.top]).toEqual(["60px", "70px"]);
    expect(events).toEqual(["cf-drag-start"]);
  });

  it("removes the preview when the pointer is released", async () => {
    const { events } = await pressed();
    point(document, "pointermove", 30, 10);
    point(document, "pointerup", 30, 10);
    expect(preview()).toBe(null);
    expect(events).toEqual(["cf-drag-start", "cf-drag-end"]);
  });

  it("starts no drag for a movement of a few pixels", async () => {
    const { events } = await pressed();
    point(document, "pointermove", 13, 12);
    expect(preview()).toBe(null);
    expect(events).toEqual([]);
  });

  it("starts no drag while disabled", async () => {
    const { events } = await pressed({ disabled: true });
    point(document, "pointermove", 30, 10);
    expect(preview()).toBe(null);
    expect(events).toEqual([]);
  });
});
