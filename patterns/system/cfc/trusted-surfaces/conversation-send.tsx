// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Trusted Conversation Send Surface with a signed action for each protected write. */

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
export const TRUSTED_CONVERSATION_SEND_SURFACE =
  "TrustedConversationSendSurface";

/** Action signed for `sendMessage`. */
const CONVERSATION_SEND_ACTION = "TrustedConversationSend";

/** Inputs and stored results for Trusted Conversation Send Surface. */
export type TrustedConversationSendSurfaceInput = {
  /** Conversation title shown for review. */
  conversationTitle: Default<string, "">;

  /** Audience within conversation shown for review. */
  audienceInput: Default<string, "">;

  /** Message shown for review. */
  messageDraft: Default<string, "">;

  /** Snapshot committed by `sendMessage`. */
  sentMessage: TrustedActionWriteWithIntegrity<
    Default<string, "">,
    typeof commitTrustedConversationSend,
    typeof CONVERSATION_SEND_ACTION,
    typeof TRUSTED_CONVERSATION_SEND_SURFACE,
    [typeof TRUSTED_CONVERSATION_SEND_SURFACE]
  >;
};

const editConversationTitle = handler<
  { value: string },
  TrustedConversationSendSurfaceInput
>((e, s) => {
  s.conversationTitle = e.value;
});

const editAudienceInput = handler<
  { value: string },
  TrustedConversationSendSurfaceInput
>((e, s) => {
  s.audienceInput = e.value;
});

const editMessageDraft = handler<
  { value: string },
  TrustedConversationSendSurfaceInput
>((e, s) => {
  s.messageDraft = e.value;
});

/** Addresses the message within the selected conversation. */
export const commitTrustedConversationSend: (
  state: TrustedConversationSendSurfaceInput,
) => Verb<Click> = handler<Click, TrustedConversationSendSurfaceInput>(
  (_, s) => {
    const titleInput = s.conversationTitle.trim();
    const title = titleInput === "" ? "conversation" : titleInput;
    const audienceInput = s.audienceInput.trim();
    const audience = audienceInput === "" ? "thread" : audienceInput;
    const message = s.messageDraft.trim();
    s.sentMessage = message !== ""
      ? `Sent in ${title} to ${audience}: ${message}`
      : "";
  },
);

/** Renders the disclosure and controls for Trusted Conversation Send Surface. */
export const TrustedConversationSendSurface = pattern((
  s: PatternState<TrustedConversationSendSurfaceInput>,
) => ({
  name: "Trusted Conversation Send Surface",
  sendMessage: commitTrustedConversationSend(s),
  sentMessage: s.sentMessage,
  [UI]: (
    <cf-card id="trusted-conversation-send-surface">
      <cf-vstack slot="content" gap="3">
        <h3>Trusted conversation send</h3>
        <cf-card className="trusted-conversation-send-disclosure">
          <cf-vstack slot="content" gap="1">
            <span>
              Send a message from within the current conversation context.
            </span>
          </cf-vstack>
        </cf-card>
        <label>
          <span>
            Conversation title
          </span>
          <input
            id="trusted-conversation-title"
            aria-label="Conversation title"
            value={s.conversationTitle}
            onInput={editConversationTitle(s)}
            placeholder="Project sync"
          />
        </label>
        <label>
          <span>
            Audience within conversation
          </span>
          <input
            id="trusted-conversation-audience"
            aria-label="Audience within conversation"
            value={s.audienceInput}
            onInput={editAudienceInput(s)}
            placeholder="team thread"
          />
        </label>
        <label>
          <span>Message</span>
          <textarea
            id="trusted-conversation-message"
            aria-label="Message"
            value={s.messageDraft}
            onInput={editMessageDraft(s)}
            rows={3}
          />
        </label>
        <cf-button
          data-ui-pattern="TrustedConversationSendSurface"
          data-ui-event-integrity="TrustedConversationSendSurface"
          data-ui-action="TrustedConversationSend"
          discloses={[s.conversationTitle, s.audienceInput, s.messageDraft]}
          onClick={commitTrustedConversationSend(s)}
        >
          Send in conversation
        </cf-button>
        <cf-card>
          <cf-vstack slot="content" gap="2">
            <span>Sent message</span>
            <div id="trusted-conversation-sent">{s.sentMessage}</div>
          </cf-vstack>
        </cf-card>
      </cf-vstack>
    </cf-card>
  ),
}));
