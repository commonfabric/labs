/** Keeps the pattern mounted when the owner opens the timeline. */

import type { ViewSubscription } from "@commonfabric/client";
import type { Described } from "@commonfabric/client/protocol";
import { interfaceView, type RowDriver } from "@commonfabric/lib-shell";

import { element } from "./controls.ts";
import {
  HistoryScrubberController,
  type HistoryView,
  mountHistoryScrubber,
  projectedHistoryView,
} from "./history-scrubber.ts";
import { type RowLocation, rowLocation } from "./location.ts";
import { projectedRows } from "./projected-rows.ts";

/** Chooses an argument-free projection when this version has no interface. */
export function previewExport(description: Described) {
  return description.exports.find((e) =>
    e.kind === "view" && !e.name.startsWith("[UI.") && !e.parameters.length
  ) ??
    description.exports.find((e) =>
      e.kind === "output" && !e.parameters.length
    );
}

/** An output chosen as a fallback has no associated actions. */
export function projectionFor(
  app: HTMLElement,
  driver: RowDriver,
  instance: string,
  view: Described["exports"][number],
  readOnly: boolean,
) {
  const rows = readOnly ? element("div") : app;
  if (readOnly) {
    rows.className = "history-output";
    app.append(element("h2", view.name), rows);
  }
  return projectedHistoryView(driver, {
    instance: view.origin?.instance ?? instance,
    view: view.id,
    subId: 1,
  }, projectedRows(rows, readOnly));
}

/** Holds one subscription for the lifetime of the selected position. */
export type Mount = (
  root: HTMLElement,
  sub: ViewSubscription,
  showTitle: (value: string | undefined) => void,
  history: { preserve?(): void; changed(): void },
) => Promise<
  { close(): Promise<void>; whenSettled(): Promise<void> } | undefined
>;

/**
 * Resolves the pattern again at each position, including across upgrades.
 * `connected` returns the driver of the connection that is open now.
 */
export async function mountWithHistory(
  app: HTMLElement,
  connected: () => RowDriver,
  address: string,
  initial: ViewSubscription,
  mount: Mount,
  showTitle: (value: string | undefined, preview?: boolean) => void,
  link: HTMLAnchorElement,
  state: RowLocation,
) {
  const toolbar = element("header");
  toolbar.hidden = true;
  let teardown: (() => Promise<void>) | undefined;
  let notify: (() => void) | undefined;
  const changed = () => {
    if (!toolbar.hidden) notify?.();
  };
  let mounted = await mount(app, initial, showTitle, { changed });
  if (!mounted) return;
  let projection: HistoryView | undefined;
  async function close() {
    const rows = projection;
    projection = undefined;
    if (rows) return rows.close();
    const previous = mounted;
    mounted = undefined;
    await previous?.close();
  }

  let first = true;
  const controller = new HistoryScrubberController(connected, {
    close,
    async withSettledView(move) {
      app.inert = true;
      try {
        await mounted?.whenSettled();
        await move();
      } finally {
        app.inert = false;
      }
    },
    async show(branch, invoke, refresh, preserve) {
      notify = refresh;
      if (first) {
        first = false;
        return;
      }
      await close();
      const title = (value: string | undefined) =>
        showTitle(value, branch !== undefined);
      title(undefined);
      app.replaceChildren();
      app.classList.remove("cf-shell-panel");
      const driver = connected();
      const target = await driver.resolve(address, { branch });
      if (target.kind === "unavailable") throw new Error("Server unavailable");
      if (target.kind === "found") {
        const instance =
          target.target.kind === "row" && target.target.instance ||
          target.entity;
        const api = await driver.describe(instance, { branch });
        const sub = interfaceView(target, api);
        if (sub) {
          mounted = await mount(app, { ...sub, branch }, title, {
            changed,
            preserve,
          });
          return;
        }
        const view = previewExport(api);
        if (view) {
          app.classList.add("cf-shell-panel");
          projection = projectionFor(
            app,
            driver,
            instance,
            view,
            view.kind === "output",
          );
          await projection.show(branch, invoke, refresh);
          return;
        }
      }
      app.textContent = "Pattern unavailable at this position.";
    },
  });

  function visible(open: boolean) {
    toolbar.hidden = !open;
    link.setAttribute("aria-expanded", String(open));
    state.panel = open ? "history" : undefined;
    const url = rowLocation(new URL(location.href), state);
    history.replaceState(history.state, "", url);
  }
  async function hide() {
    await controller.live();
    if (!app.isConnected || toolbar.hidden) return;
    visible(false);
    link.focus();
  }
  async function open() {
    if (controller.state.busy) return;
    visible(true);
    if (teardown) await controller.refresh();
    else {
      app.before(toolbar);
      teardown = await mountHistoryScrubber(toolbar, controller, hide);
      if (!app.isConnected) await teardown();
    }
  }
  const escape = (event: KeyboardEvent) => {
    if (
      event.key === "Escape" && !event.defaultPrevented && !toolbar.hidden &&
      !document.querySelector(":modal, :popover-open")
    ) hide().catch(report);
  };
  function report(error: unknown) {
    if (!controller.state.error) toolbar.append(element("p", String(error)));
  }
  globalThis.addEventListener("keydown", escape);
  link.removeAttribute("aria-current");
  link.setAttribute("aria-expanded", "false");
  link.onclick = (event) => {
    if (event.ctrlKey || event.metaKey || event.shiftKey || event.altKey) {
      return;
    }
    event.preventDefault();
    (toolbar.hidden ? open() : hide()).catch(report);
  };
  if (state.panel === "history") await open();
  return async () => {
    globalThis.removeEventListener("keydown", escape);
    link.onclick = null;
    await teardown?.();
  };
}
