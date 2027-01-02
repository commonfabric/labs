/** The look of a book, on the shelf and taken out. */

import type { Book } from "./books.ts";

/** Every book stands on its own piece of the board, so lines can wrap. */
export const board =
  "display:flex;align-items:flex-end;height:256px;border-bottom:12px solid #9a7550";

/** A spine is as wide as the book is thick, and long enough for its title. */
export function spineStyle(book: Book, out: boolean): string {
  const width = spineWidth(book);
  return `position:relative;width:${width}px;height:${
    spineHeight(book)
  }px;padding:0;border:0;border-radius:3px 3px 0 0;cursor:pointer;color:#fff6e3;background-color:${book.cover};transition:transform 0.2s;transform:translateY(${
    out ? -16 : 0
  }px)`;
}

function spineWidth(book: Book): number {
  return Math.round(Math.min(72, Math.max(34, 24 + book.pages / 14)));
}

function spineHeight(book: Book): number {
  const plain = 156 + book.pages % 50;
  return Math.min(240, Math.max(plain, book.title.length * 8 + 60));
}

/** Lays the title out along the spine, then turns it to read downwards. */
export function titleStyle(book: Book): string {
  const width = spineWidth(book);
  return `position:absolute;left:0;top:0;width:${
    spineHeight(book)
  }px;height:${width}px;line-height:${width}px;padding:0 1.75rem;box-sizing:border-box;overflow:hidden;white-space:nowrap;text-overflow:ellipsis;text-align:center;font-family:Georgia, serif;font-size:0.9375rem;transform-origin:left top;transform:translate(${width}px, 0) rotate(90deg)`;
}

/** The card of a book that is taken out has an edge in the color of its cover. */
export function cardStyle(book: Book): string {
  return `display:grid;gap:1rem;padding:1.25rem;border:1px solid var(--cf-theme-color-border);border-left:10px solid ${book.cover};border-radius:4px 12px 12px 4px;background-color:var(--cf-theme-color-surface)`;
}

export const labelStyle =
  "display:grid;gap:0.25rem;font-size:0.875rem;color:var(--cf-theme-color-text-muted)";

export const inputStyle =
  "box-sizing:border-box;width:100%;padding:0.375rem 0;border:0;border-bottom:1px solid var(--cf-theme-color-border);border-radius:0;background:transparent;color:var(--cf-theme-color-text);font-family:Georgia, serif;font-size:1.125rem";
