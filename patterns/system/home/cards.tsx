// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Linked views for Home's local piece directory. */

import {
  type Default,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

/** A local preview belonging to a directory entry. */
export interface Piece {
  did: string;
  title: string;
  summary: string;
  task: boolean;
  done: boolean;
}

/** A note preview follows the piece's row identity across list changes. */
export const NoteCard = pattern((
  { piece }: PatternState<{ piece: Piece }>,
) => ({
  [UI]: (
    <article>
      <strong>{piece.title}</strong>
      <cf-markdown
        style="font-size:14px;color:#485f60"
        content={piece.summary}
      />
    </article>
  ),
}));

/** A task preview shows the status stored on the same row. */
export const TaskCard = pattern((
  { piece }: PatternState<{ piece: Piece }>,
) => ({
  [UI]: (
    <article>
      <strong>{piece.title}</strong>{" "}
      <cf-badge style="background-color:#ddf2eb;color:#205649;font-size:12px">
        {piece.done ? "Done" : "To do"}
      </cf-badge>
      <p style="color:#666;margin:4px 0">{piece.summary}</p>
    </article>
  ),
}));

/** Display facts supplied by a private inbox adapter. */
export interface Refusal {
  code: string;
  noticed: string;
  own: boolean;
}

/** Owner warning with no capability to replace the inbox. */
export const InboxNotice = pattern((
  { entry }: PatternState<{ entry: Refusal }>,
) => ({
  [UI]: (
    <aside
      id="home-private-inbox-refusal"
      role="alert"
      style="background-color:#fffaed;color:#634413;border:1px solid #eddbac;border-left:4px solid #dda444;padding:12px 16px;border-radius:10px;margin:20px 24px 0"
    >
      <h2 style="display:flex;align-items:center;gap:8px;font-size:15px;margin:0 0 6px">
        <svg width="18" height="18" viewBox="0 0 18 18">
          <circle cx="9" cy="9" r="8" fill="#8c5b0b" />
          <path d="M9 4 V10 M9 12 V14" stroke="white" />
        </svg>
        Shares may not reach you
      </h2>
      <div style="font-size:14px;line-height:1.5">
        One of your profiles points others at an inbox Home can't use, so what
        they share with you may not arrive.{" "}
        {entry.code === "inbox-home-space" && (
          <span>It is in your Home space, where nobody else may deliver.</span>
        )}
        {entry.code === "inbox-profile-space" && (
          <span>
            It is in the profile's own space, and an inbox needs a space of its
            own.
          </span>
        )}
        {entry.code === "inbox-access-refused" && (
          <span>Home was refused access to it.</span>
        )}
        {entry.code === "inbox-adoption-acl-mismatch" && (
          <span>
            Its space does not make you its owner, or does not let others
            deliver to it. A loom daemon of yours running as another identity is
            one way this happens, and loom shares still reach that daemon.
          </span>
        )}
        {entry.code === "inbox-offers-invalid" && (
          <span>It holds no list of offers.</span>
        )}
        {entry.code === "inbox-receive-missing" && (
          <span>It has no way to receive offers.</span>
        )}
      </div>
      <p style="font-size:12px;color:#666;margin:6px 0">
        Reason:{" "}
        <code>{entry.code === "" ? "none given" : entry.code}</code>. First
        noticed {entry.noticed}.
      </p>
      {entry.own
        ? (
          <span id="home-private-inbox-own-refused">
            The refused inbox is Home's own, so Home has no other inbox to use
            instead.
          </span>
        )
        : (
          <span style="font-size:12px">
            Use the trusted Home screen to replace this inbox. A loom daemon
            using another identity may stop receiving shares.
          </span>
        )}
    </aside>
  ),
}));

/** Directory metadata and the local membership revision. */
export interface SharedSpace {
  did: string;
  title: string;
  host: string;
  kind: string;
  membership: string;
  revision: number;
  receipt: string;
}

/** The same saved room can appear in Chats and Social spaces. */
export const SpaceDetails = pattern((
  { space }: PatternState<{ space: SharedSpace }>,
) => ({
  [UI]: (
    <div style="flex:1 1 200px;overflow-wrap:anywhere">
      <strong>{space.title === "" ? space.did : space.title}</strong>
      <p style="margin:8px 0">
        <cf-badge style="background-color:#def4e9;font-size:12px">
          {space.kind} · {space.membership}
        </cf-badge>
      </p>
      <code>{space.did}</code>
      <div style="color:#666;font-size:12px">{space.host}</div>
    </div>
  ),
}));

/** One agent request. `title` is its identifier. */
export interface Run {
  title: string;
  status: string;
  space: Default<string, "">;
  queue: Default<string, "">;
}

/** Names each run and its current status for the harness. */
export function agentRuns(runs: Run[]) {
  return runs.map((r) => ({
    queue: r.queue,
    requestId: r.title,
    space: r.space,
    status: r.status === "Completed"
      ? "completed"
      : r.status === "Canceled"
      ? "canceled"
      : r.status === "In progress"
      ? "claimed"
      : "pending",
  }));
}

/** The suggestion list that a resources instance offers to consumers. */
export interface Resources {
  /** Availability and freshness of the current list. */
  suggestionsStatus: "missing" | "unavailable" | "stale" | "fresh";

  /** Cards in the provider's rank order. */
  suggestions?: {
    /** Stable identity of the suggestion. */
    id: string;

    /** Revision to which the card belongs. */
    card_revision: string;

    /** Headline for the card. */
    title: string;

    /** Text of the suggestion. */
    body: string;
  }[];
}
