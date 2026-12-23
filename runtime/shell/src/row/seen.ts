/** Decides whether a person can see the embedded control they are using. */

/** Narrowest view a person can read, in pixels. */
const narrowest = 80;

/** Smallest opening a scrolling box may show a larger view through, in pixels. */
const opening = { width: 160, height: 80 };

/** Milliseconds between checks of the guest frames in a view. */
const frameInterval = 250;

/** Events through which a person acts on a view or prepares to. */
const gestures = [
  "pointerdown",
  "mousedown",
  "pointerup",
  "mouseup",
  "click",
  "auxclick",
  "dblclick",
  "contextmenu",
  "keydown",
  "beforeinput",
  // An input method can change the text without a `beforeinput` to cancel.
  "input",
  "compositionstart",
  "compositionupdate",
  "compositionend",
  "change",
  "cut",
  "paste",
  "dragstart",
  "drop",
  "submit",
  // A drop zone learns of a drag from the source, wherever that is, and not
  // from a pointer event in the view.
  "cf-drag-enter",
  "cf-drag-leave",
  "cf-drop",
];

interface Box {
  readonly left: number;
  readonly top: number;
  readonly right: number;
  readonly bottom: number;
}

/** Reads the box a node is drawn in, through slots and shadow roots. */
function parentOf(element: Element): Element | null {
  if (element.assignedSlot) return element.assignedSlot;
  const parent = element.parentNode;
  return parent instanceof ShadowRoot ? parent.host : element.parentElement;
}

/** The area two boxes share, if there is any. */
function shared(a: Box, b: Box): Box | undefined {
  const area = {
    left: Math.max(a.left, b.left),
    top: Math.max(a.top, b.top),
    right: Math.min(a.right, b.right),
    bottom: Math.min(a.bottom, b.bottom),
  };
  if (area.right > area.left && area.bottom > area.top) return area;
}

/**
 * Whether a scrolling box shows enough of something for a person to tell what
 * it is: most of it, or as much as the smallest opening shows.
 */
function enough(part: Box, whole: Box): boolean {
  const shows = (part: number, whole: number, minimum: number) =>
    part >= Math.min(whole * 2 / 3, minimum) - 1;
  return shows(
    part.right - part.left,
    whole.right - whole.left,
    opening.width,
  ) &&
    shows(part.bottom - part.top, whole.bottom - whole.top, opening.height);
}

/** Whether one axis of a clipping ancestor leaves the view room. */
function fits(
  overflow: string,
  [start, end]: readonly [number, number],
  [clipStart, clipEnd]: readonly [number, number],
  minimum: number,
) {
  // A person can scroll the rest into view, provided the opening is usable.
  if (overflow === "auto" || overflow === "scroll") {
    return clipEnd - clipStart >= Math.min(end - start, minimum) - 1;
  }
  return start >= clipStart - 1 && end <= clipEnd + 1;
}

/**
 * The part of the view in sight through the scrolling boxes around it. Gives
 * nothing unless every surrounding element draws the view opaquely and leaves
 * it room. The view's own content is outside this check.
 */
function unobscured(view: Element): Box | undefined {
  const whole = view.getBoundingClientRect();
  if (whole.width < narrowest || whole.height <= 0) return;
  let part: Box = whole;
  for (let at: Element | null = view; at; at = parentOf(at)) {
    const style = getComputedStyle(at);
    if (Number(style.opacity) !== 1 || style.visibility !== "visible") return;
    if (
      at === view || at === document.body || at === document.documentElement
    ) continue;
    const { overflowX, overflowY } = style;
    if (overflowX === "visible" && overflowY === "visible") continue;
    const clip = at.getBoundingClientRect();
    if (
      !fits(
        overflowX,
        [part.left, part.right],
        [clip.left, clip.right],
        opening.width,
      ) ||
      !fits(
        overflowY,
        [part.top, part.bottom],
        [clip.top, clip.bottom],
        opening.height,
      )
    ) return;
    const rest = shared(part, clip);
    if (!rest || !enough(rest, whole)) return;
    part = rest;
  }
  return part;
}

/** Lists the elements drawn outside a view, through open shadow roots. */
function* elementsOutside(
  view: Element,
  root: ParentNode = document,
): Generator<Element> {
  for (const element of root.children) {
    if (element === view) continue;
    yield element;
    if (element.shadowRoot) yield* elementsOutside(view, element.shadowRoot);
    yield* elementsOutside(view, element);
  }
}

/** How far a computed `box-shadow` reaches beyond its element on each side. */
function shadowReach(shadows: string) {
  const reach = { left: 0, top: 0, right: 0, bottom: 0 };
  // A comma inside parentheses separates the parts of a color.
  for (const shadow of shadows.split(/,(?![^(]*\))/)) {
    if (shadow.includes("inset")) continue;
    const [x = 0, y = 0, blur = 0, spread = 0] = Array.from(
      shadow.matchAll(/(-?[\d.]+(?:e[+-]?\d+)?)px/g),
      ([, size]) => Number(size),
    );
    reach.left = Math.max(reach.left, blur + spread - x);
    reach.top = Math.max(reach.top, blur + spread - y);
    reach.right = Math.max(reach.right, blur + spread + x);
    reach.bottom = Math.max(reach.bottom, blur + spread + y);
  }
  return reach;
}

/**
 * Whether this is the text `cf-drag-source` draws beside the pointer. A
 * pattern cannot add a child to the page's body.
 */
function dragPreview(element: Element) {
  return element.parentElement === document.body &&
    element.hasAttribute("data-drag-preview");
}

/**
 * Areas outside the view that can be painted over it although hit testing
 * passes through them: shadows, and elements that take no pointer events.
 * One that lies behind the view counts too, because nothing here can tell.
 */
function untouchable(view: Element): Box[] {
  const around = new Set<Element>();
  for (let at: Element | null = view; at; at = parentOf(at)) around.add(at);
  const areas: Box[] = [];
  for (const element of elementsOutside(view)) {
    if (around.has(element) || dragPreview(element)) continue;
    const { pointerEvents, boxShadow, visibility, opacity } = getComputedStyle(
      element,
    );
    const passes = pointerEvents === "none";
    if (!passes && boxShadow === "none") continue;
    if (visibility !== "visible" || opacity === "0") continue;
    const box = element.getBoundingClientRect();
    const reach = shadowReach(boxShadow);
    if (!passes && Object.values(reach).every((size) => size <= 0)) continue;
    areas.push({
      left: box.left - reach.left,
      top: box.top - reach.top,
      right: box.right + reach.right,
      bottom: box.bottom + reach.bottom,
    });
  }
  return areas;
}

/** Whether most of a box on the screen shows this view and nothing else. */
function onTop(view: Element, box: Box, covers: readonly Box[]): boolean {
  let sampled = 0;
  let hits = 0;
  for (const across of [0.1, 0.3, 0.5, 0.7, 0.9]) {
    for (const down of [0.1, 0.3, 0.5, 0.7, 0.9]) {
      const x = box.left + (box.right - box.left) * across;
      const y = box.top + (box.bottom - box.top) * down;
      const top = document.elementFromPoint(x, y);
      if (!top) continue;
      sampled++;
      if (
        view.contains(top) &&
        !covers.some((cover) =>
          x >= cover.left && x <= cover.right && y >= cover.top &&
          y <= cover.bottom
        )
      ) hits++;
    }
  }
  return hits * 3 > sampled * 2;
}

/** The elements of a view that a gesture went through, innermost first. */
function pathIn(view: Element, event: Event): Element[] {
  const path = event.composedPath();
  return path.slice(0, path.indexOf(view))
    .filter((node): node is Element => node instanceof Element);
}

/** The control a gesture reached, or the closest element it was sent to. */
function controlOf(view: Element, inside: readonly Element[]): Element {
  return inside.find((node) =>
    node.matches("button,a,input,select,textarea,label,summary,[tabindex]")
  ) ?? inside[0] ?? view;
}

/** The part of a box that lies on the screen, if any does. */
function onScreen(box: Box): Box | undefined {
  return shared(box, {
    left: 0,
    top: 0,
    right: innerWidth,
    bottom: innerHeight,
  });
}

/** Whether a gesture on this view reached something the person could see. */
export function seen(view: Element, event: Event): boolean {
  const part = unobscured(view);
  const around = part && onScreen(part);
  if (!around) return false;
  const covers = untouchable(view);
  if (!onTop(view, around, covers)) return false;
  const inside = pathIn(view, event);
  const control = controlOf(view, inside).getBoundingClientRect();
  // The browser draws a modal dialog above the page and not in the view's box.
  if (inside.some((node) => node.matches("dialog[open]"))) {
    return onTop(view, control, covers);
  }
  const shown = shared(control, part);
  return !!shown && enough(shown, control) && onTop(view, shown, covers);
}

/**
 * Takes each guest frame of a view out of use while the view's surroundings
 * hide it. A gesture inside a frame never reaches this document, so the check
 * comes before the gesture.
 */
function guardFrames(view: Element) {
  // A frame of a view embedded further in belongs to that view's own check.
  const frames = Array.from(view.querySelectorAll<HTMLElement>("cf-iframe"))
    .filter((frame) => frame.closest("cf-space-view") === view.parentElement);
  if (!frames.length || document.hidden) return;
  // An inert element does not answer the hit test.
  for (const frame of frames) frame.inert = false;
  const part = unobscured(view);
  const covers = part ? untouchable(view) : [];
  const around = onScreen(part ?? view.getBoundingClientRect());
  for (const frame of frames) {
    const whole = frame.getBoundingClientRect();
    const inPart = part ? shared(whole, part) : whole;
    const shown = inPart && onScreen(inPart);
    const away = !around || !shown;
    if (
      !away && part && enough(inPart, whole) && onTop(view, around, covers) &&
      onTop(view, shown, covers)
    ) continue;
    // A screen reader can still find a frame the person has scrolled past.
    // Only typing into it has to stop.
    frame.inert = !away;
    // Chrome keeps the focus in a frame that becomes inert.
    const focused = frame.shadowRoot?.activeElement;
    if (focused instanceof HTMLElement) focused.blur();
  }
}

/**
 * Stops each gesture on a view whose surroundings hide it, until the returned
 * function is called. The listener runs before any listener inside the view.
 */
export function requireSeen(view: Element): () => void {
  let warned = false;
  const check = (event: Event) => {
    if (seen(view, event)) return;
    event.stopImmediatePropagation();
    // The browser can still move the focus out and close a dialog.
    if (
      !(event instanceof KeyboardEvent && ["Tab", "Escape"].includes(event.key))
    ) event.preventDefault();
    if (warned) return;
    warned = true;
    console.warn(
      "An embedded view ignored a gesture because the page around it " +
        "narrows, clips, fades, or covers it.",
    );
  };
  for (const type of gestures) {
    view.addEventListener(type, check, { capture: true });
  }
  const timer = setInterval(() => guardFrames(view), frameInterval);
  return () => {
    clearInterval(timer);
    for (const type of gestures) {
      view.removeEventListener(type, check, { capture: true });
    }
  };
}
