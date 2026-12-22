/** Draws other spaces' views in the elements Home sets aside for them. */

import { interfaceView } from "@commonfabric/lib-shell/row";
import type { RendererOptions, ViewSubscription } from "@commonfabric/client";
import type { Described } from "@commonfabric/client/protocol";

import { element } from "./controls.ts";
import { type Connect, localSpace } from "./membership.ts";
import { requireSeen } from "./seen.ts";

/** Views one page can hold at a time. */
const limit = 4;

/**
 * Mounts one cross-space view in a container. The view gets neither guest
 * frames nor a way to embed a further space.
 */
export type MountInline = (
  root: HTMLElement,
  sub: ViewSubscription,
  address: string,
) => Promise<(() => Promise<void>) | undefined>;

/** The page that asks for the views. */
interface Page {
  /** Space the page shows. */
  readonly space: string;

  /** Person the shell acts for. */
  readonly principal: string;

  /** Instance whose view fills the page. */
  readonly instance: string;

  /** Published description of that instance. */
  readonly description: Pick<Described, "lineage" | "planHash">;

  /** Home's lineage from the signed deployment description. */
  readonly homeRoot?: string;
}

/** One element and the view it currently shows. */
interface Slot {
  container?: HTMLElement;
  close?: () => Promise<void>;
}

/** Owns the embedded views of one page. */
export class SpaceViews {
  readonly #page: Page;
  readonly #connect: Connect;
  readonly #mount: MountInline;
  readonly #open = new Set<Slot>();
  readonly #closing = new Set<Promise<void>>();
  #closed = false;

  /** Constructs an instance for a page that {@link SpaceViews.for} admitted. */
  private constructor(page: Page, connect: Connect, mount: MountInline) {
    this.#page = page;
    this.#connect = connect;
    this.#mount = mount;
  }

  /**
   * Returns the views of the person's own Home, and nothing for any other
   * page. The lineage alone proves nothing, because anyone can publish under
   * it in a space of their own.
   */
  static for(
    page: Page,
    connect: Connect,
    mount: MountInline,
  ): SpaceViews | undefined {
    if (page.space !== page.principal || !isHome(page, page.description)) {
      return;
    }
    return new SpaceViews(page, connect, mount);
  }

  /** Binds an element of a template to the address its view supplies. */
  readonly bind: NonNullable<RendererOptions["onSpaceView"]> = (
    host,
    plan,
  ) => {
    if (!(host instanceof HTMLElement)) return;
    const slot: Slot = {};
    let shown: string | undefined;
    return {
      write: (value) => {
        const address = typeof value === "string" ? value.trim() : "";
        if (address === shown) return;
        shown = address;
        this.#release(slot);
        if (this.#admissible(address)) this.#show(host, slot, address, plan);
      },
      dispose: () => this.#release(slot),
    };
  };

  /** Releases every view and waits until each has unsubscribed. */
  async close() {
    this.#closed = true;
    for (const slot of [...this.#open]) this.#release(slot);
    await Promise.all(this.#closing);
  }

  /** Whether an address names another space on this deployment. */
  #admissible(address: string): boolean {
    try {
      const space = localSpace(address);
      return !!space && space !== this.#page.space;
    } catch {
      return false;
    }
  }

  #release(slot: Slot) {
    this.#open.delete(slot);
    slot.container?.remove();
    slot.container = undefined;
    const closing = slot.close?.();
    slot.close = undefined;
    if (!closing) return;
    // The view releases its subscription. The shell keeps the engine.
    const settled = closing.finally(() => this.#closing.delete(settled));
    this.#closing.add(settled);
  }

  #show(host: HTMLElement, slot: Slot, address: string, plan: string) {
    if (this.#closed) return;
    const container = element("div");
    container.className = "row-inline-space";
    // The surrounding view keeps no say in how this one's text is drawn.
    container.style.cssText =
      "all:initial;display:block;color-scheme:inherit;font:16px/1.6 system-ui;color:var(--font-color,CanvasText)";
    requireSeen(container);
    slot.container = container;
    host.replaceChildren(container);
    const current = () => !this.#closed && slot.container === container;
    const fail = (message: string) => {
      if (!current()) return;
      const retry = element("button", "Retry");
      retry.type = "button";
      retry.addEventListener("click", () => {
        this.#release(slot);
        this.#show(host, slot, address, plan);
      });
      container.replaceChildren(element("p", message), retry);
    };
    if (this.#open.size >= limit) {
      fail(`This page already shows ${limit} other spaces.`);
      return;
    }
    this.#open.add(slot);
    this.#fill(container, address, plan, current).then((close) => {
      if (current()) slot.close = close;
      else return close?.();
    }).catch((error) => {
      this.#open.delete(slot);
      fail(
        error instanceof Error ? error.message : "Inline space unavailable.",
      );
    });
  }

  /** Mounts the view, or throws why it cannot. */
  async #fill(
    container: HTMLElement,
    address: string,
    plan: string,
    current: () => boolean,
  ) {
    if (!await this.#fromHome(plan)) {
      throw new Error("Inline space unavailable.");
    }
    const { driver } = await this.#connect(localSpace(address));
    const resolved = await driver.resolve(address);
    if (resolved.kind !== "found") throw new Error("Inline space unavailable.");
    const instance = resolved.target.kind === "row" &&
        resolved.target.instance || resolved.entity;
    const view = interfaceView(resolved, await driver.describe(instance));
    if (!view) throw new Error("Inline space view unavailable.");
    if (!current()) return;
    return await this.#mount(container, view, address);
  }

  /**
   * Whether a template's plan is the page's own. A view that Home borrows
   * from another instance carries that instance's plan. Home's plan changes
   * when it is upgraded in place.
   */
  async #fromHome(plan: string): Promise<boolean> {
    if (plan === this.#page.description.planHash) return true;
    const { driver } = await this.#connect(this.#page.space);
    const now = await driver.describe(this.#page.instance);
    return plan === now.planHash && isHome(this.#page, now);
  }
}

/** Whether a description carries the lineage the deployment gives Home. */
function isHome(
  { homeRoot }: Pick<Page, "homeRoot">,
  { lineage }: Pick<Described, "lineage">,
): boolean {
  return !!homeRoot && lineage === homeRoot;
}
