/** Mounts the owner timeline outside the pattern's rendered subtree. */

import { confirmRecovery } from "../trusted/confirmation.ts";
import type { HistorySession } from "../../demo/history.ts";

/** The relay serializes unsigned positions as decimal strings. */
type Serialized<T> = T extends bigint ? string : T extends object ? {
    [K in keyof T]: Serialized<T[K]>;
  }
: T;

/** A single snapshot of the main timeline and available private work. */
type Snapshot = Serialized<
  Awaited<ReturnType<HistorySession["command"]>>
>;

/** Keeps view transitions exclusive while coalescing live history updates. */
export function mountHistory(
  root: HTMLElement,
  socket: WebSocket,
  settled: () => Promise<void>,
  show: (branch?: bigint) => Promise<void>,
) {
  const bar = document.createElement("div");
  bar.id = "space-history";
  const ui = bar.attachShadow({ mode: "open" });
  ui.innerHTML = `
    <style>
      :host{display:block;font:14px/1.45 system-ui;color:#173c40;margin:12px auto;max-width:1150px}
      fieldset{min-width:0;margin:0;padding:12px 16px;background:#f4faf9;border:1px solid #cadfdb;border-radius:14px}
      header,nav,footer{display:flex;align-items:center;gap:8px;flex-wrap:wrap}
      nav{margin-top:8px}footer{margin-top:12px}strong{font-size:16px}
      b{margin-right:auto;color:#08604e}b[data-branch]{color:#804514}
      button,select{font:inherit;padding:6px 10px;color:inherit;background:white;border:1px solid #bdd1d0;border-radius:8px;cursor:pointer}
      button:enabled:hover{background:#d9eeea}button:disabled{opacity:.5;cursor:default}
      #merge{background:#12675b;color:white}#discard,#recover,[role=alert]{color:#9e361f}
      #recover{margin-left:auto}
      input{flex:1;min-width:100px;accent-color:#12675b}
      time{font-variant-numeric:tabular-nums;color:#426266}
      ol{margin:8px 0 0;max-height:8em;overflow:auto}
      [hidden],ol:empty{display:none}
    </style>
    <fieldset aria-label="Space history">
      <header><strong>Space history</strong><b role="status">Live</b>
        <select aria-label="Resume branch" hidden></select>
        <button id="refresh" aria-label="Refresh history">↻</button>
      </header>
      <nav aria-label="Timeline">
        <button id="back" aria-label="Step back">←</button>
        <input aria-label="History position" type="range" min="0" step="1">
        <button id="forward" aria-label="Step forward">→</button>
        <time></time>
      </nav>
      <footer hidden>
        <button id="live">Return to live</button>
        <button id="merge">Merge onto main</button>
        <button id="discard">Discard</button>
        <button id="recover">Recover space to this point</button>
      </footer>
      <ol aria-label="Merge outcomes" aria-live="polite"></ol>
      <div role="alert"></div>
    </fieldset>`;
  root.before(bar);
  const panel = ui.querySelector("fieldset")!;
  const slider = ui.querySelector("input")!;
  const picker = ui.querySelector("select")!;
  const status = ui.querySelector("b")!;
  const alert = ui.querySelector<HTMLElement>("[role=alert]")!;
  const button = (id: string) => ui.querySelector<HTMLButtonElement>("#" + id)!;
  let ticks: Snapshot["ticks"] = [];
  let active: string | undefined;
  let pending: PromiseWithResolvers<Snapshot> | undefined;
  let busy = false;
  let dirty = false;

  function label() {
    const tick = ticks[slider.valueAsNumber];
    const text = tick
      ? "#" + tick.position + " · " +
        new Date(Number(tick.timeMs)).toLocaleString()
      : "No history";
    ui.querySelector("time")!.textContent = text;
    slider.setAttribute("aria-valuetext", text);
  }

  /** Preserves keyboard focus by keeping the slider mounted. */
  function render(snapshot: Snapshot) {
    ticks = snapshot.ticks;
    active = snapshot.active;
    const branch = snapshot.branches.find((b) => b.id === active);
    const last = ticks.length - 1;
    const index = branch
      ? ticks.findIndex((t) => t.position === branch.position)
      : last;
    slider.max = String(Math.max(0, last));
    slider.value = String(Math.max(0, index));
    slider.disabled = last < 1;
    button("back").disabled = index <= 0;
    button("forward").disabled = index >= last;
    label();
    status.toggleAttribute("data-branch", !!branch);
    status.textContent = !branch
      ? "Live (head)"
      : branch.events
      ? `Branch #${branch.id} · from #${branch.position} · ${branch.events} local change${
        branch.events === 1 ? "" : "s"
      }`
      : `Preview #${branch.position}`;
    ui.querySelector("footer")!.hidden = !branch;
    button("merge").hidden = !branch?.events;
    button("recover").disabled = index < 0;
    picker.replaceChildren(new Option("Resume branch", ""));
    for (const b of snapshot.branches) {
      if (!b.mounted) {
        picker.add(
          new Option("Resume branch #" + b.id + " · from #" + b.position, b.id),
        );
      }
    }
    picker.hidden = picker.length === 1;
    const list = ui.querySelector("ol")!;
    if (branch || snapshot.outcomes) list.replaceChildren();
    snapshot.outcomes?.forEach(({ status, reason }, i) => {
      const li = document.createElement("li");
      li.textContent = `Event #${i + 1} · ${status}` +
        (reason ? " (" + reason + ")" : "");
      list.append(li);
    });
  }

  /** Drains outstanding gestures before retiring their subscription. */
  async function run(command: string) {
    if (busy) {
      dirty = true;
      return;
    }
    busy = true;
    panel.disabled = true;
    panel.setAttribute("aria-busy", "true");
    const switching = command !== "refresh";
    if (switching) alert.textContent = "";
    try {
      if (switching) {
        root.inert = true;
        await settled();
      }
      if (socket.readyState !== WebSocket.OPEN) {
        throw new Error("Session closed");
      }
      pending = Promise.withResolvers<Snapshot>();
      socket.send(command);
      try {
        render(await pending.promise);
      } finally {
        pending = undefined;
        if (switching && socket.readyState === WebSocket.OPEN) {
          await show(active === undefined ? undefined : BigInt(active));
        }
      }
    } catch (error) {
      alert.textContent = error instanceof Error
        ? error.message
        : String(error);
    } finally {
      busy = false;
      if (switching) root.inert = false;
      panel.disabled = false;
      panel.setAttribute("aria-busy", "false");
      if (dirty) {
        dirty = false;
        void run("refresh");
      }
    }
  }

  const seek = (index: number) => {
    if (ticks[index]) {
      void run(
        index === ticks.length - 1
          ? "live"
          : "preview " + ticks[index].position,
      );
    }
  };
  slider.oninput = label;
  slider.onchange = () => seek(slider.valueAsNumber);
  button("back").onclick = () => seek(slider.valueAsNumber - 1);
  button("forward").onclick = () => seek(slider.valueAsNumber + 1);
  picker.onchange = () => {
    if (picker.value) void run("resume " + picker.value);
  };
  for (const name of ["refresh", "live", "merge", "discard"]) {
    button(name).onclick = () => run(name);
  }
  button("recover").onclick = (event) => {
    if (
      event.isTrusted && globalThis.top === document.defaultView &&
      navigator.userActivation.isActive
    ) void run("recover");
  };
  const review = new AbortController();
  socket.addEventListener("close", () => {
    review.abort();
    pending?.reject(new Error("History disconnected"));
  });
  const refresh = () => run("refresh");
  void refresh();
  return {
    refresh,
    receive(data: string) {
      const reply = JSON.parse(data);
      if (reply.review) {
        const { space, position } = reply.review;
        confirmRecovery(space, position, review.signal).then((approved) => {
          if (socket.readyState === WebSocket.OPEN) {
            socket.send(approved ? "confirm" : "cancel");
          }
        });
      } else if (reply.error) {
        active = reply.active;
        pending?.reject(new Error(reply.error));
        if (busy && root.inert) dirty = true;
      } else pending?.resolve(reply);
    },
  };
}
