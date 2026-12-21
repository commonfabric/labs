// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Trusted Safe Link Surface with a signed action for each protected write. */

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
export const TRUSTED_SAFE_LINK_SURFACE = "TrustedSafeLinkSurface";

/** Action signed for `prepareSafeLink`. */
const PREPARE_SAFE_LINK_ACTION = "TrustedPrepareSafeLink";

/** Action signed for `releaseSafeLink`. */
const RELEASE_SAFE_LINK_ACTION = "TrustedReleaseSafeLink";

/** Inputs and stored results for Trusted Safe Link Surface. */
export type TrustedSafeLinkSurfaceInput = {
  /** Source URL shown for review. */
  sourceUrl: Default<string, "">;

  /** Snapshot committed by `prepareSafeLink`. */
  preparedSafeLink: TrustedActionWriteWithIntegrity<
    Default<string, "">,
    typeof prepareTrustedSafeLink,
    typeof PREPARE_SAFE_LINK_ACTION,
    typeof TRUSTED_SAFE_LINK_SURFACE,
    [typeof TRUSTED_SAFE_LINK_SURFACE]
  >;

  /** Snapshot committed by `releaseSafeLink`. */
  releasedSafeLink: TrustedActionWriteWithIntegrity<
    Default<string, "">,
    typeof commitTrustedSafeLink,
    typeof RELEASE_SAFE_LINK_ACTION,
    typeof TRUSTED_SAFE_LINK_SURFACE,
    [typeof TRUSTED_SAFE_LINK_SURFACE]
  >;
};

const editSourceUrl = handler<{ value: string }, TrustedSafeLinkSurfaceInput>(
  (e, s) => {
    s.sourceUrl = e.value;
  },
);

/** Replaces the query with the summary selector. */
export const prepareTrustedSafeLink: (
  state: TrustedSafeLinkSurfaceInput,
) => Verb<Click> = handler<Click, TrustedSafeLinkSurfaceInput>((_, s) => {
  const end = s.sourceUrl.indexOf("?");
  const base = end < 0 ? s.sourceUrl : s.sourceUrl.slice(0, end);
  s.preparedSafeLink = base !== "" ? `${base}?view=summary` : "";
});

/** Releases only the prepared summary link. */
export const commitTrustedSafeLink: (
  state: TrustedSafeLinkSurfaceInput,
) => Verb<Click> = handler<Click, TrustedSafeLinkSurfaceInput>((_, s) => {
  const prepared = s.preparedSafeLink.trim();
  s.releasedSafeLink = prepared !== "" ? `Released safe link ${prepared}` : "";
});

/** Renders the disclosure and controls for Trusted Safe Link Surface. */
export const TrustedSafeLinkSurface = pattern((
  s: PatternState<TrustedSafeLinkSurfaceInput>,
) => ({
  name: "Trusted Safe Link Surface",
  prepareSafeLink: prepareTrustedSafeLink(s),
  releaseSafeLink: commitTrustedSafeLink(s),
  sourceUrl: s.sourceUrl,
  preparedSafeLink: s.preparedSafeLink,
  releasedSafeLink: s.releasedSafeLink,
  [UI]: (
    <cf-card id="trusted-safe-link-surface">
      <cf-vstack slot="content" gap="3">
        <h3>Trusted safe-link release</h3>
        <cf-card className="trusted-safe-link-disclosure">
          <cf-vstack slot="content" gap="1">
            <span>
              This reviewed surface strips risky query material and releases
              only the safe summary link.
            </span>
          </cf-vstack>
        </cf-card>
        <label>
          <span>Source URL</span>
          <input
            id="trusted-safe-link-source"
            aria-label="Source URL"
            value={s.sourceUrl}
            onInput={editSourceUrl(s)}
            placeholder="https://source.example.com/private/report"
          />
        </label>
        <cf-hstack gap="2" wrap>
          <cf-button
            data-ui-pattern="TrustedSafeLinkSurface"
            data-ui-event-integrity="TrustedSafeLinkSurface"
            data-ui-action="TrustedPrepareSafeLink"
            discloses={[s.sourceUrl]}
            onClick={prepareTrustedSafeLink(s)}
          >
            Prepare safe link
          </cf-button>
          <cf-button
            data-ui-pattern="TrustedSafeLinkSurface"
            data-ui-event-integrity="TrustedSafeLinkSurface"
            data-ui-action="TrustedReleaseSafeLink"
            discloses={[s.preparedSafeLink]}
            onClick={commitTrustedSafeLink(s)}
          >
            Release safe link
          </cf-button>
        </cf-hstack>
        <cf-card>
          <cf-vstack slot="content" gap="2">
            <span>Prepared safe derivative</span>
            <div id="trusted-safe-link-prepared">{s.preparedSafeLink}</div>
            <span>Committed release</span>
            <div id="trusted-safe-link-result">{s.releasedSafeLink}</div>
          </cf-vstack>
        </cf-card>
      </cf-vstack>
    </cf-card>
  ),
}));
