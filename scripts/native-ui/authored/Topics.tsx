/** @jsxImportSource @commonfabric/native-ui */
import { cursor, select, windowOf } from "@commonfabric/native-ui/jsx-runtime";
import {
  type InstanceRef,
  pattern,
  type PatternState,
  type RowRef,
  UIandroid,
  UIgpu,
  UIswift,
  UIterminal,
  type Verb,
} from "@commonfabric/pattern-language";

import { constellation } from "./Constellation.tsx";

// The host fills this display name at activation. The signed session
// establishes the principal independently of this text.
declare const viewer: string;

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
  stars: Summary[];
  replies: {
    value: { author: string; continuation: string[]; text: string };
  }[];
  selected: number;
  title: string;
}

export default pattern(
  ({ page }: PatternState<{ page: InstanceRef<Provider> }>) => {
    const items = page.activity.slice(0, 512);
    const selected = cursor(items[0].number);
    const stars = windowOf(items, "number", selected, 7);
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
      stars,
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
            <tui-pane
              size={35}
              style="list"
              text={"Threads · " + String(view.items.length)}
            >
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
              {view.continuation.map((part) => <tui-text text={part} />)}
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
            text="[↑↓] Browse   [Enter] Open   [#] Number   [c] Reply   [PgUp/Dn] Read   [q] Quit"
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
                text={"Revision · " + String(page.revision)}
              />
            </swift-hstack>
            <swift-picker
              text={"Browse " + String(view.items.length) + " discussions"}
            >
              {view.items.map((item) => (
                <swift-button
                  text={item.title + "  ›"}
                  action={select}
                  value={item.number}
                />
              ))}
            </swift-picker>
            {constellation(view)}
            <swift-text style="title" text={view.title} />
            <swift-text style="muted" text={"Started by " + view.author} />
            <swift-text text={view.body} />
            {view.continuation.map((part) => <swift-text text={part} />)}
            <swift-divider />
            <swift-text
              style="headline"
              text={view.replies.length === 128
                ? "First 128 replies"
                : view.replies.length === 1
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
            <web-view key="original" size={340} text="Open original web view" />
          </swift-vstack>
        </swift-scroll>
      ),
      [UIandroid]: (
        <android-column text="Topics">
          <android-picker
            text={"Browse " + String(view.items.length) + " discussions"}
          >
            {view.items.map((item) => (
              <android-button
                action={select}
                value={item.number}
                text={"#" + String(item.number) + "  " + item.title}
              />
            ))}
          </android-picker>
          <android-title text={view.title} />
          <android-text
            style="accent"
            text={"#" + String(view.selected) + "   ·   " + view.author}
          />
          <android-text text={view.body} />
          {view.continuation.map((part) => <android-text text={part} />)}
          <android-text
            style="accent"
            text={view.replies.length === 128
              ? "First 128 replies"
              : "Replies · " + String(view.replies.length)}
          />
          {view.replies.map((reply) => (
            <android-column style="card">
              <android-text style="accent" text={reply.value.author} />
              <android-text
                text={reply.value.text + reply.value.continuation.join("")}
              />
            </android-column>
          ))}
          <android-input
            action={post}
            value={view.selected}
            text="Write a reply…"
          />
          <web-view key="original" size={340} text="Open original web view" />
        </android-column>
      ),
      [UIgpu]: constellation(view),
      webPanel: (
        <web-page
          style="split"
          text="Topics · Constellations"
          value={page.revision}
        >
          <web-group style="atlas">
            {constellation(view)}
            <web-group style="brand">
              <web-text style="mark" text="✧" />
              <web-heading style="wordmark" text="Topics" />
              <web-text style="edition" text="Constellations" />
            </web-group>
            <web-browser
              style="finder"
              text="Find by title or number"
              key="top/"
              size={7}
              value={view.selected}
            />
            <web-group style="tools">
              <web-link key="card" text="Card" />
              <web-link key="scene" text="Expand" />
              <web-button
                key="pause"
                text="Pause motion"
                style="Resume motion"
              />
              <web-button key="home" text="Reset view" />
              <web-button key="minus" text="Zoom out" />
              <web-button key="plus" text="Zoom in" />
            </web-group>
            <web-group style="legend">
              <web-text
                style="main"
                text="Select a star to read"
              />
              <web-text style="moon" text="Orbiting lights are replies" />
            </web-group>
          </web-group>
          <web-group style="sheet">
            <web-group style="band">
              <web-text
                style="folio"
                text={"top/" + String(view.selected)}
              />
              <web-status
                style="signal"
                text="Local copy · edits stay here"
              />
            </web-group>
            <web-group style="scroll">
              <web-heading
                style="title"
                text={view.title}
                action={rename}
                value={view.selected}
                key="Rename locally"
                size={96}
              />
              <web-text style="byline" text={view.author} />
              <web-group style="lead">
                <web-text style="run" text={view.body} />
                {view.continuation.map((part) => (
                  <web-text style="run" text={part} />
                ))}
              </web-group>
              <web-text
                style="divider"
                text={view.replies.length === 128
                  ? "First 128 replies"
                  : view.replies.length === 1
                  ? "1 reply"
                  : String(view.replies.length) + " replies"}
              />
              {view.replies.map((r) => (
                <web-group style="entry">
                  <web-text style="who" text={r.value.author} />
                  <web-group style="copy">
                    <web-text style="run" text={r.value.text} />
                    {r.value.continuation.map((part) => (
                      <web-text style="run" text={part} />
                    ))}
                  </web-group>
                </web-group>
              ))}
            </web-group>
            <web-input
              action={post}
              value={view.selected}
              style="answer"
              text="Write a local reply…"
              key="Reply locally"
            />
          </web-group>
        </web-page>
      ),
    };
  },
);
