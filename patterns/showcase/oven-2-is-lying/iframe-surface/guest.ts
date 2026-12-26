/** A clear sheet between the picture and its pins that knows where it is touched. */

import { connect } from "@commonfabric/pattern-language/guest";

import type { TouchContract } from "./contract.ts";

/** A finger that moves less than this many pixels has pressed, not dragged. */
const SLIP = 9;

/** How far two fingers spread, as a ratio, for one step of zoom. */
const SPREAD = 1.3;

type Point = { x: number; y: number };

connect<TouchContract>().then((guest) => {
  const sheet = document.getElementById("sheet")!;

  const name = () => {
    sheet.setAttribute("aria-label", guest.inputs.label ?? "");
  };
  name();
  guest.onChange(name);

  // The sheet is as large as the picture. Only the browser knows how much of
  // it the opening shows. The page may be scrolled, so the largest share of
  // the height since the picture last changed its size is the opening's.
  let across = 1;
  let upright = 0;
  const watch = new IntersectionObserver((entries) => {
    const { intersectionRect: seen, boundingClientRect: whole } = entries.at(
      -1,
    )!;
    if (seen.width === 0 || seen.height === 0) return;
    across = seen.width / whole.width;
    upright = Math.max(upright, seen.height / whole.height);
    // While the picture fits, a finger that moves up or down scrolls the page.
    sheet.style.touchAction = upright > 0.9 ? "pan-y" : "none";
  }, { threshold: Array.from({ length: 101 }, (_, i) => i / 100) });
  const measure = () => {
    upright = 0;
    watch.unobserve(sheet);
    watch.observe(sheet);
  };
  measure();
  addEventListener("resize", measure);

  /** Fingers on the sheet. A dragged sheet moves, so distances use the screen. */
  const fingers = new Map<number, Point>();
  let start: Point | undefined;
  let told: Point = { x: 0, y: 0 };
  let aim: Point | undefined;
  let dragged = false;
  let spread = 0;
  let following = false;

  const apart = () => {
    const [a, b] = [...fingers.values()];
    return Math.hypot(a.x - b.x, a.y - b.y);
  };

  /** Starts to measure a drag from one finger. */
  const hold = (finger: Point) => {
    start = finger;
    told = finger;
    aim = undefined;
  };

  /**
   * Moves the picture to the newest place of the finger. The next movement
   * waits until the picture has taken the one before, so that a slow phone
   * makes fewer and longer ones instead of falling behind.
   */
  const follow = async () => {
    if (following) return;
    following = true;
    while (aim !== undefined) {
      const finger = aim;
      aim = undefined;
      // The part of the picture that does not fit in the opening.
      const hidden = {
        x: (1 - across) * innerWidth,
        y: (1 - upright) * innerHeight,
      };
      const x = hidden.x < 1 ? 0 : (told.x - finger.x) / hidden.x;
      const y = hidden.y < 1 ? 0 : (told.y - finger.y) / hidden.y;
      told = finger;
      await guest.verbs.drag({ x, y }).catch(() => undefined);
      await new Promise(requestAnimationFrame);
    }
    following = false;
  };

  sheet.addEventListener("pointerdown", (event) => {
    if (event.button !== 0) return;
    sheet.setPointerCapture(event.pointerId);
    fingers.set(event.pointerId, { x: event.screenX, y: event.screenY });
    if (fingers.size === 1) {
      dragged = false;
      hold({ x: event.screenX, y: event.screenY });
    } else if (fingers.size === 2) {
      dragged = true;
      aim = undefined;
      spread = apart();
    }
  });

  sheet.addEventListener("pointermove", (event) => {
    if (!fingers.has(event.pointerId)) return;
    fingers.set(event.pointerId, { x: event.screenX, y: event.screenY });
    if (fingers.size === 2) {
      const ratio = apart() / spread;
      if (ratio > SPREAD || ratio < 1 / SPREAD) {
        spread = apart();
        void guest.verbs.step({ by: ratio > 1 ? 1 : -1 });
      }
      return;
    }
    if (start === undefined) return;
    const distance = Math.hypot(
      event.screenX - start.x,
      event.screenY - start.y,
    );
    if (distance >= SLIP) dragged = true;
    if (!dragged) return;
    aim = { x: event.screenX, y: event.screenY };
    void follow();
  });

  const release = (event: PointerEvent) => {
    fingers.delete(event.pointerId);
    if (fingers.size === 0) start = undefined;
    else if (fingers.size === 1) hold([...fingers.values()][0]);
  };
  sheet.addEventListener("pointercancel", release);
  sheet.addEventListener("pointerup", (event) => {
    const pressed = start !== undefined && !dragged && fingers.size === 1;
    release(event);
    if (!pressed) return;

    // The pin arrives from the pattern. The ring says at once that it will.
    const ring = document.createElement("div");
    ring.className = "ring";
    ring.style.left = `${event.clientX}px`;
    ring.style.top = `${event.clientY}px`;
    ring.addEventListener("animationend", () => ring.remove());
    document.body.append(ring);
    void guest.verbs.press({
      x: event.clientX / innerWidth,
      y: event.clientY / innerHeight,
    });
  });

  void guest.verbs.ready();
});
