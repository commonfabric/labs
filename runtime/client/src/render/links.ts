/** Binds anchors to the addresses that the server releases to this viewer. */

import { parseAddressStrict } from "../address/mod.ts";
import type { DomElement } from "./dom.ts";
import type { RendererOptions } from "./renderer.ts";
import { ownsActivationPath } from "./review-press.ts";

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

/** Checks the absolute destination before giving the anchor a link role. */
function outsideUrl(value: string): boolean {
  if (/[\s\\\p{Cc}]/u.test(value)) return false;
  const url = URL.parse(value);
  if (!url) return false;
  if (url.protocol === "mailto:" || url.protocol === "tel:") {
    return /^(?:mailto|tel):[^/]/i.test(value);
  }
  // The URL parser drops empty user information from the authority.
  const authority = /^https?:\/\/([^/?#]+)/i.exec(value)?.[1];
  return !!authority && !authority.includes("@") &&
    !!url.host && !url.username && !url.password;
}

/** Routes a person's press to the host, including requests for a new tab. */
export function bindLinkPress(
  anchor: DomElement | HTMLAnchorElement,
  activate: (newTab: boolean) => void,
  href?: () => string | undefined,
) {
  // The browser follows an anchor that has an `href` when a click ends. A
  // control inside the anchor can stop the click before the handler sees it, so
  // the anchor has no `href` until the click has ended.
  const presses = href ? ["click", "auxclick"] : [];
  const hold = () => {
    anchor.removeAttribute("href");
    setTimeout(() => {
      const path = href?.();
      if (path !== undefined) anchor.setAttribute("href", path);
    });
  };
  for (const type of presses) anchor.addEventListener(type, hold, true);
  const events = ["click", "auxclick", "keydown"];
  const listener: EventListener = (event) => {
    if (event.defaultPrevented || !ownsActivationPath(anchor, event)) return;
    const e = event as MouseEvent | KeyboardEvent;
    if (
      "key" in e
        ? e.key !== "Enter"
        : e.button !== (e.type === "auxclick" ? 1 : 0)
    ) return;
    // The browser makes a click from Enter on an anchor that has an `href`.
    event.preventDefault();
    if (!event.isTrusted || ("key" in e && e.repeat)) return;
    activate(e.metaKey || e.ctrlKey || e.shiftKey || e.type === "auxclick");
  };
  for (const type of events) anchor.addEventListener(type, listener);
  return () => {
    for (const type of presses) anchor.removeEventListener(type, hold, true);
    for (const type of events) anchor.removeEventListener(type, listener);
  };
}

/**
 * Binds an anchor, retaining its live children while it has no address. An
 * outside address is the anchor's `href`, so that the browser shows it and can
 * copy it or open it in a new tab. The host opens it for a press.
 */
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
  let outside: string | undefined;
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
  if (kind === "OutsideLink") {
    anchor.setAttribute("rel", "noopener noreferrer");
    anchor.setAttribute("target", "_blank");
    // A browser gives an anchor with an address its own color.
    if (!anchor.style.getPropertyValue?.("color")) {
      anchor.style.setProperty("color", "inherit");
    }
  }
  const unbind = bindLinkPress(
    anchor,
    (newTab) => {
      if (live()) activate?.(newTab);
    },
    kind === "OutsideLink" ? () => outside : undefined,
  );
  return {
    write(value: unknown) {
      activate = undefined;
      outside = undefined;
      if (typeof value === "string") {
        if (kind === "InsideLink") {
          if (insideAddress(value)) {
            activate = (newTab) => options.onOpenAddress?.(value, newTab);
          }
        } else if (outsideUrl(value)) {
          activate = () => options.onOpenExternalUrl?.(value);
          outside = value;
          anchor.setAttribute("href", value);
        }
      }
      if (outside === undefined) anchor.removeAttribute("href");
      show(!!activate);
      return true;
    },
    dispose: unbind,
  };
}
