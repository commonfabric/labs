/** What a notebook shows to the pages that its owner opens. */

/** One person the owner of a notebook knows. */
export interface Entry {
  name: string;
  note: string;
  /** The name and note as `plain()` writes them. */
  words: string;
  /** The year in which the owner last changed the note. */
  year: number;
}

/** The exports that a circle reads through its reference to a notebook. */
export interface NotebookPage {
  book: { people: Entry[] };
}
