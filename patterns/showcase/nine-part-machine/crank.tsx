/**
 * The crank, drawn as eight still pictures. Views cannot rotate anything, so a
 * turn shows three pictures one after the other and stops on the fourth.
 *
 * Each moving picture sits in two elements. The outer one appears after a
 * delay and the inner one disappears 70 milliseconds later, so the picture is
 * visible only in between. The next turn sets both back at once.
 */

import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";

const layer = "position:absolute;left:0px;top:0px;width:190px;height:190px;";

/** Turns this picture's half of the wheel on, `step` pictures in. */
function appear(on: boolean, step: number): string {
  return `${layer}opacity:${on ? 1 : 0};transition:opacity 1ms linear ${
    on ? step * 70 : 0
  }ms`;
}

function vanish(on: boolean, step: number): string {
  return `${layer}opacity:${on ? 0 : 1};transition:opacity 1ms linear ${
    on ? (step + 1) * 70 : 4
  }ms`;
}

/** Counts every turn of the machine; each one moves the handle halfway. */
export const Crank = pattern((s: PatternState<{ turns: number }>) => {
  const down = s.turns % 2 === 1;
  return {
    [UI]: (
      <div style="position:relative;width:190px;height:190px">
        <div style={layer}>
          <svg viewBox="0 0 190 190" width="190" height="190">
            <circle cx="95" cy="98" r="88" fill="#8e1c17" />
            <circle cx="95" cy="95" r="88" fill="#f7efe0" />
            <circle cx="95" cy="95" r="78" fill="#20304a" />
            <circle cx="95" cy="95" r="62" fill="#2c4163" />
            <path
              d="M95 8 v9 M95 173 v9 M8 95 h9 M173 95 h9"
              stroke="#d5352b"
              stroke-width="4"
            />
          </svg>
        </div>
        <div style={appear(!down, 3)}>
          <svg viewBox="0 0 190 190" width="190" height="190">
            <path
              d="M95 95 V37"
              stroke="#ffc629"
              stroke-width="16"
              stroke-linecap="round"
            />
            <circle cx="95" cy="37" r="19" fill="#d5352b" />
            <circle cx="90" cy="31" r="5" fill="#f58b80" />
          </svg>
        </div>
        <div style={appear(down, 0)}>
          <div style={vanish(down, 0)}>
            <svg viewBox="0 0 190 190" width="190" height="190">
              <path
                d="M95 95 L136 54"
                stroke="#ffc629"
                stroke-width="16"
                stroke-linecap="round"
              />
              <circle cx="136" cy="54" r="19" fill="#d5352b" />
            </svg>
          </div>
        </div>
        <div style={appear(down, 1)}>
          <div style={vanish(down, 1)}>
            <svg viewBox="0 0 190 190" width="190" height="190">
              <path
                d="M95 95 H153"
                stroke="#ffc629"
                stroke-width="16"
                stroke-linecap="round"
              />
              <circle cx="153" cy="95" r="19" fill="#d5352b" />
            </svg>
          </div>
        </div>
        <div style={appear(down, 2)}>
          <div style={vanish(down, 2)}>
            <svg viewBox="0 0 190 190" width="190" height="190">
              <path
                d="M95 95 L136 136"
                stroke="#ffc629"
                stroke-width="16"
                stroke-linecap="round"
              />
              <circle cx="136" cy="136" r="19" fill="#d5352b" />
            </svg>
          </div>
        </div>
        <div style={appear(down, 3)}>
          <svg viewBox="0 0 190 190" width="190" height="190">
            <path
              d="M95 95 V153"
              stroke="#ffc629"
              stroke-width="16"
              stroke-linecap="round"
            />
            <circle cx="95" cy="153" r="19" fill="#d5352b" />
            <circle cx="90" cy="147" r="5" fill="#f58b80" />
          </svg>
        </div>
        <div style={appear(!down, 0)}>
          <div style={vanish(!down, 0)}>
            <svg viewBox="0 0 190 190" width="190" height="190">
              <path
                d="M95 95 L54 136"
                stroke="#ffc629"
                stroke-width="16"
                stroke-linecap="round"
              />
              <circle cx="54" cy="136" r="19" fill="#d5352b" />
            </svg>
          </div>
        </div>
        <div style={appear(!down, 1)}>
          <div style={vanish(!down, 1)}>
            <svg viewBox="0 0 190 190" width="190" height="190">
              <path
                d="M95 95 H37"
                stroke="#ffc629"
                stroke-width="16"
                stroke-linecap="round"
              />
              <circle cx="37" cy="95" r="19" fill="#d5352b" />
            </svg>
          </div>
        </div>
        <div style={appear(!down, 2)}>
          <div style={vanish(!down, 2)}>
            <svg viewBox="0 0 190 190" width="190" height="190">
              <path
                d="M95 95 L54 54"
                stroke="#ffc629"
                stroke-width="16"
                stroke-linecap="round"
              />
              <circle cx="54" cy="54" r="19" fill="#d5352b" />
            </svg>
          </div>
        </div>
        <div style={layer}>
          <svg viewBox="0 0 190 190" width="190" height="190">
            <circle cx="95" cy="95" r="17" fill="#f7efe0" />
            <circle cx="95" cy="95" r="7" fill="#20304a" />
          </svg>
        </div>
      </div>
    ),
  };
});
