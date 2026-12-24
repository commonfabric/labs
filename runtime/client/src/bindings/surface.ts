/** Positions highlights and live selections behind a native editing surface. */

import { MAX_TEXT_UNITS } from "../protocol/binary.ts";
import type { Peer } from "../protocol/collaborative.ts";

/** A span delivered by the host after resolving both anchors. */
export interface Highlight {
  /** UTF-16 start, inclusive. */
  readonly from: number;

  /** UTF-16 end, exclusive. */
  readonly to: number;

  /** Emphasis requested by the host. */
  readonly active: boolean;
}

/**
 * Reads each range by its field names. A plan without names numbers the
 * columns in field-name order.
 */
export function highlights(value: unknown): Highlight[] {
  if (value === undefined) return [];
  if (!Array.isArray(value)) throw new TypeError("Expected a list of ranges");
  return value.map((row) => {
    const active = row.active ?? row[0];
    const range = row.range ?? row[1];
    const from = range.from ?? range[0], to = range.to ?? range[1];
    if (
      typeof active !== "boolean" || !Number.isSafeInteger(from) ||
      !Number.isSafeInteger(to) || from < 0 || to < from
    ) throw new TypeError("Invalid highlight");
    return { from, to, active };
  });
}

/**
 * Maps the principal of each profile row to its display name, and skips a row
 * without them. A plan without names numbers the columns in field-name order.
 */
export function profileNames(value: unknown): Map<string, string> {
  const names = new Map<string, string>();
  if (!Array.isArray(value)) return names;
  for (const row of value) {
    const name = row?.displayName ?? row?.[0];
    const principal = row?.principal ?? row?.[1];
    if (typeof name === "string" && typeof principal === "string") {
      names.set(principal, name);
    }
  }
  return names;
}

const css = `
  :host { display:block; min-width:0 }
  section { overflow:hidden; position:relative; border:1px solid #aec4ca;
    border-radius:12px; background:white }
  section:focus-within { border-color:#137569; box-shadow:0 0 0 2px #13756922 }
  textarea, pre { margin:0; padding:16px; box-sizing:border-box;
    font:16px/24px ui-monospace,monospace; white-space:pre-wrap;
    overflow-wrap:break-word; tab-size:4; border:0 }
  textarea { position:relative; display:block; width:100%; resize:vertical;
    color:inherit; background:transparent; outline:none; min-height:8rem }
  pre { position:absolute; inset:0; overflow:hidden; color:transparent;
    pointer-events:none }
  mark { color:transparent; background:#f5c44155 }
  mark.active { background:#f4b62c91 }
  mark:empty::after { content:""; position:absolute; height:1.4em;
    border-left:2px solid #d39811 }
  [data-caret] { position:absolute; height:1.4em;
    border-left:2px solid var(--ink) }
  [data-caret]::after { content:""; display:block; margin-left:-4px;
    margin-top:-2px; width:6px; height:6px; background:var(--ink); border-radius:50% }
  footer { display:flex; flex-wrap:wrap; gap:.5em; font:13px system-ui }
  [data-peer] { margin-top:.6rem; padding:3px 9px; border-radius:12px;
    background:var(--wash); color:var(--ink); overflow-wrap:anywhere }
  [role=note], [role=alert] { font:14px system-ui }
  [role=alert] { color:#a63024 }
`;

const inks = ["#1065ab", "#9d3478", "#4b6280", "#6c40a4", "#097551"];

/** Creates one open shadow root, preserving light DOM paths owned by the renderer. */
export function surface(host: HTMLElement) {
  const doc = host.ownerDocument;
  const root = host.shadowRoot ?? host.attachShadow({ mode: "open" });
  const style = doc.createElement("style");
  style.textContent = css;
  const frame = doc.createElement("section");
  const input = doc.createElement("textarea");
  const names = doc.createElement("footer");
  const note = doc.createElement("div");
  note.setAttribute("role", "note");
  const alert = doc.createElement("div");
  alert.setAttribute("role", "alert");
  input.rows = 18;
  input.readOnly = true;
  input.maxLength = MAX_TEXT_UNITS;
  frame.append(input);
  root.replaceChildren(
    style,
    frame,
    names,
    note,
    alert,
    doc.createElement("slot"),
  );

  /** Keeps identical line breaks across resizes, scrolling and soft wrapping. */
  function align() {
    for (const layer of frame.querySelectorAll("pre")) {
      layer.style.width = input.clientWidth + "px";
      layer.scrollTop = input.scrollTop;
      layer.scrollLeft = input.scrollLeft;
    }
  }

  input.addEventListener("scroll", align);
  const resize = new ResizeObserver(align);
  resize.observe(input);

  /** Shares backing text across disjoint ranges. Overlaps use separate layers. */
  function paint(marks: readonly Highlight[], peers: readonly Peer[]) {
    const text = input.value;
    for (const layer of frame.querySelectorAll("pre")) layer.remove();
    names.replaceChildren();
    const layers: { node: HTMLPreElement; end: number }[] = [];

    /** Reserves a run of text in a layer that ends before the requested span. */
    function span(from: number, to: number, tag: string) {
      let layer = layers.find((item) => item.end <= from);
      if (!layer) {
        const node = doc.createElement("pre");
        node.setAttribute("aria-hidden", "true");
        frame.insertBefore(node, input);
        layers.push(layer = { node, end: 0 });
      }
      const item = doc.createElement(tag);
      item.dataset.from = String(from);
      item.dataset.to = String(to);
      item.textContent = text.slice(from, to);
      layer.node.append(text.slice(layer.end, from), item);
      layer.end = to;
      return item;
    }

    for (const mark of [...marks].sort((a, b) => a.from - b.from)) {
      span(mark.from, mark.to, "mark").classList.toggle("active", mark.active);
    }
    for (const peer of peers) {
      const ink = inks[Number(peer.member % BigInt(inks.length))]!;
      const name = doc.createElement("span");
      name.dataset.peer = peer.principal;
      name.style.setProperty("--ink", ink);
      name.style.setProperty("--wash", ink + "1c");
      name.textContent = peer.name;
      name.title = peer.principal;
      names.append(name);
      const selected = span(peer.from, peer.to, "span");
      selected.style.background = ink + "40";
      const caret = doc.createElement("span");
      caret.dataset.caret = peer.principal;
      caret.dataset.from = String(peer.from);
      caret.dataset.to = String(peer.to);
      caret.style.setProperty("--ink", ink);
      selected.after(caret);
    }
    for (const layer of layers) {
      layer.node.append(text.slice(layer.end), "\u200b");
    }
    align();
  }

  return {
    input,
    paint,
    note,
    alert,
    dispose() {
      resize.disconnect();
      root.replaceChildren();
    },
  };
}
