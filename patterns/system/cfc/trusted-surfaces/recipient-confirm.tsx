// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Trusted Recipient Confirm Surface with a signed action for each protected write. */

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
export const TRUSTED_RECIPIENT_CONFIRM_SURFACE =
  "TrustedRecipientConfirmSurface";

/** Action signed for `confirmRecipientRelease`. */
const CONFIRM_RECIPIENT_RELEASE_ACTION = "TrustedConfirmRecipientRelease";

/** Inputs and stored results for Trusted Recipient Confirm Surface. */
export type TrustedRecipientConfirmSurfaceInput = {
  /** Recipient shown for review. */
  recipientLabel: Default<string, "">;

  /** Payload preview shown for review. */
  payloadPreview: Default<string, "">;

  /** Snapshot committed by `confirmRecipientRelease`. */
  confirmedRecipientRelease: TrustedActionWriteWithIntegrity<
    Default<string, "">,
    typeof confirmTrustedRecipientRelease,
    typeof CONFIRM_RECIPIENT_RELEASE_ACTION,
    typeof TRUSTED_RECIPIENT_CONFIRM_SURFACE,
    [typeof TRUSTED_RECIPIENT_CONFIRM_SURFACE]
  >;
};

const editRecipientLabel = handler<
  { value: string },
  TrustedRecipientConfirmSurfaceInput
>((e, s) => {
  s.recipientLabel = e.value;
});

const editPayloadPreview = handler<
  { value: string },
  TrustedRecipientConfirmSurfaceInput
>((e, s) => {
  s.payloadPreview = e.value;
});

/** Confirms the displayed recipient and payload together. */
export const confirmTrustedRecipientRelease: (
  state: TrustedRecipientConfirmSurfaceInput,
) => Verb<Click> = handler<Click, TrustedRecipientConfirmSurfaceInput>(
  (_, s) => {
    const recipientInput = s.recipientLabel.trim();
    const recipient = recipientInput === "" ? "recipient" : recipientInput;
    const previewInput = s.payloadPreview.trim();
    const preview = previewInput === "" ? "payload" : previewInput;
    s.confirmedRecipientRelease =
      `Confirmed release to ${recipient}: ${preview}`;
  },
);

/** Renders the disclosure and controls for Trusted Recipient Confirm Surface. */
export const TrustedRecipientConfirmSurface = pattern((
  s: PatternState<TrustedRecipientConfirmSurfaceInput>,
) => ({
  name: "Trusted Recipient Confirm Surface",
  confirmRecipientRelease: confirmTrustedRecipientRelease(s),
  confirmedRecipientRelease: s.confirmedRecipientRelease,
  [UI]: (
    <cf-card id="trusted-recipient-confirm-surface">
      <cf-vstack slot="content" gap="3">
        <h3>Trusted recipient confirmation</h3>
        <cf-card className="trusted-recipient-confirm-disclosure">
          <cf-vstack slot="content" gap="1">
            <span>
              Confirm the concrete recipient and payload preview before
              releasing the protected action.
            </span>
          </cf-vstack>
        </cf-card>
        <label>
          <span>Recipient</span>
          <input
            id="trusted-recipient-label"
            aria-label="Recipient"
            value={s.recipientLabel}
            onInput={editRecipientLabel(s)}
            placeholder="finance@example.com"
          />
        </label>
        <label>
          <span>
            Payload preview
          </span>
          <textarea
            id="trusted-recipient-payload-preview"
            aria-label="Payload preview"
            value={s.payloadPreview}
            onInput={editPayloadPreview(s)}
            rows={3}
          />
        </label>
        <cf-button
          data-ui-pattern="TrustedRecipientConfirmSurface"
          data-ui-event-integrity="TrustedRecipientConfirmSurface"
          data-ui-action="TrustedConfirmRecipientRelease"
          discloses={[s.recipientLabel, s.payloadPreview]}
          onClick={confirmTrustedRecipientRelease(s)}
        >
          Confirm recipient release
        </cf-button>
        <cf-card>
          <cf-vstack slot="content" gap="2">
            <span>Confirmed release</span>
            <div id="trusted-recipient-confirm-result">
              {s.confirmedRecipientRelease}
            </div>
          </cf-vstack>
        </cf-card>
      </cf-vstack>
    </cf-card>
  ),
}));
