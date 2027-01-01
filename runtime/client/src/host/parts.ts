/** Opens a reference at its place in the enclosing page. */

import { parseDid } from "@commonfabric/identity/peer";

import { parseAddressStrict } from "../address/mod.ts";
import { viewRefusalMessage, withheldViewMessage } from "../protocol/limits.ts";
import type { RefusalMessage } from "../protocol/messages.ts";
import type { DomNode } from "../render/dom.ts";
import { bindLinkPress, insideAddress } from "../render/links.ts";
import type { ViewSubscription } from "./row-client-host.ts";
import type { FrameScheduler } from "./scheduler.ts";

interface Place {
  readonly element: HTMLElement;
  readonly address: string;
  readonly space: string;
  readonly instance: string;
  readonly parent: number;
  readonly depth: number;
  readonly choice: "public" | "private";
  subscription?: number;
  onScreen?: boolean;
  cancel?: () => void;
  title?: string;
  notice?: HTMLElement;
}

/** Each enclosing shadow host must also be visible at the same point. */
function hitsPlace(element: Element, x: number, y: number): boolean {
  const root = element.getRootNode();
  if (root instanceof ShadowRoot) {
    return root.elementFromPoint?.(x, y) === element &&
      hitsPlace(root.host, x, y);
  }
  return root instanceof Document && root.elementFromPoint(x, y) === element;
}

interface Session {
  view(id: number): ViewSubscription | undefined;
  subscribe(view: ViewSubscription): void;
  unmount(id: number): void;
  next(): number | undefined;
  open?: (address: string, newTab: boolean) => void;
  scheduler: FrameScheduler;
}

/**
 * Opens the places of a page over its session (CLIENT-41). Each occurrence
 * owns its window and lifetime. The core shares drafts by instance.
 */
export class Parts {
  readonly #session: Session;
  readonly #places = new WeakSet<EventTarget>();
  readonly #waiting = new Map<Element, Place>();
  #added: Place[] = [];
  readonly #opened = new Map<number, Place>();
  // One paint can remove the enclosing item before mounting its part.
  // Keep that mount off the page until the core retires it.
  readonly #retiring = new Map<number, HTMLElement>();
  #observer?: IntersectionObserver;

  /** Uses the same session for the page and every level of its parts. */
  constructor(session: Session) {
    this.#session = session;
  }

  /** Binds an address released by the server to a member slot. */
  show(
    anchor: DomNode,
    parent: number,
    path: number,
    value: unknown,
    focus = false,
  ) {
    if (!(value instanceof Uint8Array) || !anchor.parentNode) return;
    const address = new TextDecoder().decode(value.subarray(1));
    if (value[0] > 2 || !insideAddress(address)) return;
    const target = parseAddressStrict(address);
    const space = target.space && parseDid(target.space)?.toHex();
    if (!space || target.entity?.kind !== "row") return;
    const instance = target.entity.id.toHex();
    const element = document.createElement("cf-part");
    this.#places.add(element);
    element.setAttribute("role", "group");
    element.setAttribute("aria-label", "Not loaded");
    element.tabIndex = 0;
    element.style.display = "block";
    element.style.minHeight = "4rem";
    anchor.parentNode.insertBefore(element, anchor);
    const depth = (this.#opened.get(parent)?.depth ?? 0) + path + 1;
    const place: Place = {
      element,
      address,
      space,
      instance,
      parent,
      depth,
      choice: value[0] === 1 ? "public" : "private",
    };
    const ancestor = this.#ancestor(place);
    if (value[0] === 0 || depth > 16 || ancestor) {
      this.#link(place, value[0] === 0 ? "Open" : ancestor?.title ?? "Open");
    } else {
      this.#waiting.set(element, place);
      if (!this.#added.length) queueMicrotask(() => this.#openVisible());
      this.#added.push(place);
      element.addEventListener("focus", () => this.#load(place), {
        once: true,
      });
      if (this.#observer) this.#observer.observe(element);
      else {
        globalThis.addEventListener("resize", this.#observe);
        this.#observe();
      }
    }
    if (focus) element.focus();
    return () => {
      const focused = element.matches(":focus-within");
      this.#forget(place);
      place.cancel?.();
      if (place.subscription !== undefined) {
        this.#retiring.set(place.subscription, element);
        this.#opened.delete(place.subscription);
        this.#session.unmount(place.subscription);
      }
      element.remove();
      return focused;
    };
  }

  /** Whether the event originated inside a part nested in the receiving control. */
  crosses(event: Event, control: DomNode) {
    for (const node of event.composedPath?.() ?? []) {
      if (Object.is(node, control)) break;
      if (this.#places.has(node)) return true;
    }
    return false;
  }

  /** Releases the detached container after the core has unmounted its root. */
  retired(id: number) {
    this.#retiring.delete(id);
  }

  /** Returns the container for a subscription root, removing its notice. */
  destination(id: number) {
    const place = this.#opened.get(id);
    if (!place) return this.#retiring.get(id);
    place.cancel?.();
    place.cancel = undefined;
    const { element } = place;
    element.replaceChildren();
    element.style.removeProperty("min-height");
    element.tabIndex = -1;
    element.setAttribute("aria-label", place.title ?? "Embedded page");
    return element;
  }

  /** Names a group from its own presentation. */
  title(id: number, title?: string) {
    const place = this.#opened.get(id);
    if (place) {
      place.title = title;
      place.element.setAttribute("aria-label", title ?? "Embedded page");
    }
  }

  /** Leaves a temporarily withheld view subscribed for a fresh drawing. */
  withheld(id: number) {
    const element = this.destination(id);
    if (!element) return false;
    element.textContent = withheldViewMessage;
    return true;
  }

  /** A refused window leaves the confirmed rows and their focus in place. */
  windowNotice(id: number, text?: string) {
    const place = this.#opened.get(id);
    if (!place) return false;
    place.notice?.remove();
    place.notice = undefined;
    if (text) {
      const notice = document.createElement("p");
      notice.setAttribute("role", "status");
      notice.textContent = text;
      place.element.append(notice);
      place.notice = notice;
    }
    return true;
  }

  /** Ends the affected subscription and shows the reason at its place. */
  refused(
    id: number,
    reason: Extract<RefusalMessage, { reason: "refused" }>["code"],
    limit?: string,
  ) {
    const place = this.#opened.get(id);
    if (!place) return false;
    this.#focus(place);
    this.destination(id);
    this.#retiring.set(id, document.createElement("cf-part"));
    this.#opened.delete(id);
    place.subscription = undefined;
    this.#session.unmount(id);
    if (reason === "budget") {
      place.element.textContent = limit ?? "This part reached a limit.";
    } else if (reason === "no-view") {
      this.#link(place, place.title ?? "Open");
    } else {
      place.element.textContent = viewRefusalMessage(undefined, reason);
    }
    return true;
  }

  /** Keeps focus on the place when its contents disappear. */
  removing(id: number) {
    const place = this.#opened.get(id);
    if (place) this.#focus(place);
  }

  #focus({ element }: Place) {
    const root = element.getRootNode();
    const active = root instanceof ShadowRoot
      ? root.activeElement
      : element.ownerDocument.activeElement;
    if (element.contains(active)) element.focus();
  }

  #ancestor(place: Place) {
    let id: number | undefined = place.parent;
    while (id !== undefined) {
      const view = this.#session.view(id);
      const around = this.#opened.get(id);
      if (view?.space === place.space && view.instance === place.instance) {
        return { title: around?.title ?? document.title };
      }
      id = around?.parent;
    }
  }

  #link(place: Place, text: string) {
    const link = document.createElement("a");
    link.setAttribute("role", "link");
    link.tabIndex = 0;
    link.textContent = text || "Open";
    const { element } = place;
    element.tabIndex = -1;
    element.style.removeProperty("min-height");
    element.setAttribute("aria-label", link.textContent);
    element.replaceChildren(link);
    place.cancel = bindLinkPress(link, (newTab) => {
      this.#session.open?.(place.address, newTab);
    });
  }

  /** Whether the subscription still occupies a place in this parent. */
  belongsTo(subId: number, parent: number): boolean {
    return this.#opened.get(subId)?.parent === parent;
  }

  /** Whether a hit on the screen started this subscription. */
  openedOnScreen(subId: number): boolean {
    return this.#opened.get(subId)?.onScreen === true;
  }

  /** Starts visible parts after the render batch, before the next frame. */
  #openVisible() {
    const added = this.#added;
    this.#added = [];
    // Read layout together before a subscription can change it. A hit proves
    // the place is on screen even inside a clipped or scrolling container.
    // The observer covers the margin and places a hit test cannot reach.
    const visible = added.filter(({ element }) => {
      if (!this.#waiting.has(element) || !element.isConnected) return false;
      const { left, top, right, bottom } = element.getBoundingClientRect();
      const x = Math.max(0, left), y = Math.max(0, top);
      const endX = Math.min(innerWidth, right);
      const endY = Math.min(innerHeight, bottom);
      if (x >= endX || y >= endY) return false;
      return hitsPlace(element, (x + endX) / 2, (y + endY) / 2);
    });
    for (const place of visible) {
      place.onScreen = true;
      this.#load(place);
    }
  }

  #observe = () => {
    this.#observer?.disconnect();
    // Percentages in rootMargin are relative to width, including vertical ones.
    this.#observer = new IntersectionObserver((entries) => {
      for (const entry of entries) {
        const place = this.#waiting.get(entry.target);
        if (place && entry.isIntersecting) this.#load(place);
      }
    }, { rootMargin: globalThis.innerHeight + "px 0px" });
    for (const element of this.#waiting.keys()) this.#observer.observe(element);
  };

  #forget({ element }: Place) {
    if (!this.#waiting.delete(element)) return;
    this.#observer?.unobserve(element);
    if (!this.#waiting.size) {
      this.#observer?.disconnect();
      this.#observer = undefined;
      globalThis.removeEventListener("resize", this.#observe);
    }
  }

  #load(place: Place) {
    const { element, space, instance, choice } = place;
    if (!this.#waiting.has(element)) return;
    this.#forget(place);
    const subId = this.#session.next();
    if (subId === undefined) return this.#link(place, "Open");
    place.subscription = subId;
    this.#opened.set(subId, place);
    place.cancel = this.#session.scheduler.delay(() => {
      element.textContent = "Loading…";
    }, 300);
    this.#session.subscribe({
      subId,
      space,
      instance,
      page: choice,
      view: 0,
      parameters: new Uint8Array(),
      window: { cursor: new Uint8Array(), count: 65536 },
      includeChanges: false,
    });
  }
}
