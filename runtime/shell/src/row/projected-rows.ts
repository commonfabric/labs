/** Renders a released directory projection and its argument-free actions. */

import { spaceArguments } from "@commonfabric/row-client/protocol";

import type { HistoryDelivery } from "./history-scrubber.ts";

/** Displays scalar fields as text in the order supplied by the projection. */
export function projectedRows(app: HTMLElement) {
  const list = document.createElement("ol");
  const notice = document.createElement("p");
  const commands = document.createElement("div");
  const rows = new Map<string, HTMLLIElement>();

  /** Applies only server-released edits. The pattern supplies all action labels. */
  function render(delivery?: HistoryDelivery) {
    if (!delivery) {
      commands.replaceChildren();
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
          cell.replaceChildren();
          item.append(cell);
          if (
            value && "value" in value && typeof value.value !== "object"
          ) {
            cell.textContent = String(value.value);
          }
        }
      }
    }
  }

  return render;
}
