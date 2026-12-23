/** @jsxImportSource @commonfabric/pattern-language */
import {
  type BlobRef,
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSpace,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

interface Entry {
  name: string;
  kind: number;
  file: BlobRef;
}

interface State {
  files: PerSpace<Default<Entry[], []>>;
}

const add = handler<{ files: { name: string; file: BlobRef }[] }, State>(
  ({ files }, s) => {
    for (const f of files) s.files.push({ name: f.name, kind: 1, file: f.file });
  },
);

/** One component for each file. */
const One = pattern((e: PatternState<Entry>) => ({
  [UI]: <audio controls src={e.file} aria-label="one component each" />,
}));

/** One component that receives the list. */
const All = pattern((s: PatternState<{ files: Entry[]; kind: number }>) => ({
  [UI]: (
    <div>
      {s.files.filter((e) => e.kind === s.kind).map((e) => (
        <div>
          <audio controls src={e.file} aria-label="list in a component" />
        </div>
      ))}
    </div>
  ),
}));

export default pattern((s: PatternState<State>) => ({
  [TITLE]: "Files",
  [UI]: (
    <main>
      <h1>Files</h1>
      <cf-file oncf-files={add(s)} />
      {s.files.map((e) => (
        <audio controls src={e.file} aria-label="list in the page" />
      ))}
      {s.files.map((e) => (
        <audio controls src={e.file} aria-label={`text with ${e.name}`} />
      ))}
      {s.files.map((e) => <One name={e.name} kind={e.kind} file={e.file} />)}
      <All files={s.files} kind={1} />
    </main>
  ),
}));
