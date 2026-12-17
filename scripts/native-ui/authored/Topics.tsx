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
      body: topic.value.body + topic.value.continuation.join(""),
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
              <tui-text text={view.author + "  /  " + view.body} />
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
            <swift-text text={view.body} />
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
    };
  },
);
