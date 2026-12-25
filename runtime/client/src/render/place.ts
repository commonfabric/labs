/**
 * Where a pointer pressed, moved or was released inside an element. The browser
 * measures `offsetX` from the element that was hit, which can be a child, and
 * `clientX` from the window. A pattern needs the place in the element that has
 * the handler.
 */

const PLACED = new Set(["click", "pointerdown", "pointermove", "pointerup"]);

/**
 * A place in an element. It says nothing about the element's size, which
 * follows from the text that is shown there, and so can tell of a private one.
 */
export interface EventPlace {
  /** From 0 at the left edge to 1 at the right one. */
  readonly fractionX: number;

  /** From 0 at the top edge to 1 at the bottom one. */
  readonly fractionY: number;
}

/**
 * Finds a point of the window in an element that can be turned, scaled or
 * skewed, together with any element around it. The element's box is drawn as a
 * parallelogram, and the browser's bounding rectangle has the same center. So
 * the point's distance from that center, with the transforms undone, is its
 * distance from the center of the box. Returns `undefined` for an element that
 * covers no area. The function uses nothing outside of it, so that a browser
 * test can send it to a page.
 */
export function placeAt(
  element: HTMLElement,
  clientX: number,
  clientY: number,
): EventPlace | undefined {
  // The part of the transforms without their shifts: x' = ax + cy, y' = bx + dy.
  let [a, b, c, d] = [1, 0, 0, 1];
  const around = (m: DOMMatrixReadOnly) => {
    [a, b, c, d] = [
      m.a * a + m.c * b,
      m.b * a + m.d * b,
      m.a * c + m.c * d,
      m.b * c + m.d * d,
    ];
  };
  // Slotted and shadow elements are drawn inside their slot and their host.
  let at: Node | null = element;
  while (at) {
    if (at instanceof Element) {
      // CSS applies `transform` first, then `scale`, then `rotate`.
      const { transform, scale, rotate } = getComputedStyle(at);
      if (transform !== "none") around(new DOMMatrixReadOnly(transform));
      if (scale && scale !== "none") {
        const [x, y = x] = scale.split(" ").map(Number);
        around(new DOMMatrixReadOnly([x!, 0, 0, y!, 0, 0]));
      }
      if (rotate && rotate !== "none") {
        // One angle turns the element in the page, and an axis goes before it.
        const axis = rotate.replace(/^x /, "1 0 0 ").replace(/^y /, "0 1 0 ")
          .replace(/^z /, "0 0 1 ").split(" ").join(",");
        around(
          new DOMMatrixReadOnly(
            axis.includes(",") ? `rotate3d(${axis})` : `rotate(${axis})`,
          ),
        );
      }
    }
    at = (at instanceof Element ? at.assignedSlot : null) ?? at.parentNode ??
      (at instanceof ShadowRoot ? at.host : null);
  }
  const { offsetWidth: width, offsetHeight: height } = element;
  const drawn = element.getBoundingClientRect();
  // CSS `zoom` changes the drawn size and is in none of the transforms.
  const expected = (Math.abs(a) + Math.abs(b)) * width +
    (Math.abs(c) + Math.abs(d)) * height;
  const zoom = (drawn.width + drawn.height) / expected;
  const area = (a * d - b * c) * zoom;
  const x = clientX - (drawn.left + drawn.right) / 2;
  const y = clientY - (drawn.top + drawn.bottom) / 2;
  const within = (value: number) => Math.min(1, Math.max(0, value + 0.5));
  const fractionX = within((d * x - c * y) / area / width);
  const fractionY = within((a * y - b * x) / area / height);
  // A box without an area divides by zero.
  if (!(width > 0 && height > 0 && Math.abs(area) > 0)) return undefined;
  return { fractionX, fractionY };
}

/**
 * Whether the person pointed at a place. The browser sends a click also for
 * Enter, for Space, for a screen reader and for a press on the control's label.
 * Its coordinates are then made up or belong to another element.
 */
export function hasPlace(event: Event): event is MouseEvent {
  if (typeof MouseEvent === "undefined" || !(event instanceof MouseEvent)) {
    return false;
  }
  if (event.type !== "click") return true;
  if (
    event.detail === 0 ||
    typeof PointerEvent !== "undefined" && event instanceof PointerEvent &&
      event.pointerType === ""
  ) return false;
  // A press on a label reaches its control with the label's coordinates.
  const [target] = event.composedPath();
  if (!(target instanceof HTMLElement) || !("labels" in target)) return true;
  const { left, right, top, bottom } = target.getBoundingClientRect();
  const { clientX: x, clientY: y } = event;
  const labels = target.labels as NodeList | null;
  return !labels?.length ||
    x >= left && x <= right && y >= top && y <= bottom;
}

/** The point of the window to which the event belongs. */
function pointOf(event: Event) {
  if (event.type !== "cf-drop") {
    const placed = PLACED.has(event.type) && hasPlace(event);
    return placed ? { x: event.clientX, y: event.clientY } : undefined;
  }
  // A drop zone sends its own event when the person lets go of a row.
  const detail: unknown = event instanceof CustomEvent && event.detail;
  if (!detail || typeof detail !== "object") return undefined;
  if (!("pointerX" in detail) || !("pointerY" in detail)) return undefined;
  const { pointerX: x, pointerY: y } = detail;
  return typeof x === "number" && typeof y === "number" ? { x, y } : undefined;
}

/** The place of the event that was read last, for each of its fields. */
let read:
  | { element: unknown; event: Event; place: EventPlace | undefined }
  | undefined;

/** Where in `element` the person pointed. A DOM adapter has no layout. */
export function eventPlace(
  element: unknown,
  event: Event,
): EventPlace | undefined {
  if (
    typeof HTMLElement === "undefined" || !(element instanceof HTMLElement)
  ) return undefined;
  if (read?.event !== event || read.element !== element) {
    const point = pointOf(event);
    const place = point && placeAt(element, point.x, point.y);
    read = { element, event, place };
  }
  return read.place;
}
