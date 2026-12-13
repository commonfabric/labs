/** Mounts projected text rows and argument-free verbs from a directory instance. */

import { spaceArguments } from "@commonfabric/row-client/protocol";

import { RowDriver } from "../../../row-client/src/driver/mod.ts";
import { SigningKey } from "../../../row-client/src/identity/mod.ts";
import {
  type HistoryDelivery,
  HistoryScrubberController,
  mountHistoryScrubber,
  projectedHistoryView,
} from "./history-scrubber.ts";

const params = new URLSearchParams(location.hash.slice(1));
history.replaceState(null, "", location.pathname);
if (!params.has("owner")) {
  document.querySelector("section")!.textContent =
    "Open the private link from the demo terminal.";
} else {
  await start(params);
}

/** Opens the disposable owner session after removing its fragment. */
async function start(params: URLSearchParams) {
  const key = new SigningKey(Uint8Array.fromHex(params.get("owner")!));
  params.delete("owner");
  const driver = await RowDriver.connectDirectory(
    location.origin,
    key,
    params.get("identity")!,
    params.get("space")!,
  );
  const app = document.querySelector("section")!;
  const list = document.createElement("ol");
  const notice = document.createElement("p");
  const commands = document.createElement("div");
  const rows = new Map<string, HTMLLIElement>();

  /** Applies only server-released edits. The pattern supplies all action labels. */
  function render(delivery?: HistoryDelivery) {
    if (!delivery) {
      app.textContent = "View unavailable at this position.";
      rows.clear();
      list.replaceChildren();
      return;
    }
    const { description, baseline, call } = delivery;
    if (baseline) {
      commands.replaceChildren();
      notice.textContent = "";
      app.replaceChildren(commands, list, notice);
      for (const verb of description.exports) {
        if (
          verb.kind !== "verb" || verb.callable === "doesNotMeet" ||
          verb.event.kind !== "record" || verb.event.fields.length
        ) continue;
        const button = document.createElement("button");
        button.textContent = verb.name;
        button.onclick = async () => {
          try {
            const result = await call(verb.id, spaceArguments(new Map()));
            notice.textContent = result.kind === "committed"
              ? ""
              : "Action " + result.kind;
          } catch (error) {
            notice.textContent = String(error);
          }
        };
        commands.append(button);
      }
    }
    for (const edit of delivery.rows.edits) {
      if (edit.kind === "existence") continue;
      const item = rows.get(edit.id) ?? document.createElement("li");
      rows.set(edit.id, item);
      if (edit.kind === "remove") {
        item.remove();
        rows.delete(edit.id);
      } else if (edit.kind === "place") {
        item.remove();
        list.insertBefore(item, list.children.item(edit.at));
      } else {
        for (const [id, column] of edit.fields) {
          const value = column?.value;
          const cell =
            item.querySelector<HTMLSpanElement>(`span[data-field="${id}"]`) ??
              document.createElement("span");
          cell.dataset.field = String(id);
          cell.textContent = value?.kind === "text" ? value.value : "";
          item.append(cell);
        }
      }
    }
  }

  const view = projectedHistoryView(driver, {
    instance: params.get("instance")!,
    view: Number(params.get("view")),
    subId: 1,
    window: { cursor: new Uint8Array(), count: 65536 },
  }, render);
  const controller = new HistoryScrubberController(driver, view);
  controller.addEventListener(
    "change",
    () => app.inert = controller.state.busy,
  );
  await mountHistoryScrubber(document.querySelector("header")!, controller);
}
