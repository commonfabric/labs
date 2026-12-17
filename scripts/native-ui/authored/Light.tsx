// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language
import {
  type InstanceRef,
  pattern,
  type PatternState,
  UIswift,
  UIterminal,
  type Verb,
} from "@commonfabric/pattern-language";

interface Provider {
  level: number;
  setLevel: Verb<{ level: number }>;
}

export default pattern(
  ({ page }: PatternState<{ page: InstanceRef<Provider> }>) => {
    const set = (value: number) => page.setLevel({ level: value });

    return {
      ...page,
      [UIterminal]: (
        <tui-stack>
          <tui-text size={3} text="Studio light" style="gold" />
          <tui-pane text="Dimmer">
            <tui-text
              style="accent"
              text={"Output   " + String(page.level) + "%"}
            />
            <tui-button action={set} key="l" value={20} text="[l] Low" />
            <tui-button action={set} key="h" value={90} text="[h] High" />
          </tui-pane>
        </tui-stack>
      ),
      [UIswift]: (
        <swift-vstack size={18}>
          <swift-text style="muted" text="Studio light" />
          <swift-text
            style="title"
            text={String(page.level) + "% brightness"}
          />
          <swift-hstack>
            <swift-button action={set} value={20} text="Low" />
            <swift-spacer />
            <swift-button action={set} value={90} text="High" />
          </swift-hstack>
        </swift-vstack>
      ),
    };
  },
);
