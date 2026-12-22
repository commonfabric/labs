// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Exposes Home's private rows and the handlers behind its controls. */

import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";

import {
  addFavorite,
  addJournalEntry,
  addSpace,
  createPiece,
  editTag,
  type HomeInput,
  pin,
  removeFavorite,
  removeSpace,
  setUrl,
  toggleTask,
} from "./model.ts";

/** Any member can call these handlers, so each one must check the owner. */
export const Directory = pattern((s: PatternState<HomeInput>) => ({
  spaces: s.spaces,
  pieces: s.pieces,
  favorites: s.favorites,
  ranked: s.favorites.toSorted((a, b) => a.order - b.order).map((row) => ({
    title: row.piece.title,
    tag: row.tag,
  })),
  addFavorite: addFavorite(s),
  addJournalEntry: addJournalEntry(s),
  addSpace: addSpace(s),
  createPiece: createPiece(s),
  editTag: editTag(s),
  pin: pin(s),
  removeFavorite: removeFavorite(s),
  removeSpace: removeSpace(s),
  setUrl: setUrl(s),
  toggleTask: toggleTask(s),
  [UI]: <div />,
}));
