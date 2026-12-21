/** @jsxImportSource @commonfabric/native-ui */
import {
  type InstanceRef,
  pattern,
  type PatternState,
  UIandroid,
  UIswift,
  UIterminal,
  type Verb,
} from "@commonfabric/pattern-language";

interface Provider {
  level: number;
  locked: boolean;
  lock: Verb<void>;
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
          <tui-button
            data-ui-pattern="LockLight"
            data-ui-action="Lock"
            data-ui-event-integrity="LockLight"
            onClick={page.lock}
            disabled={page.locked}
            min={0}
            max={100}
            title="Studio light"
            disclosure={"Keep " + String(page.level) + "% until restart"}
            completed={"Locked at " + String(page.level) + "%"}
            key="k"
            text="[k] Lock"
          />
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
          <swift-button
            data-ui-pattern="LockLight"
            data-ui-action="Lock"
            data-ui-event-integrity="LockLight"
            onClick={page.lock}
            disabled={page.locked}
            min={0}
            max={100}
            title="Studio light"
            disclosure={"Keep " + String(page.level) + "% until restart"}
            completed={"Locked at " + String(page.level) + "%"}
            key=""
            text="Lock brightness"
          />
        </swift-vstack>
      ),
      [UIandroid]: (
        <android-column text="Studio light">
          <android-title text={String(page.level) + "% brightness"} />
          <android-button action={set} value={20} text="Low" />
          <android-button action={set} value={90} text="High" />
          <android-button
            data-ui-pattern="LockLight"
            data-ui-action="Lock"
            data-ui-event-integrity="LockLight"
            onClick={page.lock}
            disabled={page.locked}
            min={0}
            max={100}
            title="Studio light"
            disclosure={"Keep " + String(page.level) + "% until restart"}
            completed={"Locked at " + String(page.level) + "%"}
            key=""
            text="Lock this level"
          />
        </android-column>
      ),
      webPanel: (
        <web-stack>
          <web-text text={"Studio light · " + String(page.level) + "%"} />
          <web-button action={set} value={20} text="Low" />
          <web-button action={set} value={90} text="High" />
          <web-button
            data-ui-pattern="LockLight"
            data-ui-action="Lock"
            data-ui-event-integrity="LockLight"
            onClick={page.lock}
            disabled={page.locked}
            min={0}
            max={100}
            title="Studio light"
            disclosure={"Keep " + String(page.level) + "% until restart"}
            completed={"Locked at " + String(page.level) + "%"}
            key=""
            text="Lock this light"
          />
        </web-stack>
      ),
    };
  },
);
