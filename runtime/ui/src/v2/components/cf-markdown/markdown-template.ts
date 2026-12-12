/** Renders markdown with the cell renderer's link support. */

import { matchLLMFriendlyLink } from "../../core/legacy-markdown.ts";
import "../cf-cell-link/index.ts";
import {
  type MarkdownCallbacks,
  markdownTemplate as render,
} from "./render.ts";

export type { MarkdownCallbacks };

/** Renders cell references with the registered link component. */
export function markdownTemplate(source: string, callbacks: MarkdownCallbacks) {
  return render(source, { ...callbacks, cellLink: matchLLMFriendlyLink });
}
