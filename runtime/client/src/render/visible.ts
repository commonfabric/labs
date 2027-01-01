/** Tests whether a person could see a reviewed control and what it confirms. */

import { opacityBeforePulse } from "./signs.ts";

/**
 * Why a press does not count: something hides or covers a part, or a part is
 * only scrolled out of view.
 */
type Obstacle = "covered" | "away";

/** What a person could not see of what a press confirms. */
export interface Unseen {
  readonly reason: Obstacle;

  /** The place of the value in the list, if it is not the control itself. */
  readonly value?: number;
}

/** What a press on a reviewed control confirms. */
export interface Confirmed {
  readonly control: Element;

  /** The button or the field that took the press. It is in the control. */
  readonly pressed: Element;

  /** For each disclosed value, the nodes that show it. */
  readonly values: readonly (readonly Node[])[];

  /** The text of each disclosed value. */
  readonly texts: readonly string[];
}

/** The part of a color that must reach the person for a text to be legible. */
const LEGIBLE = 0.4;

/** The least height of a line of text, in pixels. */
const LEAST_HEIGHT = 8;

/** A tolerance for positions between pixels. */
const SLACK = 2;

/** The points at which one press is tested, over all of its texts. */
const POINTS = 400;

/** Elements that paint their whole box. */
const REPLACED =
  "img, video, canvas, svg, iframe, object, embed, input, textarea, select";

type Tree = Document | ShadowRoot;

/** A box in the plane of its element, or in the window for `FLAT`. */
interface Box {
  readonly left: number;
  readonly top: number;
  readonly right: number;
  readonly bottom: number;
}

/** One drawn node, with the element whose style applies to it. */
interface Drawn {
  readonly at: Element;

  /** The plane of `at`, in which the boxes are. */
  readonly plane: Plane;
  readonly boxes: readonly Box[];

  /** Whether the boxes are lines of text in `at`, and not `at` itself. */
  readonly text: boolean;

  /** Only what lies outside this element can cover the node. */
  readonly within?: Element;
}

type Point = readonly [x: number, y: number];

/**
 * How `transform` turns and scales an element together with everything around
 * it. In the plane of an element its box is upright and has the size of its
 * layout. The place of a plane does not matter, so it has the window's origin.
 */
interface Plane {
  readonly a: number;
  readonly b: number;
  readonly c: number;
  readonly d: number;
}

const FLAT: Plane = { a: 1, b: 0, c: 0, d: 1 };

function planeOf(element: Element): Plane {
  let plane = FLAT;
  for (const at of [element, ...drawnAncestors(element)]) {
    const transform = transformOf(at);
    if (transform === "none") continue;
    const { a, b, c, d } = new DOMMatrix(transform);
    plane = {
      a: a * plane.a + c * plane.b,
      b: b * plane.a + d * plane.b,
      c: a * plane.c + c * plane.d,
      d: b * plane.c + d * plane.d,
    };
  }
  return plane;
}

/** The transform that has an effect: none on lines of text or without a box. */
function transformOf(element: Element) {
  const { transform, display } = getComputedStyle(element);
  const isIgnored = display === "contents" ||
    (display === "inline" && !element.matches(REPLACED) &&
      !(element instanceof SVGElement));
  return isIgnored ? "none" : transform;
}

function toWindow({ a, b, c, d }: Plane, [x, y]: Point): Point {
  return [a * x + c * y, b * x + d * y];
}

function fromWindow(plane: Plane, [x, y]: Point): Point {
  if (plane === FLAT) return [x, y];
  const { a, b, c, d } = plane;
  const area = a * d - b * c;
  return [(d * x - c * y) / area, (a * y - b * x) / area];
}

/** The least factor by which a plane scales a length in any direction. */
function leastScale({ a, b, c, d }: Plane) {
  const area = Math.abs(a * d - b * c);
  const most = (Math.hypot(a + d, b - c) + Math.hypot(a - d, b + c)) / 2;
  return most ? area / most : 0;
}

/** Whether a text in the plane is neither mirrored nor upside down. */
function isReadable({ a, b, c, d }: Plane) {
  return a * d - b * c > 0 && a >= -0.01 * Math.hypot(a, b);
}

/** The corners of a box in the window. */
function corners(box: Box, plane: Plane): Point[] {
  const { left, top, right, bottom } = box;
  return ([[left, top], [right, top], [right, bottom], [left, bottom]] as const)
    .map((corner) => toWindow(plane, corner));
}

/** The least box of a plane that contains the points of the window. */
function around(points: readonly Point[], plane = FLAT): Box {
  let [left, top, right, bottom] = [Infinity, Infinity, -Infinity, -Infinity];
  for (const point of points) {
    const [x, y] = fromWindow(plane, point);
    left = Math.min(left, x);
    top = Math.min(top, y);
    right = Math.max(right, x);
    bottom = Math.max(bottom, y);
  }
  return { left, top, right, bottom };
}

/** The box with this size whose middle is that of a box of the window. */
function centered(box: Box, plane: Plane, width: number, height: number): Box {
  const [x, y] = fromWindow(plane, [
    (box.left + box.right) / 2,
    (box.top + box.bottom) / 2,
  ]);
  return {
    left: x - width / 2,
    top: y - height / 2,
    right: x + width / 2,
    bottom: y + height / 2,
  };
}

/** The box of an element in its plane. */
function boxOf(element: Element, plane: Plane): Box {
  const box = element.getBoundingClientRect();
  if (plane === FLAT) return box;
  if (element instanceof HTMLElement) {
    return centered(box, plane, element.offsetWidth, element.offsetHeight);
  }
  if (element instanceof SVGSVGElement && !element.ownerSVGElement) {
    const style = getComputedStyle(element);
    const across = [style.borderLeftWidth, style.borderRightWidth];
    const down = [style.borderTopWidth, style.borderBottomWidth];
    const add = (sum: number, width: string) => sum + parseFloat(width);
    return centered(
      box,
      plane,
      across.reduce(add, element.clientWidth),
      down.reduce(add, element.clientHeight),
    );
  }
  const { left, top, right, bottom } = box;
  return around(
    [[left, top], [right, top], [right, bottom], [left, bottom]],
    plane,
  );
}

function contains(box: Box, [x, y]: Point): boolean {
  return x >= box.left && x <= box.right && y >= box.top && y <= box.bottom;
}

function intersect(a: Box, b: Box): Box {
  return {
    left: Math.max(a.left, b.left),
    top: Math.max(a.top, b.top),
    right: Math.min(a.right, b.right),
    bottom: Math.min(a.bottom, b.bottom),
  };
}

function isEmpty({ left, top, right, bottom }: Box, scale = 1) {
  return (right - left) * scale < SLACK || (bottom - top) * scale < SLACK;
}

/** Whether `inner` lies in `outer`, up to the tolerance. */
function isInside(inner: Box, outer: Box) {
  return inner.left >= outer.left - SLACK && inner.top >= outer.top - SLACK &&
    inner.right <= outer.right + SLACK && inner.bottom <= outer.bottom + SLACK;
}

/** The parent in the tree that the browser draws. */
function drawnParent(node: Node): Element | null {
  if (node instanceof Element || node instanceof Text) {
    if (node.assignedSlot) return node.assignedSlot;
  }
  const parent = node.parentNode;
  return parent instanceof ShadowRoot
    ? parent.host
    : parent instanceof Element
    ? parent
    : null;
}

function* drawnAncestors(node: Node | null) {
  for (let at = node && drawnParent(node); at; at = drawnParent(at)) yield at;
}

/** Whether `outer` is `node` or an ancestor in the drawn tree. */
function holds(outer: Element, node: Node) {
  if (outer === node) return true;
  for (const at of drawnAncestors(node)) if (at === outer) return true;
  return false;
}

/** The opacity of a computed color. */
export function colorOpacity(color: string) {
  const match = /^rgba\(.*,\s*([\d.]+)\)$/.exec(color) ??
    /\/\s*([\d.]+%?)\s*\)$/.exec(color);
  if (!match) return color === "transparent" ? 0 : 1;
  return match[1].endsWith("%") ? parseFloat(match[1]) / 100 : +match[1];
}

/** A gradient from one side to the other, as a list fades out at its edge. */
const FADE =
  /^linear-gradient\((?:to (top|bottom|left|right), )?([a-z]+\([^()]*\)), ([a-z]+\([^()]*\))\)$/;

/**
 * The opacity of a computed background image at a point of its box. Only
 * components have one. Anything but a plain fade counts with its most opaque
 * color.
 */
function imageOpacity(image: string, box: Box, x: number, y: number) {
  if (image === "none") return 0;
  const fade = FADE.exec(image);
  if (!fade) {
    const colors = image.match(/[a-z]+\([^()]*\)/g);
    if (image.includes("url(") || !colors) return 1;
    return colors.reduce((most, one) => Math.max(most, colorOpacity(one)), 0);
  }
  const across = (x - box.left) / (box.right - box.left);
  const down = (y - box.top) / (box.bottom - box.top);
  const way = {
    top: 1 - down,
    bottom: down,
    left: 1 - across,
    right: across,
  }[fade[1] ?? "bottom"]!;
  return colorOpacity(fade[2]) * (1 - way) + colorOpacity(fade[3]) * way;
}

/** The opacity that has an effect: none without a box. */
function ownOpacity(element: Element) {
  const { display, opacity } = getComputedStyle(element);
  return display === "contents" ? 1 : Number(opacity);
}

/**
 * The opacity that an element has together with everything around it. The
 * pulse of a control that waits for the server hides nothing.
 */
function opacity(element: Element) {
  return [element, ...drawnAncestors(element)].reduce(
    (product, at) => product * (opacityBeforePulse(at) ?? ownOpacity(at)),
    1,
  );
}

/** The lines of a text in the plane of its element. */
function textBoxes(node: Text, plane: Plane): Box[] {
  const range = node.ownerDocument.createRange();
  range.selectNodeContents(node);
  const lines = [...range.getClientRects()]
    .filter((box) => box.width && box.height);
  if (plane === FLAT || !lines.length) return lines;
  // The caret has no width, so that its box in the window shows its height.
  const start = node.data.search(/\S/);
  range.setStart(node, start);
  range.collapse(true);
  const caret = range.getBoundingClientRect();
  const [a, b, c, d] = [plane.a, plane.b, plane.c, plane.d].map(Math.abs);
  const height = Math.hypot(caret.width, caret.height) / Math.hypot(c, d);
  return lines.map((line) =>
    centered(
      line,
      plane,
      a > b ? (line.width - c * height) / a : (line.height - d * height) / b,
      height,
    )
  );
}

/** The text in an element as the browser draws it, shadow trees included. */
function* texts(node: Node): Generator<Text> {
  if (node instanceof Text) {
    if (node.data.trim()) yield node;
    return;
  }
  if (node instanceof HTMLStyleElement || node instanceof HTMLScriptElement) {
    return;
  }
  let children: Iterable<Node> = node.childNodes;
  if (node instanceof Element && node.shadowRoot) {
    children = node.shadowRoot.childNodes;
  } else if (node instanceof HTMLSlotElement) {
    const assigned = node.assignedNodes();
    if (assigned.length) children = assigned;
  }
  for (const child of children) yield* texts(child);
}

/** The box in which an element shows its content, without its border. */
function contentBox(element: Element, plane: Plane): Box {
  const { left, top } = boxOf(element, plane);
  return {
    left: left + element.clientLeft,
    top: top + element.clientTop,
    right: left + element.clientLeft + element.clientWidth,
    bottom: top + element.clientTop + element.clientHeight,
  };
}

/** Paint containment clips both axes and implies layout containment. */
function clipsPaint(style: CSSStyleDeclaration) {
  return /\b(paint|strict|content)\b/.test(style.contain);
}

/** A containing block for positioned descendants and a stacking context. */
function containsLayout(style: CSSStyleDeclaration) {
  return clipsPaint(style) || /\blayout\b/.test(style.contain);
}

/** The part of a text that remains after its control has cut it off. */
function cutBy(control: Element, node: Text, box: Box, plane: Plane): Box {
  for (const at of drawnAncestors(node)) {
    const style = getComputedStyle(at);
    const { display, overflowX, overflowY } = style;
    const clip = clipsPaint(style);
    if (
      display !== "contents" && display !== "inline" &&
      (clip || overflowX !== "visible" || overflowY !== "visible")
    ) {
      const own = planeOf(at);
      const inner = around(corners(contentBox(at, own), own), plane);
      if (clip || overflowX !== "visible") {
        box = intersect(box, { ...inner, top: -Infinity, bottom: Infinity });
      }
      if (clip || overflowY !== "visible") {
        box = intersect(box, { ...inner, left: -Infinity, right: Infinity });
      }
    }
    if (at === control) break;
  }
  return box;
}

/**
 * How much of a box can be seen without regard to what lies over it: all of
 * it, only what a person can scroll to, or not all of it.
 */
function reach({ at, plane, text }: Drawn, box: Box): "seen" | Obstacle {
  let away = false;
  let rest = corners(box, plane);
  // An absolutely positioned element leaves the ancestors that are neither
  // positioned nor transformed, and they do not cut it off.
  let position = getComputedStyle(at).position;
  for (const outer of [at, ...drawnAncestors(at)]) {
    const style = getComputedStyle(outer);
    if (style.display === "contents" || style.display === "inline") continue;
    if (outer !== at) {
      if (
        position === "absolute" && style.position === "static" &&
        transformOf(outer) === "none" && !containsLayout(style)
      ) continue;
      position = style.position;
    } else if (!text) continue;
    if (outer === document.documentElement || outer === document.body) continue;
    if (
      !clipsPaint(style) && style.overflowX === "visible" &&
      style.overflowY === "visible"
    ) {
      continue;
    }
    const own = planeOf(outer);
    const inner = contentBox(outer, own);
    if (!isInside(around(rest, own), inner)) {
      const scrolls = [style.overflowX, style.overflowY].some((value) =>
        value === "auto" || value === "scroll"
      );
      if (!scrolls) return "covered";
      away = true;
      // Whatever is around the scrolled element can show all of its box.
      rest = corners(inner, own);
    }
  }
  const { right, bottom } = around(rest);
  const { scrollX, scrollY, innerWidth, innerHeight } = globalThis;
  if (right + scrollX < SLACK || bottom + scrollY < SLACK) {
    return "covered";
  }
  const view = { left: 0, top: 0, right: innerWidth, bottom: innerHeight };
  return away || !isInside(around(rest), view) ? "away" : "seen";
}

/** The elements of one tree at a point, from the front. */
function stack(tree: Tree, x: number, y: number) {
  return tree.elementsFromPoint(x, y).filter((at) => at.getRootNode() === tree);
}

/** What a component lays over its content with `::before` or `::after`. */
interface Veil {
  readonly host: Element;
  readonly level: number;

  /** Whether it is painted after content of the same level. */
  readonly last: boolean;

  /** The plane of the host, in which the box is. */
  readonly plane: Plane;
  readonly box: Box;
  readonly opacity: number;
  readonly color: string;
  readonly image: string;
}

function veils(element: Element): Veil[] {
  if (getComputedStyle(element).position === "static") return [];
  const plane = planeOf(element);
  const inner = contentBox(element, plane);
  return ["::before", "::after"].flatMap((name) => {
    const style = getComputedStyle(element, name);
    if (
      style.content === "none" || style.position !== "absolute" ||
      !(Number(style.zIndex) > 0) || style.transform !== "none"
    ) return [];
    const left = inner.left + parseFloat(style.left);
    const top = inner.top + parseFloat(style.top);
    const right = left + parseFloat(style.width);
    const bottom = top + parseFloat(style.height);
    return [{
      host: element,
      level: Number(style.zIndex),
      last: name === "::after",
      plane,
      box: { left, top, right, bottom },
      opacity: opacity(element) * Number(style.opacity),
      color: style.backgroundColor,
      image: style.backgroundImage,
    }];
  });
}

/** How much of what lies behind the veils shows at a point, from 0 to 1. */
function throughVeils(over: readonly Veil[], x: number, y: number) {
  let clear = 1;
  for (const { plane, box, opacity, color, image } of over) {
    const [across, down] = fromWindow(plane, [x, y]);
    if (!contains(box, [across, down])) continue;
    clear *= 1 - opacity * colorOpacity(color);
    clear *= 1 - opacity * imageOpacity(image, box, across, down);
  }
  return clear;
}

/** How much of what lies behind an element shows at a point, from 0 to 1. */
function transparency(
  element: Element,
  x: number,
  y: number,
  target: Element,
): number {
  const own = opacity(element);
  if (!own) return 1;
  if (element.shadowRoot && holds(element, target)) {
    // Only a part of the component is in front. The component is behind.
    return partsInFront(element.shadowRoot, x, y, target);
  }
  if (element.matches(REPLACED)) return 1 - own;
  const style = getComputedStyle(element);
  let clear = 1 - own * colorOpacity(style.backgroundColor);
  const plane = planeOf(element);
  const box = boxOf(element, plane);
  const [across, down] = fromWindow(plane, [x, y]);
  clear *= 1 - own * imageOpacity(style.backgroundImage, box, across, down);
  // Only the style sheet of a component adds content.
  if (element.getRootNode() instanceof ShadowRoot) {
    clear *= throughVeils(veils(element), x, y);
  }
  if (!contains(contentBox(element, plane), [across, down])) {
    const { left, right, top, bottom } = box;
    const near = [
      [across - left, style.borderLeftWidth, style.borderLeftColor],
      [right - across, style.borderRightWidth, style.borderRightColor],
      [down - top, style.borderTopWidth, style.borderTopColor],
      [bottom - down, style.borderBottomWidth, style.borderBottomColor],
    ] as const;
    for (const [distance, width, color] of near) {
      if (distance >= 0 && distance < parseFloat(width)) {
        clear *= 1 - own * colorOpacity(color);
      }
    }
  }
  for (const child of element.childNodes) {
    if (
      child instanceof Text && child.data.trim() &&
      textBoxes(child, plane).some((box) => contains(box, [across, down]))
    ) clear *= 1 - own * colorOpacity(style.color);
  }
  if (element.shadowRoot) {
    clear *= partsInFront(element.shadowRoot, x, y, target);
  }
  return clear;
}

/** The same for the parts of a component in front of what it draws in a slot. */
function partsInFront(
  tree: ShadowRoot,
  x: number,
  y: number,
  target: Element,
): number {
  let clear = 1;
  for (const part of stack(tree, x, y)) {
    // The rest is behind the target, which this component draws in a slot.
    if (holds(part, target)) break;
    clear *= transparency(part, x, y, target);
  }
  return clear;
}

/** A shadow is not in the lists of `elementsFromPoint`, but can cover text. */
interface Shadow {
  readonly element: Element;
  readonly clips: readonly { plane: Plane; box: Box }[];

  /** The plane of the element, in which the boxes are. */
  readonly plane: Plane;

  /** The box of the element, which it cuts out of the shadow. */
  readonly inside: Box;
  readonly box: Box;
  readonly blur: number;
  readonly opacity: number;
}

/** How much of a shadow has faded in at a distance inside of its edge. */
function fadedIn(distance: number, blur: number) {
  if (!blur) return distance >= 0 ? 1 : 0;
  // The blur is a normal distribution with half of the radius as its
  // deviation. This curve differs from it by less than 1%.
  return 1 / (1 + Math.exp(-1.702 * distance / (blur / 2)));
}

/** The opacity of a shadow at a point. */
function shadowAt(shadow: Shadow, point: Point) {
  const { plane, inside, box, blur, opacity } = shadow;
  for (const clip of shadow.clips) {
    if (!contains(clip.box, fromWindow(clip.plane, point))) return 0;
  }
  const [x, y] = fromWindow(plane, point);
  if (contains(inside, [x, y])) return 0;
  return opacity *
    (fadedIn(x - box.left, blur) - fadedIn(x - box.right, blur)) *
    (fadedIn(y - box.top, blur) - fadedIn(y - box.bottom, blur));
}

/**
 * The shadows that a pattern sets, which can only do so in a style attribute.
 * Those of the library's components are too narrow or too faint to hide a text.
 */
function shadows(tree: Tree): Shadow[] {
  return [...tree.querySelectorAll('[style*="box-shadow"]')].flatMap(
    (element) => {
      const style = getComputedStyle(element);
      if (Number(style.zIndex) < 0) return [];
      const plane = planeOf(element);
      const inside = boxOf(element, plane);
      // An element's paint containment clips descendant shadows, not its own.
      const clips = [...drawnAncestors(element)].flatMap((ancestor) => {
        const style = getComputedStyle(ancestor);
        if (
          style.display === "contents" || style.display === "inline" ||
          !clipsPaint(style)
        ) return [];
        const plane = planeOf(ancestor);
        return [{ plane, box: contentBox(ancestor, plane) }];
      });
      const { left, top, right, bottom } = inside;
      return style.boxShadow.split(/,(?![^(]*\))/).flatMap((shadow) => {
        if (shadow === "none" || shadow.includes("inset")) return [];
        const color = /^\s*([a-z]+\([^)]*\))/.exec(shadow)?.[1] ?? "";
        const lengths = shadow.slice(color.length).match(/-?[\d.]+px/g) ?? [];
        const [x = 0, y = 0, blur = 0, spread = 0] = lengths.map(parseFloat);
        return [{
          element,
          plane,
          inside,
          clips,
          blur,
          opacity: opacity(element) * colorOpacity(color),
          box: {
            left: left + x - spread,
            top: top + y - spread,
            right: right + x + spread,
            bottom: bottom + y + spread,
          },
        }];
      });
    },
  );
}

/** One step on the way to a box in the order in which the browser paints. */
interface Layer {
  readonly element: Element;
  readonly level: number;
}

/** Levels of what has no `z-index`. A positioned element has level 0. */
const BLOCK = -0.5;
const INLINE = -0.25;

/**
 * The steps from the page to an element, and how many of them are stacking
 * contexts. Those come first.
 */
function steps(element: Element) {
  const path: Layer[] = [];
  // Elements inside of a stacking context are painted as a part of it.
  let context = 0;
  for (const at of [...drawnAncestors(element)].reverse().concat(element)) {
    const style = getComputedStyle(at);
    // Without a box, no style of the element places what is in it.
    if (style.display === "contents") continue;
    const parent = drawnParent(at);
    const isItem = !!parent &&
      /flex|grid/.test(getComputedStyle(parent).display);
    const isPositioned = style.position !== "static";
    const level = isPositioned || isItem ? Number(style.zIndex) : NaN;
    if (
      !Number.isNaN(level) || /fixed|sticky/.test(style.position) ||
      Number(style.opacity) < 1 || transformOf(at) !== "none" ||
      style.filter !== "none" || style.isolation === "isolate" ||
      (style.display !== "inline" && containsLayout(style))
    ) {
      path.length = context;
      path.push({ element: at, level: level || 0 });
      context = path.length;
    } else if (isPositioned) {
      path.length = context;
      path.push({ element: at, level: 0 });
    } else if (
      isItem || style.display.startsWith("inline-") || style.float !== "none"
    ) path.push({ element: at, level: INLINE });
  }
  return { path, context };
}

/** The steps from the page to the box of an element, or to its text. */
function layers(element: Element, text: boolean): Layer[] {
  const { path } = steps(element);
  const own = path.at(-1)?.element === element;
  path.push({ element, level: text ? INLINE : own ? -Infinity : BLOCK });
  return path;
}

/** The element of an outer tree that contains an element of any tree. */
function liftedTo(tree: Node, element: Element) {
  let at = element;
  for (let root; (root = at.getRootNode()) !== tree;) {
    if (!(root instanceof ShadowRoot)) break;
    at = root.host;
  }
  return at;
}

/** Whether the browser paints the box of an element after the target. */
function isPaintedAfter(element: Element, { at, text }: Drawn) {
  const front = layers(element, false);
  const back = layers(at, text);
  for (const [index, layer] of front.entries()) {
    const other = back[index];
    if (!other) return true;
    if (layer.level !== other.level) return layer.level > other.level;
    if (layer.element === other.element) continue;
    const target = liftedTo(layer.element.getRootNode(), other.element);
    return !!(target.compareDocumentPosition(layer.element) &
      Node.DOCUMENT_POSITION_FOLLOWING);
  }
  return false;
}

/** Whether the browser paints a veil after a target in the same component. */
function isLaidOver({ host, level, last }: Veil, { at, text }: Drawn) {
  // The target is in the same stacking contexts, and maybe in others.
  const other = layers(at, text)[steps(host).context];
  return !other || level > other.level || (level === other.level && last);
}

/** Whether a shadow of another element is drawn over the target. */
function castOver({ element }: Shadow, drawn: Drawn) {
  return !holds(element, drawn.at) && isPaintedAfter(element, drawn);
}

/** Whether enough of a node shows at a point. */
function showsAt(
  drawn: Drawn,
  x: number,
  y: number,
  cast: readonly Shadow[],
  over: readonly Veil[],
) {
  const { at, within } = drawn;
  let clear = throughVeils(over, x, y);
  // An element without a box of its own is not in the list. The one around
  // it is, and draws the text.
  let target: Element = at;
  while (getComputedStyle(target).display === "contents") {
    const parent = drawnParent(target);
    if (!parent) return false;
    target = parent;
  }
  for (let from = target;;) {
    const tree = from.getRootNode() as Tree;
    let found = false;
    for (const element of stack(tree, x, y)) {
      if (element === from) {
        found = true;
        break;
      }
      if (within && holds(within, element)) continue;
      clear *= transparency(element, x, y, from);
    }
    if (!found) return false;
    if (tree instanceof Document) break;
    from = tree.host;
  }
  for (const shadow of cast) {
    if (within && holds(within, shadow.element)) continue;
    const strength = shadowAt(shadow, [x, y]);
    if (strength > 0.01 && castOver(shadow, drawn)) clear *= 1 - strength;
  }
  return clear >= LEGIBLE;
}

/** The points of a grid over the boxes, in proportion to their size. */
function* grid({ plane, boxes }: Drawn, limit: number) {
  const width = boxes.reduce((sum, box) => sum + box.right - box.left, 0);
  // Two letters fit between points of a line, unless the text is very long.
  const step = Math.max(12, 2 * width / limit);
  for (const { left, top, right, bottom } of boxes) {
    const columns = Math.max(2, Math.ceil((right - left) / step));
    for (const y of [0.3, 0.7]) {
      for (let column = 0; column < columns; column++) {
        yield toWindow(plane, [
          left + (right - left) * (column + 0.5) / columns,
          top + (bottom - top) * y,
        ]);
      }
    }
  }
}

function drawElement(at: Element): Drawn {
  const plane = planeOf(at);
  return { at, plane, boxes: [boxOf(at, plane)], text: false };
}

/**
 * Whether a shape, or one in a group, shows a value in the drawing. The value 0
 * can leave a shape without a size, as a bar of length 0.
 */
function isPainted(
  shape: SVGElement,
  drawing: SVGSVGElement,
  value: string,
): boolean {
  if (!(shape instanceof SVGGeometryElement)) {
    return [...shape.children].some((child) =>
      child instanceof SVGElement && isPainted(child, drawing, value)
    );
  }
  const style = getComputedStyle(shape);
  if (
    style.visibility !== "visible" ||
    [shape, ...drawnAncestors(shape)].some((at) =>
      getComputedStyle(at).display === "none"
    )
  ) return false;
  const inside = shape.getBoundingClientRect();
  const outside = drawing.getBoundingClientRect();
  if (
    inside.right < outside.left || inside.left > outside.right ||
    inside.bottom < outside.top || inside.top > outside.bottom
  ) return false;
  const { width, height } = shape.getBBox();
  const isZero = Number(value) === 0;
  const isFlat = !isZero && (width === 0 || height === 0);
  // A line and a path can be flat. No other flat shape is painted.
  const isLine = shape instanceof SVGLineElement ||
    shape instanceof SVGPathElement || shape instanceof SVGPolylineElement ||
    shape instanceof SVGPolygonElement;
  if (isFlat && (!isLine || width + height === 0)) return false;
  const shown = opacity(shape);
  const isSolid = (paint: string, part: string) =>
    paint !== "none" &&
    shown * colorOpacity(paint) * parseFloat(part) >= LEGIBLE;
  return !isFlat && isSolid(style.fill, style.fillOpacity) ||
    parseFloat(style.strokeWidth) > 0 &&
      isSolid(style.stroke, style.strokeOpacity);
}

function drawValue(node: Node, value: string): Drawn | undefined {
  if (node instanceof SVGElement && node.ownerSVGElement) {
    // A shape does not fill its box, so the whole drawing has to show.
    let drawing = node.ownerSVGElement;
    while (drawing.ownerSVGElement) drawing = drawing.ownerSVGElement;
    return isPainted(node, drawing, value) ? drawElement(drawing) : undefined;
  }
  if (!(node instanceof Text)) {
    return node instanceof Element ? drawElement(node) : undefined;
  }
  const at = drawnParent(node);
  if (!at) return;
  const plane = planeOf(at);
  return { at, plane, boxes: textBoxes(node, plane), text: true };
}

/** Whether a node shows a value that is empty, so that nothing is hidden. */
function isBlank(node: Node) {
  return node instanceof Text && !node.data.trim();
}

/** Whether the style of a node lets a person read it. */
function isLegible({ at, plane, boxes, text }: Drawn) {
  const style = getComputedStyle(at);
  const scale = leastScale(plane);
  // The text of a field is not a node of the page, so its style tells.
  const isField = at.matches("input, textarea, select");
  const letters = isField ? parseFloat(style.fontSize) : Infinity;
  return boxes.length > 0 && style.visibility === "visible" &&
    (!(text || isField) || isReadable(plane)) &&
    letters * scale >= LEAST_HEIGHT &&
    boxes.every((box) =>
      !isEmpty(box, scale) &&
      (!text || (box.bottom - box.top) * scale >= LEAST_HEIGHT)
    ) &&
    opacity(at) * (text || isField ? colorOpacity(style.color) : 1) >= LEGIBLE;
}

/** The texts of the control, or the control itself if it shows an icon. */
function drawControl({ control, pressed }: Confirmed): Drawn[] | undefined {
  const whole = { ...drawElement(pressed), within: control };
  if (!isLegible(whole)) return;
  const drawn: Drawn[] = [];
  for (const text of texts(pressed)) {
    const at = drawnParent(text);
    if (!at) continue;
    // What the control itself hides or makes small is the pattern's choice of
    // words. Nobody else can hide a part of the control in this way.
    const plane = planeOf(at);
    const boxes = textBoxes(text, plane)
      .map((box) => cutBy(control, text, box, plane))
      .filter((box) => !isEmpty(box));
    const part = { at, plane, boxes, text: true, within: control };
    if (isLegible(part)) drawn.push(part);
  }
  return drawn.length ? drawn : [whole];
}

/** The part of the boxes in the window, if they do not fit into it. */
function fitting({ plane, boxes }: Drawn): readonly Box[] {
  const height = globalThis.innerHeight;
  const { top, bottom } = around(boxes.flatMap((box) => corners(box, plane)));
  if (bottom - top <= height) return boxes;
  return boxes.filter((box) => {
    const { top, bottom } = around(corners(box, plane));
    return top >= 0 && bottom <= height;
  });
}

/**
 * Runs a test in which every element is found at a point. Components set
 * `pointer-events: none` on parts that lie over others.
 */
function withEveryElement<T>(test: () => T): T {
  const trees: Tree[] = [document];
  for (const tree of trees) {
    for (const element of tree.querySelectorAll("*")) {
      if (element.shadowRoot) trees.push(element.shadowRoot);
    }
  }
  const sheet = new CSSStyleSheet();
  sheet.replaceSync("* { pointer-events: auto !important; }");
  for (const tree of trees) {
    tree.adoptedStyleSheets = [...tree.adoptedStyleSheets, sheet];
  }
  try {
    return test();
  } finally {
    for (const tree of trees) {
      tree.adoptedStyleSheets = tree.adoptedStyleSheets.filter((one) =>
        one !== sheet
      );
    }
  }
}

/** How a part can be seen, and at which boxes to look for covers. */
interface Found {
  readonly part: Drawn;
  readonly result: "seen" | Obstacle;

  /** What the components around the part lay over it. */
  readonly over: readonly Veil[];
}

/** Finds a part that has to be in view. */
function findInView(part: Drawn): Found {
  const over = [...drawnAncestors(part.at)].filter((outer) =>
    outer.getRootNode() instanceof ShadowRoot &&
    !(part.within && holds(part.within, outer))
  ).flatMap(veils).filter((veil) => isLaidOver(veil, part));
  const boxes = fitting(part);
  let result: Found["result"] = boxes.length ? "seen" : "away";
  for (const box of boxes) {
    const at = reach(part, box);
    if (at === "covered") return { part, result: at, over };
    if (at === "away") result = at;
  }
  return { part: { ...part, boxes }, result, over };
}

/**
 * Finds a part that can also be scrolled out of view, or into the edge at
 * which a list fades out.
 */
function findAnywhere(part: Drawn): Found {
  const places = part.boxes.map((box) => reach(part, box));
  if (places.includes("covered")) return { part, result: "covered", over: [] };
  const boxes = part.boxes.filter((_, index) => places[index] === "seen");
  return { part: { ...part, boxes }, result: "seen", over: [] };
}

/**
 * Returns why a person could not see all that a press confirms, or
 * `undefined` if they could. The control has to be in view. A disclosed value
 * outside of the control can be scrolled away, because the person has seen it
 * on the way. One occurrence of an ordinary value suffices. Every word
 * of a membership act must be visible inside the pressed control.
 */
export function unseen(confirmed: Confirmed): Unseen | undefined {
  const control = drawControl(confirmed);
  if (!control) return { reason: "covered" };
  const required: { value?: number; places: Found[] }[] = control.map((
    part,
  ) => (
    { places: [findInView(part)] }
  ));
  const acts = new Set<Element>();
  for (const [value, nodes] of confirmed.values.entries()) {
    const act = nodes.find((node): node is Element =>
      node instanceof Element && node.localName === "cf-access"
    );
    if (act) {
      if (acts.has(act)) continue;
      acts.add(act);
      const display = act.shadowRoot?.querySelector("article[data-shown]");
      if (!display || !holds(confirmed.control, act)) {
        return { reason: "covered", value };
      }
      // The whole act is evidence. A visible edge or another occurrence of
      // the same value elsewhere on the page cannot stand for a hidden word.
      for (const text of texts(display)) {
        const part = drawValue(text, text.data);
        if (!part || !isLegible(part)) return { reason: "covered", value };
        required.push({ value, places: [findInView(part)] });
      }
      continue;
    }
    if (nodes.some(isBlank)) continue;
    const places = nodes.flatMap((node) => {
      const part = drawValue(node, confirmed.texts[value]);
      if (!part || !isLegible(part)) return [];
      return [
        holds(confirmed.control, node) ? findInView(part) : findAnywhere(part),
      ];
    });
    required.push({ value, places });
  }
  let away: Unseen | undefined;
  for (const { value, places } of required) {
    if (places.some(({ result }) => result === "seen")) continue;
    if (!places.some(({ result }) => result === "away")) {
      return { reason: "covered", value };
    }
    away ??= { reason: "away", value };
  }
  if (away) return away;
  return withEveryElement(() => {
    const cast = shadows(confirmed.control.getRootNode() as Tree);
    const limit = Math.max(8, POINTS / required.length);
    const isClear = ({ part, result, over }: Found) => {
      if (result !== "seen") return false;
      for (const [x, y] of grid(part, limit)) {
        if (!showsAt(part, x, y, cast, over)) return false;
      }
      return true;
    };
    const hidden = required.find(({ places }) => !places.some(isClear));
    return hidden && { reason: "covered", value: hidden.value };
  });
}
