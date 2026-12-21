// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Trusted Disclaimer Ack Surface with a signed action for each protected write. */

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
export const TRUSTED_DISCLAIMER_ACK_SURFACE = "TrustedDisclaimerAckSurface";

/** Evidence that the disclosure was rendered. */
export const TRUSTED_DISCLAIMER_RENDERED_EVIDENCE =
  "TrustedDisclaimerRenderedEvidence";

/** Action signed for `acknowledgeDisclaimer`. */
const ACKNOWLEDGE_DISCLAIMER_ACTION = "TrustedAcknowledgeDisclaimer";

/** Inputs and stored results for Trusted Disclaimer Ack Surface. */
export type TrustedDisclaimerAckSurfaceInput = {
  /** Disclaimer text shown for review. */
  disclaimerText: Default<string, "">;

  /** Snapshot committed by `acknowledgeDisclaimer`. */
  acknowledgedDisclaimer: TrustedActionWriteWithIntegrity<
    Default<string, "">,
    typeof acknowledgeTrustedDisclaimer,
    typeof ACKNOWLEDGE_DISCLAIMER_ACTION,
    typeof TRUSTED_DISCLAIMER_ACK_SURFACE,
    [
      typeof TRUSTED_DISCLAIMER_ACK_SURFACE,
      typeof TRUSTED_DISCLAIMER_RENDERED_EVIDENCE,
    ]
  >;
};

/** Records the disclaimer covered by the rendered evidence. */
export const acknowledgeTrustedDisclaimer: (
  state: TrustedDisclaimerAckSurfaceInput,
) => Verb<Click> = handler<Click, TrustedDisclaimerAckSurfaceInput>((_, s) => {
  const disclaimer = s.disclaimerText.trim();
  s.acknowledgedDisclaimer = disclaimer !== ""
    ? `Acknowledged trusted disclaimer: ${disclaimer}`
    : "";
});

/** Renders the disclosure and controls for Trusted Disclaimer Ack Surface. */
export const TrustedDisclaimerAckSurface = pattern((
  s: PatternState<TrustedDisclaimerAckSurfaceInput>,
) => ({
  name: "Trusted Disclaimer Ack Surface",
  acknowledgeDisclaimer: acknowledgeTrustedDisclaimer(s),
  acknowledgedDisclaimer: s.acknowledgedDisclaimer,
  [UI]: (
    <cf-card id="trusted-disclaimer-ack-surface">
      <cf-vstack slot="content" gap="3">
        <h3>Trusted disclaimer acknowledgment</h3>
        <cf-card className="trusted-disclaimer-ack-disclosure">
          <cf-vstack slot="content" gap="1">
            <span>
              The trusted disclaimer must be rendered before acknowledgment.
            </span>
          </cf-vstack>
        </cf-card>
        <span id="trusted-disclaimer-rendered">
          {TRUSTED_DISCLAIMER_RENDERED_EVIDENCE}
        </span>
        <span>{s.disclaimerText}</span>
        <cf-button
          data-ui-pattern="TrustedDisclaimerAckSurface"
          data-ui-event-integrity="TrustedDisclaimerAckSurface TrustedDisclaimerRenderedEvidence"
          data-ui-action="TrustedAcknowledgeDisclaimer"
          discloses={[s.disclaimerText]}
          onClick={acknowledgeTrustedDisclaimer(s)}
        >
          Acknowledge disclaimer
        </cf-button>
        <cf-card>
          <cf-vstack slot="content" gap="2">
            <span>Acknowledgment result</span>
            <div id="trusted-disclaimer-acknowledged">
              {s.acknowledgedDisclaimer}
            </div>
          </cf-vstack>
        </cf-card>
      </cf-vstack>
    </cf-card>
  ),
}));
