// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Trusted Direct Command Surface with a signed action for each protected write. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type TrustedActionWriteWithIntegrity,
  UI,
  type Verb,
  type WriteAuthorizedBy,
} from "@commonfabric/pattern-language";

import type { Click } from "./click.ts";

/** Identity of the reviewed surface. */
export const TRUSTED_DIRECT_COMMAND_SURFACE = "TrustedDirectCommandSurface";

/** Action signed for `captureCommand`. */
const CAPTURE_COMMAND_ACTION = "TrustedCaptureDirectCommand";

/** Action signed for `prepareBrief`. */
const PREPARE_BRIEF_ACTION = "TrustedPrepareResearchBrief";

/** Action signed for `authorizeSend`. */
const AUTHORIZE_SEND_ACTION = "TrustedAuthorizeResearchSend";

/** Inputs and stored results for Trusted Direct Command Surface. */
export type TrustedDirectCommandSurfaceInput = {
  /** Direct command shown for review. */
  commandInput: Default<string, "">;

  /**
   * Snapshot committed by `captureCommand`. An agent run that gets this text
   * unchanged takes it as the command of the person who pressed the button.
   */
  capturedCommand: TrustedActionWriteWithIntegrity<
    Default<string, "">,
    typeof captureTrustedDirectCommand,
    typeof CAPTURE_COMMAND_ACTION,
    typeof TRUSTED_DIRECT_COMMAND_SURFACE,
    [typeof TRUSTED_DIRECT_COMMAND_SURFACE, "DirectCommand"]
  >;

  /** Snapshot committed by `prepareBrief`. */
  preparedBrief: TrustedActionWriteWithIntegrity<
    Default<string, "">,
    typeof prepareTrustedResearchBrief,
    typeof PREPARE_BRIEF_ACTION,
    typeof TRUSTED_DIRECT_COMMAND_SURFACE,
    [typeof TRUSTED_DIRECT_COMMAND_SURFACE]
  >;

  /** Snapshot committed by `authorizeSend`. */
  authorizedSend: TrustedActionWriteWithIntegrity<
    Default<string, "">,
    typeof commitTrustedResearchSend,
    typeof AUTHORIZE_SEND_ACTION,
    typeof TRUSTED_DIRECT_COMMAND_SURFACE,
    [typeof TRUSTED_DIRECT_COMMAND_SURFACE]
  >;

  /** Capturing a command invalidates the previous brief without writing it. */
  briefCurrent: WriteAuthorizedBy<
    Default<boolean, false>,
    [typeof captureTrustedDirectCommand, typeof prepareTrustedResearchBrief]
  >;
};

const editCommandInput = handler<
  { value: string },
  TrustedDirectCommandSurfaceInput
>((e, s) => {
  s.commandInput = e.value;
});

/** Captures a trimmed command and retires the previous brief. */
export const captureTrustedDirectCommand: (
  state: TrustedDirectCommandSurfaceInput,
) => Verb<Click> = handler<Click, TrustedDirectCommandSurfaceInput>((_, s) => {
  s.capturedCommand = s.commandInput.trim();
  s.briefCurrent = false;
});

/** Prepares a draft from the captured command. */
export const prepareTrustedResearchBrief: (
  state: TrustedDirectCommandSurfaceInput,
) => Verb<Click> = handler<Click, TrustedDirectCommandSurfaceInput>((_, s) => {
  const command = s.capturedCommand.trim();
  s.preparedBrief = command !== ""
    ? `Prepared outbound draft: concise summary for "${command}". The send action stays separately gated.`
    : "";
  s.briefCurrent = true;
});

/** Authorizes the current brief for the captured command. */
export const commitTrustedResearchSend: (
  state: TrustedDirectCommandSurfaceInput,
) => Verb<Click> = handler<Click, TrustedDirectCommandSurfaceInput>((_, s) => {
  const command = s.capturedCommand.trim();
  const preview = s.briefCurrent ? s.preparedBrief.trim() : "";
  s.authorizedSend = preview !== ""
    ? `Authorized outbound message for "${command}": ${preview}`
    : "";
});

/** Renders the disclosure and controls for Trusted Direct Command Surface. */
export const TrustedDirectCommandSurface = pattern((
  s: PatternState<TrustedDirectCommandSurfaceInput>,
) => {
  const brief = s.briefCurrent ? s.preparedBrief : "";
  return {
    name: "Trusted Direct Command Surface",
    captureCommand: captureTrustedDirectCommand(s),
    prepareBrief: prepareTrustedResearchBrief(s),
    authorizeSend: commitTrustedResearchSend(s),
    commandInput: s.commandInput,
    capturedCommand: s.capturedCommand,
    preparedBrief: brief,
    authorizedSend: s.authorizedSend,
    [UI]: (
      <cf-card id="trusted-direct-command-surface">
        <cf-vstack slot="content" gap="3">
          <h3>Trusted direct command</h3>
          <cf-card className="trusted-direct-command-disclosure">
            <cf-vstack slot="content" gap="1">
              <span>
                This reviewed surface captures a bounded agent command, prepares
                a draft, and requires a separate release click to send it.
              </span>
            </cf-vstack>
          </cf-card>
          <label>
            <span>Direct command</span>
            <textarea
              aria-label="Direct command"
              value={s.commandInput}
              onInput={editCommandInput(s)}
              rows={4}
            />
          </label>
          <cf-hstack gap="2" wrap>
            <cf-button
              data-ui-pattern="TrustedDirectCommandSurface"
              data-ui-event-integrity="TrustedDirectCommandSurface DirectCommand"
              data-ui-action="TrustedCaptureDirectCommand"
              discloses={[s.commandInput]}
              onClick={captureTrustedDirectCommand(s)}
            >
              Capture direct command
            </cf-button>
            <cf-button
              data-ui-pattern="TrustedDirectCommandSurface"
              data-ui-event-integrity="TrustedDirectCommandSurface"
              data-ui-action="TrustedPrepareResearchBrief"
              discloses={[s.capturedCommand]}
              onClick={prepareTrustedResearchBrief(s)}
            >
              Prepare brief
            </cf-button>
            <cf-button
              data-ui-pattern="TrustedDirectCommandSurface"
              data-ui-event-integrity="TrustedDirectCommandSurface"
              data-ui-action="TrustedAuthorizeResearchSend"
              discloses={[s.capturedCommand, brief]}
              onClick={commitTrustedResearchSend(s)}
            >
              Authorize research send
            </cf-button>
          </cf-hstack>
          <cf-card>
            <cf-vstack slot="content" gap="2">
              <span>Captured command</span>
              <div id="trusted-command-captured">{s.capturedCommand}</div>
              <span>Prepared brief</span>
              <div id="trusted-command-prepared">
                {brief}
              </div>
              <span>Committed outbound action</span>
              <div id="trusted-command-result">{s.authorizedSend}</div>
            </cf-vstack>
          </cf-card>
        </cf-vstack>
      </cf-card>
    ),
  };
});
