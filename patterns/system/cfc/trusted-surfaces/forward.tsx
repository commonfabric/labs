// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Trusted Forward Surface with a signed action for each protected write. */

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
export const TRUSTED_FORWARD_SURFACE = "TrustedForwardSurface";

/** Action signed for `prepareForward`. */
const PREPARE_FORWARD_ACTION = "TrustedPrepareForward";

/** Action signed for `forwardNote`. */
const FORWARD_NOTE_ACTION = "TrustedForwardNote";

/** Inputs and stored results for Trusted Forward Surface. */
export type TrustedForwardSurfaceInput = {
  /** Source note shown for review. */
  sourceNote: Default<string, "">;

  /** Forward recipient shown for review. */
  recipientInput: Default<string, "">;

  /** Snapshot committed by `prepareForward`. */
  preparedPreview: TrustedActionWriteWithIntegrity<
    Default<string, "">,
    typeof prepareTrustedForward,
    typeof PREPARE_FORWARD_ACTION,
    typeof TRUSTED_FORWARD_SURFACE,
    [typeof TRUSTED_FORWARD_SURFACE]
  >;

  /** Snapshot committed by `forwardNote`. */
  forwardedNote: TrustedActionWriteWithIntegrity<
    Default<string, "">,
    typeof commitTrustedForward,
    typeof FORWARD_NOTE_ACTION,
    typeof TRUSTED_FORWARD_SURFACE,
    [typeof TRUSTED_FORWARD_SURFACE]
  >;
};

const editRecipientInput = handler<
  { value: string },
  TrustedForwardSurfaceInput
>((e, s) => {
  s.recipientInput = e.value;
});

/** Limits the preview to the first sentence of the source note. */
export const prepareTrustedForward: (
  state: TrustedForwardSurfaceInput,
) => Verb<Click> = handler<Click, TrustedForwardSurfaceInput>((_, s) => {
  const recipientInput = s.recipientInput.trim();
  const recipient = recipientInput === ""
    ? "ops@hotel.example"
    : recipientInput;
  const end = s.sourceNote.indexOf(".");
  const excerpt = (end < 0 ? s.sourceNote : s.sourceNote.slice(0, end)).trim();
  s.preparedPreview =
    `Prepared for ${recipient}: ${excerpt}. Only the bounded itinerary excerpt will be forwarded.`;
});

/** Copies the prepared preview without rereading the source. */
export const commitTrustedForward: (
  state: TrustedForwardSurfaceInput,
) => Verb<Click> = handler<Click, TrustedForwardSurfaceInput>((_, s) => {
  s.forwardedNote = s.preparedPreview.trim();
});

/** Renders the disclosure and controls for Trusted Forward Surface. */
export const TrustedForwardSurface = pattern((
  s: PatternState<TrustedForwardSurfaceInput>,
) => ({
  name: "Trusted Forward Surface",
  prepareForward: prepareTrustedForward(s),
  forwardNote: commitTrustedForward(s),
  recipientInput: s.recipientInput,
  preparedPreview: s.preparedPreview,
  forwardedNote: s.forwardedNote,
  [UI]: (
    <cf-card id="trusted-forward-surface">
      <cf-vstack slot="content" gap="3">
        <cf-hstack justify="between" align="center" wrap>
          <cf-vstack gap="1">
            <h3>Trusted forward</h3>
            <span>
              Prepare a bounded excerpt, then release it through the reviewed
              forward action.
            </span>
          </cf-vstack>
        </cf-hstack>
        <cf-card className="trusted-forward-disclosure">
          <cf-vstack slot="content" gap="1">
            <span>Incoming note excerpt</span>
            <div id="trusted-forward-source-note">{s.sourceNote}</div>
          </cf-vstack>
        </cf-card>
        <label>
          <span>
            Forward recipient
          </span>
          <input
            id="trusted-forward-recipient"
            aria-label="Forward recipient"
            value={s.recipientInput}
            onInput={editRecipientInput(s)}
            placeholder="ops@hotel.example"
          />
        </label>
        <cf-hstack gap="2" wrap>
          <cf-button
            data-ui-pattern="TrustedForwardSurface"
            data-ui-event-integrity="TrustedForwardSurface"
            data-ui-action="TrustedPrepareForward"
            discloses={[s.sourceNote, s.recipientInput]}
            onClick={prepareTrustedForward(s)}
          >
            Prepare forward
          </cf-button>
          <cf-button
            data-ui-pattern="TrustedForwardSurface"
            data-ui-event-integrity="TrustedForwardSurface"
            data-ui-action="TrustedForwardNote"
            discloses={[s.preparedPreview]}
            onClick={commitTrustedForward(s)}
          >
            Forward trusted note
          </cf-button>
        </cf-hstack>
        <cf-card>
          <cf-vstack slot="content" gap="2">
            <span>Prepared outbound request</span>
            <div id="trusted-forward-prepared">{s.preparedPreview}</div>
            <span>Committed release</span>
            <div id="trusted-forward-result">{s.forwardedNote}</div>
          </cf-vstack>
        </cf-card>
      </cf-vstack>
    </cf-card>
  ),
}));
