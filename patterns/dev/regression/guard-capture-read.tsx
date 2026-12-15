// PATTERN TIER: fixture — scaffolding that pins a bug or drives the
// runtime. Do not copy from this file. Tiers: patterns/README.md
/** Reads a captured number under scoped, object and text guards. */

import {
  type Default,
  pattern,
  type PatternState,
  type PerSession,
} from "@commonfabric/pattern-language";

type State = {
  other?: number;
  enabled: PerSession<Default<boolean, true>>;
  text?: string;
};

export default pattern((s: PatternState<State>) => {
  const scoped = s.enabled && s.other === 1;
  const loose = { ok: true };
  const record: { a: number } | undefined = { a: 1 };
  return {
    scopedAnd: scoped && s.other !== undefined ? 1 : 2,
    looseNot: !loose && s.other !== undefined ? 1 : 2,
    textCondition: s.text ? s.other ?? 0 : 2,
    recordIf: record ? s.other ?? 0 : 0,
  };
});
