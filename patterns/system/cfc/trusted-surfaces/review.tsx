// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Trusted Review Surface with a signed action for each protected write. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type RequiresIntegrity,
  type TrustedActionUiContract,
  type TrustedActionWriteWithIntegrity,
  UI,
} from "@commonfabric/pattern-language";

import type { Click } from "./click.ts";
import {
  commitTrustedSaveTitle,
  type TrustedSaveSurfaceInput,
} from "./save.tsx";
import {
  editDraftBody,
  editDraftTitle,
  saveTrustedDraftSnapshot,
  type TrustedSaveDraftSurfaceInput,
} from "./save-draft.tsx";

/** Identity of the reviewed surface. */
export const TRUSTED_REVIEW_SURFACE = "TrustedReviewSurface";

/** Action signed for `reviewSaved`. */
export const REVIEW_SNAPSHOT_ACTION = "TrustedReviewSnapshot";

/** Gesture required to commit the title. */
export type TrustedReviewedTitleUiContract = TrustedActionUiContract<
  Default<string, "">,
  typeof REVIEW_SNAPSHOT_ACTION,
  typeof TRUSTED_REVIEW_SURFACE
>;

/** Writer and gesture for hosts that bind the title to this handler. */
export type TrustedReviewedTitleWrite = TrustedActionWriteWithIntegrity<
  string,
  typeof reviewTrustedSnapshot,
  typeof REVIEW_SNAPSHOT_ACTION,
  typeof TRUSTED_REVIEW_SURFACE,
  [typeof TRUSTED_REVIEW_SURFACE]
>;

/** Gesture required to commit the body. */
export type TrustedReviewedBodyUiContract = TrustedActionUiContract<
  Default<string, "">,
  typeof REVIEW_SNAPSHOT_ACTION,
  typeof TRUSTED_REVIEW_SURFACE
>;

/** Writer and gesture for hosts that bind the body to this handler. */
export type TrustedReviewedBodyWrite = TrustedActionWriteWithIntegrity<
  string,
  typeof reviewTrustedSnapshot,
  typeof REVIEW_SNAPSHOT_ACTION,
  typeof TRUSTED_REVIEW_SURFACE,
  [typeof TRUSTED_REVIEW_SURFACE]
>;

/** Inputs and stored results for Trusted Review Surface. */
export type TrustedReviewSurfaceInput =
  & TrustedSaveSurfaceInput
  & TrustedSaveDraftSurfaceInput
  & {
    /** Snapshot committed by `reviewSaved`. */
    reviewedTitle: TrustedReviewedTitleUiContract;

    /** Integrity witness for the same atomic copy. */
    verifiedReviewedTitle: TrustedActionUiContract<
      RequiresIntegrity<Default<string, "">, ["TrustedSaveSurface"]>,
      typeof REVIEW_SNAPSHOT_ACTION,
      typeof TRUSTED_REVIEW_SURFACE
    >;

    /** Snapshot committed by `reviewSaved`. */
    reviewedBody: TrustedReviewedBodyUiContract;

    /** Integrity witness for the same atomic copy. */
    verifiedReviewedBody: TrustedActionUiContract<
      RequiresIntegrity<Default<string, "">, ["TrustedSaveDraftSurface"]>,
      typeof REVIEW_SNAPSHOT_ACTION,
      typeof TRUSTED_REVIEW_SURFACE
    >;
  };

/** Reviews the saved title and draft body together. */
export const reviewTrustedSnapshot = handler<Click, TrustedReviewSurfaceInput>(
  (_, s) => {
    // Initial empty strings have no integrity evidence. Keep the display
    // readable and require both source labels in this same transaction.
    const title: string = s.savedTitle;
    const body: string = s.savedBody;
    s.verifiedReviewedTitle = title;
    s.reviewedTitle = title;
    s.verifiedReviewedBody = body;
    s.reviewedBody = body;
  },
);

/** Renders the disclosure and controls for Trusted Review Surface. */
export const TrustedReviewSurface = pattern((
  s: PatternState<TrustedReviewSurfaceInput>,
) => ({
  name: "Trusted Review Surface",
  reviewSaved: reviewTrustedSnapshot(s),
  reviewedTitle: s.reviewedTitle,
  reviewedBody: s.reviewedBody,
  save: commitTrustedSaveTitle(s),
  saveDraft: saveTrustedDraftSnapshot(s),
  savedTitle: s.savedTitle,
  savedDraftTitle: s.savedDraftTitle,
  savedBody: s.savedBody,
  [UI]: (
    <cf-card id="trusted-review-surface">
      <cf-vstack slot="content" gap="3">
        <label>
          <span>Draft title</span>
          <input
            aria-label="Draft title"
            value={s.draftTitle}
            onInput={editDraftTitle(s)}
          />
        </label>
        <label>
          <span>Draft body</span>
          <input
            aria-label="Draft body"
            value={s.draftBody}
            onInput={editDraftBody(s)}
          />
        </label>
        <p className="trusted-save-disclosure">
          Save title copies the draft title into the protected saved title.
        </p>
        <cf-button
          data-ui-pattern="TrustedSaveSurface"
          data-ui-event-integrity="TrustedSaveSurface"
          data-ui-action="TrustedSaveTitle"
          discloses={[s.draftTitle]}
          onClick={commitTrustedSaveTitle(s)}
        >
          Save title
        </cf-button>
        <p className="trusted-save-draft-disclosure">
          Save draft snapshots both fields. Review uses the separately saved
          title and this saved body.
        </p>
        <cf-button
          data-ui-pattern="TrustedSaveDraftSurface"
          data-ui-event-integrity="TrustedSaveDraftSurface"
          data-ui-action="TrustedSaveDraft"
          discloses={[s.draftTitle, s.draftBody]}
          onClick={saveTrustedDraftSnapshot(s)}
        >
          Save draft
        </cf-button>
        <h3>Trusted review</h3>
        <cf-card className="trusted-review-disclosure">
          <cf-vstack slot="content" gap="1">
            <span>
              This reviewed button means “promote the current saved snapshot
              into the protected reviewed copy.”
            </span>
          </cf-vstack>
        </cf-card>
        <div id="trusted-review-source-title">{s.savedTitle}</div>
        <div id="trusted-review-source-body">{s.savedBody}</div>
        <cf-button
          data-ui-pattern="TrustedReviewSurface"
          data-ui-event-integrity="TrustedReviewSurface"
          data-ui-action="TrustedReviewSnapshot"
          discloses={[s.savedTitle, s.savedBody]}
          onClick={reviewTrustedSnapshot(s)}
        >
          Mark reviewed
        </cf-button>
      </cf-vstack>
    </cf-card>
  ),
}));
