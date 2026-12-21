// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Trusted Publish Surface with a signed action for each protected write. */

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
import { commitTrustedSaveTitle } from "./save.tsx";
import {
  editDraftBody,
  editDraftTitle,
  saveTrustedDraftSnapshot,
} from "./save-draft.tsx";
import {
  reviewTrustedSnapshot,
  type TrustedReviewSurfaceInput,
} from "./review.tsx";

/** Identity of the reviewed surface. */
export const TRUSTED_PUBLISH_SURFACE = "TrustedPublishSurface";

/** Action signed for `publishReviewed`. */
export const PUBLISH_SNAPSHOT_ACTION = "TrustedPublishSnapshot";

/** Gesture required to commit the title. */
export type TrustedPublishedTitleUiContract = TrustedActionUiContract<
  Default<string, "">,
  typeof PUBLISH_SNAPSHOT_ACTION,
  typeof TRUSTED_PUBLISH_SURFACE
>;

/** Writer and gesture for hosts that bind the title to this handler. */
export type TrustedPublishedTitleWrite = TrustedActionWriteWithIntegrity<
  string,
  typeof publishTrustedSnapshot,
  typeof PUBLISH_SNAPSHOT_ACTION,
  typeof TRUSTED_PUBLISH_SURFACE,
  [typeof TRUSTED_PUBLISH_SURFACE]
>;

/** Gesture required to commit the body. */
export type TrustedPublishedBodyUiContract = TrustedActionUiContract<
  Default<string, "">,
  typeof PUBLISH_SNAPSHOT_ACTION,
  typeof TRUSTED_PUBLISH_SURFACE
>;

/** Writer and gesture for hosts that bind the body to this handler. */
export type TrustedPublishedBodyWrite = TrustedActionWriteWithIntegrity<
  string,
  typeof publishTrustedSnapshot,
  typeof PUBLISH_SNAPSHOT_ACTION,
  typeof TRUSTED_PUBLISH_SURFACE,
  [typeof TRUSTED_PUBLISH_SURFACE]
>;

/** Inputs and stored results for Trusted Publish Surface. */
export type TrustedPublishSurfaceInput = TrustedReviewSurfaceInput & {
  /** Snapshot committed by `publishReviewed`. */
  publishedTitle: TrustedPublishedTitleUiContract;

  /** Integrity witness for the same atomic copy. */
  verifiedPublishedTitle: TrustedActionUiContract<
    RequiresIntegrity<Default<string, "">, ["TrustedReviewSurface"]>,
    typeof PUBLISH_SNAPSHOT_ACTION,
    typeof TRUSTED_PUBLISH_SURFACE
  >;

  /** Snapshot committed by `publishReviewed`. */
  publishedBody: TrustedPublishedBodyUiContract;

  /** Integrity witness for the same atomic copy. */
  verifiedPublishedBody: TrustedActionUiContract<
    RequiresIntegrity<Default<string, "">, ["TrustedReviewSurface"]>,
    typeof PUBLISH_SNAPSHOT_ACTION,
    typeof TRUSTED_PUBLISH_SURFACE
  >;
};

/** Publishes the reviewed pair even if a newer draft exists. */
export const publishTrustedSnapshot = handler<
  Click,
  TrustedPublishSurfaceInput
>((_, s) => {
  // Initial empty strings have no integrity evidence. Keep the display
  // readable and require both source labels in this same transaction.
  const title: string = s.reviewedTitle;
  const body: string = s.reviewedBody;
  s.verifiedPublishedTitle = title;
  s.publishedTitle = title;
  s.verifiedPublishedBody = body;
  s.publishedBody = body;
});

/** Renders the disclosure and controls for Trusted Publish Surface. */
export const TrustedPublishSurface = pattern((
  s: PatternState<TrustedPublishSurfaceInput>,
) => ({
  name: "Trusted Publish Surface",
  publishReviewed: publishTrustedSnapshot(s),
  publishedTitle: s.publishedTitle,
  publishedBody: s.publishedBody,
  save: commitTrustedSaveTitle(s),
  saveDraft: saveTrustedDraftSnapshot(s),
  savedTitle: s.savedTitle,
  savedDraftTitle: s.savedDraftTitle,
  savedBody: s.savedBody,
  reviewSaved: reviewTrustedSnapshot(s),
  reviewedTitle: s.reviewedTitle,
  reviewedBody: s.reviewedBody,
  [UI]: (
    <cf-card id="trusted-publish-surface">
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
        <p className="trusted-review-disclosure">
          Mark reviewed copies the following saved title and body into the
          protected reviewed copy.
        </p>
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
        <h3>Trusted publish</h3>
        <cf-card className="trusted-publish-disclosure">
          <cf-vstack slot="content" gap="1">
            <span>
              This reviewed button means “copy the reviewed snapshot into the
              protected published output.”
            </span>
          </cf-vstack>
        </cf-card>
        <div id="trusted-publish-source-title">{s.reviewedTitle}</div>
        <div id="trusted-publish-source-body">{s.reviewedBody}</div>
        <cf-button
          data-ui-pattern="TrustedPublishSurface"
          data-ui-event-integrity="TrustedPublishSurface"
          data-ui-action="TrustedPublishSnapshot"
          discloses={[s.reviewedTitle, s.reviewedBody]}
          onClick={publishTrustedSnapshot(s)}
        >
          Publish
        </cf-button>
      </cf-vstack>
    </cf-card>
  ),
}));
