import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";

export default pattern((_: PatternState<{ title?: string }>) => ({
  [UI]: <div style="animation:spin 2s linear infinite">handle</div>,
}));
