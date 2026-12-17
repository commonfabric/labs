// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language
import {
  type InstanceRef,
  pattern,
  type PatternState,
  UIgpu,
  UIswift,
  UIterminal,
  type Verb,
} from "@commonfabric/pattern-language";

// The public contract names the nested slots that describe returns by position.
interface Summary {
  author: string;
  count: number;
  number: number;
  title: string;
}
interface Reply {
  author: string;
  continuation: string[];
  posted: number;
  text: string;
  topic: RowRef;
}
interface Article {
  activity: number;
  author: string;
  body: string;
  continuation: string[];
  filed: number;
  number: number;
  title: string;
}
interface Detail {
  links: unknown;
  mentions: unknown;
  replies: { address: RowRef; value: Reply }[];
  revision: number;
  threads: { address: RowRef; value: Article }[];
}
interface Provider {
  activity: Summary[];
  revision: number;
  detail: (page: { number: number; start: number }) => Detail;
  update: Verb<
    {
      author: string;
      body: boolean;
      continuation: string[];
      text: string;
      topic: RowRef;
    }
  >;
  comment: Verb<
    {
      rows: {
        author: string;
        continuation: string[];
        removed: boolean;
        text: string;
        topic: RowRef;
      }[];
    }
  >;
}
interface View {
  continuation: string[];
  author: string;
  body: string;
  items: Summary[];
  replies: {
    value: { author: string; continuation: string[]; text: string };
  }[];
  selected: number;
  title: string;
}

export default pattern(
  ({ page }: PatternState<{ page: InstanceRef<Provider> }>) => {
    const items = page.activity.slice(0, 50);
    const selected = cursor(items[0].number);
    const detail = page.detail({ number: selected, start: 0 });
    const topic = detail.threads[0];
    const rename = (text: string) =>
      page.update({
        author: viewer,
        body: false,
        continuation: [],
        text,
        topic: topic.address,
      });
    const post = (text: string) =>
      page.comment({
        rows: [{
          author: viewer,
          continuation: [],
          removed: false,
          text,
          topic: topic.address,
        }],
      });
    const view: View = {
      items,
      selected,
      replies: detail.replies,
      title: topic.value.title,
      author: topic.value.author,
      body: topic.value.body,
      continuation: topic.value.continuation,
    };
    return {
      ...page,
      [UIterminal]: (
        <tui-stack>
          <tui-text
            size={2}
            style="accent"
            text={"Topics" + "   /   activity      ·      rev " +
              String(page.revision)}
          />
          <tui-split>
            <tui-pane size={35} text="Threads">
              {view.items.map((item) => (
                <tui-button
                  action={select}
                  value={item.number}
                  key={String(item.number)}
                  style={item.number === view.selected ? "active" : "plain"}
                  text={"#" + String(item.number) + "  " + item.title +
                    "\n    " + item.author + "  ·  " + (item.count === 1
                      ? "1 reply"
                      : String(item.count) + " replies")}
                />
              ))}
            </tui-pane>
            <tui-pane text="Discussion">
              <tui-text style="gold" text={view.title} />
              <tui-text
                text={view.author + "  /  " + view.body +
                  view.continuation.join("")}
              />
              {view.replies.map((r) => (
                <tui-text
                  style="accent"
                  text={r.value.author + " > " + r.value.text +
                    r.value.continuation.join("")}
                />
              ))}
            </tui-pane>
          </tui-split>
          <tui-input
            size={2}
            style="gold"
            action={post}
            value={view.selected}
            key="c"
            text="[c] Reply    [1–3] Open    Live    [PgUp/Dn] Scroll    [q] Quit"
          />
        </tui-stack>
      ),
      [UIswift]: (
        <swift-scroll>
          <swift-vstack size={16}>
            <swift-hstack>
              <swift-text
                style="accent"
                text={"Topics" + "   /   #" + String(view.selected)}
              />
              <swift-spacer />
              <swift-text
                style="muted"
                text={"Live · " + String(page.revision)}
              />
            </swift-hstack>
            <swift-text style="title" text={view.title} />
            <swift-text style="muted" text={"Started by " + view.author} />
            <swift-text text={view.body + view.continuation.join("")} />
            <swift-divider />
            <swift-text
              style="headline"
              text={view.replies.length === 1
                ? "1 reply"
                : String(view.replies.length) + " replies"}
            />
            {view.replies.map((reply) => (
              <swift-vstack size={5} style="card">
                <swift-text style="accent" text={reply.value.author} />
                <swift-text
                  text={reply.value.text + reply.value.continuation.join("")}
                />
              </swift-vstack>
            ))}
            <swift-field
              action={post}
              value={view.selected}
              text="Write a reply…"
            />
            <swift-divider />
            <swift-text style="muted" text="Other discussions" />
            {view.items.filter((item) => item.number !== view.selected).map((
              item,
            ) => (
              <swift-button
                text={item.title + "  ›"}
                action={select}
                value={item.number}
              />
            ))}
          </swift-vstack>
        </swift-scroll>
      ),
      [UIgpu]: (
        <gpu-scene
          style={bundle("design.json")}
          text="Topics · Constellations"
          value={page.revision}
        >
          <gpu-group style="atlas">
            <gpu-surface style="sky" text="Explore discussions">
              {view.items.map((item) => (
                <gpu-point
                  action={select}
                  value={item.number}
                  size={item.count}
                  style={item.number === view.selected ? "active" : "normal"}
                  text={item.title}
                  key={"top/" + String(item.number) + " · " + (item.count === 1
                    ? "1 reply"
                    : String(item.count) + " replies")}
                />
              ))}
            </gpu-surface>
            <gpu-group style="brand">
              <gpu-text style="mark" text="✧" />
              <gpu-heading style="wordmark" text="Topics" />
              <gpu-text style="edition" text="Constellations" />
            </gpu-group>
            <gpu-browser
              style="finder"
              text="Find by title or number"
              key="top/"
              size={7}
              value={view.selected}
            />
            <gpu-group style="tools">
              <gpu-button
                key="pause"
                text="Pause motion"
                style="Resume motion"
              />
              <gpu-button key="home" text="Reset view" />
              <gpu-button key="minus" text="Zoom out" />
              <gpu-button key="plus" text="Zoom in" />
            </gpu-group>
            <gpu-group style="legend">
              <gpu-text
                style="main"
                text="Select a star to read"
              />
              <gpu-text style="moon" text="Orbiting lights are replies" />
            </gpu-group>
          </gpu-group>
          <gpu-group style="sheet">
            <gpu-group style="band">
              <gpu-text
                style="folio"
                text={"top/" + String(view.selected)}
              />
              <gpu-status
                style="signal"
                text="Local copy · edits stay here"
              />
            </gpu-group>
            <gpu-group style="scroll">
              <gpu-heading
                style="title"
                text={view.title}
                action={rename}
                value={view.selected}
                key="Rename locally"
                size={96}
              />
              <gpu-text style="byline" text={view.author} />
              <gpu-group style="lead">
                <gpu-text style="run" text={view.body} />
                {view.continuation.map((part) => (
                  <gpu-text style="run" text={part} />
                ))}
              </gpu-group>
              <gpu-text
                style="divider"
                text={view.replies.length === 128
                  ? "First 128 replies"
                  : view.replies.length === 1
                  ? "1 reply"
                  : String(view.replies.length) + " replies"}
              />
              {view.replies.map((r) => (
                <gpu-group style="entry">
                  <gpu-text style="who" text={r.value.author} />
                  <gpu-group style="copy">
                    <gpu-text style="run" text={r.value.text} />
                    {r.value.continuation.map((part) => (
                      <gpu-text style="run" text={part} />
                    ))}
                  </gpu-group>
                </gpu-group>
              ))}
            </gpu-group>
            <gpu-input
              action={post}
              value={view.selected}
              style="answer"
              text="Write a local reply…"
              key="Reply locally"
            />
          </gpu-group>
        </gpu-scene>
      ),
    };
  },
);
