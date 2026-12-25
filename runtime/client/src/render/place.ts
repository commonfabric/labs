/**
 * Where a pointer pressed, moved or was released inside an element. The browser
 * measures `offsetX` from the element that was hit, which can be a child, and
 * `clientX` from the window. A pattern needs the place in the element that has
 * the handler.
 */

/** A place in an element, with the size that the element has in its page. */
export interface EventPlace {
  /** From 0 at the left edge to 1 at the right one. */
  readonly fractionX: number;

  /** From 0 at the top edge to 1 at the bottom one. */
  readonly fractionY: number;

  /** In CSS pixels, before the element or the page around it is transformed. */
  readonly width: number;
  readonly height: number;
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
  element: Element,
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
  let width: number;
  let height: number;
  const shape = element instanceof SVGGraphicsElement &&
    element.ownerSVGElement !== null;
  if (shape) {
    const box = element.getBBox();
    const drawn = element.getScreenCTM();
    if (!drawn) return undefined;
    around(drawn);
    width = box.width * Math.hypot(a, b);
    height = box.height * Math.hypot(c, d);
    const [across, down] = [Math.hypot(a, b) || 1, Math.hypot(c, d) || 1];
    [a, b, c, d] = [a / across, b / across, c / down, d / down];
  } else {
    const box = element instanceof HTMLElement
      ? [element.offsetWidth, element.offsetHeight]
      : [element.clientWidth, element.clientHeight];
    [width, height] = [box[0]!, box[1]!];
    // Slotted and shadow elements are drawn inside their slot and their host.
    let at: Node | null = element;
    while (at) {
      if (at instanceof Element) {
        const style = getComputedStyle(at);
        // CSS applies `transform` first, then `scale`, then `rotate`.
        const { transform, scale, rotate } = style;
        if (transform !== "none") around(new DOMMatrixReadOnly(transform));
        if (scale && scale !== "none") {
          const [x, y = x] = scale.split(" ").map(Number);
          around(new DOMMatrixReadOnly([x!, 0, 0, y!, 0, 0]));
        }
        if (rotate && rotate !== "none") {
          around(
            new DOMMatrixReadOnly(
              rotate.includes(" ")
                ? `rotate3d(${
                  rotate.replace(/^x /, "1 0 0 ").replace(/^y /, "0 1 0 ")
                    .replace(/^z /, "0 0 1 ").split(" ").join(",")
                })`
                : `rotate(${rotate})`,
            ),
          );
        }
      }
      at = (at instanceof Element ? at.assignedSlot : null) ?? at.parentNode ??
        (at instanceof ShadowRoot ? at.host : null);
    }
  }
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
  if (Number.isNaN(fractionX) || Number.isNaN(fractionY) || !(expected > 0)) {
    return undefined;
  }
  if (!(width > 0) || !(height > 0) || area === 0) return undefined;
  return { fractionX, fractionY, width, height };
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
