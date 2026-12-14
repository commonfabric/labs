// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Room placements, attachment previews and message rendering. */

import {
  type AuthoredByCurrentUser,
  type Default,
  handler,
  type InstanceRef,
  pattern,
  type PatternState,
  type PerSession,
  type PerUser,
  type Principal,
  UI,
  type Verb,
  type Wish,
  type WriteAuthorizedBy,
} from "@commonfabric/pattern-language";

import type { Attachment } from "./pieces.tsx";

/** Stamps the issuer and restricts a field to the declared handlers. */
type Reviewed<T, Writer> = AuthoredByCurrentUser<WriteAuthorizedBy<T, Writer>>;

/** A room label is computed from the placement's public minimum. */
export type Place = { kind: "group"; title: string } | {
  kind: "direct";
  peer: string;
} | { kind: "shared"; container: string };

/** A fixture owner identifies the moderator of a nondirect room. */
export interface Room {
  key: string;
  place: Place;
  owner: Principal;
}

/** One piece in the shared attachment picker. */
export interface Card {
  item?: InstanceRef<Attachment>;
  pinChanges: number;
  room: string;
  title: string;
  kind: string;
  value: string;
}

interface Body {
  author: Reviewed<Principal, typeof submit>;
  name: Reviewed<string, typeof submit>;
  text: Reviewed<string, readonly [typeof submit, typeof obliterate]>;
}

/** A tombstone keeps its location and time. Obliteration also clears the byline. */
export interface Message {
  room: string;
  body?: Body;
  stamp: string;
  sent: number;
  replies: number;
  edited: boolean;
  status: string;
  moderatedBy?: Reviewed<Principal, typeof obliterate>;
  quote?: Message;
  root?: Message;
  card?: Card;
}

/** A roster entry is keyed by actor within one room. */
export interface Member {
  room: string;
  actor: Principal;
  name: AuthoredByCurrentUser<string>;
}

interface Reaction {
  message: Message;
  actor: Principal;
  emoji: AuthoredByCurrentUser<string>;
}

/** An invitation for one principal in the readable catalog. */
export interface Offer {
  room: string;
  recipient: Principal;
  sender: AuthoredByCurrentUser<Principal>;
}

/** Public identity resolved in the viewer's home. */
interface SelectedProfile {
  /** Owner of the name. */
  principal: Principal;

  /** Display name shown on new messages. */
  name: string;
}

/** Returns a name only for the authenticated actor. */
export function displayName(
  profile: SelectedProfile | undefined,
  actor: Principal,
) {
  return profile !== undefined && profile.principal === actor
    ? profile.name.trim()
    : "";
}

/** Shared rows, personal selections and session editors. */
export interface Chat {
  offers: Default<Offer[], []>;
  rooms: Default<Room[], []>;
  bodies: Default<Body[], []>;
  messages: Default<Message[], []>;
  cards: Default<Card[], []>;
  reactions: Default<Reaction[], []>;
  members: Default<Member[], []>;
  profile?: Wish<SelectedProfile, "home", "profile">;
  current: PerUser<Default<string, "studio">>;
  count: PerSession<Default<number, 30>>;
  thread?: PerUser<Message>;
  quote?: PerUser<Message>;
  picked?: PerUser<Card>;
  editing?: PerUser<Message>;
  pending?: PerUser<Message>;
  strip: PerUser<Default<boolean, false>>;
  replyDraft: PerSession<Default<string, "">>;
  draft: PerSession<Default<string, "">>;
}

/** A text control supplies its new value under detail. */
export interface Change {
  detail: { value: string };
}

/** Adapts each catalog entry to the room selector. */
export const Placement = pattern((s: PatternState<{ room: Room }>) => {
  const p = s.room.place;
  return {
    [UI]: (
      <span>
        {p.kind === "group"
          ? "# " + p.title
          : p.kind === "direct"
          ? "● " + p.peer
          : "↗ " + p.container}
      </span>
    ),
  };
});

/** Shows the room catalog content below the independently mounted provider. */
export const Preview = pattern((s: PatternState<{ card: Card }>) => {
  const c = s.card;
  return {
    [UI]: (
      <div style="padding:10px;box-shadow:0 2px 6px #dbe1ed;margin-top:6px;background-color:#ffffff;border-radius:9px;border-color:#dce4ef;border-width:1px;border-style:solid">
        <strong>{s.card.title}</strong>
        {c.kind === "note" && <cf-markdown content={c.value} />}
        {c.kind === "poll" && <p>{c.value}</p>}
        {c.kind === "file" && <p>📎 {c.value}</p>}
        {c.kind === "link" && (
          <p>
            <a href={c.value} target="_blank" rel="noopener noreferrer">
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

/** Projects a message and its quote independently of the visible window. */
export function bubble(m: Message, viewer: Principal): Bubble {
  return {
    name: m.body?.name ?? "",
    stamp: m.stamp,
    own: m.body?.author === viewer,
    edited: m.edited,
    live: m.status === "live",
    text: m.body?.text ?? "",
    quoted: m.quote === undefined
      ? ""
      : m.quote.status === "live"
      ? m.quote.body?.text ?? ""
      : "Message deleted",
  };
}

/** Shows the same message in the timeline and drawer. */
export const MessageRow = pattern((
  { content: m }: PatternState<{ content: Bubble }>,
) => ({
  [UI]: (
    <article style="display:flex;gap:10px;margin-top:12px">
      {m.name !== "" && (
        <cf-profile-badge
          role="img"
          aria-label={m.name}
          variant="circle"
          size="sm"
          fallbackName={m.name}
          noNavigate
        />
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
  text: string;
  inThread: boolean;
  /** Display snapshot from the wish. Authorship always comes from the issuer. */
  name: string;
}

type Submission = Pick<
  Chat,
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
  | "members"
  | "quote"
  | "thread"
>;

/** Checks the issuer for every change to an authored message. */
export const submit: (state: Submission) => Verb<Write> = handler<
  Write,
  Submission
>(
  ({ erase, text, inThread, name }, s, { issuer, time }) => {
    if (!erase && s.pending !== undefined) {
      throw new Error("Finish removal first.");
    }
    const key = s.current;
    if (name.trim() === "") {
      throw new Error("Set a profile first.");
    }
    const edit = erase ? s.pending : s.editing;
    if (erase && edit === undefined) throw new Error("Choose a message.");
    if (edit !== undefined) {
      const body = edit.body;
      if (body === undefined) throw new Error("No author.");
      if (inThread) throw new Error("Finish editing before replying.");
      if (
        !s.messages.includes(edit) || edit.room !== key ||
        body.author !== issuer || edit.status !== "live"
      ) throw new Error("Only the author can edit.");
      if (erase) {
        body.text = "";
        edit.status = "deleted";
        edit.card = undefined;
        edit.quote = undefined;
        edit.edited = false;
        s.pending = undefined;
        for (const reaction of s.reactions.filter((r) => r.message === edit)) {
          s.reactions.remove(reaction);
        }
        return;
      }
      if (text.trim() === "" && edit.card === undefined) {
        throw new Error("Empty message.");
      }
      body.text = text;
      edit.edited = true;
      s.editing = undefined;
    } else {
      const root = inThread ? s.thread : undefined;
      const quote = s.quote;
      const card = s.picked;
      if (text.trim() === "" && card === undefined) {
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
      if (!s.members.some((p) => p.room === key && p.actor === issuer)) {
        s.members.push({ room: key, actor: issuer, name });
      }
      if (root !== undefined) root.replies = root.replies + 1;
      // Read the occurrence created in this transaction to link the timeline row.
      s.bodies.push({ name, author: issuer, text });
      const body = s.bodies.at(-1);
      if (body === undefined) throw new Error("No body.");
      s.messages.push({
        replies: 0,
        room: key,
        body,
        sent: time,
        stamp: "Just now",
        edited: false,
        status: "live",
        root,
        quote,
        card,
      });
    }
    if (inThread) s.replyDraft = "";
    else s.draft = "";
    s.picked = undefined;
    s.quote = undefined;
  },
);

type Moderation = Pick<
  Chat,
  "rooms" | "messages" | "pending" | "current" | "reactions" | "bodies"
>;

/** Removes the authored row and records the acting moderator on the tombstone. */
export const obliterate: (state: Moderation) => Verb<{ confirm: boolean }> =
  handler<{ confirm: boolean }, Moderation>(({ confirm }, s, { issuer }) => {
    if (!confirm) return;
    const m = s.pending;
    if (m === undefined) throw new Error("Choose a message.");

    const body = m.body;
    if (body === undefined) throw new Error("No author.");
    const key = s.current;
    const room = s.rooms.find((r) => r.key === key);
    if (
      !s.messages.includes(m) || room === undefined || m.room !== room.key ||
      (m.status !== "live" && m.status !== "deleted")
    ) throw new Error("Message unavailable.");
    if (room.place.kind === "direct") {
      if (body.author !== issuer) {
        throw new Error("Only the author can remove this message.");
      }
    } else if (room.owner !== issuer) {
      throw new Error("Only the owner can remove this message.");
    }
    body.text = "";
    m.body = undefined;
    s.bodies.remove(body);
    m.status = "obliterated";
    m.moderatedBy = issuer;
    s.pending = undefined;

    m.card = undefined;
    m.quote = undefined;
    m.edited = false;
    for (const r of s.reactions.filter((r) => r.message === m)) {
      s.reactions.remove(r);
    }
  });

/** The message surface used by both conversation lists. */
export default MessageRow;
