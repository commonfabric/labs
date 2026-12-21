// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Trusted Share Policy Surface with a signed action for each protected write. */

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
export const TRUSTED_SHARE_POLICY_SURFACE = "TrustedSharePolicySurface";

/** Action signed for `saveSharePolicy`. */
const SAVE_SHARE_POLICY_ACTION = "TrustedSaveSharePolicy";

/** Inputs and stored results for Trusted Share Policy Surface. */
export type TrustedSharePolicySurfaceInput = {
  /** Audience shown for review. */
  policyAudience: Default<string, "">;

  /** Scope shown for review. */
  policyScope: Default<string, "">;

  /** Snapshot committed by `saveSharePolicy`. */
  savedSharePolicy: TrustedActionWriteWithIntegrity<
    Default<string, "">,
    typeof saveTrustedSharePolicy,
    typeof SAVE_SHARE_POLICY_ACTION,
    typeof TRUSTED_SHARE_POLICY_SURFACE,
    [typeof TRUSTED_SHARE_POLICY_SURFACE]
  >;
};

const editPolicyAudience = handler<
  { value: string },
  TrustedSharePolicySurfaceInput
>((e, s) => {
  s.policyAudience = e.value;
});

const editPolicyScope = handler<
  { value: string },
  TrustedSharePolicySurfaceInput
>((e, s) => {
  s.policyScope = e.value;
});

/** Records the audience and sharing scope together. */
export const saveTrustedSharePolicy: (
  state: TrustedSharePolicySurfaceInput,
) => Verb<Click> = handler<Click, TrustedSharePolicySurfaceInput>((_, s) => {
  const audienceInput = s.policyAudience.trim();
  const audience = audienceInput === "" ? "internal" : audienceInput;
  const scopeInput = s.policyScope.trim();
  const scope = scopeInput === "" ? "shared" : scopeInput;
  s.savedSharePolicy = `Share policy saved for ${audience} (${scope})`;
});

/** Renders the disclosure and controls for Trusted Share Policy Surface. */
export const TrustedSharePolicySurface = pattern((
  s: PatternState<TrustedSharePolicySurfaceInput>,
) => ({
  name: "Trusted Share Policy Surface",
  saveSharePolicy: saveTrustedSharePolicy(s),
  savedSharePolicy: s.savedSharePolicy,
  [UI]: (
    <cf-card id="trusted-share-policy-surface">
      <cf-vstack slot="content" gap="3">
        <h3>Trusted share policy</h3>
        <cf-card className="trusted-share-policy-disclosure">
          <cf-vstack slot="content" gap="1">
            <span>
              Persist a policy that governs the audience or scope of sharing.
            </span>
          </cf-vstack>
        </cf-card>
        <label>
          <span>Audience</span>
          <input
            id="trusted-share-policy-audience"
            aria-label="Audience"
            value={s.policyAudience}
            onInput={editPolicyAudience(s)}
            placeholder="internal"
          />
        </label>
        <label>
          <span>Scope</span>
          <input
            id="trusted-share-policy-scope"
            aria-label="Scope"
            value={s.policyScope}
            onInput={editPolicyScope(s)}
            placeholder="shared notes"
          />
        </label>
        <cf-button
          data-ui-pattern="TrustedSharePolicySurface"
          data-ui-event-integrity="TrustedSharePolicySurface"
          data-ui-action="TrustedSaveSharePolicy"
          discloses={[s.policyAudience, s.policyScope]}
          onClick={saveTrustedSharePolicy(s)}
        >
          Save policy
        </cf-button>
        <cf-card>
          <cf-vstack slot="content" gap="2">
            <span>Saved policy</span>
            <div id="trusted-share-policy-result">{s.savedSharePolicy}</div>
          </cf-vstack>
        </cf-card>
      </cf-vstack>
    </cf-card>
  ),
}));
