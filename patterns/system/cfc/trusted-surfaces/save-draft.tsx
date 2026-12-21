// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Trusted Save Draft Surface with a signed action for each protected write. */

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
export const TRUSTED_SAVE_DRAFT_SURFACE = "TrustedSaveDraftSurface";

/** Action signed for `saveDraft`. */
export const SAVE_DRAFT_ACTION = "TrustedSaveDraft";

/** Gesture required to commit the title. */
export type TrustedSavedDraftTitleUiContract = TrustedActionUiContract<
  Default<string, "">,
  typeof SAVE_DRAFT_ACTION,
  typeof TRUSTED_SAVE_DRAFT_SURFACE
>;

/** Writer and gesture for hosts that bind the title to this handler. */
export type TrustedSavedDraftTitleWrite = TrustedActionWriteWithIntegrity<
  string,
  typeof saveTrustedDraftSnapshot,
  typeof SAVE_DRAFT_ACTION,
  typeof TRUSTED_SAVE_DRAFT_SURFACE,
  [typeof TRUSTED_SAVE_DRAFT_SURFACE]
>;

/** Gesture required to commit the body. */
export type TrustedSavedDraftBodyUiContract = TrustedActionUiContract<
  Default<string, "">,
  typeof SAVE_DRAFT_ACTION,
  typeof TRUSTED_SAVE_DRAFT_SURFACE
>;

/** Writer and gesture for hosts that bind the body to this handler. */
export type TrustedSavedDraftBodyWrite = TrustedActionWriteWithIntegrity<
  string,
  typeof saveTrustedDraftSnapshot,
  typeof SAVE_DRAFT_ACTION,
  typeof TRUSTED_SAVE_DRAFT_SURFACE,
  [typeof TRUSTED_SAVE_DRAFT_SURFACE]
>;

/** Inputs and stored results for Trusted Save Draft Surface. */
export type TrustedSaveDraftSurfaceInput = {
  /** Draft title shown for review. */
  draftTitle: Default<string, "">;

  /** Draft body shown for review. */
  draftBody: Default<string, "">;

  /** Snapshot committed by `saveDraft`. */
  savedDraftTitle: TrustedSavedDraftTitleUiContract;

  /** Snapshot committed by `saveDraft`. */
  savedBody: TrustedSavedDraftBodyUiContract;
};

/** Changes the shared title draft without modifying a saved copy. */
export const editDraftTitle = handler<
  { value: string },
  TrustedSaveDraftSurfaceInput
>((e, s) => {
  s.draftTitle = e.value;
});

/** Changes the body that the next draft save will capture. */
export const editDraftBody = handler<
  { value: string },
  TrustedSaveDraftSurfaceInput
>((e, s) => {
  s.draftBody = e.value;
});

/** Saves both trimmed fields in one gesture. */
export const saveTrustedDraftSnapshot = handler<
  Click,
  TrustedSaveDraftSurfaceInput
>((_, s) => {
  s.savedDraftTitle = s.draftTitle.trim();
  s.savedBody = s.draftBody.trim();
});

/** Renders the disclosure and controls for Trusted Save Draft Surface. */
export const TrustedSaveDraftSurface = pattern((
  s: PatternState<TrustedSaveDraftSurfaceInput>,
) => ({
  name: "Trusted Save Draft Surface",
  saveDraft: saveTrustedDraftSnapshot(s),
  savedTitle: s.savedDraftTitle,
  savedBody: s.savedBody,
  [UI]: (
    <cf-card id="trusted-save-draft-surface">
      <cf-vstack slot="content" gap="3">
        <h3>Trusted save draft</h3>
        <cf-card className="trusted-save-draft-disclosure">
          <cf-vstack slot="content" gap="1">
            <span>
              This reviewed surface snapshots the current draft title and body
              into the protected saved copy.
            </span>
          </cf-vstack>
        </cf-card>
        <label>
          <span>
            Draft title
          </span>
          <input
            id="trusted-save-draft-title-input"
            aria-label="Draft title"
            value={s.draftTitle}
            onInput={editDraftTitle(s)}
            placeholder="Draft title"
          />
        </label>
        <label>
          <span>Draft body</span>
          <input
            id="trusted-save-draft-body-input"
            aria-label="Draft body"
            value={s.draftBody}
            onInput={editDraftBody(s)}
            placeholder="Draft body"
          />
        </label>
        <cf-button
          data-ui-pattern="TrustedSaveDraftSurface"
          data-ui-event-integrity="TrustedSaveDraftSurface"
          data-ui-action="TrustedSaveDraft"
          discloses={[s.draftTitle, s.draftBody]}
          onClick={saveTrustedDraftSnapshot(s)}
        >
          Save draft
        </cf-button>
      </cf-vstack>
    </cf-card>
  ),
}));
