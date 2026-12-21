// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Trusted Save Surface with a signed action for each protected write. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type TrustedActionUiContract,
  type TrustedActionWriteWithIntegrity,
  UI,
} from "@commonfabric/pattern-language";

import type { Click } from "./click.ts";

/** Identity of the reviewed surface. */
export const TRUSTED_SAVE_SURFACE = "TrustedSaveSurface";

/** Action signed for `save`. */
export const SAVE_TITLE_ACTION = "TrustedSaveTitle";

/** Gesture required to commit the title. */
export type TrustedSaveTitleUiContract = TrustedActionUiContract<
  Default<string, "">,
  typeof SAVE_TITLE_ACTION,
  typeof TRUSTED_SAVE_SURFACE
>;

/** Writer and gesture for hosts that bind the title to this handler. */
export type TrustedSaveTitleWrite = TrustedActionWriteWithIntegrity<
  string,
  typeof commitTrustedSaveTitle,
  typeof SAVE_TITLE_ACTION,
  typeof TRUSTED_SAVE_SURFACE,
  [typeof TRUSTED_SAVE_SURFACE]
>;

/** Inputs and stored results for Trusted Save Surface. */
export type TrustedSaveSurfaceInput = {
  /** Draft title shown for review. */
  draftTitle: Default<string, "">;

  /** Snapshot committed by `save`. */
  savedTitle: TrustedSaveTitleUiContract;
};

const editDraftTitle = handler<{ value: string }, TrustedSaveSurfaceInput>(
  (e, s) => {
    s.draftTitle = e.value;
  },
);

/** Saves the trimmed title independently of the draft snapshot. */
export const commitTrustedSaveTitle = handler<Click, TrustedSaveSurfaceInput>(
  (_, s) => {
    s.savedTitle = s.draftTitle.trim();
  },
);

/** Renders the disclosure and controls for Trusted Save Surface. */
export const TrustedSaveSurface = pattern((
  s: PatternState<TrustedSaveSurfaceInput>,
) => ({
  name: "Trusted Save Surface",
  save: commitTrustedSaveTitle(s),
  savedTitle: s.savedTitle,
  [UI]: (
    <cf-card id="trusted-save-surface">
      <cf-vstack slot="content" gap="3">
        <h3>Trusted save</h3>
        <cf-card className="trusted-save-disclosure">
          <cf-vstack slot="content" gap="1">
            <span>
              This reviewed surface means “copy the current draft title into the
              protected saved field.”
            </span>
          </cf-vstack>
        </cf-card>
        <label>
          <span>Draft title</span>
          <input
            id="trusted-save-draft-input"
            aria-label="Draft title"
            value={s.draftTitle}
            onInput={editDraftTitle(s)}
            placeholder="Draft title"
          />
        </label>
        <cf-button
          data-ui-pattern="TrustedSaveSurface"
          data-ui-event-integrity="TrustedSaveSurface"
          data-ui-action="TrustedSaveTitle"
          discloses={[s.draftTitle]}
          onClick={commitTrustedSaveTitle(s)}
        >
          Save title
        </cf-button>
      </cf-vstack>
    </cf-card>
  ),
}));
