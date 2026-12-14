/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** An independent reading item exposes its progress to a containing list. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

/** The editor shares all fields with collaborators. */
type ReadingItemInput = {
  /** Heading of the work. */
  title: Default<string, "">;

  /** Creator of the work, when known. */
  author: Default<string, "">;

  /** Link entered by the reader. */
  url: Default<string, "">;

  /** Medium shown on the list card. */
  type: Default<string, "article">;

  /** Reading progress, initially on the wish list. */
  status: Default<string, "want">;

  /** Full text of the reader's comments. */
  notes: Default<string, "">;

  /** Creation time in milliseconds. */
  addedAt: Default<number, 0>;

  /** Latest star count, empty until rated. Each edit replaces the selection. */
  ratings: Default<number[], []>;

  /** Completion times supplied by the list, most recent last. */
  completions: Default<number[], []>;
};

/** Checks a status sent directly or selected in the editor. */
function validStatus(value: string) {
  return value === "want" || value === "reading" || value === "finished" ||
    value === "abandoned";
}

/** Checks the medium selected by the reader. */
function validType(value: string) {
  return value === "book" || value === "paper" || value === "article" ||
    value === "video";
}

const setStatus = handler<{ status: string }, ReadingItemInput>((e, s) => {
  if (validStatus(e.status)) s.status = e.status;
});

const setRating = handler<{ rating?: number }, ReadingItemInput>((e, s) => {
  if (e.rating === undefined) s.ratings = [];
  else s.ratings = [e.rating];
});

/** An empty menu value clears the rating. */
const editRating = handler<{ value: string }, ReadingItemInput>((e, s) => {
  if (
    e.value !== "" && e.value !== "1" && e.value !== "2" && e.value !== "3" &&
    e.value !== "4" && e.value !== "5"
  ) return;
  if (e.value === "") s.ratings = [];
  else s.ratings = [Number(e.value)];
});

const setNotes = handler<{ notes: string }, ReadingItemInput>((e, s) => {
  s.notes = e.notes;
});
const editTitle = handler<{ value: string }, ReadingItemInput>((e, s) => {
  s.title = e.value;
});
const editAuthor = handler<{ value: string }, ReadingItemInput>((e, s) => {
  s.author = e.value;
});
const editURL = handler<{ value: string }, ReadingItemInput>((e, s) => {
  s.url = e.value;
});
const editNotes = handler<{ value: string }, ReadingItemInput>((e, s) => {
  s.notes = e.value;
});
const editType = handler<{ value: string }, ReadingItemInput>((e, s) => {
  if (validType(e.value)) s.type = e.value;
});
const editStatus = handler<{ value: string }, ReadingItemInput>((e, s) => {
  if (validStatus(e.value)) s.status = e.value;
});

/** Edits one work and summarizes its title, byline, progress and notes. */
export const ReadingItemDetail = pattern(
  (s: PatternState<ReadingItemInput>) => {
    const title = s.title === "" ? "New Item" : s.title;
    const byline = s.author === "" ? "" : ` by ${s.author}`;
    const excerpt = s.notes === "" ? "" : ` ${s.notes.slice(0, 150)}`;
    const type = validType(s.type) ? s.type : "article";
    const status = validStatus(s.status) ? s.status : "want";
    const stars = s.ratings.at(-1) ?? 0;
    const rating = s.ratings.length === 0 ? undefined : stars;
    const finishedAt = s.completions.length === 0
      ? undefined
      : (s.completions.at(-1) ?? 0);

    return {
      name: `Reading: ${title}`,
      title: s.title,
      author: s.author,
      url: s.url,
      type,
      status,
      rating,
      notes: s.notes,
      addedAt: s.addedAt,
      finishedAt,
      summary: `${s.title}${byline} (${status})${excerpt}`,
      setStatus: setStatus(s),
      setRating: setRating(s),
      setNotes: setNotes(s),
      [UI]: (
        <section style="display:grid;gap:1rem;padding:1rem">
          <h2>{title}</h2>
          <label>
            Title<input
              aria-label="Title"
              placeholder="Title"
              value={s.title}
              onChange={editTitle(s)}
            />
          </label>
          <label>
            Author<input
              aria-label="Author"
              placeholder="Author name"
              value={s.author}
              onChange={editAuthor(s)}
            />
          </label>
          <label>
            URL<input
              aria-label="URL"
              type="url"
              placeholder="https://..."
              value={s.url}
              onChange={editURL(s)}
            />
          </label>
          <label>
            Type<select aria-label="Type" value={type} onChange={editType(s)}>
              <option value="article">📄 Article</option>
              <option value="book">📚 Book</option>
              <option value="paper">📑 Paper</option>
              <option value="video">🎬 Video</option>
            </select>
          </label>
          <label>
            Status<select
              aria-label="Status"
              value={status}
              onChange={editStatus(s)}
            >
              <option value="want">Want to read</option>
              <option value="reading">Reading</option>
              <option value="finished">Finished</option>
              <option value="abandoned">Abandoned</option>
            </select>
          </label>
          <label>
            Rating<select
              aria-label="Rating"
              value={rating === undefined ? "" : `${stars}`}
              onChange={editRating(s)}
            >
              <option value="">No rating</option>
              <option value="1">★☆☆☆☆ (1)</option>
              <option value="2">★★☆☆☆ (2)</option>
              <option value="3">★★★☆☆ (3)</option>
              <option value="4">★★★★☆ (4)</option>
              <option value="5">★★★★★ (5)</option>
            </select>
          </label>
          <label style="display:grid;gap:0.5rem">
            Notes<textarea
              aria-label="Notes"
              placeholder="Your thoughts, highlights, quotes..."
              rows={8}
              value={s.notes}
              onChange={editNotes(s)}
            />
          </label>
        </section>
      ),
    };
  },
);
export default ReadingItemDetail;
