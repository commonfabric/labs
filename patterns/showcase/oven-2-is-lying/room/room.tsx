/**
 * The bakery at 5:35, drawn in ten sheets that lie on top of each other. One
 * drawing can hold only so many shapes.
 */

import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";

import { SHEET } from "../look.ts";
import { Corners } from "./corner.tsx";
import { Front } from "./front.tsx";
import { Hanging } from "./hanging.tsx";
import { OvenOne } from "./oven1.tsx";
import { OvenTwo } from "./oven2.tsx";
import { Proofer } from "./proofer.tsx";
import { Table } from "./table.tsx";
import { Tabletop } from "./tabletop.tsx";
import { OvenTools } from "./tools.tsx";
import { Walls } from "./walls.tsx";

/** The whole drawing, 2200 units wide and 1000 units high. */
// deno-lint-ignore ban-types -- The drawing takes no input.
export const Room = pattern((_: PatternState<{}>) => ({
  [UI]: (
    <div
      role="img"
      aria-label="Drawing of a bakery: a window and a bread trolley, two ovens under a hood, a proofer, a long table under a whiteboard, a red mixer and the door of the cold room."
      style={SHEET}
    >
      <div style={SHEET}>
        <Walls />
      </div>
      <div style={SHEET}>
        <Hanging />
      </div>
      <div style={SHEET}>
        <OvenOne />
      </div>
      <div style={SHEET}>
        <OvenTwo />
      </div>
      <div style={SHEET}>
        <OvenTools />
      </div>
      <div style={SHEET}>
        <Proofer />
      </div>
      <div style={SHEET}>
        <Table />
      </div>
      <div style={SHEET}>
        <Tabletop />
      </div>
      <div style={SHEET}>
        <Corners />
      </div>
      <div style={SHEET}>
        <Front />
      </div>
    </div>
  ),
}));
