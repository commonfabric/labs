// First, so that the document it installs is there when Lit loads.
import { mount } from "../../test-utils/dom.ts";

import { FakeTime } from "@std/testing/time";
import { expect } from "@std/expect";

import { getCurrentDrag } from "../../core/drag-channel.ts";
import { boundHandler } from "../../test-utils/template.ts";
import { CFDropZone } from "../cf-drop-zone/index.ts";
import { RowCFDragSource } from "./row.ts";
import { afterEach, describe, it } from "@commonfabric/test-support/test";

customElements.define("cf-drag-source", RowCFDragSource);

const LAMP = { row: "lamp" };

/**
 * Mounts a source holding `content` and a drop zone that covers x and y from
 * 100 to 200. Returns them with the name of every drag event, and the row of
 * every drop.
 */
async function mountRoom(content = "<span>Lamp</span>") {
  const source = Object.assign(new RowCFDragSource(), {
    cell: LAMP,
    type: "thing",
  });
  source.innerHTML = content;
  const zone = Object.assign(new CFDropZone(), { accept: "chair, thing" });
  zone.getBoundingClientRect = () => new DOMRect(100, 100, 100, 100);
  const events: string[] = [];
  const dropped: unknown[] = [];
  for (const name of ["cf-drag-start", "cf-drag-end"]) {
    source.addEventListener(name, () => events.push(name));
  }
  for (const name of ["cf-drag-enter", "cf-drag-leave"]) {
    zone.addEventListener(name, () => events.push(name));
  }
  zone.addEventListener("cf-drop", (event) => {
    dropped.push((event as CustomEvent).detail.sourceCell);
  });
  await mount(source);
  await mount(zone);
  // happy-dom has no pointer capture.
  source.shadowRoot!.querySelector<HTMLElement>(".drag-body")!
    .setPointerCapture = () => {};
  return { source, zone, events, dropped };
}

/** Presses on the source's content, which happy-dom does not route itself. */
function press(
  source: RowCFDragSource,
  pointerType = "mouse",
  pointerId = 1,
) {
  boundHandler<
    Pick<
      PointerEvent,
      | "target"
      | "clientX"
      | "clientY"
      | "pointerId"
      | "pointerType"
      | "isPrimary"
    >
  >(source.render(), "@pointerdown", source)({
    target: source.firstElementChild!,
    clientX: 10,
    clientY: 10,
    pointerId,
    pointerType,
    isPrimary: pointerId === 1,
  });
}

/** Dispatches a pointer event of `type` at (`x`, `y`) on the document. */
function pointer(type: string, x: number, y: number, pointerId = 1) {
  document.dispatchEvent(
    new PointerEvent(type, { clientX: x, clientY: y, pointerId }),
  );
}

/** Whether the source keeps the browser from scrolling with the finger. */
function holdsTheFinger(source: RowCFDragSource): boolean {
  const move = new Event("touchmove", { bubbles: true, cancelable: true });
  source.dispatchEvent(move);
  return move.defaultPrevented;
}

/** Lets the drop, which waits for the row, reach its zone. */
async function landed() {
  for (let i = 0; i < 10; i++) await Promise.resolve();
}

describe("cf-drag-source", () => {
  afterEach(() => {
    pointer("pointercancel", 0, 0);
    document.body.replaceChildren();
  });

  it("drops its row where the mouse lets go", async () => {
    const { source, events, dropped } = await mountRoom();
    press(source);
    pointer("pointermove", 12, 12);
    expect(getCurrentDrag()).toBe(null);
    pointer("pointermove", 150, 150);
    expect(getCurrentDrag()?.preview.style.left).toBe("160px");
    pointer("pointerup", 150, 150);
    await landed();

    expect(dropped).toEqual([LAMP]);
    expect(events).toEqual([
      "cf-drag-enter",
      "cf-drag-start",
      "cf-drag-leave",
      "cf-drag-end",
    ]);
    expect(getCurrentDrag()).toBe(null);
  });

  it("drops nothing outside of a zone, or when the browser cancels the drag", async () => {
    const { source, dropped } = await mountRoom();
    press(source);
    pointer("pointermove", 150, 150);
    pointer("pointermove", 300, 300);
    pointer("pointerup", 300, 300);

    press(source);
    pointer("pointermove", 150, 150);
    pointer("pointercancel", 150, 150);
    await landed();

    expect(dropped).toEqual([]);
    expect(getCurrentDrag()).toBe(null);
  });

  it("uses the release position when the last move was inside the zone", async () => {
    const { source, dropped } = await mountRoom();
    press(source);
    pointer("pointermove", 150, 150);
    pointer("pointerup", 230, 150);
    await landed();
    expect(dropped).toEqual([]);
  });

  it("keeps the first drag when another finger presses another source", async () => {
    const { source, dropped } = await mountRoom();
    const other = await mountRoom("<span>Chair</span>");
    other.source.cell = { row: "chair" };
    {
      using time = new FakeTime();
      press(source, "touch");
      press(other.source, "touch", 2);
      time.tick(300);
    }
    expect(getCurrentDrag()?.cell).toBe(LAMP);
    pointer("pointermove", 150, 150);
    pointer("pointerup", 150, 150);
    pointer("pointerup", 150, 150, 2);
    await landed();
    expect(other.events).not.toContain("cf-drag-start");
    expect(dropped).toEqual([LAMP]);
  });

  it("follows only the pointer that pressed it", async () => {
    const { source, dropped } = await mountRoom();
    press(source);
    pointer("pointermove", 150, 150, 2);
    expect(getCurrentDrag()).toBe(null);
    pointer("pointermove", 150, 150);
    pointer("pointerup", 150, 150, 2);
    expect(getCurrentDrag()?.cell).toBe(LAMP);
    pointer("pointerup", 150, 150);
    await landed();
    expect(dropped).toEqual([LAMP]);
  });

  it("does not start a drag when it is disabled or a control in it is pressed", async () => {
    const { source } = await mountRoom("<button>Open</button>");
    press(source);
    pointer("pointermove", 150, 150);
    expect(getCurrentDrag()).toBe(null);

    source.innerHTML = "<span>Lamp</span>";
    source.disabled = true;
    press(source);
    pointer("pointermove", 150, 150);
    expect(getCurrentDrag()).toBe(null);
  });

  it("does not accept a drag of another type", async () => {
    const { source, dropped, events } = await mountRoom();
    source.type = "person";
    press(source);
    pointer("pointermove", 150, 150);
    pointer("pointerup", 150, 150);
    await landed();
    expect(dropped).toEqual([]);
    expect(events).toEqual(["cf-drag-start", "cf-drag-end"]);
  });

  describe("under a finger", () => {
    it("drags after the finger has rested on it", async () => {
      const { source, dropped } = await mountRoom();
      {
        using time = new FakeTime();
        press(source, "touch");
        expect(holdsTheFinger(source)).toBe(false);
        time.tick(300);
      }
      expect(holdsTheFinger(source)).toBe(true);
      pointer("pointermove", 150, 150);
      pointer("pointerup", 150, 150);
      await landed();
      expect(dropped).toEqual([LAMP]);
      expect(holdsTheFinger(source)).toBe(false);
    });

    it("leaves a finger that moves at once to scroll", async () => {
      const { source, events, dropped } = await mountRoom();
      using time = new FakeTime();
      press(source, "touch");
      pointer("pointermove", 10, 40);
      time.tick(300);
      expect(holdsTheFinger(source)).toBe(false);
      pointer("pointermove", 150, 150);
      pointer("pointerup", 150, 150);
      await landed();
      expect(events).toEqual([]);
      expect(dropped).toEqual([]);
    });

    it("starts one drag when a second finger rests on it too", async () => {
      const { source, events, dropped } = await mountRoom();
      {
        using time = new FakeTime();
        press(source, "touch");
        time.tick(100);
        press(source, "touch", 2);
        time.tick(300);
      }
      expect(events).toEqual(["cf-drag-start"]);
      const { preview } = getCurrentDrag()!;
      pointer("pointermove", 300, 300, 2);
      pointer("pointermove", 150, 150);
      pointer("pointerup", 150, 150);
      await landed();
      expect(dropped).toEqual([LAMP]);
      expect(preview.isConnected).toBe(false);
    });

    it("starts no drag when it is disabled before the finger has rested", async () => {
      const { source, events } = await mountRoom();
      using time = new FakeTime();
      press(source, "touch");
      source.disabled = true;
      time.tick(300);
      source.disabled = false;
      pointer("pointermove", 150, 150);
      expect(events).toEqual([]);
      expect(getCurrentDrag()).toBe(null);
    });

    it("drops nothing after a long press that does not move", async () => {
      const { source, zone, dropped } = await mountRoom();
      zone.getBoundingClientRect = () => new DOMRect(0, 0, 100, 100);
      {
        using time = new FakeTime();
        press(source, "touch");
        time.tick(300);
      }
      pointer("pointerup", 10, 10);
      await landed();
      expect(dropped).toEqual([]);
    });
  });

  it("starts no drag when the page removes it during the press", async () => {
    const { source, events } = await mountRoom();
    press(source);
    source.remove();
    pointer("pointermove", 150, 150);
    expect(events).toEqual([]);
  });

  it("drops the row that the source shows when the drag begins", async () => {
    const { source, dropped } = await mountRoom();
    press(source);
    const chair = { row: "chair" };
    source.cell = chair;
    await source.updateComplete;
    pointer("pointermove", 150, 150);
    pointer("pointerup", 150, 150);
    await landed();
    expect(dropped).toEqual([chair]);
  });
});
