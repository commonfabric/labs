/** The changes both keepers of a given line can make. */

import {
  type BlobRef,
  handler,
  type InstanceRef,
  type Principal,
} from "@commonfabric/pattern-language";

import { isDate } from "./calendar.ts";
import type { GivenState, GivenStop, NetworkPage } from "./given-state.ts";
import { originOf } from "./given-words.ts";
import { profileName } from "./people.ts";
import { readTimetable } from "./timetable.ts";

type Opened = Pick<GivenState, "stops" | "open">;

/** Shows this person under the name in their profile from now on. */
export const signLine = handler<
  void,
  Pick<GivenState, "keepers" | "profile">
>((_, s, { issuer }) => {
  const name = profileName(s.profile, issuer);
  const row = s.keepers.find((keeper) => keeper.principal === issuer);
  if (row === undefined) s.keepers.push({ principal: issuer, name });
  else row.name = name;
});

/** Signs the line, and makes a row for each stop of its text, once. */
export const openLine = handler<
  void,
  Pick<
    GivenState,
    | "keepers"
    | "profile"
    | "timetable"
    | "opened"
    | "number"
    | "name"
    | "color"
    | "year"
    | "giver"
    | "stops"
  >
>((_, s, { issuer }) => {
  if (s.opened) return;
  s.opened = true;
  s.keepers.push({ principal: issuer, name: profileName(s.profile, issuer) });
  const line = readTimetable(s.timetable);
  s.number = line.number;
  s.name = line.name;
  s.color = line.color;
  s.year = line.year;
  s.giver = line.giver;
  for (const stop of line.stops) {
    s.stops.push({
      date: stop.date,
      name: stop.name,
      note: stop.note,
      origin: originOf(stop),
      closed: stop.closed,
    });
  }
});

export const openGivenStop = handler<{ stop: GivenStop }, Opened>(
  ({ stop }, s) => {
    s.open = s.open === stop ? undefined : stop;
  },
);

export const renameGivenStop = handler<{ value: string }, Opened>(
  ({ value }, s) => {
    const stop = s.open;
    if (stop === undefined || !s.stops.includes(stop)) return;
    if (value.trim() !== "") stop.name = value.trim();
  },
);

export const noteGivenStop = handler<{ value: string }, Opened>(
  ({ value }, s) => {
    const stop = s.open;
    if (stop !== undefined && s.stops.includes(stop)) stop.note = value.trim();
  },
);

export const moveGivenStop = handler<{ value: string }, Opened>(
  ({ value }, s) => {
    const stop = s.open;
    if (stop !== undefined && s.stops.includes(stop) && isDate(value)) {
      stop.date = value;
    }
  },
);

/** Chooses the closed track to write about: the track before `stop`. */
export const writeAbout = handler<
  { stop: GivenStop },
  Pick<GivenState, "closing">
>(({ stop }, s) => {
  s.closing = stop;
});

/** Writes what happened while the line did not run. */
export const explainClosure = handler<
  { value: string },
  Pick<GivenState, "stops" | "closing">
>(({ value }, s) => {
  const stop = s.closing;
  if (stop !== undefined && s.stops.includes(stop)) stop.closed = value.trim();
  s.closing = undefined;
});

export const photographGivenStop = handler<
  { files: { name: string; file: BlobRef }[] },
  Opened
>(({ files }, s) => {
  const stop = s.open;
  const image = files.find((entry) => entry.file.type.startsWith("image/"));
  if (stop === undefined || !s.stops.includes(stop)) return;
  if (image === undefined) throw new Error("Choose a picture.");
  stop.photo = image.file;
});

export const removeGivenStop = handler<
  void,
  Opened & Pick<GivenState, "removed" | "removedPhoto">
>((_, s) => {
  const stop = s.open;
  if (stop === undefined || !s.stops.includes(stop)) return;
  s.removed = {
    date: stop.date,
    name: stop.name,
    note: stop.note,
    origin: stop.origin,
    by: stop.by,
    closed: stop.closed,
  };
  s.removedPhoto = stop.photo;
  s.open = undefined;
  s.stops.remove(stop);
});

export const restoreGivenStop = handler<
  void,
  Pick<GivenState, "stops" | "removed" | "removedPhoto">
>((_, s) => {
  const copy = s.removed;
  if (copy === undefined) return;
  s.stops.push({
    date: copy.date,
    name: copy.name,
    note: copy.note,
    origin: copy.origin,
    by: copy.by,
    closed: copy.closed,
    photo: s.removedPhoto,
  });
  s.removed = undefined;
  s.removedPhoto = undefined;
});

export const setGivenDate = handler<
  { value: string },
  Pick<GivenState, "newDate">
>(({ value }, s) => {
  s.newDate = value;
});

export const setGivenName = handler<
  { value: string },
  Pick<GivenState, "newName">
>(({ value }, s) => {
  s.newName = value;
});

export const setMapName = handler<
  { value: string },
  Pick<GivenState, "mapName">
>(({ value }, s) => {
  s.mapName = value.trim();
});

/** Adds the stop the other person forgot. */
export const addGivenStop = handler<
  void,
  Pick<GivenState, "stops" | "newDate" | "newName">
>((_, s, { issuer }) => {
  const name = s.newName.trim();
  if (name === "") throw new Error("Give the stop a name.");
  if (!isDate(s.newDate)) throw new Error("Choose a day that exists.");
  s.stops.push({
    date: s.newDate,
    name,
    note: "",
    origin: "",
    by: issuer,
  });
  s.newDate = "";
  s.newName = "";
});

/** Keeps the network that the space control just made for this person. */
export const keepNetwork = handler<
  {
    root: string;
    subjects: { role: string; subject: Principal }[];
    target?: InstanceRef<NetworkPage>;
  },
  Pick<GivenState, "own">
>(({ target }, s) => {
  if (target !== undefined) s.own = target;
});
