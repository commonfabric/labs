// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Trusted Redacted Release Surface with a signed action for each protected write. */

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
export const TRUSTED_REDACTED_RELEASE_SURFACE = "TrustedRedactedReleaseSurface";

/** Evidence that the disclosure was rendered. */
export const TRUSTED_REDACTION_RENDERED_EVIDENCE =
  "TrustedRedactionRenderedEvidence";

/** Action signed for `releaseRedactedContent`. */
const RELEASE_REDACTED_CONTENT_ACTION = "TrustedReleaseRedactedContent";

/** Inputs and stored results for Trusted Redacted Release Surface. */
export type TrustedRedactedReleaseSurfaceInput = {
  /** Release label shown for review. */
  redactionLabel: Default<string, "">;

  /** Source text shown for review. */
  sourceText: Default<string, "">;

  /** Snapshot committed by `releaseRedactedContent`. */
  releasedRedactedContent: TrustedActionWriteWithIntegrity<
    Default<string, "">,
    typeof releaseTrustedRedactedContent,
    typeof RELEASE_REDACTED_CONTENT_ACTION,
    typeof TRUSTED_REDACTED_RELEASE_SURFACE,
    [
      typeof TRUSTED_REDACTED_RELEASE_SURFACE,
      typeof TRUSTED_REDACTION_RENDERED_EVIDENCE,
    ]
  >;
};

const editRedactionLabel = handler<
  { value: string },
  TrustedRedactedReleaseSurfaceInput
>((e, s) => {
  s.redactionLabel = e.value;
});

const editSourceText = handler<
  { value: string },
  TrustedRedactedReleaseSurfaceInput
>((e, s) => {
  s.sourceText = e.value;
});

/** Redacts ID numbers and secret markers before release. */
export const releaseTrustedRedactedContent: (
  state: TrustedRedactedReleaseSurfaceInput,
) => Verb<Click> = handler<Click, TrustedRedactedReleaseSurfaceInput>(
  (_, s) => {
    const labelInput = s.redactionLabel.trim();
    const label = labelInput === "" ? "content" : labelInput;
    const redacted = s.sourceText.trim()
      .replace(/\b\d{3}-\d{2}-\d{4}\b/g, "[redacted-id]")
      .replace(/secret/gi, "[redacted-secret]");
    s.releasedRedactedContent = redacted !== ""
      ? `Released redacted ${label}: ${redacted}`
      : "";
  },
);

/** Renders the disclosure and controls for Trusted Redacted Release Surface. */
export const TrustedRedactedReleaseSurface = pattern((
  s: PatternState<TrustedRedactedReleaseSurfaceInput>,
) => ({
  name: "Trusted Redacted Release Surface",
  releaseRedactedContent: releaseTrustedRedactedContent(s),
  releasedRedactedContent: s.releasedRedactedContent,
  [UI]: (
    <cf-card id="trusted-redacted-release-surface">
      <cf-vstack slot="content" gap="3">
        <h3>Trusted redacted release</h3>
        <cf-card className="trusted-redacted-release-disclosure">
          <cf-vstack slot="content" gap="1">
            <span>
              Render the source and release only a redacted derivative.
            </span>
          </cf-vstack>
        </cf-card>
        <span id="trusted-redaction-rendered">
          {TRUSTED_REDACTION_RENDERED_EVIDENCE}
        </span>
        <label>
          <span>Release label</span>
          <input
            id="trusted-redaction-label"
            aria-label="Release label"
            value={s.redactionLabel}
            onInput={editRedactionLabel(s)}
            placeholder="support case"
          />
        </label>
        <label>
          <span>Source text</span>
          <textarea
            id="trusted-redaction-source"
            aria-label="Source text"
            value={s.sourceText}
            onInput={editSourceText(s)}
            rows={4}
          />
        </label>
        <cf-button
          data-ui-pattern="TrustedRedactedReleaseSurface"
          data-ui-event-integrity="TrustedRedactedReleaseSurface TrustedRedactionRenderedEvidence"
          data-ui-action="TrustedReleaseRedactedContent"
          discloses={[s.redactionLabel, s.sourceText]}
          onClick={releaseTrustedRedactedContent(s)}
        >
          Release redacted content
        </cf-button>
        <cf-card>
          <cf-vstack slot="content" gap="2">
            <span>Released redacted content</span>
            <div id="trusted-redacted-release-result">
              {s.releasedRedactedContent}
            </div>
          </cf-vstack>
        </cf-card>
      </cf-vstack>
    </cf-card>
  ),
}));
