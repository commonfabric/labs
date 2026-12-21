// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Trusted Long Running Job Surface with a signed action for each protected write. */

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
export const TRUSTED_LONG_RUNNING_JOB_SURFACE = "TrustedLongRunningJobSurface";

/** Action signed for `startJob`. */
const AUTHORIZE_LONG_RUNNING_JOB_ACTION = "TrustedAuthorizeLongRunningJob";

/** Action signed for `cancelJob`. */
const CANCEL_LONG_RUNNING_JOB_ACTION = "TrustedCancelLongRunningJob";

/** Inputs and stored results for Trusted Long Running Job Surface. */
export type TrustedLongRunningJobSurfaceInput = {
  /** Job name shown for review. */
  jobName: Default<string, "">;

  /** Job status after the last authorized action. */
  jobStatus: WriteAuthorizedBy<
    Default<string, "">,
    [typeof authorizeTrustedLongRunningJob, typeof cancelTrustedLongRunningJob]
  >;

  /** Snapshot committed by `startJob`. */
  jobAuthorization: TrustedActionWriteWithIntegrity<
    Default<string, "">,
    typeof authorizeTrustedLongRunningJob,
    typeof AUTHORIZE_LONG_RUNNING_JOB_ACTION,
    typeof TRUSTED_LONG_RUNNING_JOB_SURFACE,
    [typeof TRUSTED_LONG_RUNNING_JOB_SURFACE]
  >;

  /** Snapshot committed by `cancelJob`. */
  jobCancellation: TrustedActionWriteWithIntegrity<
    Default<string, "">,
    typeof cancelTrustedLongRunningJob,
    typeof CANCEL_LONG_RUNNING_JOB_ACTION,
    typeof TRUSTED_LONG_RUNNING_JOB_SURFACE,
    [typeof TRUSTED_LONG_RUNNING_JOB_SURFACE]
  >;
};

const editJobName = handler<
  { value: string },
  TrustedLongRunningJobSurfaceInput
>((e, s) => {
  s.jobName = e.value;
});

/** Records the authorization and marks the job as running. */
export const authorizeTrustedLongRunningJob: (
  state: TrustedLongRunningJobSurfaceInput,
) => Verb<Click> = handler<Click, TrustedLongRunningJobSurfaceInput>((_, s) => {
  const nameInput = s.jobName.trim();
  const name = nameInput === "" ? "job" : nameInput;
  s.jobStatus = "Running";
  s.jobAuthorization = `Authorized long-running job: ${name}`;
});

/** Records cancellation and updates the visible status. */
export const cancelTrustedLongRunningJob: (
  state: TrustedLongRunningJobSurfaceInput,
) => Verb<Click> = handler<Click, TrustedLongRunningJobSurfaceInput>((_, s) => {
  const nameInput = s.jobName.trim();
  const name = nameInput === "" ? "job" : nameInput;
  s.jobStatus = "Cancelled";
  s.jobCancellation = `Cancelled long-running job: ${name}`;
});

/** Renders the disclosure and controls for Trusted Long Running Job Surface. */
export const TrustedLongRunningJobSurface = pattern((
  s: PatternState<TrustedLongRunningJobSurfaceInput>,
) => ({
  name: "Trusted Long Running Job Surface",
  startJob: authorizeTrustedLongRunningJob(s),
  cancelJob: cancelTrustedLongRunningJob(s),
  jobStatus: s.jobStatus,
  jobAuthorization: s.jobAuthorization,
  jobCancellation: s.jobCancellation,
  [UI]: (
    <cf-card id="trusted-long-running-job-surface">
      <cf-vstack slot="content" gap="3">
        <h3>Trusted long-running job</h3>
        <cf-card className="trusted-long-running-job-disclosure">
          <cf-vstack slot="content" gap="1">
            <span>
              Keep the job visible and cancelable while the trusted kernel
              authorizes it.
            </span>
          </cf-vstack>
        </cf-card>
        <label>
          <span>Job name</span>
          <input
            id="trusted-job-name"
            aria-label="Job name"
            value={s.jobName}
            onInput={editJobName(s)}
            placeholder="Bulk export"
          />
        </label>
        <cf-hstack gap="2" wrap>
          <cf-button
            data-ui-pattern="TrustedLongRunningJobSurface"
            data-ui-event-integrity="TrustedLongRunningJobSurface"
            data-ui-action="TrustedAuthorizeLongRunningJob"
            discloses={[s.jobName]}
            onClick={authorizeTrustedLongRunningJob(s)}
          >
            Authorize job
          </cf-button>
          <cf-button
            data-ui-pattern="TrustedLongRunningJobSurface"
            data-ui-event-integrity="TrustedLongRunningJobSurface"
            data-ui-action="TrustedCancelLongRunningJob"
            discloses={[s.jobName, s.jobStatus]}
            onClick={cancelTrustedLongRunningJob(s)}
          >
            Cancel job
          </cf-button>
        </cf-hstack>
        <cf-card>
          <cf-vstack slot="content" gap="2">
            <span>Current status</span>
            <div id="trusted-job-status">{s.jobStatus}</div>
            <span>Authorization</span>
            <div id="trusted-job-authorization">{s.jobAuthorization}</div>
            <span>Cancellation</span>
            <div id="trusted-job-cancellation">{s.jobCancellation}</div>
          </cf-vstack>
        </cf-card>
      </cf-vstack>
    </cf-card>
  ),
}));
