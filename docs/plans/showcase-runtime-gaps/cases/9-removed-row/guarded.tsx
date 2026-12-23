/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */
import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSession,
  type PerSpace,
  type PerUser,
  UI,
} from "@commonfabric/pattern-language";

interface Stop {
  name: string;
}
interface Photo {
  stop?: Stop;
  caption: string;
}
interface State {
  stops: PerSpace<Default<Stop[], [{ name: "one" }]>>;
  photos: PerSpace<Default<Photo[], []>>;
  loose?: PerUser<Photo>;
  /** The row that is open in this browser window. */
  open?: PerSession<Stop>;
}

export const add = handler<void, State>((_, s) => {
  const stop = s.stops.at(0);
  if (stop !== undefined) s.photos.push({ stop, caption: "a photo" });
});
/** Keeps a reference to a shared row in a field of this person. */
export const refer = handler<void, State>((_, s) => {
  const photo = s.photos.at(0);
  if (photo !== undefined) s.loose = photo;
});
/** Clears the optional reference in the row. */
export const clear = handler<void, State>((_, s) => {
  const photo = s.photos.at(0);
  if (photo !== undefined) photo.stop = undefined;
});
/** Removes the row that the photo refers to. */
export const removeStop = handler<void, State>((_, s) => {
  const stop = s.stops.at(0);
  if (stop !== undefined) s.stops.remove(stop);
});
/** Clears the reference and removes the row, in one press. */
export const clearAndRemove = handler<void, State>((_, s) => {
  const photo = s.photos.at(0);
  const stop = s.stops.at(0);
  if (photo !== undefined) photo.stop = undefined;
  if (stop !== undefined) s.stops.remove(stop);
});
/** Removes the row that refers, and then the row it refers to. */
export const removeBoth = handler<void, State>((_, s) => {
  const photo = s.photos.at(0);
  const stop = s.stops.at(0);
  if (photo !== undefined) s.photos.remove(photo);
  if (stop !== undefined) s.stops.remove(stop);
});
/** Opens a row in this browser window only. */
export const openStop = handler<void, State>((_, s) => {
  s.open = s.stops.at(0);
});

export default pattern((s: PatternState<State>) => ({
  add: add(s),
  refer: refer(s),
  clear: clear(s),
  removeStop: removeStop(s),
  clearAndRemove: clearAndRemove(s),
  removeBoth: removeBoth(s),
  [UI]: (
    <p>
      {s.stops.length} stops, {s.photos.length} photos, loose:{" "}
      {s.loose === undefined ? "no" : "yes"}, open:{" "}
      {s.stops.filter((stop) => stop === s.open).map((stop) => (
        <b>{stop.name}</b>
      ))}
      <button type="button" onClick={openStop(s)}>Open</button>
    </p>
  ),
}));
