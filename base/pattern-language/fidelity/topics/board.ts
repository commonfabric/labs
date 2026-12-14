/** A numbered discussion board with a living document and a flat thread. */

// deno-lint-ignore cf-package/no-self-import -- The compilers resolve the public authoring module by name.
import {
  type AuthoredByCurrentUser,
  type Confidential,
  type CurrentPrincipal,
  type Default,
  handler,
  type PerSession,
  type PerSpace,
  type PerUser,
  type Principal,
  type Verb,
  type WriteAuthorizedBy,
} from "@commonfabric/pattern-language";

/** Restricts the readers of a scoped control to its owner. */
type Private<T> = Confidential<
  T,
  readonly [{
    type: "https://commonfabric.org/cfc/atom/User";
    subject: CurrentPrincipal;
  }]
>;

/** Unpublished text in the current browser session. */
type Draft = PerSession<Private<Default<string, "">>>;

/** Keeps the display signature distinct from the authenticated actor. */
interface Audit {
  /** Display signature supplied with the content. */
  agent: string;

  /** Principal behind the event. */
  by: Principal;

  /** Host clock in seconds. */
  at: number;
}

/** Ties each position to the verb responsible for the stamp. */
type Stamp<Writer> = AuthoredByCurrentUser<WriteAuthorizedBy<Audit, Writer>>;

/** The numbered member also holds the scalars needed to draw its card. */
interface Topic {
  /** Permanent filing order. */
  number: number;

  /** Trimmed card heading. */
  title: string;

  /** Document saved as a whole. */
  body: string;

  /** Original attribution survives edits. */
  filed: Stamp<typeof file>;

  /** Last save of the title. */
  renamed?: Stamp<typeof update>;

  /** Last save of the document. */
  revised?: Stamp<typeof update>;

  /** Live replies only. */
  commentCount: number;

  /** Includes edits and removals. */
  lastActivityAt: number;
}

/** A thread entry keeps its place after retraction. */
interface Reply {
  /** Stable selection across removals and edits in the board. */
  serial: number;

  /** Parent by row identity. */
  topic: Topic;

  /** Current Markdown source. */
  text: string;

  /** Additional event fields of an imported long reply. */
  continuation: string[];

  /** Original signature. */
  posted: Stamp<typeof comment>;

  /** Most recent correction. */
  edited?: Stamp<typeof discuss>;

  /** The source no longer showed this entry at import. */
  retracted: boolean;

  /** Presence hides the reply. */
  removed?: Stamp<typeof discuss>;
}

/** An external resource with an optional display label. */
interface Resource {
  /** Owning topic. */
  topic: Topic;

  /** Web address validated before insertion. */
  url: string;

  /** Category badge. */
  kind: string;

  /** Empty selects the URL. */
  label: string;

  /** Attribution on insertion. */
  added: Stamp<typeof link>;

  /** The source no longer showed this entry at import. */
  retracted: boolean;

  /** Presence hides the resource. */
  removed?: Stamp<typeof detach>;
}

/** A directed reference survives a rename on either side. */
interface Mention {
  /** Topic containing the reference. */
  source: Topic;

  /** Topic receiving the backlink. */
  target: Topic;
}

/** State advanced together at filing. */
interface Filing {
  /** Members in filing order. Only filing can grow the board. */
  topics: PerSpace<WriteAuthorizedBy<Default<Topic[], []>, typeof file>>;

  /** Sequence allocator. */
  lastNumber: PerSpace<WriteAuthorizedBy<Default<number, 0>, typeof file>>;

  /** Published count independent of the window. Advances by the number of topics filed. */
  topicCount: PerSpace<WriteAuthorizedBy<Default<number, 0>, typeof file>>;
}

/** Shared records and independently scoped view controls. */
export interface Board extends Filing {
  /** Last assigned reply number, including retracted replies. */
  lastReply: PerSpace<Default<number, 0>>;

  /** All threads in posting order. */
  comments: PerSpace<Default<Reply[], []>>;

  /** Resources in posting order. */
  links: PerSpace<Default<Resource[], []>>;

  /** Explicit references. */
  mentions: PerSpace<Default<Mention[], []>>;

  /** Window size shared by a user's tabs. */
  shown: PerUser<Private<Default<number, 50>>>;

  /** Zero opens the board. */
  selected: PerSession<Private<Default<number, 0>>>;

  /** Offset of the open section of an oversized document. */
  bodyOffset: PerSession<Private<Default<number, 0>>>;

  /** Only the reader chooses which reply to expand. */
  reading: PerSession<Private<Default<number, 0>>>;

  /** Index into the expanded reply's continuation. */
  part: PerSession<Private<Default<number, 0>>>;

  /** Filing order replaces activity order when set. */
  oldest: PerSession<Private<Default<boolean, false>>>;

  /** Title and body prefix query. */
  needle: Draft;

  /** A display signature grants no authority. */
  signature: PerSession<Private<Default<string, "Guest">>>;

  /** Title for a new member. */
  title: Draft;

  /** Current editor or the empty string for reading. */
  editing: Draft;

  /** Title or body seeded on Edit. */
  draft: Draft;

  /** Reply under composition. */
  reply: Draft;

  /** Link destination. */
  url: Draft;

  /** Link caption. */
  label: Draft;

  /** Selected resource type. */
  kind: PerSession<Private<Default<string, "web">>>;

  /** Title prefix for an explicit mention. */
  destination: Draft;
}

/** Checks the display signature at every authored write. */
function stamp(signature: string, by: Principal, at: number): Audit {
  const agent = signature.trim();
  if (agent === "") throw new Error("Enter an agent name.");
  return { agent, by, at };
}

/** Resolves event references on this board before writing. */
function member(topics: Topic[], target: Topic): Topic {
  const topic = topics.find((row) => row === target);
  if (topic === undefined) throw new Error("Topic unavailable.");
  return topic;
}

/** Splits long documents across bounded event fields. */
type Filings = {
  rows: {
    author: string;
    body: string;
    continuation: string[];
    title: string;
  }[];
};

const file: (state: Filing) => Verb<Filings> = handler<Filings, Filing>(
  ({ rows }, state, { issuer, time }) => {
    let number = state.lastNumber;
    for (const row of rows) {
      const title = row.title.trim();
      if (title === "") throw new Error("A topic needs a title.");
      number += 1;
      if (!Number.isSafeInteger(number) || number < 1) {
        throw new Error("Topic number unavailable.");
      }
      state.topics.push({
        number,
        title,
        body: row.body + row.continuation.join(""),
        filed: stamp(row.author, issuer, time),
        commentCount: 0,
        lastActivityAt: time,
      });
    }
    state.lastNumber = number;
    state.topicCount += rows.length;
  },
);

/** Event carries the explicit publication of a draft. */
type Save = { topic: Topic; title: boolean; text: string; signature: string };

/** The board owns the referenced row. */
type Members = Pick<Board, "topics">;

const update: (state: Members) => Verb<Save> = handler<Save, Members>(
  ({ topic, title, text, signature }, state, { issuer, time }) => {
    const row = member(state.topics, topic);
    const audit = stamp(signature, issuer, time);
    if (title) {
      if (text.trim() === "") throw new Error("A topic needs a title.");
      row.title = text.trim();
      row.renamed = audit;
    } else {
      row.body = text;
      row.revised = audit;
    }
    row.lastActivityAt = time;
  },
);

/** Limits reply lookup to this board. */
type Thread = Pick<Board, "topics" | "comments" | "lastReply">;

/** Imported replies retain their posting order and removal status. */
type Replies = {
  rows: {
    author: string;
    continuation: string[];
    removed: boolean;
    text: string;
    topic: Topic;
  }[];
};

const comment: (state: Thread) => Verb<Replies> = handler<Replies, Thread>(
  ({ rows }, state, { issuer, time }) => {
    let serial = state.lastReply;
    for (const row of rows) {
      const topic = member(state.topics, row.topic);
      const text = row.continuation.length === 0 ? row.text.trim() : row.text;
      if (text === "") throw new Error("A comment needs text.");
      const posted = stamp(row.author, issuer, time);
      serial += 1;
      state.comments.push({
        serial,
        topic,
        text,
        continuation: row.continuation,
        posted,
        retracted: row.removed,
      });
      if (!row.removed) topic.commentCount += 1;
      topic.lastActivityAt = time;
    }
    state.lastReply = serial;
  },
);

/** Editing retains the original signature and position. */
type Discussion = {
  topic: Topic;
  signature: string;
  action:
    | { kind: "edit"; reply: Reply; text: string }
    | { kind: "remove"; reply: Reply };
};

const discuss: (state: Thread) => Verb<Discussion> = handler<
  Discussion,
  Thread
>(
  ({ topic, signature, action }, state, { issuer, time }) => {
    const parent = member(state.topics, topic);
    const audit = stamp(signature, issuer, time);
    const row = state.comments.find((item) =>
      item === action.reply && item.topic === parent
    );
    if (row === undefined || row.retracted || row.removed !== undefined) {
      throw new Error("Choose a live comment on this topic.");
    }
    if (action.kind === "remove") {
      row.removed = audit;
      parent.commentCount -= 1;
    } else {
      const text = action.text.trim();
      if (text === "") throw new Error("A comment needs text.");
      row.text = text;
      row.continuation = [];
      row.edited = audit;
    }
    parent.lastActivityAt = time;
  },
);

/** Imported resources can carry categories outside the composer choices. */
type Resources = {
  rows: {
    author: string;
    caption: string;
    kind: string;
    removed: boolean;
    topic: Topic;
    url: string;
  }[];
};

/** Links and their parents. */
type Links = Pick<Board, "topics" | "links">;

/** Requires an HTTP(S) scheme and a nonempty host token. */
export function validLink(url: string): boolean {
  return /^https?:\/\/[a-z0-9-]+(\.[a-z0-9-]+)*(:([0-9]{1,4}|[0-5][0-9]{4}|6[0-4][0-9]{3}|65[0-4][0-9]{2}|655[0-2][0-9]|6553[0-5]))?([/?#][^\s\\]*)?$/i
    .test(url.trim());
}

const link: (state: Links) => Verb<Resources> = handler<Resources, Links>(
  ({ rows }, state, { issuer, time }) => {
    for (const row of rows) {
      const topic = member(state.topics, row.topic);
      const url = row.url.trim();
      if (!validLink(url)) throw new Error("Enter an HTTP or HTTPS URL.");
      const added = stamp(row.author, issuer, time);
      state.links.push({
        topic,
        url,
        kind: row.kind,
        label: row.caption.trim(),
        added,
        retracted: row.removed,
      });
      topic.lastActivityAt = time;
    }
  },
);

/** Removal targets one occurrence even when URLs repeat. */
type Detach = { topic: Topic; signature: string; resource: Resource };

const detach: (state: Links) => Verb<Detach> = handler<Detach, Links>(
  ({ topic, signature, resource }, state, { issuer, time }) => {
    const parent = member(state.topics, topic);
    const row = state.links.find((item) =>
      item === resource && item.topic === parent
    );
    if (row === undefined || row.retracted || row.removed !== undefined) {
      throw new Error("Choose a live link on this topic.");
    }
    row.removed = stamp(signature, issuer, time);
    parent.lastActivityAt = time;
  },
);

/** Uses the committed row references returned by a batch filing. */
const connect = handler<
  { rows: { source: Topic; target: Topic }[] },
  Pick<Board, "topics" | "mentions">
>(({ rows }, state) => {
  for (const row of rows) {
    const source = member(state.topics, row.source);
    const target = member(state.topics, row.target);
    if (source === target) throw new Error("Choose another topic.");
    const existing = state.mentions.find((edge) =>
      edge.source === source && edge.target === target
    );
    if (existing === undefined) state.mentions.push({ source, target });
  }
});

const mention = handler<
  { source: number; number: number; include: boolean },
  Pick<Board, "topics" | "mentions">
>(
  ({ source, number, include }, state) => {
    const from = state.topics.find((row) => row.number === source);
    if (from === undefined) throw new Error("Topic unavailable.");
    const target = state.topics.find((row) => row.number === number);
    if (target === undefined || target === from) {
      throw new Error("Choose another topic number.");
    }
    const existing = state.mentions.find((edge) =>
      edge.source === from && edge.target === target
    );
    if (include && existing === undefined) {
      state.mentions.push({ source: from, target });
    }
    if (!include && existing !== undefined) state.mentions.remove(existing);
  },
);

/** Text emitted by an input or textarea. */
type Input = { detail: { value: string } };

const search = handler<Input, Pick<Board, "needle">>(({ detail }, state) => {
  state.needle = detail.value;
});
const setSignature = handler<Input, Pick<Board, "signature">>(
  ({ detail }, state) => {
    state.signature = detail.value;
  },
);
const setTitle = handler<Input, Pick<Board, "title">>(({ detail }, state) => {
  state.title = detail.value;
});
const setDraft = handler<Input, Pick<Board, "draft">>(({ detail }, state) => {
  state.draft = detail.value;
});
const setReply = handler<Input, Pick<Board, "reply">>(({ detail }, state) => {
  state.reply = detail.value;
});
const setUrl = handler<Input, Pick<Board, "url">>(({ detail }, state) => {
  state.url = detail.value;
});
const setLabel = handler<Input, Pick<Board, "label">>(({ detail }, state) => {
  state.label = detail.value;
});
const setDestination = handler<Input, Pick<Board, "destination">>(
  ({ detail }, state) => {
    state.destination = detail.value;
  },
);
const edit = handler<
  { field: string; text: string },
  Pick<Board, "editing" | "draft">
>(({ field, text }, state) => {
  state.editing = field;
  state.draft = text;
});
const readBody = handler<{ offset: number }, Pick<Board, "bodyOffset">>(
  ({ offset }, state) => {
    state.bodyOffset = offset;
  },
);
const readReply = handler<
  { reply: number; part: number },
  Pick<Board, "reading" | "part">
>(
  ({ reply, part }, state) => {
    state.reading = reply;
    state.part = part;
  },
);
const select = handler<
  { number: number },
  Pick<
    Board,
    | "reading"
    | "bodyOffset"
    | "selected"
    | "editing"
    | "draft"
    | "reply"
    | "url"
    | "label"
    | "destination"
  >
>(({ number }, state) => {
  state.selected = number;
  state.reading = 0;
  state.bodyOffset = 0;
  state.editing = "";
  state.draft = "";
  state.reply = "";
  state.url = "";
  state.label = "";
  state.destination = "";
});
const order = handler<{ oldest: boolean }, Pick<Board, "oldest">>(
  ({ oldest }, state) => {
    state.oldest = oldest;
  },
);
const resize = handler<{ more: boolean }, Pick<Board, "shown">>(
  ({ more }, state) => {
    state.shown = more ? state.shown + 50 : 50;
  },
);
const categorize = handler<{ kind: string }, Pick<Board, "kind">>(
  ({ kind }, state) => {
    state.kind = kind;
  },
);

export {
  categorize,
  comment,
  connect,
  detach,
  discuss,
  edit,
  file,
  link,
  mention,
  order,
  readBody,
  readReply,
  resize,
  search,
  select,
  setDestination,
  setDraft,
  setLabel,
  setReply,
  setSignature,
  setTitle,
  setUrl,
  update,
};
