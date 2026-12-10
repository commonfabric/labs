/**
 * Pure text and quotation slice of a FabriChat message row.
 * @jsxImportSource @commonfabric/pattern-language
 * @jsxImportSourceTypes @commonfabric/pattern-language
 */

// Exercise the same public import an external pattern uses.
// deno-lint-ignore cf-package/no-self-import
import {
  type JSX,
  pattern,
  type PerSpace,
  UI,
} from "@commonfabric/pattern-language";

interface Profile {
  name?: string;
}

export interface RepliedMessage {
  sentAt: bigint;
  body: { kind: "text"; text: string } | { kind: "deleted" };
  authorProfile?: Profile;
}

export interface Message extends RepliedMessage {
  editedAt?: bigint;
  replyTo?: {
    /** The room root row reference, compared by row identity (LANG-10). */
    thread?: RepliedMessage;
    quotes?: RepliedMessage;
    shownIn: "main" | "thread" | "both";
  };
}

interface MessageRowInput {
  message: Message;
  inThread: boolean;
  replies: number;
}

interface MessageRowOutput {
  [UI]: JSX.Element;
  deleted: boolean;
  obliterated: boolean;
  edited: boolean;
  text: string;
  quote: string;
  inThreadMarker: boolean;
  threadLink: boolean;
  threadLabel: string;
}

function bodyText(message: RepliedMessage | undefined): string {
  if (message === undefined) return "";
  if (message.body.kind === "text") return message.body.text;
  return message.authorProfile === undefined
    ? "This message was removed."
    : "This message was deleted.";
}

export const MessageRow = pattern<MessageRowInput, MessageRowOutput>(
  ({ message, inThread, replies }) => {
    const deleted = message.body.kind === "deleted";
    const reply = message.replyTo;
    const text = bodyText(message);
    const quote = reply === undefined ? "" : bodyText(reply.quotes);
    return {
      [UI]: (
        <article>
          {quote === "" ? undefined : <blockquote>{quote}</blockquote>}
          <p>{text}</p>
        </article>
      ),
      deleted,
      obliterated: deleted && message.authorProfile === undefined,
      edited: !deleted && message.editedAt !== undefined,
      text,
      quote,
      inThreadMarker: !inThread && reply !== undefined &&
        reply.thread !== undefined,
      threadLink: !inThread && replies > 0,
      threadLabel: replies === 1 ? "1 reply" : `${replies} replies`,
    };
  },
);

interface RoomInput {
  messages: PerSpace<Message[]>;
}

interface Thread {
  root: Message;
  replyCount: number;
  latestReplyAt: bigint;
  messages: Message[];
  hasOlder: boolean;
}

interface RoomListOutput {
  [UI]: JSX.Element;
  count: number;
  latest: { messages: Message[]; hasOlder: boolean };
  threads: Thread[];
  legacyReplies: number;
}

const maxWindowCount = 100;

export default pattern<RoomInput, RoomListOutput>(({ messages }) => {
  const inMain = messages.filter((message) => {
    const reply = message.replyTo;
    return reply === undefined || reply.shownIn !== "thread";
  });
  const repliesByRoot = new Map<RepliedMessage, Message[]>();
  for (const message of messages) {
    const reply = message.replyTo;
    if (reply === undefined || reply.thread === undefined) continue;
    const existing = repliesByRoot.get(reply.thread);
    if (existing === undefined) repliesByRoot.set(reply.thread, [message]);
    else existing.push(message);
  }
  const threads = inMain.flatMap((root) => {
    const replies = repliesByRoot.get(root) ?? [];
    const latestReplyAt = replies.reduce<bigint | undefined>(
      (latest, reply) =>
        latest === undefined || reply.sentAt > latest ? reply.sentAt : latest,
      undefined,
    );
    return latestReplyAt === undefined ? [] : [{
      root,
      replyCount: replies.length,
      latestReplyAt,
      messages: [root, ...replies.slice(-maxWindowCount)],
      hasOlder: replies.length > maxWindowCount,
    }];
  });
  const legacyReplies = messages.filter((message) => {
    const reply = message.replyTo;
    return reply !== undefined && reply.thread === undefined &&
      reply.quotes === undefined;
  }).length;
  const latest = inMain.slice(-maxWindowCount);
  const threadsByRoot = new Map(threads.map((thread) => [thread.root, thread]));
  return {
    [UI]: (
      <section>
        {latest.map((message) => {
          const thread = threadsByRoot.get(message);
          return (
            <MessageRow
              message={message}
              inThread={false}
              replies={thread === undefined ? 0 : thread.replyCount}
            />
          );
        })}
      </section>
    ),
    count: messages.length,
    latest: {
      messages: latest,
      hasOlder: inMain.length > maxWindowCount,
    },
    threads,
    legacyReplies,
  };
});
