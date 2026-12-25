/** Tests whether a person could see a reviewed control and what it confirms. */

import { opacityBeforePulse } from "./signs.ts";

/**
 * Why a press does not count: something hides or covers a part, or a part is
 * only scrolled out of view.
 */
export type Unseen = "covered" | "away";

/** What a press on a reviewed control confirms. */
export interface Confirmed {
  readonly control: Element;

  /** The button or the field that took the press. It is in the control. */
  readonly pressed: Element;

  /** For each disclosed value, the nodes that show it. */
  readonly values: readonly (readonly Node[])[];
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

interface Box {
  readonly left: number;
  readonly top: number;
  readonly right: number;
  readonly bottom: number;
}

/** One drawn node, with the element whose style applies to it. */
interface Drawn {
  readonly at: Element;
  readonly boxes: readonly Box[];

  /** Whether the boxes are lines of text in `at`, and not `at` itself. */
  readonly text: boolean;

  /** Only what lies outside this element can cover the node. */
  readonly within?: Element;
}

function contains(box: Box, x: number, y: number) {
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

function isEmpty({ left, top, right, bottom }: Box) {
  return right - left < SLACK || bottom - top < SLACK;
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

export function* drawnAncestors(node: Node | null) {
  for (let at = node && drawnParent(node); at; at = drawnParent(at)) yield at;
}

/** Whether `outer` is `node` or an ancestor in the drawn tree. */
export function holds(outer: Element, node: Node) {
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

/**
 * The opacity that an element has together with everything around it. The
 * pulse of a control that waits for the server hides nothing.
 */
function opacity(element: Element) {
  return [element, ...drawnAncestors(element)].reduce(
    (product, at) =>
      product *
      (opacityBeforePulse(at) ?? Number(getComputedStyle(at).opacity)),
    1,
  );
}

function textBoxes(node: Text): Box[] {
  const range = node.ownerDocument.createRange();
  range.selectNodeContents(node);
  return [...range.getClientRects()].filter((box) => box.width && box.height);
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
function contentBox(element: Element): Box {
  const { left, top } = element.getBoundingClientRect();
  return {
    left: left + element.clientLeft,
    top: top + element.clientTop,
    right: left + element.clientLeft + element.clientWidth,
    bottom: top + element.clientTop + element.clientHeight,
  };
}

/** The part of a text that remains after its control has cut it off. */
function cutBy(control: Element, node: Text, box: Box): Box {
  for (const at of drawnAncestors(node)) {
    const { display, overflowX, overflowY } = getComputedStyle(at);
    if (display !== "contents" && display !== "inline") {
      const inner = contentBox(at);
      if (overflowX !== "visible") {
        box = intersect(box, { ...inner, top: -Infinity, bottom: Infinity });
      }
      if (overflowY !== "visible") {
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
function reach({ at, text }: Drawn, box: Box): "seen" | Unseen {
  let away = false;
  let rest = box;
  // An absolutely positioned element leaves the ancestors that are not
  // positioned themselves, and they do not cut it off.
  let position = getComputedStyle(at).position;
  for (const outer of [at, ...drawnAncestors(at)]) {
    const style = getComputedStyle(outer);
    if (style.display === "contents" || style.display === "inline") continue;
    if (outer !== at) {
      if (position === "absolute" && style.position === "static") continue;
      position = style.position;
    } else if (!text) continue;
    if (outer === document.documentElement || outer === document.body) continue;
    if (style.overflowX === "visible" && style.overflowY === "visible") {
      continue;
    }
    const inner = contentBox(outer);
    if (!isInside(rest, inner)) {
      const scrolls = [style.overflowX, style.overflowY].some((value) =>
        value === "auto" || value === "scroll"
      );
      if (!scrolls) return "covered";
      away = true;
      // Whatever is around the scrolled element can show all of its box.
      rest = inner;
    }
  }
  const { scrollX, scrollY, innerWidth, innerHeight } = globalThis;
  if (rest.right + scrollX < SLACK || rest.bottom + scrollY < SLACK) {
    return "covered";
  }
  const view = { left: 0, top: 0, right: innerWidth, bottom: innerHeight };
  return away || !isInside(rest, view) ? "away" : "seen";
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

  readonly box: Box;
  readonly opacity: number;
  readonly color: string;
  readonly image: string;
}

function veils(element: Element): Veil[] {
  if (getComputedStyle(element).position === "static") return [];
  const inner = contentBox(element);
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
  for (const { box, opacity, color, image } of over) {
    if (!contains(box, x, y)) continue;
    clear *= 1 - opacity * colorOpacity(color);
    clear *= 1 - opacity * imageOpacity(image, box, x, y);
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
  const box = element.getBoundingClientRect();
  clear *= 1 - own * imageOpacity(style.backgroundImage, box, x, y);
  // Only the style sheet of a component adds content.
  if (element.getRootNode() instanceof ShadowRoot) {
    clear *= throughVeils(veils(element), x, y);
  }
  if (!contains(contentBox(element), x, y)) {
    const { left, right, top, bottom } = box;
    const near = [
      [x - left, style.borderLeftWidth, style.borderLeftColor],
      [right - x, style.borderRightWidth, style.borderRightColor],
      [y - top, style.borderTopWidth, style.borderTopColor],
      [bottom - y, style.borderBottomWidth, style.borderBottomColor],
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
      textBoxes(child).some((box) => contains(box, x, y))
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
function shadowAt({ box, blur, opacity }: Shadow, x: number, y: number) {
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
      const { left, top, right, bottom } = element.getBoundingClientRect();
      return style.boxShadow.split(/,(?![^(]*\))/).flatMap((shadow) => {
        if (shadow === "none" || shadow.includes("inset")) return [];
        const color = /^\s*([a-z]+\([^)]*\))/.exec(shadow)?.[1] ?? "";
        const lengths = shadow.slice(color.length).match(/-?[\d.]+px/g) ?? [];
        const [x = 0, y = 0, blur = 0, spread = 0] = lengths.map(parseFloat);
        return [{
          element,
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
    const parent = drawnParent(at);
    const isItem = !!parent &&
      /flex|grid/.test(getComputedStyle(parent).display);
    const isPositioned = style.position !== "static";
    const level = isPositioned || isItem ? Number(style.zIndex) : NaN;
    if (
      !Number.isNaN(level) || /fixed|sticky/.test(style.position) ||
      Number(style.opacity) < 1 || style.transform !== "none" ||
      style.filter !== "none" || style.isolation === "isolate"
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

/** Whether a shadow of another element is drawn over the target at a point. */
function castOver(
  { element }: Shadow,
  drawn: Drawn,
  x: number,
  y: number,
) {
  return !contains(element.getBoundingClientRect(), x, y) &&
    !holds(element, drawn.at) && isPaintedAfter(element, drawn);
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
    const strength = shadowAt(shadow, x, y);
    if (strength > 0.01 && castOver(shadow, drawn, x, y)) clear *= 1 - strength;
  }
  return clear >= LEGIBLE;
}

/** The points of a grid over the boxes, in proportion to their size. */
function* grid(boxes: readonly Box[], limit: number) {
  const width = boxes.reduce((sum, box) => sum + box.right - box.left, 0);
  // Two letters fit between points of a line, unless the text is very long.
  const step = Math.max(12, 2 * width / limit);
  for (const { left, top, right, bottom } of boxes) {
    const columns = Math.max(2, Math.ceil((right - left) / step));
    for (const y of [0.3, 0.7]) {
      for (let column = 0; column < columns; column++) {
        yield [
          left + (right - left) * (column + 0.5) / columns,
          top + (bottom - top) * y,
        ] as const;
      }
    }
  }
}

function drawValue(node: Node): Drawn | undefined {
  if (!(node instanceof Text)) {
    return node instanceof Element
      ? { at: node, boxes: [node.getBoundingClientRect()], text: false }
      : undefined;
  }
  const at = drawnParent(node);
  return at ? { at, boxes: textBoxes(node), text: true } : undefined;
}

/** Whether a node shows a value that is empty, so that nothing is hidden. */
function isBlank(node: Node) {
  return node instanceof Text && !node.data.trim();
}

/** Whether the style of a node lets a person read it. */
function isLegible({ at, boxes, text }: Drawn) {
  const style = getComputedStyle(at);
  return boxes.length > 0 && style.visibility === "visible" &&
    boxes.every((box) =>
      !isEmpty(box) && (!text || box.bottom - box.top >= LEAST_HEIGHT)
    ) &&
    opacity(at) * (text ? colorOpacity(style.color) : 1) >= LEGIBLE;
}

/** The texts of the control, or the control itself if it shows an icon. */
function drawControl({ control, pressed }: Confirmed): Drawn[] | undefined {
  const whole = {
    at: pressed,
    boxes: [pressed.getBoundingClientRect()],
    text: false,
    within: control,
  };
  if (!isLegible(whole)) return;
  const drawn: Drawn[] = [];
  for (const text of texts(pressed)) {
    const at = drawnParent(text);
    if (!at) continue;
    // What the control itself hides or makes small is the pattern's choice of
    // words. Nobody else can hide a part of the control in this way.
    const boxes = textBoxes(text).map((box) => cutBy(control, text, box))
      .filter((box) => !isEmpty(box));
    const part = { at, boxes, text: true, within: control };
    if (isLegible(part)) drawn.push(part);
  }
  return drawn.length ? drawn : [whole];
}

/** The part of the boxes in the window, if they do not fit into it. */
function fitting(boxes: readonly Box[]): readonly Box[] {
  const height = globalThis.innerHeight;
  let top = Infinity;
  let bottom = -Infinity;
  for (const box of boxes) {
    top = Math.min(top, box.top);
    bottom = Math.max(bottom, box.bottom);
  }
  if (bottom - top <= height) return boxes;
  return boxes.filter((box) => box.top >= 0 && box.bottom <= height);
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
  readonly result: "seen" | Unseen;

  /** What the components around the part lay over it. */
  readonly over: readonly Veil[];
}

/** Finds a part that has to be in view. */
function findInView(part: Drawn): Found {
  const over = [...drawnAncestors(part.at)].filter((outer) =>
    outer.getRootNode() instanceof ShadowRoot &&
    !(part.within && holds(part.within, outer))
  ).flatMap(veils).filter((veil) => isLaidOver(veil, part));
  const boxes = fitting(part.boxes);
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
 * on the way. If the page shows a value more than once, one place is enough.
 */
export function unseen(confirmed: Confirmed): Unseen | undefined {
  const control = drawControl(confirmed);
  if (!control) return "covered";
  const required = control.map((part) => [findInView(part)]);
  for (const nodes of confirmed.values) {
    if (nodes.some(isBlank)) continue;
    required.push(nodes.flatMap((node) => {
      const part = drawValue(node);
      if (!part || !isLegible(part)) return [];
      return [
        holds(confirmed.control, node) ? findInView(part) : findAnywhere(part),
      ];
    }));
  }
  let away = false;
  for (const places of required) {
    if (places.some(({ result }) => result === "seen")) continue;
    if (!places.some(({ result }) => result === "away")) return "covered";
    away = true;
  }
  if (away) return "away";
  return withEveryElement(() => {
    const cast = shadows(confirmed.control.getRootNode() as Tree);
    const limit = Math.max(8, POINTS / required.length);
    const isClear = ({ part, result, over }: Found) => {
      if (result !== "seen") return false;
      for (const [x, y] of grid(part.boxes, limit)) {
        if (!showsAt(part, x, y, cast, over)) return false;
      }
      return true;
    };
    return required.every((places) => places.some(isClear))
      ? undefined
      : "covered";
  });
}
