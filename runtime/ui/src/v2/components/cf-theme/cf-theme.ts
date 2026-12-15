/** The cell host's `<cf-theme>` with its bindings selected at construction. */

import { type CellHandle, isCellHandle } from "@commonfabric/runtime-client";
import { valueForDisplay } from "../../core/value-for-display.ts";

import { RowCFThemeProvider } from "./row.ts";
export * from "./row.ts";

export function unwrapThemeCellValues(
  value: unknown,
  seen = new WeakSet<object>(),
): unknown {
  if (isCellHandle(value)) {
    // A theme value the worker will not show, or has not answered, reads as
    // `undefined`, which the object branch below leaves out, so the default
    // takes its place, as it does for a cell inside its own value.
    if (seen.has(value)) return undefined;
    seen.add(value);
    const unwrapped = unwrapThemeCellValues(valueForDisplay(value), seen);
    seen.delete(value);
    return unwrapped;
  }

  if (!value || typeof value !== "object") {
    return value;
  }

  if (seen.has(value)) {
    return value;
  }
  seen.add(value);

  if (Array.isArray(value)) {
    return value.map((item) => unwrapThemeCellValues(item, seen));
  }

  const out: Record<string, unknown> = {};
  for (const [key, child] of Object.entries(value)) {
    const unwrapped = unwrapThemeCellValues(child, seen);
    // Left out rather than set to `undefined`, which a merge would take
    // over the default.
    if (unwrapped !== undefined) out[key] = unwrapped;
  }
  return out;
}

/**
 * The `CellHandle`s `value` reaches, each once: those it holds, through
 * arrays, objects, and cycles, and those the values of those cells hold in
 * turn.
 */
export function themeCellHandles(value: unknown): Set<CellHandle<unknown>> {
  const cells = new Set<CellHandle<unknown>>();
  const seen = new WeakSet<object>();
  const visit = (current: unknown) => {
    if (isCellHandle(current)) {
      if (cells.has(current)) return;
      cells.add(current);
      visit(valueForDisplay(current));
      return;
    }
    if (!current || typeof current !== "object" || seen.has(current)) return;
    seen.add(current);
    for (const child of Object.values(current)) visit(child);
  };
  visit(value);
  return cells;
}

/** Connects `<cf-theme>` to the cell runtime. */
export class CFThemeProvider extends RowCFThemeProvider {
  protected override get resolvedTheme() {
    return unwrapThemeCellValues(this.theme);
  }
  protected override get themeCells() {
    return themeCellHandles(this.theme);
  }
}
