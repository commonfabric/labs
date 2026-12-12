import { type CellHandle, UI, type VNode } from "@commonfabric/runtime-client";
import { render } from "@commonfabric/html/client";

import { createNameChip } from "./name-chip.ts";

import type { DragPreview } from "./drag-channel.ts";
export * from "./drag-channel.ts";

/**
 * Create a drag preview element for a cell.
 * Uses the cell's [UI] property if available, otherwise falls back to
 * a chip naming the cell.
 *
 * The preview renders the cell's `[UI]`, or the name in the chip, through the
 * same renderer the page uses, so the confidentiality policy that decides
 * what a piece may show decides what its drag preview shows. When even the
 * name cannot be rendered, the preview shows the short form of the cell's id.
 *
 * @param cell - The CellHandle to create a preview for
 * @returns The preview element and its teardown
 */
export function createDragPreview(cell: CellHandle): DragPreview {
  const preview = document.createElement("div");
  preview.style.cssText = `
    position: fixed;
    pointer-events: none;
    z-index: 10000;
    opacity: 0.9;
    box-shadow: 0 4px 12px rgba(0, 0, 0, 0.15);
    background: white;
    border: 1px solid #ccc;
    border-radius: 4px;
    padding: 0.5rem;
    max-width: 300px;
    max-height: 200px;
    overflow: hidden;
  `;

  const cellValue = cell.get();
  if (!cellValue || typeof cellValue !== "object" || !(UI in cellValue)) {
    return { preview, cleanup: _addFallbackPreview(preview, cell) };
  }

  try {
    const cleanup = render(
      preview,
      (cell as CellHandle<Record<string, VNode>>).key(UI),
      {
        onError: (error) => {
          console.warn("[drag-state] Failed to render [UI] preview:", error);
        },
      },
    );
    return { preview, cleanup };
  } catch (error) {
    console.warn("[drag-state] Failed to render [UI] preview:", error);
    return { preview, cleanup: _addFallbackPreview(preview, cell) };
  }
}

/**
 * Adds a chip naming `cell` to `container` and returns the teardown of its
 * render, or shows the short form of the cell's id when the name cannot be
 * rendered.
 */
function _addFallbackPreview(
  container: HTMLElement,
  cell: CellHandle,
): (() => void) | undefined {
  const onError = (error: unknown) => {
    console.warn("[drag-state] Failed to render the name preview:", error);
  };
  try {
    const { chip, cleanup } = createNameChip(cell, { onError });
    container.appendChild(chip);
    return cleanup;
  } catch (error) {
    onError(error);
    container.textContent = `#${cell.id().slice(-6)}`;
    return undefined;
  }
}
