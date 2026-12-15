// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Lists files shared in this space and removes individual rows by identity. */

import {
  type BlobRef,
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSpace,
  UI,
} from "@commonfabric/pattern-language";

interface Entry {
  name: string;
  file: BlobRef;
}

type Library = { files: PerSpace<Default<Entry[], []>> };

const add = handler<{ files: { name: string; file: BlobRef }[] }, Library>(
  ({ files }, state) => {
    for (const entry of files) {
      state.files.push({ name: entry.name, file: entry.file });
    }
  },
);

const remove = handler<{ entry: Entry }, Library>(({ entry }, state) => {
  if (state.files.includes(entry)) state.files.remove(entry);
});

/** The picker supplies one batch. Names and file contents can both repeat. */
export const FabriFile = pattern((state: PatternState<Library>) => {
  const upload = add(state);
  const discard = remove(state);
  return {
    files: state.files.map((entry) => ({ name: entry.name, file: entry.file })),
    count: state.files.length,
    add: upload,
    [UI]: (
      <section>
        <h2>Files ({state.files.length})</h2>
        <cf-file oncf-files={upload} />
        <ul>
          {state.files.map((entry) => (
            <li>
              <strong>{entry.name}</strong>
              <span>{entry.file.type} · {entry.file.size} bytes</span>
              {entry.file.type.startsWith("image/") && (
                <img src={entry.file} alt={entry.name} />
              )}
              {entry.file.type.startsWith("video/") && (
                <video src={entry.file} controls />
              )}
              {entry.file.type.startsWith("audio/") && (
                <audio src={entry.file} controls />
              )}
              <cf-file src={entry.file} name={entry.name} />
              <button
                type="button"
                aria-label={`Remove ${entry.name}`}
                onClick={() => discard({ entry })}
              >
                Remove
              </button>
            </li>
          ))}
        </ul>
      </section>
    ),
  };
});

export default FabriFile;
