// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** FabriChat's room, message occurrences, and thread composers. */

// deno-lint-ignore cf-package/no-self-import -- This survey exercises the public authoring entry point.
import {
  type Confidential,
  type CurrentPrincipal,
  type Default,
  handler,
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

interface TextAttachment {
  message: Message;
  text: string;
}

type MessageBody =
  | { kind: "text"; text: string; author?: Profile }
  | { kind: "rich"; member: RichBody; author?: Profile }
  | { kind: "deleted"; author?: Profile }
  | { kind: "obliterated" };

interface Reaction {
  profile: Profile;
  emoji: string;
  sentAt: number;
}

interface Message {
  body: MessageBody;
  sentAt: number;
  editedAt?: number;
  reply?:
    | { shownIn: "main"; mainQuote: Message }
    | { shownIn: "thread"; root: Message; quote?: Message }
    | { shownIn: "both"; root: Message; quote?: Message };
  reactions: Reaction[];
}

interface Title {
  root: Message;
  text: string;
}

interface ExpandedQuote {
  message: Message;
  inThread: boolean;
}

interface Room {
  title: string;
  kind: RoomKind;
  ownersMayObliterate?: boolean;
  messages: PerSpace<Default<Message[], []>>;
  attachments: PerSpace<Default<TextAttachment[], []>>;
  expanded: PerUser<Private<Default<ExpandedQuote[], []>>>;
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
  const body = message.body;
  if (body.kind === "deleted" || body.kind === "obliterated") {
    return false;
  }
  if (action === "obliterate") {
    return body.author !== undefined &&
      ((kind === "direct" && isCurrentAuthor) ||
        (ownersMayObliterate && hasOwner));
  }
  return hasProfile && isCurrentAuthor;
}

/** Distinguishes a thread reply from a quote in the main conversation. */
function rootOf(message: Message): Message | undefined {
  const { reply } = message;
  if (reply === undefined || reply.shownIn === "main") return undefined;
  return reply.root;
}

/** Main quotes always name a message. A thread reply can omit the quote. */
function quoteOf(message: Message): Message | undefined {
  const { reply } = message;
  if (reply === undefined) return undefined;
  if (reply.shownIn === "main") return reply.mainQuote;
  return reply.quote;
}

/** Formats the text that the body's own read policy permits. */
function messageText(message: Message): string {
  const body = message.body;
  if (body.kind === "text") return body.text;
  if (body.kind === "rich") return body.member.text;
  return "Message deleted";
}

interface MessageRowInput {
  message: Message;
  replyCount: number;
  expanded: boolean;
  attachment?: string;
  reactionPicker: PerUser<Private<Default<boolean, false>>>;
  editDraft: PerUser<Private<Default<string, "">>>;
}

const toggleQuote = handler<
  { message: Message; inThread: boolean },
  Pick<Room, "expanded" | "messages">
>(({ message, inThread }, state) => {
  const row = state.messages.find((item) => item === message);
  if (row === undefined || quoteOf(row) === undefined) {
    throw new Error("Choose a message with a quote in this room.");
  }
  const open = state.expanded.find((item) =>
    item.message === message && item.inThread === inThread
  );
  if (open === undefined) state.expanded.push({ message, inThread });
  else state.expanded.remove(open);
});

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
    const quote = quoteOf(message);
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
      togglePicker: togglePicker(state),
      keepEditDraft: keepEditDraft(state),
      [UI]: (
        <article>
          {expanded && quote !== undefined && (
            <blockquote>{messageText(quote)}</blockquote>
          )}
          <p>{messageText(message)}</p>
          {state.attachment !== undefined && <pre>{state.attachment}</pre>}
          {replyCount > 0 && <p>{replyCount} thread replies</p>}
          <p>
            {tallies.map(({ emoji, count, mine }) =>
              `${emoji} ${count}${mine ? " (includes your reaction)" : ""}`
            ).join(" · ")}
          </p>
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
  { target: Message },
  Pick<Room, "messages" | "activeThread">
>(
  ({ target }, state) => {
    const row = state.messages.find((message) => message === target);
    if (row === undefined || rootOf(row) !== undefined) {
      throw new Error("Choose a thread root in this room.");
    }
    state.activeThread = row;
  },
);

const closeThread = handler<void, Pick<Room, "activeThread">>((_, state) => {
  state.activeThread = undefined;
});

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
  const replies = messages.filter((message) =>
    root !== undefined && rootOf(message) === root
  );
  const thread = [...matchingRoots, ...replies.slice(-windowCount)];
  const threadTitle = titles.find((row) => row.root === root)?.text;
  // Quoting a message needs its text, not its attachment. Resolve attachments
  // only for the message occurrences mounted in each pane.
  const attachment = (message: Message) =>
    message.body.kind === "text" || message.body.kind === "rich"
      ? state.attachments.find((row) => row.message === message)?.text
      : undefined;
  const replyCounts = new Map<Message, number>();
  for (const message of messages) {
    const root = rootOf(message);
    if (root !== undefined) {
      replyCounts.set(root, (replyCounts.get(root) ?? 0) + 1);
    }
  }
  const toggle = toggleQuote(state);
  const openThread = selectThread(state);
  const earlier = showEarlier(state);
  const quoteHere = selectQuote(state);
  return {
    kind,
    ownersMayObliterate: state.ownersMayObliterate ?? kind !== "direct",
    window,
    thread,
    keepDraft: keepDraft(state),
    selectThread: openThread,
    closeThread: closeThread(state),
    selectQuote: quoteHere,
    toggleQuote: toggle,
    showEarlier: earlier,
    [UI]: (
      <section>
        <h1>{title}</h1>
        {main.length > window.length && windowCount < 100 && (
          <button type="button" onClick={earlier}>Show earlier messages</button>
        )}
        <div role="list" aria-label="Conversation">
          {window.map((message) => (
            <div role="listitem">
              {quoteOf(message) !== undefined && (
                <button
                  type="button"
                  onClick={() => toggle({ message, inThread: false })}
                >
                  {state.expanded.some((item) =>
                      item.message === message && !item.inThread
                    )
                    ? "Hide quote"
                    : "Show quote"}
                </button>
              )}
              <FabriChatMessageRow
                message={message}
                attachment={attachment(message)}
                expanded={state.expanded.some((item) =>
                  item.message === message && !item.inThread
                )}
                replyCount={replyCounts.get(message) ?? 0}
              />
              {(message.body.kind === "text" || message.body.kind === "rich") &&
                (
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
        </div>
        {root !== undefined && (
          <aside>
            <h2>{threadTitle ?? "Thread"}</h2>
            <button type="button" onClick={closeThread(state)}>
              Close thread
            </button>
            {thread.map((message) => (
              <div>
                {quoteOf(message) !== undefined && (
                  <button
                    type="button"
                    onClick={() => toggle({ message, inThread: true })}
                  >
                    {state.expanded.some((item) =>
                        item.message === message && item.inThread
                      )
                      ? "Hide quote"
                      : "Show quote"}
                  </button>
                )}
                <FabriChatMessageRow
                  message={message}
                  attachment={attachment(message)}
                  expanded={state.expanded.some((item) =>
                    item.message === message && item.inThread
                  )}
                  replyCount={0}
                />
              </div>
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
