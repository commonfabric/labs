// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Room placements, attachment previews and message rendering. */

import {
  type AuthoredByCurrentUser,
  type Default,
  handler,
  type InstanceRef,
  isUnavailable,
  type Members,
  pattern,
  type PatternState,
  type PerSession,
  type PerUser,
  type Principal,
  type RequiresOwner,
  type TrustedActionWrite,
  UI,
  type Verb,
  type Wish,
  type WritePolicyAnyOf,
} from "@commonfabric/pattern-language";

import type { Entry } from "../fabrifile/main.tsx";
import { isSingleEmoji } from "./logic.ts";
import type { Attachment, RoomNote } from "./pieces.tsx";
import {
  displayName,
  type ProfileView,
  viewDisplayName,
} from "./profile-view.ts";

export { displayName, type ProfileView, viewDisplayName };

/** Stamps the issuer and restricts a field to the declared handlers. */
type Posted<T> = AuthoredByCurrentUser<
  WritePolicyAnyOf<T, [
    TrustedActionWrite<unknown, typeof submit, "Post", "FabriChat">,
    TrustedActionWrite<unknown, typeof obliterate, "Obliterate", "FabriChat">,
  ]>
>;

/** One piece in the shared attachment picker. */
export interface Card {
  item?: InstanceRef<Attachment>;
  note?: InstanceRef<RoomNote>;
  pinChanges: number;
  room: string;
  title: string;
  kind: string;
  value: string;
}

interface Body {
  author: Posted<Principal>;
  name: Posted<string>;
  text: AuthoredByCurrentUser<
    WritePolicyAnyOf<string, [
      TrustedActionWrite<unknown, typeof submit, "Post", "FabriChat">,
      TrustedActionWrite<unknown, typeof submit, "Delete", "FabriChat">,
      TrustedActionWrite<unknown, typeof saveEdit, "Edit", "FabriChat">,
      TrustedActionWrite<unknown, typeof obliterate, "Obliterate", "FabriChat">,
    ]>
  >;
  /** When the author posted it. A body from before this field has none. */
  posted?: Posted<number>;
}

/** A tombstone keeps its location and time. Obliteration also clears the byline. */
export interface Message {
  room: string;
  body?: Body;

  /** Not shown. Earlier versions stored the text "Just now" here. */
  stamp: string;

  /** When it was sent, in seconds since 1970. */
  sent: number;
  replies: number;
  edited: boolean;
  status: string;
  moderatedBy?: AuthoredByCurrentUser<
    TrustedActionWrite<Principal, typeof obliterate, "Obliterate", "FabriChat">
  >;
  quote?: Message;
  root?: Message;
  card?: Card;
  file?: SharedFile;
  threadTitle?: TrustedActionWrite<
    string,
    typeof retitleThread,
    "RenameThread",
    "FabriChat"
  >;
}

/** A roster entry is keyed by actor within one room. */
export interface Member {
  room: string;
  actor: Principal;
  name: AuthoredByCurrentUser<string>;
  profile?: InstanceRef<ProfileView>;
}

interface Reaction {
  message: Message;
  actor: Principal;
  emoji: AuthoredByCurrentUser<string>;
}

/** A file is posted by copying its receipt-bound reference from the user's drafts. */
interface SharedFile extends Entry {}

export interface PendingFile extends Entry {}

/** Live display name for a room member, falling back to the joined snapshot. */
export function memberName(member: Member): string {
  const live = viewDisplayName(member.profile, member.actor);
  return live === "" ? member.name : live;
}

interface Invitation {
  role: string;
  subject: Principal;
}

/** Room membership, invitations and the shared timeline. */
export interface Conversation extends Chat {
  /** The binding of installed rooms, empty on creation. */
  attachments: Members<Attachment>;

  /** The live piece the viewer chose in Home. */
  library?: Wish<
    InstanceRef<Attachment>,
    "home",
    "shareablePiece"
  >;
  invitations: Default<Invitation[], []>;
  departed: PerUser<Default<boolean, false>>;
  deleted: Default<boolean, false>;
}

/** Shared rows, personal selections and session editors. */
export interface Chat {
  /** Name from the latest rename. Empty until an owner confirms the first. */
  title: TrustedActionWrite<
    Default<string, "">,
    typeof retitle,
    "RenameRoom",
    "FabriChat"
  >;

  /** Name that the room is created with. The page shows it until a rename. */
  firstTitle: Default<string, "Design studio">;

  invitee?: PerSession<Principal>;
  direct: Default<string, "group">;
  uploads: PerUser<Default<PendingFile[], []>>;
  files: Default<SharedFile[], []>;
  bodies: Default<Body[], []>;
  messages: Default<Message[], []>;
  cards: Default<Card[], []>;
  reactions: WritePolicyAnyOf<Default<Reaction[], []>, [
    TrustedActionWrite<unknown, typeof react, "React", "FabriChat">,
    TrustedActionWrite<unknown, typeof submit, "Delete", "FabriChat">,
    TrustedActionWrite<unknown, typeof obliterate, "Obliterate", "FabriChat">,
  ]>;
  members: Default<Member[], []>;
  profile?: Wish<InstanceRef<ProfileView>, "home", "profile">;
  current: Default<string, "studio">;
  count: PerSession<Default<number, 30>>;
  thread?: PerUser<Message>;
  quote?: PerUser<Message>;
  picked?: PerUser<Card>;
  editing?: PerSession<Message>;

  /** Changed text of the message in `editing`. Absent until it is changed. */
  revision?: PerSession<string>;
  pending?: PerUser<Message>;
  strip: PerUser<Default<boolean, false>>;
  replyDraft: PerSession<Default<string, "">>;
  draft: PerSession<Default<string, "">>;
}

/** The current room and the viewer's message selection. */
type Selection = Pick<
  Chat,
  | "current"
  | "messages"
  | "pending"
  | "strip"
  | "editing"
  | "revision"
  | "picked"
  | "quote"
>;

/** Selects a message for a quote, edit or removal. */
export const select = handler<
  { target: Message; mode: string },
  Selection
>(
  ({ target, mode }, s, { issuer }) => {
    if (!s.messages.includes(target) || target.room !== s.current) {
      throw new Error("Message unavailable.");
    }
    if (mode === "delete" || mode === "strip") {
      s.editing = undefined;
      s.quote = undefined;
      s.pending = target;
      s.strip = mode === "strip";
      return;
    }
    s.pending = undefined;
    if (target.status !== "live") {
      throw new Error("Message deleted.");
    }
    if (mode === "edit") {
      if (target.body === undefined || target.body.author !== issuer) {
        throw new Error("Only the author can edit.");
      }
      if (s.editing !== target) s.revision = undefined;
      s.editing = target;
      s.picked = undefined;
      s.quote = undefined;
    } else {
      s.quote = target;
      s.editing = undefined;
    }
  },
);

/** Lists the verified Home profile once, only on an explicit room join. */
export const joinAsViewer = handler<
  void,
  Pick<Chat, "current" | "members" | "profile">
>((_, s, { issuer }) => {
  const name = displayName(s.profile, issuer);
  const room = s.current;
  if (name === "") return;
  const existing = s.members.find((p) => p.room === room && p.actor === issuer);
  if (existing !== undefined) {
    if (existing.profile === undefined && s.profile !== undefined) {
      existing.profile = s.profile;
    }
    return;
  }
  s.members.push({ room, actor: issuer, name, profile: s.profile });
});

/** A text control supplies its new value under detail. */
export interface Change {
  detail: { value: string };
}

/** Reads a shared title with the viewer’s access to its provider. */
export function pieceTitle(card: Card): string {
  const item = card.item;
  return item === undefined || isUnavailable(item.title)
    ? card.title
    : item.title;
}

/** Mounts local notes and shows the accessible title of remote pieces. */
export const Preview = pattern((s: PatternState<{ card: Card }>) => {
  const c = s.card;
  return {
    [UI]: (
      <div style="padding:10px;box-shadow:0 2px 6px #dbe1ed;margin-top:6px;background-color:#ffffff;border-radius:9px;border-color:#dce4ef;border-width:1px;border-style:solid">
        {c.kind !== "reference" && c.item !== undefined && (
          <span>{c.item}</span>
        )}
        {c.note !== undefined && (
          <span>
            {c.note}
            <small>Pin changes · {c.pinChanges}</small>
          </span>
        )}
        <strong>{pieceTitle(c)}</strong>
        {c.kind === "note" && <cf-markdown content={c.value} />}
        {c.kind === "poll" && <p>{c.value}</p>}
        {c.kind === "file" && <p>📎 {c.value}</p>}
        {c.kind === "link" && (
          <p>
            <a href={c.value}>
              {c.value}
            </a>
          </p>
        )}
        {c.kind === "invite" && <p>✉ Join {c.value}</p>}
      </div>
    ),
  };
});

type Bubble = {
  name: string;
  own: boolean;
  stamp: string;
  edited: boolean;
  text: string;
  live: boolean;
  quoted: string;
};

/** Day and time of a message. A pattern does not learn its reader's time zone. */
export function sentAt(m: Message): string {
  return `${
    new Date(m.sent * 1000).toISOString().slice(0, 16).replace("T", " ")
  } UTC`;
}

/** The text shown for a quoted message, which can be deleted later. */
export function quotedText(m: Message): string {
  return m.status === "live" ? m.body?.text ?? "" : "Message deleted";
}

/** Projects a message and its quote independently of the visible window. */
export function bubble(m: Message, viewer: Principal): Bubble {
  return {
    name: m.body?.name ?? "",
    stamp: sentAt(m),
    own: m.body?.author === viewer,
    edited: m.edited,
    live: m.status === "live",
    text: m.body?.text ?? "",
    quoted: m.quote === undefined ? "" : quotedText(m.quote),
  };
}

/** Shows the same message in the timeline and drawer. */
export const MessageRow = pattern((
  { content: m }: PatternState<{ content: Bubble }>,
) => ({
  [UI]: (
    <article style="display:flex;gap:10px;margin-top:12px">
      {m.name !== "" && (
        <span
          role="img"
          aria-label={m.name}
          style="width:28px;height:28px;line-height:28px;text-align:center;border-radius:50%;background-color:#e1eaff;color:#315cc8"
        >
          {m.name.slice(0, 1)}
        </span>
      )}
      <div style="flex-grow:1;min-width:0">
        <strong>{m.own ? "You" : m.name}</strong>{" "}
        <small style="color:#6c788d">
          {m.stamp} {m.edited ? "(edited)" : ""}
        </small>
        <div
          style={{
            backgroundColor: m.own ? "#e1eaff" : "#f1f4f8",
            padding: "10px",
            borderRadius: "14px",
          }}
        >
          {m.quoted !== "" && (
            <blockquote style="padding:8px;margin:6px;background-color:#ffffff;color:#516486;border-radius:6px">
              {m.quoted}
            </blockquote>
          )}
          {m.live ? <cf-markdown content={m.text} /> : <em>Message deleted</em>}
        </div>
      </div>
    </article>
  ),
}));

interface Write {
  erase: boolean;
  inThread: boolean;
}

type Submission = Pick<
  Chat,
  | "uploads"
  | "files"
  | "profile"
  | "draft"
  | "replyDraft"
  | "messages"
  | "current"
  | "pending"
  | "bodies"
  | "editing"
  | "reactions"
  | "picked"
  | "cards"
  | "quote"
  | "thread"
>;

/** Closes only the editor for the committed message. */
export function finishEdit(
  s: PatternState<Pick<Chat, "editing" | "revision">>,
  target: Message,
) {
  target.edited = true;
  // The signed template binds the selected row even when its labeled session
  // reference is absent from the event. Preserve a different open editor.
  if (s.editing === undefined || s.editing === target) {
    s.editing = undefined;
    s.revision = undefined;
  }
}

type EditState = Pick<
  Chat,
  "editing" | "revision" | "messages" | "current" | "profile" | "pending"
>;

/** Binds the signed save to the displayed row even if the selection changes. */
export const saveEdit: (s: EditState) => Verb<{ message: Message }> = handler<
  { message: Message },
  EditState
>(
  ({ message }, s, { issuer }) => {
    if (displayName(s.profile, issuer) === "") {
      throw new Error("Set a profile first.");
    }
    if (s.pending !== undefined) throw new Error("Finish removal first.");
    const body = message.body;
    if (
      body === undefined || body.author !== issuer ||
      !s.messages.includes(message) || message.room !== s.current ||
      message.status !== "live"
    ) throw new Error("Only the author can edit.");
    const text = s.revision ?? body.text;
    if (
      text.trim() === "" && message.card === undefined &&
      message.file === undefined
    ) throw new Error("Empty message.");
    body.text = text;
    finishEdit(s, message);
  },
);

/** Checks the issuer for every change to an authored message. */
export const submit: (state: Submission) => Verb<Write> = handler<
  Write,
  Submission
>(
  ({ erase, inThread }, s, { issuer, time }) => {
    const name = displayName(s.profile, issuer);
    const text = inThread ? s.replyDraft : s.draft;
    if (!erase && s.pending !== undefined) {
      throw new Error("Finish removal first.");
    }
    const key = s.current;
    if (name.trim() === "") {
      throw new Error("Set a profile first.");
    }
    if (!erase && s.editing !== undefined) {
      throw new Error("Finish editing first.");
    }
    if (erase) {
      const edit = s.pending;
      if (edit === undefined) throw new Error("Choose a message.");
      const body = edit.body;
      if (body === undefined) throw new Error("No author.");
      if (inThread) throw new Error("Finish editing before replying.");
      if (
        !s.messages.includes(edit) || edit.room !== key ||
        body.author !== issuer || edit.status !== "live"
      ) throw new Error("Only the author can edit.");
      body.text = "";
      edit.status = "deleted";
      edit.card = undefined;
      if (edit.file !== undefined) s.files.remove(edit.file);
      edit.file = undefined;
      edit.quote = undefined;
      edit.edited = false;
      s.pending = undefined;
      for (const reaction of s.reactions.filter((r) => r.message === edit)) {
        s.reactions.remove(reaction);
      }
      return;
    }
    const root = inThread ? s.thread : undefined;
    const quote = inThread ? undefined : s.quote;
    const card = inThread ? undefined : selection(s.picked);
    const upload = inThread ? undefined : s.uploads.at(0);
    if (text.trim() === "" && card === undefined && upload === undefined) {
      throw new Error("Empty message.");
    }
    if (
      card !== undefined &&
      (!s.cards.includes(card) || card.room !== key)
    ) throw new Error("Attachment unavailable.");
    if (
      inThread &&
      (root === undefined || !s.messages.includes(root) ||
        root.room !== key || root.root !== undefined)
    ) throw new Error("Unknown thread.");
    if (
      quote !== undefined &&
      (!s.messages.includes(quote) || quote.room !== key ||
        quote.status !== "live" || (quote !== root && quote.root !== root))
    ) throw new Error("Invalid quote.");
    if (root !== undefined) root.replies = root.replies + 1;
    // Read the occurrence created in this transaction to link the timeline row.
    s.bodies.push({ name, author: issuer, text, posted: time });
    const body = s.bodies.at(-1);
    if (body === undefined) throw new Error("No body.");
    if (upload !== undefined) {
      s.files.push({ name: upload.name, file: upload.file });
      s.uploads.remove(upload);
    }
    s.messages.push({
      file: upload === undefined ? undefined : s.files.at(-1),
      replies: 0,
      room: key,
      body,
      sent: time,
      stamp: "",
      edited: false,
      status: "live",
      root,
      quote,
      card,
    });
    if (!inThread) {
      s.picked = undefined;
      s.quote = undefined;
    }
    if (inThread) s.replyDraft = "";
    else s.draft = "";
  },
);

type Moderation = Pick<
  Chat,
  | "direct"
  | "files"
  | "messages"
  | "pending"
  | "current"
  | "reactions"
  | "bodies"
>;

/** Removes the authored row and records the acting moderator on the tombstone. */
export const obliterate: (state: Moderation) => Verb<{ confirm: boolean }> =
  handler<RequiresOwner<{ confirm: boolean }>, Moderation>(
    ({ confirm }, s, { issuer }) => {
      if (!confirm) return;
      const m = s.pending;
      if (m === undefined) throw new Error("Choose a message.");

      const body = m.body;
      if (body === undefined) throw new Error("No author.");
      const key = s.current;

      if (
        !s.messages.includes(m) || m.room !== key ||
        (m.status !== "live" && m.status !== "deleted")
      ) throw new Error("Message unavailable.");
      if (s.direct === "direct") {
        if (body.author !== issuer) {
          throw new Error("Only the author can remove this message.");
        }
      }
      body.text = "";
      m.body = undefined;
      s.bodies.remove(body);
      m.status = "obliterated";
      m.moderatedBy = issuer;
      s.pending = undefined;

      m.card = undefined;
      if (m.file !== undefined) s.files.remove(m.file);
      m.file = undefined;
      m.quote = undefined;
      m.edited = false;
      for (const r of s.reactions.filter((r) => r.message === m)) {
        s.reactions.remove(r);
      }
    },
  );

/** The message surface used by both conversation lists. */
export default MessageRow;

type TitleState = Pick<Chat, "title" | "direct">;
/** Group names are changed on an owner-reviewed surface. */
export const retitle: (s: TitleState) => Verb<Change> = handler<
  RequiresOwner<Change>,
  TitleState
>(({ detail }, s) => {
  const title = detail.value.trim();
  if (title === "" || s.direct === "direct") {
    throw new Error("Enter a group name.");
  }
  s.title = title;
});

type ReactionState = Pick<
  Chat,
  "current" | "messages" | "reactions" | "profile"
>;
type ReactionEvent = { message: Message; emoji: string };
/** Toggles one issuer’s reaction to a live message. */
export const react: (s: ReactionState) => Verb<ReactionEvent> = handler<
  ReactionEvent,
  ReactionState
>(
  ({ message, emoji }, s, { issuer }) => {
    const name = displayName(s.profile, issuer);
    const m = message;
    if (
      !s.messages.includes(m) || m.status !== "live" || m.room !== s.current ||
      name === ""
    ) throw new Error("Reaction unavailable.");
    if (!isSingleEmoji(emoji)) {
      throw new Error("Choose one emoji.");
    }

    const old = s.reactions.find((r) =>
      r.message === m && r.actor === issuer && r.emoji === emoji
    );
    if (old !== undefined) s.reactions.remove(old);
    else {
      s.reactions.push({ message: m, actor: issuer, emoji });
    }
  },
);

type ThreadTitleState = Pick<Chat, "thread" | "messages" | "current">;

/** A writer can retitle only a root in the current room. */
export const retitleThread: (s: ThreadTitleState) => Verb<Change> = handler<
  Change,
  ThreadTitleState
>(({ detail }, s) => {
  const root = s.thread;
  if (
    root === undefined || !s.messages.includes(root) ||
    root.room !== s.current || root.root !== undefined
  ) throw new Error("Open a thread first.");
  const name = detail.value.trim();
  if (name === "") throw new Error("Enter a thread title.");
  root.threadTitle = name;
});

/** Closes the selected message action without changing the draft. */
export function cancelAction(
  s: PatternState<Pick<Chat, "quote" | "editing" | "revision" | "pending">>,
) {
  s.quote = undefined;
  s.editing = undefined;
  s.revision = undefined;
  s.pending = undefined;
}

/** A piece another member withdrew stops being a pending attachment. */
export function selection(card: Card | undefined): Card | undefined {
  return card?.kind === "removed" ? undefined : card;
}

/** Opens a thread in the current room or closes the selected one. */
export function focusThread(
  s: PatternState<Pick<Chat, "current" | "messages" | "thread">>,
  target: Message,
  close: boolean,
) {
  if (close) {
    s.thread = undefined;
    return;
  }
  if (
    !s.messages.includes(target) || target.root !== undefined ||
    target.room !== s.current
  ) {
    throw new Error("Invalid root.");
  }
  s.thread = target;
}

export const cancel = handler<
  void,
  Pick<Chat, "quote" | "editing" | "revision" | "pending">
>(
  (_, s) => {
    cancelAction(s);
  },
);
export const focus = handler<
  { target: Message; close: boolean },
  Pick<Chat, "current" | "messages" | "thread">
>(({ target, close }, s) => {
  focusThread(s, target, close);
});
