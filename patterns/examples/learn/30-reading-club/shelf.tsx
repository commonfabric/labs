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
  type PerSession,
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
  title: PerSession<Default<string, "">>;
  author: PerSession<Default<string, "">>;
  pages: PerSession<Default<string, "">>;
}

/** What a reader of a shelf can use. */
export type ShelfRef = InstanceRef<{
  reading: { title: string; author: string }[];
  progress: (title: string) => { owned: boolean; page: number; pages: number };
}>;

/** Takes the change and not the new page, so that quick presses all count. */
const turn = handler<{ book: Book; by: number }, State>(({ book, by }) => {
  book.page = Math.max(0, Math.min(book.pages, book.page + by));
});

const finish = handler<{ book: Book }, State>(({ book }) => {
  book.page = book.pages;
});

const add = handler<{ title: string; author: string; pages: string }, State>(
  (e, s) => {
    const title = e.title.trim();
    const pages = Number(e.pages);
    if (title === "") throw new Error("Which book is it?");
    if (!(pages >= 1)) throw new Error("How many pages does it have?");
    s.books.push({ title, author: e.author.trim(), pages: Math.floor(pages) });
    s.title = "";
    s.author = "";
    s.pages = "";
  },
);

const editTitle = handler<{ value: string }, State>(({ value }, s) => {
  s.title = value;
});
const editAuthor = handler<{ value: string }, State>(({ value }, s) => {
  s.author = value;
});
const editPages = handler<{ value: string }, State>(({ value }, s) => {
  s.pages = value;
});

function place(page: number, pages: number): string {
  if (page === 0) return `${pages} pages, not begun`;
  return page >= pages ? "Finished" : `Page ${page} of ${pages}`;
}

const INPUT =
  "box-sizing:border-box;min-width:0;padding:0.5rem 0.625rem;font-size:1rem;color:var(--cf-theme-color-text);background-color:var(--cf-theme-color-background);border:1px solid var(--cf-theme-color-border);border-radius:var(--cf-theme-border-radius)";

export const Shelf = pattern((s: PatternState<State>) => ({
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
  [TITLE]: "Bookshelf",
  [UI]: (
    <cf-theme theme={{ accentColor: { light: "#8a3b3b", dark: "#f0a3a3" } }}>
      <main style="display:grid;gap:1.25rem;box-sizing:border-box;width:100%;max-width:40rem;margin:0 auto;padding:1.5rem 1rem 3rem">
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
            </div>
          </article>
        ))}
        <section style="display:grid;gap:0.5rem;padding-top:1rem;border-top:1px solid var(--cf-theme-color-border)">
          <h2 style="margin:0;font-size:1.125rem">Add a book</h2>
          <input
            aria-label="Title"
            placeholder="Title"
            value={s.title}
            onInput={editTitle(s)}
            style={INPUT}
          />
          <div style="display:grid;grid-template-columns:2fr 1fr;gap:0.5rem">
            <input
              aria-label="Author"
              placeholder="Author"
              value={s.author}
              onInput={editAuthor(s)}
              style={INPUT}
            />
            <input
              aria-label="Pages"
              placeholder="Pages"
              value={s.pages}
              onInput={editPages(s)}
              style={INPUT}
            />
          </div>
          <cf-button
            color="primary"
            variant="solid"
            onClick={() =>
              add(s)({ title: s.title, author: s.author, pages: s.pages })}
          >
            Put it on the shelf
          </cf-button>
        </section>
      </main>
    </cf-theme>
  ),
}));

export default Shelf;

/** With a default export, the shelf can also be installed without a club. */
export default Shelf;
