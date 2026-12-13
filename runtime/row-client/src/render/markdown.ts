/** Renders a display-only Markdown subset using explicit DOM constructors. */

import type { DomElement, DomHost, DomNode } from "./dom.ts";

/** Adds inline emphasis, literal code and absolute web links. */
function inline(
  doc: DomHost,
  parent: DomNode,
  source: string,
  allowed: (url: string) => boolean,
) {
  const tokens =
    /\x60([^\x60]+)\x60|\*\*([^*]+)\*\*|__([^_]+)__|\*([^*]+)\*|_([^_]+)_|\[([^\[\]]+)\]\(([^\s)]+)\)/g;
  let offset = 0;
  for (const match of source.matchAll(tokens)) {
    if (match.index > offset) {
      parent.insertBefore(
        doc.createTextNode(source.slice(offset, match.index)),
        null,
      );
    }
    const [, code, bold, strong, italic, emphasis, label, url] = match;
    const text = code ?? bold ?? strong ?? italic ?? emphasis ?? label;
    if (url && (!/^https?:\/\//i.test(url) || !allowed(url))) {
      parent.insertBefore(doc.createTextNode(label), null);
    } else {
      const node = doc.createElement(
        url ? "a" : code ? "code" : bold || strong ? "strong" : "em",
      );
      if (url) node.setAttribute("href", url);
      node.insertBefore(doc.createTextNode(text), null);
      parent.insertBefore(node, null);
    }
    offset = match.index + match[0].length;
  }
  if (offset < source.length) {
    parent.insertBefore(doc.createTextNode(source.slice(offset)), null);
  }
}

/** Replaces only the children owned by a Markdown display. */
export function renderMarkdown(
  element: DomElement,
  value: unknown,
  allowed: (url: string) => boolean,
) {
  const doc = element.ownerDocument;
  if (!doc) return false;
  while (element.childNodes.length) element.removeChild(element.childNodes[0]);
  if (value === undefined) return true;
  if (typeof value !== "string") return false;
  const lines = value.split(/\r?\n/);
  let list: DomElement | undefined;
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i];
    const item = /^\s*([-+*]|\d+\.)\s+(.+)$/.exec(line);
    if (item) {
      const tag = item[1].endsWith(".") ? "ol" : "ul";
      if (list?.localName !== tag) {
        list = doc.createElement(tag);
        element.insertBefore(list, null);
      }
      const li = doc.createElement("li");
      inline(doc, li, item[2], allowed);
      list.insertBefore(li, null);
      continue;
    }
    list = undefined;
    if (!line.trim()) continue;
    if (line.startsWith("```")) {
      const start = ++i;
      while (i < lines.length && !lines[i].startsWith("```")) i++;
      const pre = doc.createElement("pre");
      const code = doc.createElement("code");
      code.insertBefore(
        doc.createTextNode(lines.slice(start, i).join("\n")),
        null,
      );
      pre.insertBefore(code, null);
      element.insertBefore(pre, null);
      continue;
    }
    const heading = /^(#{1,6})\s+/.exec(line);
    const quote = /^>\s?/.exec(line);
    const block = doc.createElement(
      heading ? "h" + heading[1].length : quote ? "blockquote" : "p",
    );
    inline(
      doc,
      block,
      line.slice((heading ?? quote)?.[0].length ?? 0),
      allowed,
    );
    element.insertBefore(block, null);
  }
  return true;
}
