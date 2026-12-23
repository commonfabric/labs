/** Draws the other instances' views that patterns embed in their own. */

import { interfaceView } from "@commonfabric/lib-shell/row";
import type { RendererOptions, ViewSubscription } from "@commonfabric/client";

import { element } from "./controls.ts";
import { type Connect, localSpace } from "./membership.ts";
import { requireSeen } from "./seen.ts";

/** Views one page can hold at a time, counting those inside other views. */
const limit = 32;

/** Views that can lie inside one another. */
const deepest = 4;

/** Claims the elements in which one view asks for others. */
type Bind = NonNullable<RendererOptions["onSpaceView"]>;

/** Mounts one embedded view in a container. The binding is for its own views. */
export type MountInline = (
  root: HTMLElement,
  sub: ViewSubscription,
  address: string,
  onSpaceView: Bind,
) => Promise<(() => Promise<void>) | undefined>;

/** One instance whose view is drawn. */
interface Drawn {
  readonly space: string;
  readonly instance: string;
}

/** One element and the view it currently shows. */
interface Slot {
  /** Instances whose views contain the element, outermost first. */
  readonly around: readonly Drawn[];

  container?: HTMLElement;
  release?: () => void;
  close?: () => Promise<void>;
}

/** Owns the embedded views of one page. */
export class SpaceViews {
  readonly #connect: Connect;
  readonly #mount: MountInline;
  readonly #open = new Set<Slot>();
  readonly #closing = new Set<Promise<void>>();
  #closed = false;

  /** Binds the elements in the page's own view. */
  readonly bind: Bind;

  /** Constructs an instance for the view that fills the page. */
  constructor(page: Drawn, connect: Connect, mount: MountInline) {
    this.#connect = connect;
    this.#mount = mount;
    this.bind = this.#within([page]);
  }

  /**
   * Releases every view and waits until each open one has unsubscribed. A view
   * still on its way is released when it arrives.
   */
  async close() {
    this.#closed = true;
    for (const slot of [...this.#open]) this.#release(slot);
    await Promise.all(this.#closing);
  }

  /** Binds the elements in a view that lies inside the given ones. */
  #within(around: readonly Drawn[]): Bind {
    return (host) => {
      if (!(host instanceof HTMLElement)) return;
      const slot: Slot = { around };
      let shown: string | undefined;
      return {
        write: (value) => {
          const address = typeof value === "string" ? value.trim() : "";
          if (address === shown) return;
          shown = address;
          this.#release(slot);
          if (onDeployment(address)) this.#show(host, slot, address);
        },
        dispose: () => this.#release(slot),
      };
    };
  }

  #release(slot: Slot) {
    this.#open.delete(slot);
    slot.container?.remove();
    slot.container = undefined;
    slot.release?.();
    slot.release = undefined;
    const closing = slot.close?.();
    slot.close = undefined;
    if (!closing) return;
    // The view releases its subscription. The shell keeps the engine.
    const settled = closing.finally(() => this.#closing.delete(settled));
    this.#closing.add(settled);
  }

  #show(host: HTMLElement, slot: Slot, address: string) {
    if (this.#closed) return;
    const container = element("div");
    container.className = "row-inline-space";
    // The surrounding view keeps no say in how this one's text is drawn, and
    // this one paints nothing outside its own box.
    container.style.cssText =
      "all:initial;display:block;contain:paint;color-scheme:inherit;font:16px/1.6 system-ui;color:var(--font-color,CanvasText)";
    slot.release = requireSeen(container);
    slot.container = container;
    host.replaceChildren(container);
    const current = () => !this.#closed && slot.container === container;
    const fail = (message: string) => {
      if (!current()) return;
      slot.release?.();
      slot.release = undefined;
      const retry = element("button", "Retry");
      retry.type = "button";
      retry.addEventListener("click", () => {
        this.#release(slot);
        this.#show(host, slot, address);
      });
      container.replaceChildren(element("p", message), retry);
    };
    if (slot.around.length > deepest) {
      fail("This view is too deep inside other views to open here.");
      return;
    }
    if (this.#open.size >= limit) {
      fail(`This page already shows ${limit} embedded views.`);
      return;
    }
    this.#open.add(slot);
    this.#fill(container, address, slot.around, current).then((close) => {
      if (!current()) return close?.();
      if (!close) throw new Error("Embedded view unavailable.");
      slot.close = close;
    }).catch((error) => {
      // The slot can already hold a later view.
      if (!current()) return;
      this.#open.delete(slot);
      fail(
        error instanceof Error ? error.message : "Embedded view unavailable.",
      );
    });
  }

  /** Mounts the view, or throws why it cannot. */
  async #fill(
    container: HTMLElement,
    address: string,
    around: readonly Drawn[],
    current: () => boolean,
  ) {
    const { driver } = await this.#connect(localSpace(address));
    const resolved = await driver.resolve(address);
    if (resolved.kind !== "found") {
      throw new Error("Embedded view unavailable.");
    }
    const target = resolved.target.kind === "row" &&
        resolved.target.instance || resolved.entity;
    const view = interfaceView(resolved, await driver.describe(target));
    if (!view) throw new Error("Embedded view unavailable.");
    // An instance can show the view of another one.
    const { space, instance = target } = view;
    if (around.some((at) => at.space === space && at.instance === instance)) {
      throw new Error("This view is already open around it.");
    }
    if (!current()) return;
    return await this.#mount(
      container,
      view,
      address,
      this.#within([...around, { space, instance }]),
    );
  }
}

/** Whether an address names something on this deployment. */
function onDeployment(address: string): boolean {
  try {
    return !!localSpace(address);
  } catch {
    return false;
  }
}
