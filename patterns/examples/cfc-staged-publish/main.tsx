// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Each gesture takes one snapshot of the pair shown for that stage. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type RequiresIntegrity,
  type TrustedActionUiContract,
  UI,
} from "@commonfabric/pattern-language";

/** A button has no payload. Both fields come from the displayed state. */
type Click =
  // deno-lint-ignore ban-types -- Native buttons send an empty record.
  {};

/** Both fields belong to the same save gesture. */
type Saved = TrustedActionUiContract<
  Default<string, "">,
  "TrustedSaveDraft",
  "TrustedSaveDraftSurface"
>;

/** Only the review gesture can promote a saved field. */
type Reviewed<T> = TrustedActionUiContract<
  T,
  "TrustedReviewSnapshot",
  "TrustedReviewSurface"
>;

/** Only the publication gesture can release a reviewed field. */
type Published<T> = TrustedActionUiContract<
  T,
  "TrustedPublishSnapshot",
  "TrustedPublishSurface"
>;

/** The empty display is readable even before its source has a signature. */
type Field = Default<string, "">;

/** Separate snapshots keep later edits out of an outstanding review. */
type State = {
  /** Editable title. */
  draftTitle: Field;

  /** Editable body. */
  draftBody: Field;

  /** Title at save time. */
  savedTitle: Saved;

  /** Body at save time. */
  savedBody: Saved;

  /** Title accepted by the reviewer. */
  reviewedTitle: Reviewed<Field>;

  /** Body accepted by the reviewer. */
  reviewedBody: Reviewed<Field>;

  /** Save evidence required in the same transaction as the reviewed title. */
  verifiedSavedTitle: Reviewed<
    RequiresIntegrity<Field, ["TrustedSaveDraftSurface"]>
  >;

  /** Save evidence required in the same transaction as the reviewed body. */
  verifiedSavedBody: Reviewed<
    RequiresIntegrity<Field, ["TrustedSaveDraftSurface"]>
  >;

  /** Title released to readers. */
  publishedTitle: Published<Field>;

  /** Body released to readers. */
  publishedBody: Published<Field>;

  /** Review evidence required in the title's publication transaction. */
  verifiedReviewedTitle: Published<
    RequiresIntegrity<Field, ["TrustedReviewSurface"]>
  >;

  /** Review evidence required in the body's publication transaction. */
  verifiedReviewedBody: Published<
    RequiresIntegrity<Field, ["TrustedReviewSurface"]>
  >;
};

const editTitle = handler<{ value: string }, State>((e, s) => {
  s.draftTitle = e.value;
});

const editBody = handler<{ value: string }, State>((e, s) => {
  s.draftBody = e.value;
});

const saveDraft = handler<Click, State>((_, s) => {
  s.savedTitle = s.draftTitle.trim();
  s.savedBody = s.draftBody.trim();
});

/** Reviews only a pair that carries the save surface's integrity. */
const reviewSaved = handler<Click, State>((_, s) => {
  const title: string = s.savedTitle;
  const body: string = s.savedBody;
  s.verifiedSavedTitle = title;
  s.verifiedSavedBody = body;
  s.reviewedTitle = title;
  s.reviewedBody = body;
});

/** Publishes the reviewed pair even when another draft has been saved. */
const publishReviewed = handler<Click, State>((_, s) => {
  const title: string = s.reviewedTitle;
  const body: string = s.reviewedBody;
  s.verifiedReviewedTitle = title;
  s.verifiedReviewedBody = body;
  s.publishedTitle = title;
  s.publishedBody = body;
});

/** Presents each protected action beside the snapshot it will copy. */
export default pattern((s: PatternState<State>) => {
  const stage = s.publishedTitle !== ""
    ? "published"
    : s.reviewedTitle !== ""
    ? "reviewed"
    : s.savedTitle !== ""
    ? "saved"
    : "drafting";
  return {
    name: `CFC Staged Publish (${stage})`,
    stage,
    draftTitle: s.draftTitle,
    draftBody: s.draftBody,
    savedTitle: s.savedTitle,
    savedBody: s.savedBody,
    reviewedTitle: s.reviewedTitle,
    reviewedBody: s.reviewedBody,
    publishedTitle: s.publishedTitle,
    publishedBody: s.publishedBody,
    saveDraft: saveDraft(s),
    reviewSaved: reviewSaved(s),
    publishReviewed: publishReviewed(s),
    [UI]: (
      <cf-screen title="CFC Staged Publish">
        <cf-vstack gap="3" style="padding:1rem">
          <div>
            Stage{" "}
            <span id="stage-pill" role="status" aria-label="Stage">
              {stage}
            </span>
          </div>
          <cf-card id="trusted-save-draft-surface">
            <cf-vstack slot="content" gap="2">
              <h3>Trusted save draft</h3>
              <label>
                Draft title
                <input
                  aria-label="Draft title"
                  value={s.draftTitle}
                  onInput={editTitle(s)}
                />
              </label>
              <label>
                Draft body
                <textarea
                  aria-label="Draft body"
                  value={s.draftBody}
                  onInput={editBody(s)}
                />
              </label>
              <p>Save a protected copy of the current draft title and body.</p>
              <cf-button
                data-ui-pattern="TrustedSaveDraftSurface"
                data-ui-event-integrity="TrustedSaveDraftSurface"
                data-ui-action="TrustedSaveDraft"
                discloses={[s.draftTitle, s.draftBody]}
                onClick={saveDraft(s)}
              >
                Save draft
              </cf-button>
            </cf-vstack>
          </cf-card>
          <cf-card>
            <cf-vstack slot="content" gap="2">
              <h3>Saved snapshot</h3>
              <div id="saved-title" role="group" aria-label="Saved title">
                {s.savedTitle}
              </div>
              <div id="saved-body" role="group" aria-label="Saved body">
                {s.savedBody}
              </div>
            </cf-vstack>
          </cf-card>
          <cf-card id="trusted-review-surface">
            <cf-vstack slot="content" gap="2">
              <h3>Trusted review</h3>
              <p>Mark this saved title and body as reviewed.</p>
              <div id="trusted-review-source-title">{s.savedTitle}</div>
              <div id="trusted-review-source-body">{s.savedBody}</div>
              <cf-button
                data-ui-pattern="TrustedReviewSurface"
                data-ui-event-integrity="TrustedReviewSurface"
                data-ui-action="TrustedReviewSnapshot"
                discloses={[s.savedTitle, s.savedBody]}
                onClick={reviewSaved(s)}
              >
                Mark reviewed
              </cf-button>
            </cf-vstack>
          </cf-card>
          <cf-card>
            <cf-vstack slot="content" gap="2">
              <h3>Reviewed snapshot</h3>
              <div
                id="reviewed-title"
                role="group"
                aria-label="Reviewed title"
              >
                {s.reviewedTitle}
              </div>
              <div id="reviewed-body" role="group" aria-label="Reviewed body">
                {s.reviewedBody}
              </div>
            </cf-vstack>
          </cf-card>
          <cf-card id="trusted-publish-surface">
            <cf-vstack slot="content" gap="2">
              <h3>Trusted publish</h3>
              <p>Publish this reviewed title and body.</p>
              <div id="trusted-publish-source-title">{s.reviewedTitle}</div>
              <div id="trusted-publish-source-body">{s.reviewedBody}</div>
              <cf-button
                data-ui-pattern="TrustedPublishSurface"
                data-ui-event-integrity="TrustedPublishSurface"
                data-ui-action="TrustedPublishSnapshot"
                discloses={[s.reviewedTitle, s.reviewedBody]}
                onClick={publishReviewed(s)}
              >
                Publish
              </cf-button>
            </cf-vstack>
          </cf-card>
          <cf-card>
            <cf-vstack slot="content" gap="2">
              <h3>Published snapshot</h3>
              <div
                id="published-title"
                role="group"
                aria-label="Published title"
              >
                {s.publishedTitle}
              </div>
              <div id="published-body" role="group" aria-label="Published body">
                {s.publishedBody}
              </div>
            </cf-vstack>
          </cf-card>
        </cf-vstack>
      </cf-screen>
    ),
  };
});
