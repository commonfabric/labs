// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Trusted Provenance Review Surface with a signed action for each protected write. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type TrustedActionWriteWithIntegrity,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";

import type { Click } from "./click.ts";

/** Identity of the reviewed surface. */
export const TRUSTED_PROVENANCE_REVIEW_SURFACE =
  "TrustedProvenanceReviewSurface";

/** Evidence that the disclosure was rendered. */
export const TRUSTED_PROVENANCE_RENDERED_EVIDENCE =
  "TrustedProvenanceRenderedEvidence";

/** Action signed for `reviewProvenance`. */
const REVIEW_PROVENANCE_ACTION = "TrustedReviewProvenance";

/** Inputs and stored results for Trusted Provenance Review Surface. */
export type TrustedProvenanceReviewSurfaceInput = {
  /** Provenance text shown for review. */
  provenanceText: Default<string, "">;

  /** Snapshot committed by `reviewProvenance`. */
  reviewedProvenance: TrustedActionWriteWithIntegrity<
    Default<string, "">,
    typeof reviewTrustedProvenance,
    typeof REVIEW_PROVENANCE_ACTION,
    typeof TRUSTED_PROVENANCE_REVIEW_SURFACE,
    [
      typeof TRUSTED_PROVENANCE_REVIEW_SURFACE,
      typeof TRUSTED_PROVENANCE_RENDERED_EVIDENCE,
    ]
  >;
};

/** Records the provenance shown to the reviewer. */
export const reviewTrustedProvenance: (
  state: TrustedProvenanceReviewSurfaceInput,
) => Verb<Click> = handler<Click, TrustedProvenanceReviewSurfaceInput>(
  (_, s) => {
    const provenance = s.provenanceText.trim();
    s.reviewedProvenance = provenance !== ""
      ? `Reviewed provenance: ${provenance}`
      : "";
  },
);

/** Renders the disclosure and controls for Trusted Provenance Review Surface. */
export const TrustedProvenanceReviewSurface = pattern((
  s: PatternState<TrustedProvenanceReviewSurfaceInput>,
) => ({
  name: "Trusted Provenance Review Surface",
  reviewProvenance: reviewTrustedProvenance(s),
  reviewedProvenance: s.reviewedProvenance,
  [UI]: (
    <cf-card id="trusted-provenance-review-surface">
      <cf-vstack slot="content" gap="3">
        <h3>Trusted provenance review</h3>
        <cf-card className="trusted-provenance-review-disclosure">
          <cf-vstack slot="content" gap="1">
            <span>
              Review the provenance disclosure before reusing the content.
            </span>
          </cf-vstack>
        </cf-card>
        <span id="trusted-provenance-rendered">
          {TRUSTED_PROVENANCE_RENDERED_EVIDENCE}
        </span>
        <span>{s.provenanceText}</span>
        <cf-button
          data-ui-pattern="TrustedProvenanceReviewSurface"
          data-ui-event-integrity="TrustedProvenanceReviewSurface TrustedProvenanceRenderedEvidence"
          data-ui-action="TrustedReviewProvenance"
          discloses={[s.provenanceText]}
          onClick={reviewTrustedProvenance(s)}
        >
          Accept provenance
        </cf-button>
        <cf-card>
          <cf-vstack slot="content" gap="2">
            <span>Reviewed provenance result</span>
            <div id="trusted-provenance-reviewed">
              {s.reviewedProvenance}
            </div>
          </cf-vstack>
        </cf-card>
      </cf-vstack>
    </cf-card>
  ),
}));
