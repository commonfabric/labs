/** Keeps destinations off the DOM until the host receives a trusted gesture. */

import { parseAddressStrict } from "../address/mod.ts";
import type { DomElement } from "./dom.ts";
import type { RendererOptions } from "./renderer.ts";

/** Accepts only complete canonical row addresses supplied by the server. */
export function insideAddress(value: string): boolean {
  try {
    const address = parseAddressStrict(value);
    return !!address.space && address.entity?.kind === "row" &&
      !address.tokens.length;
  } catch {
    return false;
  }
}

/** Binds an inert anchor, retaining its live children across refusals. */
export function bindLink(
  anchor: DomElement,
  kind: "InsideLink" | "OutsideLink",
  options: RendererOptions,
  prepare: (() => void)[],
  live: () => boolean,
) {
  const document = anchor.ownerDocument!;
  const start = document.createComment("");
  const end = document.createComment("");
  let activate: ((newTab: boolean) => void) | undefined;
  function show(visible: boolean) {
    const parent = end.parentNode!;
    if (visible && !anchor.parentNode) {
      while (start.nextSibling && start.nextSibling !== end) {
        anchor.insertBefore(start.nextSibling, null);
      }
      parent.insertBefore(anchor, end);
    } else if (!visible && anchor.parentNode) {
      while (anchor.childNodes[0]) {
        parent.insertBefore(anchor.childNodes[0], anchor);
      }
      parent.removeChild(anchor);
    }
  }
  prepare.push(() => {
    anchor.parentNode!.insertBefore(start, anchor);
    anchor.parentNode!.insertBefore(end, anchor.nextSibling);
    show(false);
  });
  anchor.setAttribute("role", "link");
  anchor.setAttribute("tabindex", "0");
  anchor.style.setProperty("cursor", "pointer");
  anchor.style.setProperty("text-decoration", "underline");
  const events = ["click", "auxclick", "keydown"];
  const listener: EventListener = (event) => {
    // RULING-PENDING(LABEL-109) Only a browser activation releases a URL
    // or a cross-deployment address to its destination.
    if (!event.isTrusted || !activate || !live() || event.defaultPrevented) {
      return;
    }
    const e = event as MouseEvent | KeyboardEvent;
    if (
      "key" in e
        ? e.key !== "Enter" || e.repeat
        : e.button !== (e.type === "auxclick" ? 1 : 0)
    ) return;
    event.preventDefault();
    activate(e.metaKey || e.ctrlKey || e.shiftKey || e.type === "auxclick");
  };
  for (const type of events) anchor.addEventListener(type, listener);
  return {
    write(value: unknown) {
      activate = undefined;
      if (typeof value === "string") {
        if (kind === "InsideLink") {
          if (insideAddress(value)) {
            activate = (newTab) => options.onOpenAddress?.(value, newTab);
          }
        } else if (/^[01]https?:\/\/[^/?#]+/i.test(value)) {
          const url = value.slice(1);
          const parsed = URL.parse(url);
          if (
            parsed && ["http:", "https:"].includes(parsed.protocol) &&
            parsed.host && !parsed.username && !parsed.password &&
            !url.slice(url.indexOf("://") + 3).split(/[/?#]/, 1)[0].includes(
              "@",
            ) &&
            !url.includes("\\")
          ) {
            activate = () => options.onOpenExternalUrl?.(url, value[0] === "1");
          }
        }
      }
      show(!!activate);
      return true;
    },
    dispose() {
      for (const type of events) anchor.removeEventListener(type, listener);
    },
  };
}
