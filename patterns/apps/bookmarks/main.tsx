/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** Collects shared links and filters them for each session. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSession,
  UI,
} from "@commonfabric/pattern-language";

/** Saved link with optional search metadata. */
export interface Bookmark {
  url: string;
  title?: string;
  description?: string;
}

/** Search text stays local to the viewer's current session. */
export type BookmarksInput = {
  bookmarks: Default<Bookmark[], []>;
  search: PerSession<Default<string, "">>;
};

// The address is stored as it was typed. A link opens an address that a person
// typed, and code did not change.
const add = handler<{ message: string }, BookmarksInput>(({ message }, s) => {
  if (message.trim() === "") return;
  s.bookmarks.push({ url: message, title: "", description: "" });
});

const save = handler<
  { url: string; title: string; description: string },
  BookmarksInput
>((e, s) => {
  if (e.url.trim() === "") return;
  s.bookmarks.push({
    url: e.url,
    title: e.title,
    description: e.description,
  });
});

const search = handler<{ value: string }, BookmarksInput>(({ value }, s) => {
  s.search = value;
});

const remove = handler<{ bookmark: Bookmark }, BookmarksInput>(
  ({ bookmark }, s) => {
    if (s.bookmarks.includes(bookmark)) s.bookmarks.remove(bookmark);
  },
);

/** Removes the selected row by identity even when other cards are hidden. */
export const Bookmarks = pattern((s: PatternState<BookmarksInput>) => {
  const submit = add(s);
  const discard = remove(s);
  const needle = s.search.toLowerCase();
  return {
    name: `🔖 Bookmarks (${s.bookmarks.length})`,
    count: s.bookmarks.length,
    bookmarks: s.bookmarks.map((b) => ({
      url: b.url.trim(),
      title: b.title ?? "",
      description: b.description ?? "",
    })),
    save: save(s),
    [UI]: (
      <section style="display:grid;gap:1rem">
        <cf-message-input
          placeholder="Add a URL..."
          aria-label="Add a URL..."
          buttonText="Add"
          oncf-send={(event: { detail: { message: string } }) =>
            submit(event.detail)}
        />
        <cf-input
          aria-label="Search bookmarks..."
          placeholder="Search bookmarks..."
          value={s.search}
          oncf-input={search(s)}
          style="font-size:14px"
        />
        <div style="display:grid;grid-template-columns:repeat(3,minmax(0,1fr));gap:1rem">
          {s.bookmarks.filter((b) =>
            b.url.toLowerCase().includes(needle) ||
            (b.title ?? "").toLowerCase().includes(needle) ||
            (b.description ?? "").toLowerCase().includes(needle)
          ).map((b) => (
            <div style="position:relative;border:1px solid #d7dce2;border-radius:8px;padding:12px 36px 12px 12px;overflow-wrap:anywhere">
              <a href={b.url}>{b.title || b.url.trim()}</a>
              {b.title && (
                <p style="margin:4px 0 0;font-size:12px">{b.url.trim()}</p>
              )}
              {b.description && <p style="margin:4px 0 0">{b.description}</p>}
              <button
                type="button"
                title="Remove bookmark"
                aria-label={`Remove ${b.url.trim()}`}
                onClick={() => discard({ bookmark: b })}
                style="position:absolute;top:4px;right:4px;background-color:rgba(0,0,0,0.5);color:white;border:none;border-radius:50%;width:24px;height:24px;cursor:pointer;font-size:12px"
              >
                ✕
              </button>
            </div>
          ))}
        </div>
      </section>
    ),
  };
});

export default Bookmarks;
