// First, so that the document it installs is there for the module under test.
import "../../ui/src/v2/test-utils/dom.ts";

import { expect } from "@std/expect";
import { FakeTime } from "@std/testing/time";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

import { requireSeen } from "../src/row/seen.ts";
import { installGlobals } from "./browser-globals.ts";

/** Left, top, width and height of an element, in pixels. */
type Place = readonly [number, number, number, number];

/** The computed styles that the check reads. */
interface Style {
  opacity?: string;
  visibility?: string;
  overflowX?: string;
  overflowY?: string;
  pointerEvents?: string;
  boxShadow?: string;
}

/** Longer than the time between two checks of the guest frames. */
const nextCheck = 300;

/**
 * Where each element is drawn and how, since the test document has no layout.
 * Later entries lie over earlier ones.
 */
const drawn = new Map<Element, { place: Place; style: Style }>();

/** Draws an element, which has no other content yet, in `parent`. */
function draw(
  parent: ParentNode,
  place: Place,
  style: Style = {},
  tag = "div",
): HTMLElement {
  const element = document.createElement(tag);
  parent.append(element);
  drawn.set(element, { place, style });
  const [left, top, width, height] = place;
  element.getBoundingClientRect = () => new DOMRect(left, top, width, height);
  return element;
}

/** Returns the uppermost element at a point that takes pointer events. */
function elementFromPoint(x: number, y: number): Element | null {
  if (x < 0 || y < 0 || x >= innerWidth || y >= innerHeight) return null;
  const hit = [...drawn].findLast(([element, { place, style }]) => {
    const [left, top, width, height] = place;
    return element.isConnected && style.pointerEvents !== "none" &&
      !(element instanceof HTMLElement && element.inert) &&
      x >= left && x < left + width && y >= top && y < top + height;
  });
  return hit?.[0] ?? document.body;
}

/** Draws a view with one button in it, and starts checking its gestures. */
function drawView(
  parent: ParentNode = document.body,
  place: Place = [100, 100, 400, 300],
) {
  const view = draw(parent, place);
  const button = draw(view, [place[0], place[1], 60, 30], {}, "button");
  releases.push(requireSeen(view));
  return { view, button };
}

/** Sends a gesture to `target`, and reports what became of it. */
function send(target: Element, event: Event = click()) {
  let arrived = false;
  const arrive = () => arrived = true;
  target.addEventListener(event.type, arrive);
  target.dispatchEvent(event);
  target.removeEventListener(event.type, arrive);
  return { arrived, prevented: event.defaultPrevented };
}

function click() {
  return new MouseEvent("click", {
    bubbles: true,
    cancelable: true,
    composed: true,
  });
}

function press(key: string) {
  return new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true });
}

let releases: (() => void)[] = [];
let warnings: unknown[] = [];
let time: FakeTime;
let restore: () => void;

describe("requireSeen()", () => {
  beforeEach(() => {
    time = new FakeTime();
    warnings = [];
    const { warn } = console;
    console.warn = (...values: unknown[]) => void warnings.push(values);
    const original = document.elementFromPoint;
    document.elementFromPoint = elementFromPoint;
    const restoreGlobals = installGlobals({
      getComputedStyle: (element: Element) => ({
        opacity: "1",
        visibility: "visible",
        overflowX: "visible",
        overflowY: "visible",
        pointerEvents: "auto",
        boxShadow: "none",
        ...drawn.get(element)?.style,
      }),
    });
    restore = () => {
      restoreGlobals();
      document.elementFromPoint = original;
      console.warn = warn;
    };
  });

  afterEach(() => {
    for (const release of releases) release();
    releases = [];
    document.body.replaceChildren();
    drawn.clear();
    restore();
    time.restore();
  });

  it("delivers a gesture on a view in plain sight", () => {
    const { button } = drawView();
    expect(send(button)).toEqual({ arrived: true, prevented: false });
    expect(warnings).toEqual([]);
  });

  it("delivers a gesture sent to the view itself", () => {
    expect(send(drawView().view).arrived).toBe(true);
  });

  it("checks no more gestures once released", () => {
    const pane = draw(document.body, [0, 0, 600, 600], { opacity: "0.5" });
    const { button } = drawView(pane);
    expect(send(button).arrived).toBe(false);
    releases.pop()?.();
    expect(send(button).arrived).toBe(true);
  });

  it("warns once about a view that ignores gestures", () => {
    const pane = draw(document.body, [0, 0, 600, 600], { opacity: "0.5" });
    const { button } = drawView(pane);
    send(button);
    send(button);
    expect(warnings).toHaveLength(1);
  });

  it("cancels an ignored key press, except one that leaves the view", () => {
    const pane = draw(document.body, [0, 0, 600, 600], { opacity: "0.5" });
    const { button } = drawView(pane);
    const ignored = { arrived: false, prevented: true };
    expect(send(button, press("Enter"))).toEqual(ignored);
    for (const key of ["Tab", "Escape"]) {
      expect(send(button, press(key))).toEqual({
        arrived: false,
        prevented: false,
      });
    }
  });

  describe("the size and position of the view", () => {
    for (
      const [name, place, arrived] of [
        ["just wide enough to read", [100, 100, 80, 40], true],
        ["too narrow to read", [100, 100, 79, 40], false],
        ["without height", [100, 100, 400, 0], false],
        ["partly off the screen", [-20, 100, 400, 300], true],
        ["off the screen", [-500, 100, 400, 300], false],
      ] as const
    ) {
      it(`${arrived ? "accepts" : "refuses"} a view ${name}`, () => {
        const { view } = drawView(document.body, place);
        expect(send(view).arrived).toBe(arrived);
      });
    }
  });

  describe("the elements around the view", () => {
    // The view fills 100 to 500 across and 100 to 400 down.
    for (
      const [name, place, style, arrived] of [
        ["an ordinary element", [0, 0, 50, 50], {}, true],
        ["a faded element", [0, 0, 600, 600], { opacity: "0.9" }, false],
        ["a hidden element", [0, 0, 600, 600], { visibility: "hidden" }, false],
        [
          "an element that clips nothing of it",
          [100, 100, 400, 300],
          { overflowX: "hidden", overflowY: "hidden" },
          true,
        ],
        [
          "an element that clips its side",
          [100, 100, 300, 300],
          { overflowX: "hidden" },
          false,
        ],
        [
          "an element that clips its foot",
          [100, 100, 400, 200],
          { overflowY: "clip" },
          false,
        ],
        [
          "a scrolling element of a usable size",
          [100, 100, 160, 80],
          { overflowX: "auto", overflowY: "scroll" },
          true,
        ],
        [
          "a scrolling element too small to use",
          [100, 100, 160, 40],
          { overflowX: "auto", overflowY: "scroll" },
          false,
        ],
      ] as const
    ) {
      it(`${arrived ? "accepts" : "refuses"} a view in ${name}`, () => {
        const pane = draw(document.body, place, style);
        expect(send(drawView(pane).view).arrived).toBe(arrived);
      });
    }

    it("refuses a view in a shadow root whose host is faded", () => {
      const host = draw(document.body, [0, 0, 600, 600], { opacity: "0" });
      const { view } = drawView(host.attachShadow({ mode: "open" }));
      expect(send(view).arrived).toBe(false);
    });

    it("refuses a view whose slot lies in an element that clips it", () => {
      const host = draw(document.body, [0, 0, 600, 600]);
      const clip = draw(
        host.attachShadow({ mode: "open" }),
        [100, 100, 200, 300],
        { overflowX: "hidden" },
      );
      const slot = document.createElement("slot");
      clip.append(slot);
      const { view } = drawView(host);
      // happy-dom assigns no slots.
      Object.defineProperty(view, "assignedSlot", { value: slot });
      expect(send(view).arrived).toBe(false);
    });
  });

  describe("the elements over the view", () => {
    for (
      const [name, place, style, arrived] of [
        ["beside it", [600, 100, 400, 300], {}, true],
        ["over a corner of it", [440, 340, 100, 100], {}, true],
        ["over most of it", [100, 140, 400, 260], {}, false],
        ["over its button alone", [100, 100, 60, 30], {}, false],
        [
          "that passes clicks through",
          [100, 100, 400, 300],
          { pointerEvents: "none" },
          false,
        ],
        [
          "that is transparent and passes clicks through",
          [100, 100, 400, 300],
          { pointerEvents: "none", opacity: "0" },
          true,
        ],
        [
          "beside it with an ordinary shadow",
          [600, 100, 300, 300],
          { boxShadow: "rgba(0, 0, 0, 0.2) 0px 2px 8px 0px" },
          true,
        ],
        [
          "beside it with a shadow that covers it",
          [600, 100, 300, 300],
          { boxShadow: "rgb(0, 0, 0) -500px 0px 0px 0px" },
          false,
        ],
        [
          "beside it with a shadow inside itself",
          [600, 100, 300, 300],
          { boxShadow: "rgb(0, 0, 0) -500px 0px 0px 0px inset" },
          true,
        ],
      ] as const
    ) {
      it(`${arrived ? "accepts" : "refuses"} a view with one ${name}`, () => {
        const { button } = drawView();
        draw(document.body, place, style);
        expect(send(button).arrived).toBe(arrived);
      });
    }

    it("refuses a view under an element in another shadow root", () => {
      const { button } = drawView();
      const host = draw(document.body, [0, 0, 0, 0]);
      draw(host.attachShadow({ mode: "open" }), [100, 100, 400, 300], {
        pointerEvents: "none",
      });
      expect(send(button).arrived).toBe(false);
    });

    it("accepts the preview of a drag on the body, and nowhere else", () => {
      const { button } = drawView();
      const pane = draw(document.body, [0, 0, 0, 0]);
      const preview = draw(document.body, [100, 100, 400, 300], {
        pointerEvents: "none",
      });
      preview.dataset.dragPreview = "";
      expect(send(button).arrived).toBe(true);
      pane.append(preview);
      expect(send(button).arrived).toBe(false);
    });
  });

  describe("the guest frames in the view", () => {
    /** Draws a view as the shell does, with one guest frame in it. */
    function drawFrame(place: Place = [100, 200, 400, 200]) {
      const host = draw(
        document.body,
        [100, 100, 400, 300],
        {},
        "cf-space-view",
      );
      const { view } = drawView(host);
      return { view, frame: draw(view, place, {}, "cf-iframe") };
    }

    it("leaves a frame in plain sight in use", () => {
      const { frame } = drawFrame();
      time.tick(nextCheck);
      expect(frame.inert).toBe(false);
    });

    it("takes a covered frame out of use until the cover is gone", () => {
      const { frame } = drawFrame();
      const cover = draw(document.body, [100, 100, 400, 300]);
      time.tick(nextCheck);
      expect(frame.inert).toBe(true);
      cover.remove();
      time.tick(nextCheck);
      expect(frame.inert).toBe(false);
    });

    it("takes the focus from a frame that goes out of use", () => {
      const { frame } = drawFrame();
      const guest = document.createElement("input");
      frame.attachShadow({ mode: "open" }).append(guest);
      guest.focus();
      expect(frame.shadowRoot?.activeElement).toBe(guest);
      draw(document.body, [100, 100, 400, 300]);
      time.tick(nextCheck);
      expect(frame.shadowRoot?.activeElement).toBe(null);
    });

    it("leaves a frame the person has scrolled past to a screen reader", () => {
      const { frame } = drawFrame([100, 5000, 400, 200]);
      time.tick(nextCheck);
      expect(frame.inert).toBe(false);
    });

    it("leaves the frame of an inner view to that view's own check", () => {
      const { view } = drawFrame();
      const inner = draw(view, [100, 100, 40, 40], {}, "cf-space-view");
      const frame = draw(
        draw(inner, [100, 100, 40, 40]),
        [100, 100, 40, 40],
        {},
        "cf-iframe",
      );
      draw(document.body, [100, 100, 400, 300]);
      time.tick(nextCheck);
      expect(frame.inert).toBe(false);
    });
  });
});
