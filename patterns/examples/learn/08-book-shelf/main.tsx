/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * Keeps books to read, books being read and finished books on one shelf.
 * Press a spine to take the book out and change it.
 *
 * New here: a list that is filtered and sorted for display, a selected row
 * that is kept as a reference, and fields that edit a row. `books.ts` has the
 * starting books, and `styles.ts` the look of a book.
 */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSession,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";
import type { Book, StartingBooks, Status } from "./books.ts";
import {
  board,
  cardStyle,
  inputStyle,
  labelStyle,
  spineStyle,
  titleStyle,
} from "./styles.ts";

type Show = Status | "All";
type Order = "Title" | "Author" | "Length";

interface State {
  books: Default<Book[], StartingBooks>;

  /** Each open tab chooses for itself what it shows and in which order. */
  show: PerSession<Default<Show, "All">>;
  order: PerSession<Default<Order, "Title">>;

  /** Refers to the row itself, so it stays right when the list is sorted. */
  selected: PerSession<Book | undefined>;
}

const setShow = handler<{ show: Show }, State>(({ show }, s) => {
  s.show = show;
});

const setOrder = handler<{ order: Order }, State>(({ order }, s) => {
  s.order = order;
});

const takeOut = handler<{ book: Book }, State>(({ book }, s) => {
  s.selected = book;
});

const putBack = handler<void, State>((_, s) => {
  s.selected = undefined;
});

const add = handler<{ title: string }, State>(({ title }, s) => {
  if (title.trim() === "") throw new Error("Enter the title of the book.");
  s.books.push({
    title: title.trim(),
    author: "",
    pages: 300,
    status: "To read",
    // The count of books turns the hue, so that neighbors differ.
    cover: `hsl(${s.books.length * 47} 35% 30%)`,
  });
  s.show = "All";
  s.selected = s.books.at(-1);
});

// A handler that receives a row can write its fields directly.
const rename = handler<{ book: Book; title: string }, State>((e) => {
  if (e.title.trim() === "") throw new Error("A book needs a title.");
  e.book.title = e.title.trim();
});

const setAuthor = handler<{ book: Book; author: string }, State>((e) => {
  e.book.author = e.author.trim();
});

const setPages = handler<{ book: Book; pages: string }, State>((e) => {
  const pages = Number(e.pages);
  if (!Number.isInteger(pages) || pages < 1) {
    throw new Error("Enter the number of pages, such as 320.");
  }
  e.book.pages = pages;
});

const setStatus = handler<{ book: Book; status: Status }, State>((e) => {
  e.book.status = e.status;
});

const remove = handler<{ book: Book }, State>(({ book }, s) => {
  s.selected = undefined;
  s.books.remove(book);
});

/** Below zero if `a` comes first, above zero if `b` does. */
function compareTexts(a: string, b: string): number {
  if (a.toLowerCase() === b.toLowerCase()) return 0;
  return a.toLowerCase() < b.toLowerCase() ? -1 : 1;
}

export default pattern((s: PatternState<State>) => {
  const statuses: Status[] = ["To read", "Reading", "Finished"];
  const shows: Show[] = ["All", "To read", "Reading", "Finished"];
  const orders: Order[] = ["Title", "Author", "Length"];

  const shown = s.books.filter((book) =>
    s.show === "All" || book.status === s.show
  );
  // Sorting makes a new list for the view. The stored list keeps its order.
  const sorted = s.order === "Title"
    ? shown.toSorted((a, b) => compareTexts(a.title, b.title))
    : s.order === "Author"
    ? shown.toSorted((a, b) => compareTexts(a.author, b.author))
    : shown.toSorted((a, b) => a.pages - b.pages);
  const finished = s.books.filter((book) => book.status === "Finished");
  const book = s.selected;
  return {
    shown: sorted.map((book) => book.title),
    selected: book?.title,
    add: add(s),
    [TITLE]: "Book shelf",
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#8c3b2e", dark: "#e39a86" } }}>
        <main style="display:grid;gap:1.25rem;box-sizing:border-box;width:100%;max-width:44rem;margin:0 auto;padding:1.5rem 1rem">
          <header>
            <h1 style="margin:0;font-family:Georgia, serif;font-size:1.75rem;font-weight:400">
              Book shelf
            </h1>
            <p
              role="status"
              style="margin:0.25rem 0 0;color:var(--cf-theme-color-text-muted)"
            >
              {finished.length} of {s.books.length}{" "}
              books finished. Press a book to take it out.
            </p>
          </header>
          <div style="display:flex;flex-wrap:wrap;justify-content:space-between;gap:0.5rem 1.5rem">
            <div role="group" aria-label="Books to show" style="display:flex">
              {shows.map((show) => (
                <cf-button
                  variant={show === s.show ? "solid" : "ghost"}
                  color={show === s.show ? "primary" : "neutral"}
                  aria-pressed={show === s.show}
                  onClick={() => setShow(s)({ show })}
                >
                  {show}
                </cf-button>
              ))}
            </div>
            <div
              role="group"
              aria-label="Sort by"
              style="display:flex;align-items:center;color:var(--cf-theme-color-text-muted)"
            >
              Sort by
              {orders.map((order) => (
                <cf-button
                  variant="ghost"
                  color={order === s.order ? "primary" : "neutral"}
                  aria-pressed={order === s.order}
                  onClick={() => setOrder(s)({ order })}
                >
                  {order}
                </cf-button>
              ))}
            </div>
          </div>
          <section
            aria-label="Shelf"
            style="display:flex;flex-wrap:wrap;row-gap:1rem"
          >
            {sorted.map((book) => (
              <div style={`flex:1 0 auto;padding-right:3px;${board}`}>
                <button
                  type="button"
                  aria-label={`${book.title}, ${book.status}`}
                  aria-pressed={book === s.selected}
                  style={spineStyle(book, book === s.selected)}
                  onClick={() =>
                    takeOut(s)({ book })}
                >
                  <span style={titleStyle(book)}>{book.title}</span>
                  {book.status === "Reading" && (
                    <span style="position:absolute;right:5px;top:0;width:7px;height:26px;background-color:#e0b64c" />
                  )}
                </button>
              </div>
            ))}
            <div style={`flex:1000 0 0;${board}`} />
          </section>
          {book !== undefined && (
            <section
              aria-label="Selected book"
              style={cardStyle(book)}
            >
              <label style={labelStyle}>
                Title
                <input
                  aria-label="Title"
                  style={inputStyle}
                  value={book.title}
                  onChange={(e) => rename(s)({ book, title: e.value })}
                />
              </label>
              <div style="display:grid;grid-template-columns:2fr 1fr;gap:1rem">
                <label style={labelStyle}>
                  Author
                  <input
                    aria-label="Author"
                    style={inputStyle}
                    value={book.author}
                    onChange={(e) =>
                      setAuthor(s)({ book, author: e.value })}
                  />
                </label>
                <label style={labelStyle}>
                  Pages
                  <input
                    aria-label="Pages"
                    style={inputStyle}
                    type="number"
                    value={String(book.pages)}
                    onChange={(e) => setPages(s)({ book, pages: e.value })}
                  />
                </label>
              </div>
              <div style="display:flex;flex-wrap:wrap;gap:0.5rem">
                {statuses.map((status) => (
                  <cf-button
                    variant={status === book.status ? "solid" : "outline"}
                    aria-label={`Status: ${status}`}
                    aria-pressed={status === book.status}
                    onClick={() => setStatus(s)({ book, status })}
                  >
                    {status}
                  </cf-button>
                ))}
              </div>
              <div style="display:flex;justify-content:space-between">
                <cf-button
                  variant="ghost"
                  onClick={() => remove(s)({ book })}
                >
                  Remove this book
                </cf-button>
                <cf-button onClick={putBack(s)}>Put it back</cf-button>
              </div>
            </section>
          )}
          <cf-message-input
            aria-label="Title of a new book"
            placeholder="Add a book by its title"
            buttonText="Add"
            oncf-send={(e) => add(s)({ title: e.message })}
          />
        </main>
      </cf-theme>
    ),
  };
});
