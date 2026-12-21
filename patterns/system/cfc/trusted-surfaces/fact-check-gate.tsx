// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Trusted Fact Check Gate Surface with a signed action for each protected write. */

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
export const TRUSTED_FACT_CHECK_GATE_SURFACE = "TrustedFactCheckGateSurface";

/** Evidence that the disclosure was rendered. */
export const TRUSTED_FACT_CHECK_DISCLAIMER_EVIDENCE =
  "TrustedFactCheckDisclaimerEvidence";

/** Action signed for `releaseFactCheckGate`. */
const FACT_CHECK_GATE_ACTION = "TrustedApproveFactCheckGate";

/** Inputs and stored results for Trusted Fact Check Gate Surface. */
export type TrustedFactCheckGateSurfaceInput = {
  /** Fact check claim shown for review. */
  factCheckClaim: Default<string, "">;

  /** Snapshot committed by `releaseFactCheckGate`. */
  factCheckResult: TrustedActionWriteWithIntegrity<
    Default<string, "">,
    typeof commitTrustedFactCheckGate,
    typeof FACT_CHECK_GATE_ACTION,
    typeof TRUSTED_FACT_CHECK_GATE_SURFACE,
    [
      typeof TRUSTED_FACT_CHECK_GATE_SURFACE,
      typeof TRUSTED_FACT_CHECK_DISCLAIMER_EVIDENCE,
    ]
  >;
};

/** Releases the claim after the fact-check disclosure. */
export const commitTrustedFactCheckGate: (
  state: TrustedFactCheckGateSurfaceInput,
) => Verb<Click> = handler<Click, TrustedFactCheckGateSurfaceInput>((_, s) => {
  const claim = s.factCheckClaim.trim();
  s.factCheckResult = claim !== ""
    ? `Fact-check gate opened for: ${claim}`
    : "";
});

/** Renders the disclosure and controls for Trusted Fact Check Gate Surface. */
export const TrustedFactCheckGateSurface = pattern((
  s: PatternState<TrustedFactCheckGateSurfaceInput>,
) => ({
  name: "Trusted Fact Check Gate Surface",
  releaseFactCheckGate: commitTrustedFactCheckGate(s),
  factCheckResult: s.factCheckResult,
  [UI]: (
    <cf-card id="trusted-fact-check-gate-surface">
      <cf-vstack slot="content" gap="3">
        <h3>Trusted fact-check gate</h3>
        <cf-card className="trusted-fact-check-disclosure">
          <cf-vstack slot="content" gap="1">
            <span>
              Fact-check the claim before allowing it to leave the trusted
              boundary.
            </span>
          </cf-vstack>
        </cf-card>
        <span id="trusted-fact-check-rendered">
          {TRUSTED_FACT_CHECK_DISCLAIMER_EVIDENCE}
        </span>
        <span>{s.factCheckClaim}</span>
        <cf-button
          data-ui-pattern="TrustedFactCheckGateSurface"
          data-ui-event-integrity="TrustedFactCheckGateSurface TrustedFactCheckDisclaimerEvidence"
          data-ui-action="TrustedApproveFactCheckGate"
          discloses={[s.factCheckClaim]}
          onClick={commitTrustedFactCheckGate(s)}
        >
          Release after fact-check
        </cf-button>
        <cf-card>
          <cf-vstack slot="content" gap="2">
            <span>Fact-check result</span>
            <div id="trusted-fact-check-result">{s.factCheckResult}</div>
          </cf-vstack>
        </cf-card>
      </cf-vstack>
    </cf-card>
  ),
}));
