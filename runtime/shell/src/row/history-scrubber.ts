/** Owner controls for retained space history and private rehearsal branches. */

import { refusalMessage } from "@commonfabric/lib-shell/row";
import {
  type Bytes,
  decodeRows,
  type Described,
  type EventOutcome,
  type RowDelivery,
  type SubscribeMessage,
} from "@commonfabric/client/protocol";

import {
  ActionRefused,
  type ConfirmRecovery,
  DirectoryBusy,
  type HistoryTick,
  type MergeOutcome,
  type RowDriver,
  RowUnavailable,
  type SpaceBranch,
} from "../../../client/src/driver/mod.ts";
import { mergeReason } from "../../../client/src/protocol/outcome.ts";
import { confirmRecovery } from "../../../client/src/trusted/confirmation.ts";

function historyError(error: unknown) {
  if (error instanceof ActionRefused) return refusalMessage(error.reason);
  if (error instanceof DirectoryBusy) {
    return refusalMessage({ class: "unavailable" });
  }
  if (error instanceof RowUnavailable) {
    return error.code ? error.message : refusalMessage({ class: "not-found" });
  }
  return error instanceof Error ? error.message : "History request failed";
}

/** Operations used by the toolbar on the same session as the app. */
type Client = Pick<
  RowDriver,
  "history" | "branches" | "branch" | "merge" | "discard" | "recover" | "call"
>;

/** A binding remains valid only while its branch is displayed. */
type Invoke = (
  handler: number,
  args: Bytes,
  target: { instance: string; planHash: string },
) => Promise<EventOutcome>;

/** The app display owns its subscription and routes gestures through invoke. */
export interface HistoryView {
  /** Replaces the current subscription and presents its initial state. */
  show(
    branch: bigint | undefined,
    invoke: Invoke,
    changed: () => void,
    preserve?: () => void,
  ): Promise<void>;

  /** Releases the last subscription. */
  close(): void | Promise<void>;

  /** Pattern gestures run on a separate socket and must finish before a move. */
  withSettledView?(move: () => Promise<void>): Promise<void>;
}

/** A projected baseline or incremental edit with branch-bound actions. */
export type HistoryDelivery = {
  rows: RowDelivery;
  baseline: boolean;
  description: Described;
  call: (
    handler: number,
    args: Bytes,
    origin?: Described["exports"][number]["origin"],
  ) => Promise<EventOutcome>;
};

/**
 * Switches one directory view between main and branch subscriptions.
 * An absent delivery clears the app, including at ticks before its creation.
 */
export function projectedHistoryView(
  driver: RowDriver,
  { instance, view, subId, ...options }:
    & { instance: string }
    & Pick<SubscribeMessage, "view" | "subId">
    & Partial<Pick<SubscribeMessage, "parameters" | "projection" | "window">>,
  render: (delivery?: HistoryDelivery) => void,
): HistoryView {
  let stop: (() => void) | undefined;
  function close() {
    const unsubscribe = stop;
    stop = undefined;
    try {
      unsubscribe?.();
    } finally {
      render();
    }
  }
  return {
    close,
    async show(branch, invoke, changed) {
      close();
      try {
        const description = await driver.describe(instance, { branch });
        const first = await driver.subscribe(subId, undefined, {
          ...options,
          instance,
          view,
          branch,
        });
        if (first.kind === "refusal" && first.reason === "refused") return;
        if (first.kind !== "first") throw new Error("Missing view baseline");
        const deliver = (rows: RowDelivery, baseline: boolean) => {
          if (rows.view !== view || rows.instance !== instance) {
            throw new Error("Unexpected view");
          }
          render({
            rows,
            baseline,
            description,
            call: (handler, args, origin) =>
              invoke(handler, args, {
                instance: origin?.instance ?? instance,
                planHash: origin?.planHash ?? description.planHash,
              }),
          });
        };
        const remove = driver.onFrame((frame) => {
          if (frame.refusals?.some((r) => r.subId === subId)) {
            remove();
            stop = undefined;
            render();
            changed();
          } else if (frame.deltas.some((d) => d.subId === subId)) {
            deliver(decodeRows(frame, subId, description), false);
            changed();
          }
        });
        stop = () => {
          remove();
          driver.unsubscribe(subId);
        };
        deliver(decodeRows(first, subId, description), true);
      } catch (error) {
        close();
        if (!(error instanceof RowUnavailable)) throw error;
      }
    },
  };
}

/** Only the controller that minted a preview may automatically remove it. */
type Active = {
  id: bigint;
  basePosition: bigint;
  events: bigint;
  preview: boolean;
};

/** Coordinates a single app subscription and its owner-only timeline. */
export class HistoryScrubberController extends EventTarget {
  readonly #connected: () => Client;
  readonly #view: HistoryView;
  #ticks: readonly HistoryTick[] = [];
  #branches: readonly SpaceBranch[] = [];
  #active?: Active;
  #outcomes?: MergeOutcome[];
  #busy?: Promise<void>;
  #binding = 0;
  #viewReady = false;
  #closed = false;
  #owner = false;
  #error = "";

  /**
   * Constructs an instance with the app's view and a function that returns
   * the authenticated session of the connection that is open now.
   */
  constructor(connected: () => Client, view: HistoryView) {
    super();
    this.#connected = connected;
    this.#view = view;
  }

  get #client() {
    return this.#connected();
  }

  /** Snapshot consumed by the toolbar on each change event. */
  get state() {
    return {
      owner: this.#owner,
      ticks: this.#ticks,
      branches: this.#branches,
      active: this.#active && { ...this.#active },
      outcomes: this.#outcomes,
      busy: !!this.#busy,
      error: this.#error,
    };
  }

  /** Opens main for every viewer and discovers owner controls by reading history. */
  connect() {
    return this.#run(async () => {
      await this.#show(undefined);
      await this.#refresh();
    });
  }

  /** Rechecks retained positions and work left by other sessions. */
  refresh() {
    return this.#run(() => this.#refresh());
  }

  #move(action: () => Promise<void>) {
    return this.#run(() => this.#view.withSettledView?.(action) ?? action());
  }

  /** Previews a retained position. The last slider stop follows main. */
  scrub(position: bigint) {
    if (position === this.#ticks.at(-1)?.position) return this.live();
    return this.#move(async () => {
      if (!this.#ticks.some((t) => t.position === position)) {
        throw new Error("Unknown history position");
      }
      // Creating a branch can retire the live engine before the fork reply.
      let id: bigint;
      try {
        if (!this.#active) await this.#closeView();
        id = await this.#client.branch(position);
      } catch (error) {
        if (!this.#active) await this.#show(undefined);
        throw error;
      }
      await this.#switch({
        id,
        basePosition: position,
        preview: true,
        events: 0n,
      });
    });
  }

  /** Reopens retained work without adopting it as an ephemeral preview. */
  resume(id: bigint) {
    return this.#move(async () => {
      const saved = this.#branches.find((b) => b.id === id);
      if (!saved) throw new Error("Branch unavailable");
      if (id !== this.#active?.id) {
        await this.#switch({ ...saved, preview: false });
      }
    });
  }

  /** Follows main and leaves modified work available in the branch picker. */
  async live() {
    // Escape can arrive after a branch renders but before its metadata does.
    while (this.#busy) await this.#busy;
    if (this.#closed || (!this.#active && this.#viewReady)) return;
    return this.#move(() => this.#switch(undefined));
  }

  /** Replays the selected branch and retains its per-event report on main. */
  merge() {
    return this.#move(async () => {
      const report = await this.#client.merge(this.#selected().id);
      this.#active = undefined;
      this.#outcomes = report;
      await this.#show(undefined);
      await this.#refresh();
    });
  }

  /** Explicitly removes the selected branch, including any local work. */
  discard() {
    return this.#move(async () => {
      await this.#client.discard(this.#selected().id);
      this.#active = undefined;
      await this.#switch(undefined);
    });
  }

  /** Reviews recovery of the base position, independently of local edits. */
  recover(confirm: ConfirmRecovery) {
    return this.#move(async () => {
      if (await this.#client.recover(this.#selected().basePosition, confirm)) {
        await this.#switch(undefined);
      }
    });
  }

  /** Waits for any in-flight gesture before releasing an untouched preview. */
  async disconnect() {
    this.#closed = true;
    if (this.#busy) await this.#busy;
    const active = this.#active;
    this.#active = undefined;
    // Start the discard during pagehide, before the directory socket is told
    // to close. The socket then waits for the discard's signature.
    await Promise.all([
      this.#closeView(),
      active?.preview && this.#client.discard(active.id),
    ]);
  }

  async #closeView() {
    this.#viewReady = false;
    await this.#view.close();
  }

  #selected() {
    if (!this.#active) throw new Error("Select a branch");
    return this.#active;
  }

  /** Disables competing gestures until both receipt and subscription settle. */
  async #run<T>(action: () => Promise<T>): Promise<T> {
    if (this.#closed || this.#busy) throw new Error("History view unavailable");
    const done = Promise.withResolvers<void>();
    this.#busy = done.promise;
    this.#error = "";
    this.dispatchEvent(new Event("change"));
    try {
      return await action();
    } catch (error) {
      this.#error = historyError(error);
      throw error;
    } finally {
      this.#busy = undefined;
      done.resolve();
      this.dispatchEvent(new Event("change"));
    }
  }

  /** Reconciles a preview with changes made from other sessions. */
  async #refresh() {
    try {
      this.#ticks = await this.#client.history();
      this.#branches = await this.#client.branches();
      const active = this.#active;
      if (active) {
        const saved = this.#branches.find((b) => b.id === active.id);
        if (saved) {
          active.events = saved.events;
          if (saved.events > 0n) active.preview = false;
        } else {
          this.#active = undefined;
          await this.#show(undefined);
        }
      }
      this.#owner = true;
    } catch (error) {
      if (!(error instanceof RowUnavailable)) throw error;
      this.#error = historyError(error);
      this.#owner = false;
      this.#ticks = [];
      this.#branches = [];
      this.#outcomes = undefined;
      if (this.#active) {
        this.#active = undefined;
        await this.#show(undefined);
      }
    }
  }

  /** Binds each action to the view that supplied its handler. */
  async #show(active: Active | undefined) {
    this.#viewReady = false;
    const binding = ++this.#binding;
    await this.#view.show(
      active?.id,
      (handler, args, target) =>
        this.#run(async () => {
          if (binding !== this.#binding || active !== this.#active) {
            throw new Error("View changed");
          }
          // Preserve the branch even when the connection drops before its receipt.
          if (active) active.preview = false;
          const outcome = await this.#client.call(handler, args, {
            ...target,
            branch: active?.id,
          });
          if (this.#owner) await this.#refresh();
          return outcome;
        }),
      () => {
        // A second owner session can edit the displayed branch.
        if (
          binding !== this.#binding || this.#closed || this.#busy ||
          !this.#owner
        ) return;
        // The toolbar reports refresh failures through its change listener.
        this.refresh().catch(() => {});
      },
      () => {
        // A pattern event can still be in flight when the page closes.
        if (active) active.preview = false;
      },
    );
    this.#viewReady = true;
  }

  /** Removes an unused fork before opening an engine that discard would retire. */
  async #switch(next: Active | undefined) {
    const previous = this.#active;
    if (!next && previous?.preview) {
      await this.#discardEmpty(previous.id);
      this.#active = undefined;
    }
    try {
      await this.#show(next);
    } catch (error) {
      if (next?.preview) await this.#client.discard(next.id);
      await this.#show(this.#active);
      throw error;
    }
    this.#active = next;
    this.#outcomes = undefined;
    if (next && previous?.preview) await this.#discardEmpty(previous.id);
    await this.#refresh();
  }

  async #discardEmpty(id: bigint) {
    const saved = (await this.#client.branches()).find((b) => b.id === id);
    if (saved?.events === 0n) await this.#client.discard(id);
  }
}

/** Formats the selected batch without converting its position to a number. */
function label(tick?: HistoryTick) {
  if (!tick) return "No retained history";
  const date = new Date(Number(tick.timeMs));
  const time = Number.isFinite(date.getTime())
    ? date.toLocaleString(undefined, {
      dateStyle: "medium",
      timeStyle: "medium",
    })
    : "Time unavailable";
  return `#${tick.position} · ${time}`;
}

/** Mounts an isolated, keyboard-accessible toolbar and returns its teardown. */
export async function mountHistoryScrubber(
  parent: HTMLElement,
  controller: HistoryScrubberController,
  exit: () => Promise<void>,
) {
  const host = document.createElement("div");
  host.hidden = true;
  const root = host.attachShadow({ mode: "open" });
  root.innerHTML = `
    <style>
      :host{container-type:inline-size;font:14px/1.5 system-ui;color:var(--font-color);font-variant-numeric:tabular-nums}
      fieldset{min-width:0;border:1px solid var(--shell-divider);background:var(--shell-surface);border-radius:18px;
        padding:12px 16px;margin:0;box-shadow:0 8px 32px #0f172a24,0 2px 8px #0f172a10}
      section,nav,footer{display:flex;align-items:center;gap:8px;flex-wrap:wrap}
      nav{margin:8px 0 4px;flex-wrap:nowrap}
      footer{margin-top:14px}
      [hidden],:empty:is(output,aside,ol){display:none}
      fieldset[data-unavailable] :is(nav,select,footer,nav+section,output,ol){display:none}
      strong{font-size:14px;margin-right:auto}
      #close,#refresh{border:0;font-size:18px;line-height:1;padding:7px 9px}
      b{font-weight:600;background:light-dark(#ddf6ef,#16483e);color:var(--shell-accent);border-radius:12px;padding:5px 10px}
      b[data-branch]{background:light-dark(#fff1d3,#523815);color:light-dark(#784410,#ffdda3)}
      button,select{cursor:pointer;background:var(--shell-surface);border:1px solid var(--shell-divider);
        border-radius:10px;font:inherit;font-weight:550;color:inherit;padding:7px 11px;max-width:100%}
      button:enabled:hover,select:enabled:hover{background:var(--shell-surface-hover)}
      button:disabled,input:disabled{opacity:.48;cursor:default}
      #merge{color:white;background:var(--shell-action);border-color:transparent}
      #merge:enabled:hover{background:#174b47}
      #discard,aside{color:var(--shell-danger)}
      #recover{margin-left:auto}
      input{flex:1;min-width:40px;accent-color:var(--shell-accent);cursor:pointer}
      time,small{color:var(--shell-text-muted);font-size:13px}
      small{margin-left:auto}
      output,aside{display:block;margin-top:12px;font-weight:600}
      ol{margin:4px 0;max-height:9em;overflow:auto}
      @container (max-width:580px){
        fieldset{padding:10px 12px}
        b[data-branch],select{order:1;flex-basis:100%}
        nav{margin-top:10px}
        footer:not([hidden]){display:grid;grid-template-columns:1fr 1fr}
        footer button{height:100%;width:100%;padding-inline:5px;font-size:13px}
      }
    </style>
    <fieldset aria-label="Space history">
      <section><strong>Space history</strong><b role="status"></b>
        <select aria-label="Saved branches"></select>
        <button id="refresh" aria-label="Refresh history" title="Refresh history">↻</button>
        <button id="close" aria-label="Close history" title="Close history">×</button>
      </section>
      <nav aria-label="Timeline">
        <button id="back" aria-label="Step back">←</button>
        <input type="range" aria-label="History position" min="0" step="1">
        <button id="forward" aria-label="Step forward">→</button>
      </nav>
      <section><time></time><small></small></section>
      <footer>
        <button id="live">Return to Live</button>
        <button id="merge">Merge to Main</button>
        <button id="discard">Discard Branch</button>
        <button id="recover">Recover to This Point</button>
      </footer>
      <output aria-live="polite"></output><ol></ol><aside role="alert"></aside>
    </fieldset>`;
  const panel = root.querySelector("fieldset")!;
  const slider = root.querySelector("input")!;
  const picker = root.querySelector("select")!;
  const badge = root.querySelector("b")!;
  const button = (name: string) =>
    root.querySelector<HTMLButtonElement>("#" + name)!;
  const alert = root.querySelector("aside")!;
  const selection = () => {
    const { ticks } = controller.state;
    const index = slider.valueAsNumber;
    const text = label(ticks[index]);
    root.querySelector("time")!.textContent = text;
    slider.setAttribute("aria-valuetext", text);
    root.querySelector("small")!.textContent = ticks.length
      ? `${index + 1} of ${ticks.length}`
      : "";
  };
  const page = parent.parentElement;
  const syncSize = () => {
    if (page && host.isConnected) {
      page.style.setProperty("--history-space", parent.offsetHeight + "px");
    }
  };
  /** Updates controls in place so keyboard focus stays on the timeline. */
  function render() {
    try {
      const { owner, active, branches, ticks, outcomes, busy, error } =
        controller.state;
      host.hidden = false;
      panel.toggleAttribute("data-unavailable", !owner);
      alert.textContent = owner ? error : "";
      panel.disabled = busy;
      panel.setAttribute("aria-busy", String(busy));
      if (!owner) {
        badge.textContent = busy ? "Loading…" : error;
        return;
      }
      const last = ticks.length - 1;
      const index = active
        ? ticks.findIndex((t) => t.position === active.basePosition)
        : last;
      slider.max = String(Math.max(0, last));
      slider.value = String(Math.max(0, index));
      slider.disabled = last < 1;
      button("back").disabled = index <= 0;
      button("forward").disabled = index >= last;
      selection();
      if (active && index < 0) {
        const text = `#${active.basePosition} · Outside retained history`;
        root.querySelector("time")!.textContent = text;
        slider.setAttribute("aria-valuetext", text);
      }
      badge.toggleAttribute("data-branch", !!active);
      badge.textContent = !active
        ? "Live (head)"
        : active.preview
        ? `Preview #${active.basePosition} · effects paused`
        : `Branched from #${active.basePosition} · ${active.events} local change${
          active.events === 1n ? "" : "s"
        } · effects paused`;
      root.querySelector("footer")!.hidden = !active;
      button("merge").hidden = !!active?.preview;
      button("recover").disabled = index < 0;
      picker.replaceChildren(new Option("Saved branches", ""));
      for (const b of branches) {
        if (b.id !== active?.id) {
          picker.add(
            new Option(
              `Branch #${b.id} · from #${b.basePosition}`,
              String(b.id),
            ),
          );
        }
      }
      picker.hidden = picker.length === 1;
      const summary = root.querySelector("output")!;
      const list = root.querySelector("ol")!;
      list.replaceChildren();
      summary.textContent = "";
      if (outcomes) {
        const counts = { committed: 0, refused: 0, undisclosed: 0 };
        for (const { ingress, status, reason } of outcomes) {
          counts[status]++;
          const row = document.createElement("li");
          row.textContent = `Event #${ingress} · ${status}` +
            (reason === undefined
              ? ""
              : ` · ${refusalMessage(mergeReason(reason))}`);
          list.append(row);
        }
        summary.textContent =
          `Merge · ${counts.committed} committed · ${counts.refused} refused` +
          (counts.undisclosed ? ` · ${counts.undisclosed} undisclosed` : "");
      }
    } finally {
      syncSize();
    }
  }
  const run = (action: Promise<void>) =>
    action.catch((error) => {
      alert.textContent = historyError(error);
      syncSize();
    });
  const seek = (index: number) => {
    const tick = controller.state.ticks[index];
    if (tick) run(controller.scrub(tick.position));
  };
  slider.oninput = selection;
  slider.onchange = () => seek(slider.valueAsNumber);
  picker.onchange = () => {
    if (picker.value) run(controller.resume(BigInt(picker.value)));
  };
  button("back").onclick = () => seek(slider.valueAsNumber - 1);
  button("forward").onclick = () => seek(slider.valueAsNumber + 1);
  button("refresh").onclick = () => run(controller.refresh());
  button("live").onclick = () => run(controller.live());
  button("merge").onclick = () => run(controller.merge());
  button("discard").onclick = () => run(controller.discard());
  const review = new AbortController();
  button("recover").onclick = (event) => {
    if (
      !event.isTrusted || document.defaultView !== globalThis.top ||
      !navigator.userActivation.isActive
    ) return;
    run(
      controller.recover((space, position) =>
        confirmRecovery(space, position, review.signal)
      ),
    );
  };
  parent.append(host);
  // The last pattern control must scroll clear of the overlay at every width.
  syncSize();
  const size = new ResizeObserver(syncSize);
  size.observe(parent);
  controller.addEventListener("change", render);
  async function unmount() {
    globalThis.removeEventListener("pagehide", leave);
    controller.removeEventListener("change", render);
    size.disconnect();
    review.abort();
    host.remove();
    page?.style.removeProperty("--history-space");
    await controller.disconnect();
  }
  const leave = () => run(unmount());
  button("close").onclick = () => run(exit());
  globalThis.addEventListener("pagehide", leave, { once: true });
  await run(controller.connect());
  return unmount;
}
