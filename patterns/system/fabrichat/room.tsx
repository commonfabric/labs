// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Projects the messages already visible to a room's readers. */

import {
  handler,
  pattern,
  type PatternState,
  type PerUser,
  UI,
} from "@commonfabric/pattern-language";

import type { EditorSlot } from "./adapter.tsx";
import { isInMain, isRoot } from "./logic.ts";
import { bodyText, threadTitleOf } from "./message-row.tsx";
import { commitWindow, type RoomRecords } from "./room-records.tsx";
import type { VisibleMessage } from "./schemas.tsx";

interface Input extends RoomRecords {
  editor?: EditorSlot;
  thread?: PerUser<VisibleMessage>;
}

/** Follows a reply shown in both places to the thread it belongs to. */
const followThread = handler<
  { reply: VisibleMessage },
  Pick<Input, "thread" | "messages">
>(({ reply }, s) => {
  if (
    !s.messages.includes(reply) || reply.replyTo === undefined ||
    reply.replyTo.shownIn !== "both"
  ) throw new Error("Expected a reply in both views.");
  const key = reply.replyTo.thread;
  const root = s.messages.find((m) => m.key === key);
  if (root === undefined || !isRoot(root.replyTo)) {
    throw new Error("Invalid thread root.");
  }
  s.thread = root;
});

/** A message that joins another thread cannot root its own. */
const openThread = handler<
  { root: VisibleMessage },
  Pick<Input, "thread" | "messages">
>(({ root }, s) => {
  if (!s.messages.includes(root) || !isRoot(root.replyTo)) {
    throw new Error("Invalid thread root.");
  }
  s.thread = root;
});

const closeThread = handler<void, Pick<Input, "thread">>((_, s) => {
  s.thread = undefined;
});

/** Lists conversation and thread rows with a separate window set per session. */
export const Room = pattern((s: PatternState<Input>) => {
  const main = s.messages.filter((m) => isInMain(m.replyTo));
  const root = s.thread;
  const roots = s.messages.filter((m) => m === root);
  const tail = s.messages.filter((m) =>
    root !== undefined && m.replyTo !== undefined &&
    m.replyTo.thread === root.key
  ).slice(-100);
  const thread = roots.concat(tail);
  const legacyReplies = s.messages.filter((m) =>
    m.replyTo !== undefined && m.replyTo.thread === undefined &&
    m.replyTo.quotes === undefined
  ).length;
  const display: string = legacyReplies > 0 ? "block" : "none";
  const prefix: string = legacyReplies === 1
    ? " message here was"
    : " messages here were";
  const warning = String(legacyReplies) + prefix +
    " sent with an earlier FabriChat. Each is shown without what it replied to, and one sent only to a thread isn't shown.";
  const open = openThread(s);
  const follow = followThread(s);
  const counts = new Map<string, number>();
  const latest = new Map<string, number>();
  for (const item of s.messages) {
    const root = item.replyTo === undefined ? undefined : item.replyTo.thread;
    if (root !== undefined) {
      counts.set(root, (counts.get(root) ?? 0) + 1);
      const known = latest.get(root) ?? item.sentAt;
      latest.set(root, item.sentAt > known ? item.sentAt : known);
    }
  }
  return {
    places: s.messages.map((item) => ({
      key: item.key,
      inMain: isInMain(item.replyTo),
      replies: counts.get(item.key) ?? 0,
      latestReplyAt: latest.get(item.key),
      thread: item.replyTo === undefined ? undefined : item.replyTo.thread,
    })),

    messages: s.messages,
    count: s.messages.length,
    oldestAt: s.messages.at(0)?.sentAt,
    newestAt: s.messages.at(-1)?.sentAt,
    latest: main.slice(-100).map((m) => ({
      body: bodyText(m.body, m.tombstone),
      key: m.key,
    })),
    hasOlder: main.length > 100,
    legacyReplies,
    display,
    warning,
    threads: main.filter((m) =>
      (counts.get(m.key) ?? 0) > 0
    ).map((m) => ({
      key: m.key,
      title: threadTitleOf(m.threadTitle, m.body, m.tombstone),
      replyCount: counts.get(m.key) ?? 0,
      latestReplyAt: latest.get(m.key),
    })),
    thread: thread.map((m) => ({
      key: m.key,
      body: bodyText(m.body, m.tombstone),
    })),
    openThread: open,
    followThread: follow,
    closeThread: closeThread(s),
    windows: s.windows.map((w) => ({
      windowId: w.windowId,
      requestId: w.requestId,
      root: w.root?.key,
      hasOlder: w.hasOlder,
      hasNewer: w.hasNewer,
      messages: w.messages.map((m) => ({
        body: bodyText(m.body, m.tombstone),
        key: m.key,
      })),
    })),
    window: commitWindow(s),
    [UI]: (
      <section>
        {s.editor && <s.editor label="Message" />}
        <p style={{ display }}>{warning}</p>
        {main.slice(-100).map((m) => (
          <article>
            <p>{bodyText(m.body, m.tombstone)}</p>
            {m.replyTo !== undefined && m.replyTo.thread !== undefined && (
              <button
                type="button"
                onClick={() => follow({ reply: m })}
              >
                In a thread
              </button>
            )}
            {(counts.get(m.key) ?? 0) > 0 && (
              <span>
                {counts.get(m.key) ?? 0}{" "}
                {(counts.get(m.key) ?? 0) === 1 ? "reply" : "replies"}
              </span>
            )}
            {isRoot(m.replyTo) && (
              <button
                type="button"
                onClick={() => open({ root: m })}
              >
                Thread · {threadTitleOf(m.threadTitle, m.body, m.tombstone)}
              </button>
            )}
          </article>
        ))}
        {root !== undefined && (
          <aside>
            <h3>
              {threadTitleOf(root.threadTitle, root.body, root.tombstone)}
            </h3>
            <button type="button" onClick={closeThread(s)}>Close thread</button>
            {thread.map((m) => (
              <article>{bodyText(m.body, m.tombstone)}</article>
            ))}
          </aside>
        )}
      </section>
    ),
  };
});
