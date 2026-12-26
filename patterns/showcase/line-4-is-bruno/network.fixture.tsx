/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * The state and the handlers of a network without its map, for
 * `network.test.tsx`. The map shows a stop only as a button, and a test that
 * presses many controls of the map is more than the compiler accepts.
 */

import {
  type Default,
  pattern,
  type PatternState,
  type PerSpace,
  type Principal,
  UI,
} from "@commonfabric/pattern-language";

import {
  addLine,
  addPhoto,
  addStop,
  chooseLine,
  dropOn,
  given,
  offerLine,
  openStop,
  readPasted,
  recolor,
  removeLine,
  removeStop,
  renameLine,
  renameStop,
  restoreStop,
  setClosed,
  setDate,
  setNewDate,
  setNewLine,
  setNewName,
  setNote,
  setPasted,
  setRecipient,
  setZoom,
  share,
  startFrom,
  takeFound,
  toggleClosed,
  toggleEnd,
  toggleFound,
} from "./handlers.ts";
import type {
  Gift,
  Giving,
  Line,
  Personal,
  Photo,
  Session,
  Sources,
  Stop,
} from "./state.ts";

interface Network extends Personal, Session, Sources {
  /** Whom a test gives lines to. */
  people: Default<Principal[], []>;
  owner: PerSpace<Default<string, "">>;
  year: PerSpace<Default<number, 2026>>;
  lines: PerSpace<Default<Line[], []>>;
  stops: PerSpace<Default<Stop[], []>>;
  photos: PerSpace<Default<Photo[], []>>;
  gifts: PerSpace<Default<Gift[], []>>;
  giving: PerSpace<Default<Giving[], []>>;
  free: PerSpace<Default<number, 1>>;
  start: Default<string, "">;
  started: PerSpace<Default<boolean, false>>;
}

export default pattern((s: PatternState<Network>) => ({
  lines: s.lines,
  stops: s.stops,
  found: s.found,
  unread: s.unread,
  letter: s.letter,
  gifts: s.gifts.length,
  givenLines: s.gifts.map((gift) => gift.line),
  people: s.people,
  someoneGets: s.recipient !== undefined,
  photos: s.photos.length,
  given: given(s),

  addLine: addLine(s),
  addPhoto: addPhoto(s),
  addStop: addStop(s),
  chooseLine: chooseLine(s),
  dropOn: dropOn(s),
  offerLine: offerLine(s),
  openStop: openStop(s),
  readPasted: readPasted(s),
  recolor: recolor(s),
  removeLine: removeLine(s),
  removeStop: removeStop(s),
  renameLine: renameLine(s),
  renameStop: renameStop(s),
  restoreStop: restoreStop(s),
  setClosed: setClosed(s),
  setDate: setDate(s),
  setNewDate: setNewDate(s),
  setNewLine: setNewLine(s),
  setNewName: setNewName(s),
  setNote: setNote(s),
  setPasted: setPasted(s),
  setRecipient: setRecipient(s),
  setZoom: setZoom(s),
  share: share(s),
  startFrom: startFrom(s),
  takeFound: takeFound(s),
  toggleClosed: toggleClosed(s),
  toggleEnd: toggleEnd(s),
  toggleFound: toggleFound(s),
  [UI]: <p>{s.owner}</p>,
}));
