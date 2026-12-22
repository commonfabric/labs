/** Decides whether a person can see the embedded control they are using. */

/** Smallest part of a view a surrounding box may leave showing, in pixels. */
const least = { width: 160, height: 80 };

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
  "change",
  "cut",
  "paste",
  "dragstart",
  "drop",
  "submit",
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

/** Whether one axis of a clipping ancestor leaves enough of the view showing. */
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
 * Whether every surrounding element draws the view opaquely and leaves it
 * room. The view's own content is outside this check.
 */
function unobscured(view: Element): boolean {
  let box: Box = view.getBoundingClientRect();
  if (box.right - box.left < least.width || box.bottom <= box.top) return false;
  for (let at: Element | null = view; at; at = parentOf(at)) {
    const style = getComputedStyle(at);
    if (Number(style.opacity) !== 1 || style.visibility !== "visible") {
      return false;
    }
    if (
      at === view || at === document.body || at === document.documentElement
    ) continue;
    const { overflowX, overflowY } = style;
    if (overflowX === "visible" && overflowY === "visible") continue;
    const clip = at.getBoundingClientRect();
    if (
      !fits(
        overflowX,
        [box.left, box.right],
        [clip.left, clip.right],
        least.width,
      ) ||
      !fits(
        overflowY,
        [box.top, box.bottom],
        [clip.top, clip.bottom],
        least.height,
      )
    ) return false;
    box = clip;
  }
  return true;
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
 * Areas outside the view that can be painted over it although hit testing
 * passes through them: shadows, and elements that take no pointer events.
 * One that lies behind the view counts too, because nothing here can tell.
 */
function untouchable(view: Element): Box[] {
  const around = new Set<Element>();
  for (let at: Element | null = view; at; at = parentOf(at)) around.add(at);
  const areas: Box[] = [];
  for (const element of elementsOutside(view)) {
    if (around.has(element)) continue;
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

/** The control a gesture reached, or the closest element it was sent to. */
function controlOf(view: Element, event: Event): Element {
  const path = event.composedPath();
  const inside = path.slice(0, path.indexOf(view))
    .filter((node): node is Element => node instanceof Element);
  return inside.find((node) =>
    node.matches("button,a,input,select,textarea,label,summary,[tabindex]")
  ) ?? inside[0] ?? view;
}

/** Whether a gesture on this view reached something the person could see. */
export function seen(view: Element, event: Event): boolean {
  if (!unobscured(view)) return false;
  const box = view.getBoundingClientRect();
  const shown = {
    left: Math.max(box.left, 0),
    top: Math.max(box.top, 0),
    right: Math.min(box.right, innerWidth),
    bottom: Math.min(box.bottom, innerHeight),
  };
  if (shown.right <= shown.left || shown.bottom <= shown.top) return false;
  const covers = untouchable(view);
  return onTop(view, shown, covers) &&
    onTop(view, controlOf(view, event).getBoundingClientRect(), covers);
}

/**
 * Stops each gesture on a view whose surroundings hide it. The listener runs
 * before any listener inside the view.
 */
export function requireSeen(view: Element) {
  const check = (event: Event) => {
    // Focus can always leave a view, and a dialog in it can close.
    if (
      event instanceof KeyboardEvent && ["Tab", "Escape"].includes(event.key)
    ) return;
    if (seen(view, event)) return;
    event.preventDefault();
    event.stopImmediatePropagation();
  };
  for (const type of gestures) {
    view.addEventListener(type, check, { capture: true });
  }
}
