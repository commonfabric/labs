/** What the album stores and everything that changes it. */

import {
  type BlobRef,
  type Default,
  handler,
  type PerSession,
  type Principal,
} from "@commonfabric/pattern-language";

import type { People, Person } from "../people.ts";

/** A drawing that stands in while a moment has no photo. */
export type Scene = "lake" | "trail" | "fire";

/** Something that happened, and that people remember together. */
export interface Moment {
  title: string;
  when?: string;
  scene: Scene;
}

/** One photo of a moment. */
export interface Photo {
  moment: Moment;
  by: Person;

  /**
   * A reference to the bytes of the file. The space stores them outside the
   * row, so a list of photos stays small and loads fast.
   */
  file: BlobRef;

  /** The name that the file had on the device it came from. */
  name: string;
}

/** What one person remembers of a moment. */
export interface Story {
  moment: Moment;
  by: Person;
  text: string;
}

export interface State extends People {
  name: Default<string, "A week at the lake">;
  moments: Default<Moment[], [
    { title: "Fog on the first morning"; when: "Saturday"; scene: "lake" },
    { title: "The long way to the viewpoint"; when: "Tuesday"; scene: "trail" },
    { title: "Soup after the rain"; when: "Thursday evening"; scene: "fire" },
  ]>;
  photos: Default<Photo[], []>;
  stories: Default<Story[], []>;

  /** The moment that this tab shows. */
  open: PerSession<Moment | undefined>;

  /** The story that this tab has typed and not saved yet, and its moment. */
  draft: PerSession<string | undefined>;
  draftFor: PerSession<Moment | undefined>;
}

/** The sender's own row, without which nothing can be added. */
function member(people: readonly Person[], issuer: Principal): Person {
  const me = people.find((p) => p.principal === issuer);
  if (me === undefined) throw new Error("Join the album first.");
  return me;
}

/**
 * Whether a file has a picture format that every browser can show. The device
 * of the sender chose the type, usually from the ending of the file's name. A
 * text file named `list.png` therefore passes, and shows as a broken picture.
 */
function isPicture(file: BlobRef): boolean {
  switch (file.type) {
    case "image/jpeg":
    case "image/png":
    case "image/gif":
    case "image/webp":
      return true;
    default:
      return false;
  }
}

/**
 * Adds photos to a moment. The space has stored the files before this
 * runs, and the event holds a reference to each. A file can be of any kind,
 * so the handler looks at its type and leaves out what is no picture.
 */
export const addPhotos = handler<
  { moment: Moment; files: { file: BlobRef; name: string }[] },
  State
>(({ moment, files }, s, { issuer }) => {
  const by = member(s.people, issuer);
  const pictures = files.filter((f) => isPicture(f.file));
  if (pictures.length === 0) {
    throw new Error("Choose photos in the format JPEG, PNG, GIF or WebP.");
  }
  for (const { file, name } of pictures) {
    s.photos.push({ moment, by, file, name });
  }
});

export const removePhoto = handler<{ photo: Photo }, State>(
  ({ photo }, s, { issuer }) => {
    if (photo.by.principal !== issuer) {
      throw new Error("Only the person who added this photo can remove it.");
    }
    s.photos.remove(photo);
  },
);

/** Adds a moment and opens it. */
export const addMoment = handler<{ title: string }, State>(
  ({ title }, s, { issuer }) => {
    member(s.people, issuer);
    if (title.trim() === "") throw new Error("Say what happened.");
    s.moments.push({ title: title.trim(), scene: "lake" });
    s.open = s.moments.at(-1);
  },
);

/** Removes an empty moment. Nobody can remove what others have added to it. */
export const removeMoment = handler<{ moment: Moment }, State>(
  ({ moment }, s, { issuer }) => {
    member(s.people, issuer);
    if (
      s.photos.some((p) => p.moment === moment) ||
      s.stories.some((t) => t.moment === moment)
    ) {
      throw new Error("This moment still has photos or stories.");
    }
    s.moments.remove(moment);
  },
);

export const look = handler<{ moment: Moment }, State>(({ moment }, s) => {
  s.open = moment;
});

export const close = handler<void, State>((_, s) => {
  s.open = undefined;
});

/** Turns to the next moment, or to the one before with -1. */
export const turn = handler<{ by: number }, State>(({ by }, s) => {
  const place = s.moments.findIndex((m) => m === s.open);
  const count = s.moments.length;
  if (place < 0) return;
  s.open = s.moments.at((place + by + count) % count);
});

/**
 * Keeps the moment with the draft, so that the story waits there while somebody
 * looks at other moments. A new story for another moment takes its place.
 */
export const typeStory = handler<{ value: string }, State>(({ value }, s) => {
  s.draft = value;
  s.draftFor = s.open;
});

/**
 * Keeps what the sender remembers. Each person has one story for each moment
 * and writes only that one, so nobody can change the words of somebody else.
 *
 * The button sends no text. What the page shows can lack the last letter if
 * somebody presses right after typing it, and the stored draft has it.
 */
export const tell = handler<{ moment: Moment }, State>(
  ({ moment }, s, { issuer }) => {
    // The second of two quick presses finds no draft.
    if (s.draft === undefined || s.draftFor !== moment) return;
    const me = member(s.people, issuer);
    const words = s.draft.trim();
    const mine = s.stories.find((t) => t.moment === moment && t.by === me);
    if (mine === undefined) {
      if (words === "") throw new Error("Write what you remember.");
      s.stories.push({ moment, by: me, text: words });
    } else if (words === "") {
      s.stories.remove(mine);
    } else {
      mine.text = words;
    }
  },
);

/**
 * Closes the form after a press on "Save your story". If `tell` did this, it would
 * come from the server, so late that it takes away what the person types next.
 * This handler changes only what belongs to the tab, so it runs in the browser at
 * once.
 */
export const clearDraft = handler<void, State>((_, s) => {
  s.draft = undefined;
});
