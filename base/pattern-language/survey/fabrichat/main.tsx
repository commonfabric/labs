// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** FabriChat's room, message occurrences, and thread composers. */

// deno-lint-ignore cf-package/no-self-import -- This survey exercises the public authoring entry point.
import {
  type Confidential,
  type CurrentPrincipal,
  type Default,
  handler,
  type JSX,
  pattern,
  type PatternState,
  type PerSession,
  type PerSpace,
  type PerUser,
  type Principal,
  UI,
} from "@commonfabric/pattern-language";

type Private<T> = Confidential<
  T,
  readonly [{
    type: "https://commonfabric.org/cfc/atom/User";
    subject: CurrentPrincipal;
  }]
>;
type RoomKind = "direct" | "group";

interface Profile {
  name: string;
  principal: Principal;
}

interface RichBody {
  text: string;
}

type RetainedAuthorBody =
  | { kind: "text"; text: string }
  | { kind: "rich"; member: RichBody }
  | { kind: "deleted" };

interface Reaction {
  profile: Profile;
  emoji: string;
  sentAt: number;
}

type Reply =
  | { shownIn: "main"; quote: Message }
  | { shownIn: "thread" | "both"; root: Message; quote?: Message };

interface MessageFields {
  sentAt: number;
  editedAt?: number;
  reply?: Reply;
  reactions: Reaction[];
}

type Message =
  & MessageFields
  & (
    | { author?: Profile; body: RetainedAuthorBody }
    | { author?: never; body: { kind: "obliterated" } }
  );

interface Title {
  root: Message;
  text: string;
}

interface Room {
  title: string;
  kind: RoomKind;
  ownersMayObliterate?: boolean;
  messages: PerSpace<Default<Message[], []>>;
  titles: PerSpace<Default<Title[], []>>;
  draft: PerUser<Private<Default<string, "">>>;
  quote?: PerUser<Private<Message>>;
  activeThread?: PerUser<Private<Message>>;
  windowCount: PerSession<Default<number, 30>>;
  showComposer: PerSession<Default<boolean, false>>;
}

type MessageRight = "edit" | "delete" | "obliterate";

interface MessagePolicyFacts {
  hasWrite: boolean;
  hasProfile: boolean;
  isCurrentAuthor: boolean;
  hasOwner: boolean;
}

interface DraftChange {
  detail: { value: string };
}

/** Evaluates a message action from the required policy observations. */
export function messageRight(
  action: MessageRight,
  kind: RoomKind,
  ownersMayObliterate: boolean,
  message: Message,
  { hasWrite, hasProfile, isCurrentAuthor, hasOwner }: MessagePolicyFacts,
): boolean {
  if (!hasWrite && !hasOwner) return false;
  if (message.body.kind === "deleted" || message.body.kind === "obliterated") {
    return false;
  }
  switch (action) {
    case "edit":
    case "delete":
      return hasProfile && isCurrentAuthor;
    case "obliterate":
      return message.author !== undefined &&
        ((kind === "direct" && isCurrentAuthor) ||
          (ownersMayObliterate && hasOwner));
  }
}

/** Distinguishes a thread reply from a quote in the main conversation. */
function rootOf(message: Message): Message | undefined {
  const reply = message.reply;
  if (reply === undefined || reply.shownIn === "main") return undefined;
  return reply.root;
}

/** Formats the text that the body's own read policy permits. */
function messageText(message: Message): string {
  const body = message.body;
  switch (body.kind) {
    case "text":
      return body.text;
    case "rich":
      return body.member.text;
    case "deleted":
    case "obliterated":
      return "Message deleted";
  }
}

interface MessageRowInput {
  message: Message;
  replyCount: number;
  expanded: PerUser<Private<Default<boolean, false>>>;
  reactionPicker: PerUser<Private<Default<boolean, false>>>;
  editDraft: PerUser<Private<Default<string, "">>>;
}

const toggleQuote = handler<void, Pick<MessageRowInput, "expanded">>(
  (_, state) => {
    state.expanded = !state.expanded;
  },
);

const togglePicker = handler<void, Pick<MessageRowInput, "reactionPicker">>(
  (_, state) => {
    state.reactionPicker = !state.reactionPicker;
  },
);

const keepEditDraft = handler<
  DraftChange,
  Pick<MessageRowInput, "editDraft">
>(
  ({ detail: { value } }, state) => {
    state.editDraft = value;
  },
);

/** Frames one occurrence of a message and owns its reader's local state. */
export const FabriChatMessageRow = pattern(
  (state: PatternState<MessageRowInput>, { viewer }) => {
    const { message, replyCount, expanded, reactionPicker, editDraft } = state;
    const reply = message.reply;
    const quote = reply === undefined ? undefined : reply.quote;
    const reactions = message.reactions;
    const tallies = reactions
      .filter((reaction, index) =>
        reactions.findIndex((other) => other.emoji === reaction.emoji) === index
      )
      .map(({ emoji }) => {
        const matches = reactions.filter((reaction) =>
          reaction.emoji === emoji
        );
        return {
          emoji,
          count: matches.length,
          mine: matches.some((reaction) =>
            reaction.profile.principal === viewer
          ),
        };
      });
    return {
      tallies,
      toggleQuote: toggleQuote(state),
      togglePicker: togglePicker(state),
      keepEditDraft: keepEditDraft(state),
      [UI]: (
        <article>
          {quote !== undefined && (
            <button type="button" onClick={toggleQuote(state)}>
              {expanded ? "Hide quote" : "Show quote"}
            </button>
          )}
          {expanded && quote !== undefined && (
            <blockquote>{messageText(quote)}</blockquote>
          )}
          <p>{messageText(message)}</p>
          {replyCount > 0 && <p>{replyCount} thread replies</p>}
          <ul>
            {tallies.map(({ emoji, count, mine }) => (
              <li>{emoji} {count}{mine ? " (includes your reaction)" : ""}</li>
            ))}
          </ul>
          {reactionPicker && <p>Reaction picker open</p>}
          {editDraft !== "" && <p>{editDraft}</p>}
        </article>
      ),
    };
  },
);

interface ThreadComposerInput {
  root: Message;
  draft: PerUser<Private<Default<string, "">>>;
}

const keepThreadDraft = handler<
  DraftChange,
  Pick<ThreadComposerInput, "draft">
>(
  ({ detail: { value } }, state) => {
    state.draft = value;
  },
);

/** Keeps the draft with its thread root while the panel is closed. */
export const FabriChatThreadComposer = pattern(
  (state: PatternState<ThreadComposerInput>) => ({
    keepDraft: keepThreadDraft(state),
    [UI]: (
      <cf-textarea
        aria-label="Thread draft"
        value={state.draft}
        oncf-input={keepThreadDraft(state)}
      />
    ),
  }),
);

const keepDraft = handler<DraftChange, Pick<Room, "draft">>(
  ({ detail: { value } }, state) => {
    state.draft = value;
  },
);

const selectQuote = handler<
  { target?: Message },
  Pick<Room, "messages" | "quote">
>(
  ({ target }, state) => {
    if (target === undefined) {
      state.quote = undefined;
      return;
    }
    const row = state.messages.find((message) => message === target);
    if (
      row === undefined ||
      row.body.kind === "deleted" || row.body.kind === "obliterated" ||
      row.reply?.shownIn === "thread"
    ) throw new Error("Choose a live message in the conversation.");
    state.quote = row;
  },
);

const selectThread = handler<
  { target?: Message },
  Pick<Room, "messages" | "activeThread">
>(
  ({ target }, state) => {
    if (target === undefined) {
      state.activeThread = undefined;
      return;
    }
    const row = state.messages.find((message) => message === target);
    if (row === undefined || rootOf(row) !== undefined) {
      throw new Error("Choose a thread root in this room.");
    }
    state.activeThread = row;
  },
);

const showEarlier = handler<void, Pick<Room, "windowCount">>((_, state) => {
  state.windowCount = Math.min(100, state.windowCount + 30);
});

const toggleComposer = handler<void, Pick<Room, "showComposer">>((_, state) => {
  state.showComposer = !state.showComposer;
});

/** Opens a read-authorized room without using membership as a read grant. */
export const FabriChat = pattern((state: PatternState<Room>) => {
  const {
    title,
    kind,
    messages,
    titles,
    windowCount,
    activeThread,
    quote,
    draft,
  } = state;
  const main = messages.filter((message) =>
    message.reply?.shownIn !== "thread"
  );
  const window = main.slice(-windowCount);
  const matchingRoots = messages.filter((message) => message === activeThread);
  const root = matchingRoots.at(0);
  const replies = root === undefined
    ? []
    : messages.filter((message) => rootOf(message) === root);
  const thread = root === undefined
    ? []
    : [root, ...replies.slice(-windowCount)];
  const threadTitle = titles.find((row) => row.root === root)?.text;
  const replyCounts = new Map<Message, number>();
  for (const message of messages) {
    const root = rootOf(message);
    if (root !== undefined) {
      replyCounts.set(root, (replyCounts.get(root) ?? 0) + 1);
    }
  }
  const openThread = selectThread(state);
  const earlier = showEarlier(state);
  const quoteHere = selectQuote(state);
  const earlierButton: JSX.Element | undefined =
    main.length > window.length && windowCount < 100
      ? <button type="button" onClick={earlier}>Show earlier messages</button>
      : undefined;

  return {
    kind,
    ownersMayObliterate: state.ownersMayObliterate ?? kind !== "direct",
    window,
    thread,
    keepDraft: keepDraft(state),
    selectThread: openThread,
    selectQuote: quoteHere,
    showEarlier: earlier,
    [UI]: (
      <section>
        <h1>{title}</h1>
        {earlierButton}
        {window.map((message) => (
          <div>
            <FabriChatMessageRow
              message={message}
              replyCount={replyCounts.get(message) ?? 0}
            />
            {(message.body.kind === "text" || message.body.kind === "rich") && (
              <button
                type="button"
                onClick={() => quoteHere({ target: message })}
              >
                Quote in draft
              </button>
            )}
            {rootOf(message) === undefined && (
              <button
                type="button"
                onClick={() => openThread({ target: message })}
              >
                Open thread
              </button>
            )}
          </div>
        ))}
        {root !== undefined && (
          <aside>
            <h2>{threadTitle ?? "Thread"}</h2>
            <button type="button" onClick={() => openThread({})}>
              Close thread
            </button>
            {thread.map((message) => (
              <FabriChatMessageRow message={message} replyCount={0} />
            ))}
            {matchingRoots.map((root) => (
              <FabriChatThreadComposer root={root} />
            ))}
          </aside>
        )}
        <button type="button" onClick={toggleComposer(state)}>
          {state.showComposer ? "Hide draft" : "Show draft"}
        </button>
        {state.showComposer && (
          <div>
            {quote !== undefined && (
              <blockquote>{messageText(quote)}</blockquote>
            )}
            <cf-textarea
              aria-label="Conversation draft"
              value={draft}
              oncf-input={keepDraft(state)}
            />
          </div>
        )}
      </section>
    ),
  };
});
