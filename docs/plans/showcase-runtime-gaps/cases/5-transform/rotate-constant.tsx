import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";

export default pattern((_: PatternState<{ title?: string }>) => ({
  [UI]: <div style="transform:rotate(45deg)">handle</div>,
}));
