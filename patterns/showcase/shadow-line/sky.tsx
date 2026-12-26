/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * The sky over one watcher: the moon crosses the sun, and it gets dark. In a
 * rehearsal it follows the calculated times, so that people see when to press.
 */

import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";

interface Props {
  /** The moon's distance from the middle of the sun, in pixels. */
  left: number;
  /** In how many seconds the moon goes there. */
  over: number;
  /** The styles that let the night come, and let it go again. */
  night: string;
  day: string;
  cloud: boolean;
  /** Whose sky it is, when it gets dark there, and what they said. */
  who: string;
  when: string;
  words: string;
}

export const Sky = pattern((s: PatternState<Props>) => ({
  [UI]: (
    <div style="position:relative;overflow:hidden;height:330px;margin:16px 0 2px;background-color:#8ec9e0">
      <span style="position:absolute;left:calc(50% - 75px);top:70px;width:150px;height:150px;border-radius:50%;background-color:#ffc83d" />
      <span
        style={`position:absolute;left:calc(50% - 77px + ${s.left}px);top:68px;width:154px;height:154px;border-radius:50%;background-color:#8ec9e0;transition:left ${s.over}s linear`}
      />
      <div style={`position:absolute;left:0;right:0;top:0;bottom:0;${s.day}`}>
        <div
          style={`position:absolute;left:0;right:0;top:0;bottom:0;background-color:#10163a;${s.night}`}
        >
          <span style="position:absolute;left:0;right:0;bottom:0;height:34px;background-color:#e8743b" />
          <span style="position:absolute;left:calc(50% - 160px);top:-15px;width:320px;height:320px">
            <svg viewBox="0 0 320 320" width="320" height="320">
              <path
                d="M2 160 A158 112 0 1 0 318 160 A158 112 0 1 0 2 160 Z"
                fill="#212648"
              />
              <path
                d="M48 160 A112 140 0 1 0 272 160 A112 140 0 1 0 48 160 Z"
                fill="#2a3052"
              />
              <path
                d="M32 160 A128 98 0 1 0 288 160 A128 98 0 1 0 32 160 Z"
                fill="#464b69"
              />
              <path
                d="M63 160 A97 106 0 1 0 257 160 A97 106 0 1 0 63 160 Z"
                fill="#5d6280"
              />
              <circle cx="160" cy="160" r="92" fill="#aeb0bc" />
              <circle cx="160" cy="160" r="82" fill="#ffffff" />
              <circle cx="160" cy="160" r="76" fill="#05081c" />
              <circle cx="302" cy="246" r="4" fill="#ffffff" />
              <circle cx="24" cy="46" r="2" fill="#ffffff" />
            </svg>
          </span>
        </div>
      </div>
      {s.cloud && (
        <span style="position:absolute;left:0;right:0;top:0;bottom:0;background-color:#8d95a3b8" />
      )}
      <div style="position:absolute;left:0;bottom:0;max-width:360px;box-sizing:border-box;padding:14px 18px;background-color:#ffffff">
        <p style="margin:0;font-size:19px;line-height:27px;font-weight:700">
          {s.who}
        </p>
        <p style="margin:2px 0 0">{s.when}</p>
        {s.words !== "" && (
          <p style="margin:6px 0 0;font-size:19px;line-height:27px">
            “{s.words}”
          </p>
        )}
      </div>
    </div>
  ),
}));
