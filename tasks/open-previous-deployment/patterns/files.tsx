/** Files that members of a space have added. */

import {
  type BlobRef,
  type Default,
  handler,
  pattern,
  type PatternState,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

interface State {
  files: Default<{ name: string; file: BlobRef }[], []>;
}

const add = handler<{ name: string; file: BlobRef }, State>(
  ({ name, file }, s) => {
    s.files.push({ name, file });
  },
);

export default pattern((s: PatternState<State>) => ({
  names: s.files.map((row) => row.name),
  files: s.files.map((row) => row.file),
  add: add(s),
  [TITLE]: "Files",
  [UI]: (
    <ul>
      {s.files.map((row) => <li>{row.name}</li>)}
    </ul>
  ),
}));
