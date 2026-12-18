/** Firebreak Commons stores shared edits separately from viewer settings. */

import {
  type Default,
  guest,
  handler,
  pattern,
  type PatternState,
  type PerSpace,
  type PerUser,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

import type { Contract, Intent } from "./contract.ts";

/** Shared rows and scoped preferences projected into the frame. */
interface State {
  actions: PerSpace<Default<Intent[], []>>;
  name: PerUser<Default<string, "Commons crew">>;
  color: PerUser<Default<string, "amber">>;
  tool: PerUser<Default<string, "water">>;
}

const Frame = guest<Contract>({
  document: "./guest.html",
  script: "./guest.js",
});

const act = handler<
  { id: string; turn: number; type: string; tileId: string },
  State
>((e, s, { issuer }) => {
  if (
    e.type !== "water" && e.type !== "firebreak" && e.type !== "evacuate" &&
    e.type !== "advance-turn"
  ) throw new Error("Unknown tool.");
  if (e.id.trim() === "" || e.turn % 1 !== 0 || e.turn < 1 || e.turn > 12) {
    throw new Error("Choose an action ID and a turn from 1 to 12.");
  }
  if (
    e.type === "advance-turn"
      ? e.tileId !== ""
      : !/^tile-[0-8]-[0-6]$/.test(e.tileId)
  ) {
    throw new Error("Choose a tile on the board only for crew actions.");
  }
  if (s.actions.some((a) => a.id === e.id)) return;
  s.actions.push({
    id: e.id,
    actorId: issuer,
    turn: e.turn,
    type: e.type,
    tileId: e.tileId,
  });
});

const crew = handler<{ name: string; color: string; tool: string }, State>(
  (e, s) => {
    if (e.tool !== "firebreak" && e.tool !== "water" && e.tool !== "evacuate") {
      throw new Error("Unknown tool.");
    }
    if (
      e.color !== "amber" && e.color !== "blue" && e.color !== "mint" &&
      e.color !== "violet"
    ) throw new Error("Unknown color.");
    if (e.name.trim() === "") throw new Error("Name the crew.");
    s.name = e.name.trim();
    s.color = e.color;
    s.tool = e.tool;
  },
);

/** Binds the same actions for browser and native clients. */
export default pattern((s: PatternState<State>) => ({
  actions: s.actions,
  name: s.name,
  color: s.color,
  tool: s.tool,
  act: act(s),
  crew: crew(s),
  [TITLE]: "Firebreak Commons",
  [UI]: (
    <Frame
      actions={s.actions}
      name={s.name}
      color={s.color}
      tool={s.tool}
      self
      onAct={act(s)}
      onCrew={crew(s)}
    />
  ),
}));
