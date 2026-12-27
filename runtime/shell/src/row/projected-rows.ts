/** Renders a released directory projection and its argument-free actions. */

import {
  besideNull,
  isNull,
  type ResultValue,
  spaceArguments,
  type StructuralType,
} from "@commonfabric/client/protocol";

import type { HistoryDelivery } from "./history-scrubber.ts";

/** Uses the field names from the description at the selected position. */
export function outputText(type: StructuralType, value: ResultValue): string {
  if (type.kind === "optional") return outputText(type.element, value);
  if (
    type.kind === "union" && (value.kind === "enum" || value.kind === "union")
  ) {
    const tag = value.kind === "enum" ? value.value : value.tag;
    const variant = type.fields.find((field) => field.id === tag);
    if (!variant) return "—";
    if (isNull(variant.type)) return "null";
    if (value.kind === "union" && value.value && besideNull(type)) {
      return outputText(variant.type, value.value);
    }
    return value.kind === "union" && value.value
      ? variant.name + " · " + outputText(variant.type, value.value)
      : variant.name;
  }
  if (value.kind === "decimal") {
    const { coefficient, scale } = value;
    if (!scale) return String(coefficient);
    // Bound padding even when the wire scale exceeds the width of an i64.
    if (scale > 19) return coefficient + "e-" + scale;
    const sign = coefficient < 0n ? "-" : "";
    const digits = String(coefficient < 0n ? -coefficient : coefficient)
      .padStart(scale + 1, "0");
    return sign + digits.slice(0, -scale) + "." + digits.slice(-scale);
  }
  if (type.kind === "array" && value.kind === "array") {
    return value.items.map((item) =>
      item ? outputText(type.element, item) : "—"
    ).join("\n") || "[]";
  }
  if (type.kind === "record" && value.kind === "record") {
    return type.fields.flatMap((field) => {
      const item = value.fields.get(field.id);
      if (!item) return [];
      const text = outputText(field.type, item);
      return [/^\d+$/u.test(field.name) ? text : field.name + " " + text];
    }).join(" · ") || "{}";
  }
  if (
    "value" in value && value.value !== undefined &&
    typeof value.value !== "object"
  ) {
    return String(value.value);
  }
  return "—";
}

/** A history preview of an output has no associated actions. */
export function projectedRows(app: HTMLElement, output = false) {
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
      for (const verb of output ? [] : description.exports) {
        if (
          verb.kind !== "verb" || verb.callable === "doesNotMeet" ||
          verb.event.kind !== "record" || verb.event.fields.length
        ) continue;
        const button = document.createElement("button");
        button.textContent = verb.name;
        button.onclick = async () => {
          try {
            const result = await call(
              verb.id,
              spaceArguments(new Map()),
              verb.origin,
            );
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
          if (output && value) {
            cell.textContent = outputText(column.field.type, value);
          } else if (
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
