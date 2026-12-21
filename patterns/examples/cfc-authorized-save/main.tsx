// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Two buttons share the save handler. Only a reviewed activation signs. */

import {
  handler,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

import {
  commitTrustedSaveTitle,
  type TrustedSaveSurfaceInput,
} from "../../system/cfc/trusted-surfaces/save.tsx";

const edit = handler<{ value: string }, TrustedSaveSurfaceInput>((e, s) => {
  s.draftTitle = e.value;
});

export default pattern((s: PatternState<TrustedSaveSurfaceInput>) => {
  const save = commitTrustedSaveTitle(s);
  return {
    name: `Authorized Save (${s.savedTitle === "" ? "empty" : s.savedTitle})`,
    draftTitle: s.draftTitle,
    savedTitle: s.savedTitle,
    save,
    [UI]: (
      <cf-screen title="Authorized Save">
        <cf-vstack gap="3">
          <cf-card id="trusted-save-surface">
            <div
              slot="content"
              data-ui-pattern="TrustedSaveSurface"
              data-ui-event-integrity="TrustedSaveSurface"
            >
              <h3>Trusted save</h3>
              <p>Save a trimmed copy of the current draft title.</p>
              <input
                aria-label="Draft title"
                value={s.draftTitle}
                onInput={edit(s)}
              />
              <cf-button
                aria-label="Trusted save title"
                data-ui-action="TrustedSaveTitle"
                discloses={[s.draftTitle]}
                onClick={save}
              >
                Save title
              </cf-button>
            </div>
          </cf-card>
          <cf-card id="legacy-save-panel">
            <div slot="content">
              <h3>Host shortcut</h3>
              <cf-button aria-label="Host save title" onClick={save}>
                Save title
              </cf-button>
            </div>
          </cf-card>
          <div id="saved-title" role="status" aria-label="Saved title">
            {s.savedTitle}
          </div>
        </cf-vstack>
      </cf-screen>
    ),
  };
});
