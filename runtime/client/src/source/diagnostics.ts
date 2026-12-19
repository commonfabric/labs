/** Places compiler feedback against the exact text submitted for a save. */

import type { SourceDiagnostic } from "../protocol/mod.ts";

/** Replaces stale feedback and marks the one-based UTF-16 location in each excerpt. */
export function showDiagnostics(
  container: HTMLElement,
  modules: ReadonlyMap<string, string>,
  diagnostics: readonly SourceDiagnostic[],
) {
  const document = container.ownerDocument;
  container.replaceChildren();
  for (const { file, line, column, severity, message } of diagnostics) {
    const item = document.createElement("section");
    const label = document.createElement("p");
    label.textContent = `${file}:${line}:${column} ${severity} — ${message}`;
    item.append(label);
    const text = modules.get(file)?.split(/\r\n?|\n/)[line - 1];
    if (text !== undefined) {
      const code = document.createElement("pre");
      const mark = document.createElement("mark");
      const start = column - 1;
      const point = text.codePointAt(start);
      const token = point === undefined ? "" : String.fromCodePoint(point);
      mark.textContent = token || "▏";
      code.append(text.slice(0, start), mark, text.slice(start + token.length));
      item.append(code);
    }
    container.append(item);
  }
}
