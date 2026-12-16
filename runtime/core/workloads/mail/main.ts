/** A mirror of a mail connector's store: one row for each message. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSpace,
  type PerUser,
  searchText,
} from "@commonfabric/pattern-language";

interface Message {
  key: string;
  conversation: string;
  sender: string;
  subject: string;
  snippet: string;
  body: string;
  sentAt: number;
  fromMe: boolean;
}

/** One record as the connector states it. A value in an event, not a row. */
interface Incoming {
  key: string;
  conversation: string;
  sender: string;
  subject: string;
  snippet: string;
  body: string;
  sentAt: number;
  fromMe: boolean;
}

interface MirrorInput {
  messages: PerSpace<Default<Message[], []>>;
  ingested: PerSpace<Default<number, 0>>;
  selected: PerUser<Default<string, "">>;
  query: PerUser<Default<string, "">>;
}

/** Backfill: the caller states that no key in the batch is stored yet. */
const append = handler<
  { batch: Incoming[] },
  Pick<MirrorInput, "messages" | "ingested">
>(({ batch }, state) => {
  for (const row of batch) {
    state.messages.push({
      key: row.key,
      conversation: row.conversation,
      sender: row.sender,
      subject: row.subject,
      snippet: row.snippet,
      body: row.body,
      sentAt: row.sentAt,
      fromMe: row.fromMe,
    });
  }
  state.ingested = state.ingested + batch.length;
});

/** Keeping current: a stored key is updated in place, a new one is added. */
const upsert = handler<
  { batch: Incoming[] },
  Pick<MirrorInput, "messages" | "ingested">
>(({ batch }, state) => {
  let added = 0;
  for (const row of batch) {
    const stored = state.messages.find((m) => m.key === row.key);
    if (stored === undefined) {
      state.messages.push({
        key: row.key,
        conversation: row.conversation,
        sender: row.sender,
        subject: row.subject,
        snippet: row.snippet,
        body: row.body,
        sentAt: row.sentAt,
        fromMe: row.fromMe,
      });
      added = added + 1;
    } else {
      stored.subject = row.subject;
      stored.snippet = row.snippet;
      stored.body = row.body;
      stored.sentAt = row.sentAt;
    }
  }
  state.ingested = state.ingested + added;
});

const select = handler<{ conversation: string }, Pick<MirrorInput, "selected">>(
  ({ conversation }, state) => {
    state.selected = conversation;
  },
);

const search = handler<{ text: string }, Pick<MirrorInput, "query">>(
  ({ text }, state) => {
    state.query = text;
  },
);

const newest = (a: Message, b: Message) => b.sentAt - a.sentAt;

export const Mirror = pattern((state: PatternState<MirrorInput>) => {
  const { messages, selected } = state;
  const query = state.query;
  const conversations = [...new Set(messages.map((row) => row.conversation))];
  return {
    ingested: state.ingested,
    // Row views: a client reads these in windows, and the engine can answer
    // them from its indexes.
    recent: messages.toSorted((a, b) => b.sentAt - a.sentAt).slice(0, 50),
    thread: messages.filter((row) => row.conversation === selected).toSorted((
      a,
      b,
    ) => a.sentAt - b.sentAt),
    hits: searchText(messages, query, {
      fields: (row) => [row.subject, row.snippet, row.body],
      weights: [2, 1, 1],
      prefix: true,
    }).slice(0, 50),
    threads: conversations.map((conversation) =>
      messages.filter((row) => row.conversation === conversation)
        .toSorted(newest)[0]
    ).toSorted(newest).slice(0, 50).map((row) => ({
      conversation: row.conversation,
      sender: row.sender,
      subject: row.subject,
      snippet: row.snippet,
      sentAt: row.sentAt,
    })),
    append: append(state),
    upsert: upsert(state),
    select: select(state),
    search: search(state),
  };
});

export default Mirror;
