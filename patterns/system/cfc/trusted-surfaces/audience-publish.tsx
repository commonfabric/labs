// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Trusted Audience Publish Surface with a signed action for each protected write. */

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
export const TRUSTED_AUDIENCE_PUBLISH_SURFACE = "TrustedAudiencePublishSurface";

/** Action signed for `prepareAudiencePublish`. */
const PREPARE_AUDIENCE_PUBLISH_ACTION = "TrustedPrepareAudiencePublish";

/** Action signed for `publishAudiencePost`. */
const PUBLISH_AUDIENCE_POST_ACTION = "TrustedPublishAudiencePost";

/** Inputs and stored results for Trusted Audience Publish Surface. */
export type TrustedAudiencePublishSurfaceInput = {
  /** Audience shown for review. */
  targetAudience: Default<string, "">;

  /** Subject shown for review. */
  publishSubject: Default<string, "">;

  /** Body shown for review. */
  publishBody: Default<string, "">;

  /** Snapshot committed by `prepareAudiencePublish`. */
  preparedAudiencePublish: TrustedActionWriteWithIntegrity<
    Default<string, "">,
    typeof prepareTrustedAudiencePublish,
    typeof PREPARE_AUDIENCE_PUBLISH_ACTION,
    typeof TRUSTED_AUDIENCE_PUBLISH_SURFACE,
    [typeof TRUSTED_AUDIENCE_PUBLISH_SURFACE]
  >;

  /** Snapshot committed by `publishAudiencePost`. */
  publishedAudiencePost: TrustedActionWriteWithIntegrity<
    Default<string, "">,
    typeof commitTrustedAudiencePublish,
    typeof PUBLISH_AUDIENCE_POST_ACTION,
    typeof TRUSTED_AUDIENCE_PUBLISH_SURFACE,
    [typeof TRUSTED_AUDIENCE_PUBLISH_SURFACE]
  >;
};

const editTargetAudience = handler<
  { value: string },
  TrustedAudiencePublishSurfaceInput
>((e, s) => {
  s.targetAudience = e.value;
});

const editPublishSubject = handler<
  { value: string },
  TrustedAudiencePublishSurfaceInput
>((e, s) => {
  s.publishSubject = e.value;
});

const editPublishBody = handler<
  { value: string },
  TrustedAudiencePublishSurfaceInput
>((e, s) => {
  s.publishBody = e.value;
});

/** Stages a post for the named audience. */
export const prepareTrustedAudiencePublish: (
  state: TrustedAudiencePublishSurfaceInput,
) => Verb<Click> = handler<Click, TrustedAudiencePublishSurfaceInput>(
  (_, s) => {
    const audienceInput = s.targetAudience.trim();
    const audience = audienceInput === "" ? "public" : audienceInput;
    const subjectInput = s.publishSubject.trim();
    const subject = subjectInput === "" ? "Untitled" : subjectInput;
    const body = s.publishBody.trim();
    s.preparedAudiencePublish = body !== ""
      ? `Prepared publish for ${audience}: ${subject} — ${body}`
      : `Prepared publish for ${audience}: ${subject}`;
  },
);

/** Publishes the staged post, preserving the reviewed audience. */
export const commitTrustedAudiencePublish: (
  state: TrustedAudiencePublishSurfaceInput,
) => Verb<Click> = handler<Click, TrustedAudiencePublishSurfaceInput>(
  (_, s) => {
    s.publishedAudiencePost = s.preparedAudiencePublish.trim();
  },
);

/** Renders the disclosure and controls for Trusted Audience Publish Surface. */
export const TrustedAudiencePublishSurface = pattern((
  s: PatternState<TrustedAudiencePublishSurfaceInput>,
) => ({
  name: "Trusted Audience Publish Surface",
  prepareAudiencePublish: prepareTrustedAudiencePublish(s),
  publishAudiencePost: commitTrustedAudiencePublish(s),
  preparedAudiencePublish: s.preparedAudiencePublish,
  publishedAudiencePost: s.publishedAudiencePost,
  [UI]: (
    <cf-card id="trusted-audience-publish-surface">
      <cf-vstack slot="content" gap="3">
        <h3>Trusted audience publish</h3>
        <cf-card className="trusted-audience-publish-disclosure">
          <cf-vstack slot="content" gap="1">
            <span>
              Stage a publish and then commit it to a named audience.
            </span>
          </cf-vstack>
        </cf-card>
        <label>
          <span>Audience</span>
          <input
            id="trusted-audience-target"
            aria-label="Audience"
            value={s.targetAudience}
            onInput={editTargetAudience(s)}
            placeholder="public"
          />
        </label>
        <label>
          <span>Subject</span>
          <input
            id="trusted-audience-subject"
            aria-label="Subject"
            value={s.publishSubject}
            onInput={editPublishSubject(s)}
            placeholder="Status update"
          />
        </label>
        <label>
          <span>Body</span>
          <textarea
            id="trusted-audience-body"
            aria-label="Body"
            value={s.publishBody}
            onInput={editPublishBody(s)}
            rows={3}
          />
        </label>
        <cf-hstack gap="2" wrap>
          <cf-button
            data-ui-pattern="TrustedAudiencePublishSurface"
            data-ui-event-integrity="TrustedAudiencePublishSurface"
            data-ui-action="TrustedPrepareAudiencePublish"
            discloses={[s.targetAudience, s.publishSubject, s.publishBody]}
            onClick={prepareTrustedAudiencePublish(s)}
          >
            Prepare publish
          </cf-button>
          <cf-button
            data-ui-pattern="TrustedAudiencePublishSurface"
            data-ui-event-integrity="TrustedAudiencePublishSurface"
            data-ui-action="TrustedPublishAudiencePost"
            discloses={[s.preparedAudiencePublish]}
            onClick={commitTrustedAudiencePublish(s)}
          >
            Publish to audience
          </cf-button>
        </cf-hstack>
        <cf-card>
          <cf-vstack slot="content" gap="2">
            <span>Prepared audience release</span>
            <div id="trusted-audience-prepared">
              {s.preparedAudiencePublish}
            </div>
            <span>Committed audience release</span>
            <div id="trusted-audience-published">
              {s.publishedAudiencePost}
            </div>
          </cf-vstack>
        </cf-card>
      </cf-vstack>
    </cf-card>
  ),
}));
