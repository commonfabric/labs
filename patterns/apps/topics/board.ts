import {
  type AuthoredByCurrentUser,
  type Confidential,
  type CurrentPrincipal,
  type Default,
  handler,
  type PerSession,
  type PerSpace,
  type PerUser,
  type Verb,
  type WriteAuthorizedBy,
} from "@commonfabric/pattern-language";

import { type Audit, audit } from "./audit.ts";

type Private<T> = Confidential<
  T,
  readonly [{
    type: "https://commonfabric.org/cfc/atom/User";
    subject: CurrentPrincipal;
  }]
>;

type AuthoredAudit<Writer> = AuthoredByCurrentUser<
  WriteAuthorizedBy<Audit, Writer>
>;

export interface TopicRow {
  author: string;
  number: number;
  title: string;
  body: string;
  continuation: string[];
  filed: AuthoredAudit<typeof file>;
  bodyEdit?: AuthoredAudit<typeof revise>;
  titleEdit?: AuthoredAudit<typeof revise>;
  commentCount: number;
  lastActivityAt: number;
}

interface Comment {
  author: string;
  topic: TopicRow;
  text: string;
  continuation: string[];
  posted: AuthoredAudit<typeof comment>;
  editedAt?: WriteAuthorizedBy<number, typeof comment>;
  retracted?: AuthoredAudit<readonly [typeof comment, typeof retractComment]>;
}

interface LinkItem {
  author: string;
  topic: TopicRow;
  url: string;
  kind: string;
  caption: string;
  posted: AuthoredAudit<typeof link>;
  retracted?: AuthoredAudit<readonly [typeof link, typeof retractLink]>;
}

interface Mention {
  source: TopicRow;
  target: TopicRow;
}

interface Filing {
  revision?: PerSpace<number>;
  topics: PerSpace<WriteAuthorizedBy<Default<TopicRow[], []>, typeof file>>;
  lastNumber: PerSpace<WriteAuthorizedBy<Default<number, 0>, typeof file>>;
  filedCount: PerSpace<WriteAuthorizedBy<Default<number, 0>, typeof file>>;
}

export interface Board extends Filing {
  comments: PerSpace<Default<Comment[], []>>;
  links: PerSpace<Default<LinkItem[], []>>;
  mentions: PerSpace<Default<Mention[], []>>;
  shown: PerUser<Private<Default<number, 50>>>;
  query: PerSession<Private<Default<string, "">>>;
  list: PerSession<Private<Default<"activity" | "words", "activity">>>;
  /** The search text `list` was chosen for. Any other text shows its matches. */
  listQuery: PerSession<Private<Default<string, "">>>;
  selectedNumber: PerSession<Private<Default<number, 0>>>;
  title: PerSession<Private<Default<string, "">>>;
  body: PerSession<Private<Default<string, "">>>;
  authorName: PerSession<Private<Default<string, "Guest">>>;
  url: PerSession<Private<Default<string, "">>>;
  commentDraft: PerSession<Private<Default<string, "">>>;
}

/** Requires a live reference to this board. */
function requireTopic(topics: TopicRow[], target: TopicRow): TopicRow {
  const row = topics.find((topic) => topic === target);
  if (row === undefined) throw new Error("Topic unavailable.");
  return row;
}

// Both event and subscription frames bound each text field to 32,768 UTF-16 units.
type Filings = {
  rows: {
    author: string;
    body: string;
    continuation: string[];
    title: string;
  }[];
};
type NewTopic = Filing & Pick<Board, "title" | "body">;
/** Files topics and empties the caller's form for a new one. */
export const file: (state: NewTopic) => Verb<Filings> = handler<
  Filings,
  NewTopic
>(
  ({ rows }, state, { issuer, time }) => {
    state.revision = (state.revision ?? 0) + 1;
    let number = state.lastNumber;
    for (const row of rows) {
      const title = row.title.trim();
      if (title === "") throw new Error("A topic needs a title.");
      number += 1;
      if (!Number.isSafeInteger(number) || number < 1) {
        throw new Error("Topic number unavailable.");
      }
      state.topics.push({
        author: row.author.trim(),
        number,
        title,
        body: row.body + row.continuation.join(""),
        continuation: row.continuation,
        filed: audit(row.author, issuer, time),
        commentCount: 0,
        lastActivityAt: time,
      });
    }
    state.lastNumber = number;
    state.filedCount += rows.length;
    state.title = "";
    state.body = "";
  },
);

type Revision = {
  continuation?: string[];
  topic: TopicRow;
  text: string;
  body: boolean;
  author: string;
};
type BoardTopics = Pick<Board, "topics" | "revision">;
export const revise: (state: BoardTopics) => Verb<Revision> = handler<
  Revision,
  BoardTopics
>(
  ({ topic, text, body, author, continuation }, state, { issuer, time }) => {
    state.revision = (state.revision ?? 0) + 1;
    const row = requireTopic(state.topics, topic);
    const stamp = audit(author, issuer, time);
    if (body) {
      row.continuation = continuation ?? [];
      row.body = text + row.continuation.join("");
      row.bodyEdit = stamp;
    } else {
      const title = text.trim();
      if (title === "") throw new Error("A topic needs a title.");
      row.title = title;
      row.titleEdit = stamp;
    }
    row.lastActivityAt = time;
  },
);

type Replies = {
  rows: {
    author: string;
    continuation: string[];
    removed: boolean;
    text: string;
    topic: TopicRow;
  }[];
};
type Discussion = Pick<Board, "topics" | "revision" | "comments">;
type RemoveComment = { item: Comment; author: string };
export const retractComment: (state: Discussion) => Verb<RemoveComment> =
  handler<
    RemoveComment,
    Discussion
  >(
    ({ item, author }, state, { issuer, time }) => {
      state.revision = (state.revision ?? 0) + 1;
      if (!state.comments.includes(item) || item.retracted !== undefined) {
        throw new Error("Choose a live comment.");
      }
      if (issuer !== item.posted.by.principal) {
        throw new Error("Only the author can retract this comment.");
      }
      const topic = requireTopic(state.topics, item.topic);
      item.retracted = audit(author, issuer, time);
      topic.commentCount = Math.max(0, topic.commentCount - 1);
      topic.lastActivityAt = time;
    },
  );

type NewComment = Discussion & Pick<Board, "commentDraft">;
/** Posts comments and empties the caller's comment field. */
export const comment: (state: NewComment) => Verb<Replies> = handler<
  Replies,
  NewComment
>(
  ({ rows }, state, { issuer, time }) => {
    state.revision = (state.revision ?? 0) + 1;
    for (const row of rows) {
      const topic = requireTopic(state.topics, row.topic);
      const text = row.continuation.length === 0
        ? row.text.trim()
        : row.text + row.continuation.join("");
      if (text.trim() === "") throw new Error("A comment needs text.");
      const posted = audit(row.author, issuer, time);
      state.comments.push({
        author: row.author.trim(),
        topic,
        text,
        continuation: row.continuation,
        posted,
        retracted: row.removed ? posted : undefined,
      });
      if (!row.removed) topic.commentCount += 1;
      topic.lastActivityAt = time;
    }
    state.commentDraft = "";
  },
);

type Links = {
  rows: {
    author: string;
    caption: string;
    kind: string;
    removed: boolean;
    topic: TopicRow;
    url: string;
  }[];
};
type Resources = Pick<Board, "topics" | "revision" | "links">;
type RemoveLink = { item: LinkItem; author: string };
export const retractLink: (state: Resources) => Verb<RemoveLink> = handler<
  RemoveLink,
  Resources
>(
  ({ item, author }, state, { issuer, time }) => {
    state.revision = (state.revision ?? 0) + 1;
    if (!state.links.includes(item) || item.retracted !== undefined) {
      throw new Error("Choose a live link.");
    }
    const topic = requireTopic(state.topics, item.topic);
    if (issuer !== item.posted.by.principal) {
      throw new Error("Only the author can retract this link.");
    }
    item.retracted = audit(author, issuer, time);
    topic.lastActivityAt = time;
  },
);

type NewLink = Resources & Pick<Board, "url">;
/** Adds links and empties the caller's URL field. */
export const link: (state: NewLink) => Verb<Links> = handler<
  Links,
  NewLink
>(
  ({ rows }, state, { issuer, time }) => {
    state.revision = (state.revision ?? 0) + 1;
    for (const row of rows) {
      const topic = requireTopic(state.topics, row.topic);
      const url = row.url.trim();
      if (!/^https?:\/\/[^/\s]+[^\s]*$/i.test(url)) {
        throw new Error("Enter an HTTP or HTTPS URL.");
      }
      const posted = audit(row.author, issuer, time);
      state.links.push({
        author: row.author.trim(),
        topic,
        url,
        kind: row.kind,
        caption: row.caption.trim(),
        posted,
        retracted: row.removed ? posted : undefined,
      });
      topic.lastActivityAt = time;
    }
    state.url = "";
  },
);

type References = Pick<Board, "topics" | "revision" | "mentions">;

function canMention(state: References, source: TopicRow, target: TopicRow) {
  if (source === target) throw new Error("Choose another Topic.");
  return !state.mentions.some((edge) =>
    edge.source === source && edge.target === target
  );
}

export const citeTopic = handler<
  { number: number; target: TopicRow },
  References
>(
  ({ number, target }, state) => {
    state.revision = (state.revision ?? 0) + 1;
    const source = state.topics.find((row) => row.number === number);
    if (source === undefined) throw new Error("Topic unavailable.");
    requireTopic(state.topics, target);
    if (canMention(state, source, target)) {
      state.mentions.push({ source, target });
    }
  },
);

export const mention = handler<
  { rows: { source: TopicRow; target: TopicRow }[] },
  Pick<Board, "topics" | "revision" | "mentions">
>(
  ({ rows }, state) => {
    state.revision = (state.revision ?? 0) + 1;
    for (const row of rows) {
      const source = requireTopic(state.topics, row.source);
      const target = requireTopic(state.topics, row.target);
      if (canMention(state, source, target)) {
        state.mentions.push({ source, target });
      }
    }
  },
);

export const unmention = handler<
  { edge: Mention },
  Pick<Board, "mentions" | "revision">
>(
  ({ edge }, state) => {
    state.revision = (state.revision ?? 0) + 1;
    if (state.mentions.includes(edge)) state.mentions.remove(edge);
  },
);

type Input = { detail: { value: string } };
export const setUrl = handler<Input, Pick<Board, "url">>(
  ({ detail }, state) => {
    state.url = detail.value;
  },
);

/**
 * Writes the search text alone. The runtime shows a private value in its own
 * editor only while the editor's handler writes no other field.
 */
export const setQuery = handler<Input, Pick<Board, "query">>(
  ({ detail }, state) => {
    state.query = detail.value;
  },
);

export const setTitle = handler<Input, Pick<Board, "title">>(
  ({ detail }, state) => {
    state.title = detail.value;
  },
);
export const setBody = handler<Input, Pick<Board, "body">>(
  ({ detail }, state) => {
    state.body = detail.value;
  },
);
export const setName = handler<Input, Pick<Board, "authorName">>(
  ({ detail }, state) => {
    state.authorName = detail.value;
  },
);
export const setDraft = handler<Input, Pick<Board, "commentDraft">>(
  ({ detail }, state) => {
    state.commentDraft = detail.value;
  },
);

/** Chooses a list for the current search text. */
export const setMode = handler<
  { list: "activity" | "words"; query: string },
  Pick<Board, "list" | "listQuery">
>(({ list, query }, state) => {
  state.list = list;
  state.listQuery = query;
});

/**
 * Forgets the chosen list when the search text is edited, so that typing the
 * same text again shows its matches.
 */
export const forgetMode = handler<void, Pick<Board, "list" | "listQuery">>(
  (_event, state) => {
    state.list = "activity";
    state.listQuery = "";
  },
);

export const selectTopic = handler<
  { number: number },
  Pick<Board, "selectedNumber" | "commentDraft" | "url">
>(({ number }, state) => {
  state.selectedNumber = number;
  state.commentDraft = "";
  state.url = "";
});

/** Opens the topic a link names. Any other text opens none. */
export const openLinked = handler<Input, Pick<Board, "selectedNumber">>(
  ({ detail }, state) => {
    const number = Number(detail.value);
    state.selectedNumber = Number.isSafeInteger(number) && number > 0 &&
        String(number) === detail.value
      ? number
      : 0;
  },
);
export const changeWindow = handler<{ more: boolean }, Pick<Board, "shown">>(
  ({ more }, state) => {
    state.shown = Math.max(50, state.shown + (more ? 50 : -50));
  },
);
