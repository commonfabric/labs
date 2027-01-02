/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * One person's bookshelf. It has a page of its own and does not know the club.
 * The club, or any other page, can read what it exports.
 *
 * New here: an output that is a function is a query. A reader calls it with an
 * argument and gets an answer that follows the shelf.
 */

import {
  type Default,
  handler,
  type InstanceRef,
  pattern,
  type PatternState,
  type Principal,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

interface Book {
  title: string;
  author: string;
  pages: number;

  /** The last page that was read, and 0 before the first one. */
  page: Default<number, 0>;
}

interface State {
  books: Default<Book[], []>;

  /**
   * Whose shelf it is. Nobody else can change its books, but an owner of the space
   * can put somebody else here. Without an owner, everybody who can write in the
   * space can change the shelf.
   */
  owner?: Principal;
}

/** What a reader of a shelf can use. */
export type ShelfRef = InstanceRef<{
  reading: { title: string; author: string }[];
  progress: (title: string) => { owned: boolean; page: number; pages: number };
}>;

/** The handlers ask this, and the view asks it to show only what works. */
function mayChange(owner: Principal | undefined, person: Principal): boolean {
  return owner === undefined || owner === person;
}

/** Takes the change and not the new page, so that quick presses all count. */
const turn = handler<{ book: Book; by: number }, State>(
  ({ book, by }, s, { issuer }) => {
    if (!mayChange(s.owner, issuer)) throw new Error("This is not your shelf.");
    book.page = Math.max(0, Math.min(book.pages, book.page + by));
  },
);

const finish = handler<{ book: Book }, State>(({ book }, s, { issuer }) => {
  if (!mayChange(s.owner, issuer)) throw new Error("This is not your shelf.");
  book.page = book.pages;
});

/** Takes a line such as "Piranesi, Susanna Clarke, 272". */
const add = handler<{ line: string }, State>(({ line }, s, { issuer }) => {
  if (!mayChange(s.owner, issuer)) throw new Error("This is not your shelf.");
  // The title comes first and may have commas of its own.
  const parts = line.trim().match(/^(.+?)\s*,\s*([^,]+?)\s*,\s*(\d{1,5})$/);
  if (parts === null || Number(parts[3]) === 0) {
    throw new Error("Write the title, the author and the number of pages.");
  }
  s.books.push({ title: parts[1], author: parts[2], pages: Number(parts[3]) });
});

function place(page: number, pages: number): string {
  if (page === 0) return `${pages} pages, not begun`;
  return page >= pages ? "Finished" : `Page ${page} of ${pages}`;
}

export const Shelf = pattern((s: PatternState<State>, { viewer }) => ({
  title: "Bookshelf",

  /** A list of records. Its rows stay on the shelf. */
  reading: s.books
    .filter((book) => book.page > 0 && book.page < book.pages)
    .map((book) => ({ title: book.title, author: book.author })),

  /** A query. Nobody has to fetch all books to learn about one. */
  progress: (title: string) => {
    const book = s.books.find((book) => book.title === title);
    return {
      owned: book !== undefined,
      page: book?.page ?? 0,
      pages: book?.pages ?? 0,
    };
  },
  add: add(s),
  [TITLE]: "Bookshelf",
  [UI]: (
    <cf-theme theme={{ accentColor: { light: "#8a3b3b", dark: "#f0a3a3" } }}>
      <div style="display:grid;gap:1.25rem;box-sizing:border-box;width:100%;max-width:40rem;margin:0 auto;padding:1.5rem 1rem 3rem">
        <h1 style="margin:0;font-size:1.5rem">Bookshelf</h1>
        {s.books.length === 0 && (
          <p style="margin:0;color:var(--cf-theme-color-text-muted)">
            The shelf is empty. Add the book that lies next to your bed.
          </p>
        )}
        {s.books.map((book) => (
          <article style="display:grid;gap:0.5rem;padding:0.75rem 0 0.75rem 0.875rem;border-left:6px solid var(--cf-theme-color-primary)">
            <div>
              <strong>{book.title}</strong>
              <p style="margin:0;color:var(--cf-theme-color-text-muted)">
                {book.author}
              </p>
            </div>
            <div style="display:flex;flex-wrap:wrap;align-items:center;justify-content:space-between;gap:0.5rem">
              <span>{place(book.page, book.pages)}</span>
              {mayChange(s.owner, viewer) && (
                <div style="display:flex;gap:0.25rem">
                  <cf-button
                    size="sm"
                    variant="ghost"
                    aria-label={`Back ten pages in ${book.title}`}
                    onClick={() =>
                      turn(s)({ book, by: -10 })}
                  >
                    −10
                  </cf-button>
                  <cf-button
                    size="sm"
                    variant="outline"
                    aria-label={`Read ten pages of ${book.title}`}
                    onClick={() => turn(s)({ book, by: 10 })}
                  >
                    +10 pages
                  </cf-button>
                  <cf-button
                    size="sm"
                    variant="ghost"
                    aria-label={`Finish ${book.title}`}
                    onClick={() => finish(s)({ book })}
                  >
                    Finish
                  </cf-button>
                </div>
              )}
            </div>
          </article>
        ))}
        {mayChange(s.owner, viewer) && (
          <section style="display:grid;gap:0.5rem;padding-top:1rem;border-top:1px solid var(--cf-theme-color-border)">
            <h2 style="margin:0;font-size:1.125rem">Add a book</h2>
            <cf-message-input
              aria-label="Title, author and pages"
              placeholder="Piranesi, Susanna Clarke, 272"
              buttonText="Add"
              oncf-send={(e) => add(s)({ line: e.message })}
            />
          </section>
        )}
      </div>
    </cf-theme>
  ),
}));

/** With a default export, the shelf can also be installed without a club. */
export default Shelf;
