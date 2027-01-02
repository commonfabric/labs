/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** Says who leads in a game. It stores nothing and only looks at the game. */

import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";

import { type GameRef } from "./game.tsx";

interface State {
  /** Comes from the tray. */
  name: string;

  /** The tray does not know this input. It is bound in advance. */
  game: GameRef;
}

function verdict(us: number, them: number): string {
  if (us === them) return us === 0 ? "No points yet" : "All square";
  return us > them ? `We lead by ${us - them}` : `They lead by ${them - us}`;
}

export const Leader = pattern((s: PatternState<State>) => ({
  verdict: verdict(s.game.us, s.game.them),
  [UI]: (
    <p
      role="status"
      style="margin:0;text-align:center;font-size:1.25rem;font-weight:600"
    >
      {verdict(s.game.us, s.game.them)}
    </p>
  ),
}));
