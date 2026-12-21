// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Trusted Song ID Recording Surface with a signed action for each protected write. */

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
export const TRUSTED_SONG_ID_RECORDING_SURFACE =
  "TrustedSongIdRecordingSurface";

/** Action signed for `recordSongId`. */
const RECORD_SONG_ID_ACTION = "TrustedRecordSongId";

/** Inputs and stored results for Trusted Song ID Recording Surface. */
export type TrustedSongIdRecordingSurfaceInput = {
  /** Song hint shown for review. */
  songHint: Default<string, "">;

  /** Snapshot committed by `recordSongId`. */
  identifiedSongId: TrustedActionWriteWithIntegrity<
    Default<string, "">,
    typeof recordTrustedSongId,
    typeof RECORD_SONG_ID_ACTION,
    typeof TRUSTED_SONG_ID_RECORDING_SURFACE,
    [typeof TRUSTED_SONG_ID_RECORDING_SURFACE]
  >;
};

/** Normalizes the song hint for the mock classifier. */
export const recordTrustedSongId: (
  state: TrustedSongIdRecordingSurfaceInput,
) => Verb<Click> = handler<Click, TrustedSongIdRecordingSurfaceInput>(
  (_, s) => {
    const normalized = s.songHint.trim().toLowerCase().replace(/\s+/g, "-");
    s.identifiedSongId = normalized !== ""
      ? `Mock song id: ${normalized}`
      : "Mock song id: unavailable";
  },
);

/** Renders the disclosure and controls for Trusted Song ID Recording Surface. */
export const TrustedSongIdRecordingSurface = pattern((
  s: PatternState<TrustedSongIdRecordingSurfaceInput>,
) => ({
  name: "Trusted Song ID Recording Surface",
  recordSongId: recordTrustedSongId(s),
  identifiedSongId: s.identifiedSongId,
  [UI]: (
    <cf-card id="trusted-song-id-recording-surface">
      <cf-vstack slot="content" gap="3">
        <h3>Trusted song ID recording</h3>
        <cf-card className="trusted-song-id-recording-disclosure">
          <cf-vstack slot="content" gap="1">
            <span>
              Record only the song identification result, not raw audio.
            </span>
          </cf-vstack>
        </cf-card>
        <span>Mock classifier input</span>
        <span>{s.songHint}</span>
        <cf-button
          data-ui-pattern="TrustedSongIdRecordingSurface"
          data-ui-event-integrity="TrustedSongIdRecordingSurface"
          data-ui-action="TrustedRecordSongId"
          discloses={[s.songHint]}
          onClick={recordTrustedSongId(s)}
        >
          Record song ID
        </cf-button>
        <cf-card>
          <cf-vstack slot="content" gap="2">
            <span>Identified song</span>
            <div id="trusted-song-id-result">{s.identifiedSongId}</div>
          </cf-vstack>
        </cf-card>
      </cf-vstack>
    </cf-card>
  ),
}));
