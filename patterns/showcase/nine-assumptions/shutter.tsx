/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** Stands where a number would be that this person may not read. */

import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";

import { AMOUNT, AMOUNT_NAME } from "./styles.ts";

export const Shutter = pattern(({ name }: PatternState<{ name: string }>) => ({
  [UI]: (
    <div style={AMOUNT}>
      <div style={AMOUNT_NAME}>{name}</div>
      <div
        role="img"
        aria-label="Closed to you"
        style="position:relative;height:34px;margin:2px 0 0;border:2px solid #5b6a62;border-radius:3px;background-color:#b9c5bd"
      >
        <span style="position:absolute;left:0;right:0;top:5px;border-top:2px solid #8c9b91" />
        <span style="position:absolute;left:0;right:0;top:12px;border-top:2px solid #8c9b91" />
        <span style="position:absolute;left:0;right:0;top:19px;border-top:2px solid #8c9b91" />
        <span style="position:absolute;left:42%;right:42%;bottom:3px;height:4px;border-radius:2px;background-color:#47554e" />
      </div>
    </div>
  ),
}));

/** The second shutter. A view can use a component only once. */
export const LeftOver = pattern((s: PatternState<{ name: string }>) => ({
  [UI]: <Shutter name={s.name} />,
}));
