import { pattern, type PatternState } from "@commonfabric/pattern-language";

export const Named = pattern((s: PatternState<{ name: string }>) => ({
  name: s.name,
}));

export default Named;
