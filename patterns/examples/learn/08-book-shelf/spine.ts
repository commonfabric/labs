/** The sizes and styles of a book that stands on the shelf. */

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
