/** Checks reviewed grants and bounds each owner's and session's start history. */

import {
  type Default,
  handler,
  type InstanceRef,
  type PatternState,
  type PerSession,
  type PerUser,
  type Principal,
  type RequiresOwner,
} from "@commonfabric/pattern-language";

/** A personal shortcut to a conversation in its own space. */
export interface Conversation {
  address: string;
  target?: InstanceRef<{ title: string }>;
  title: string;
  peer?: Principal;
  deleted: boolean;
}

/** Reviewed title and invitation for a single start. */
export interface Proposal {
  /** Session that submitted the proposal. */
  session: number;

  /** Display title copied into the room. */
  title: string;

  /** Only direct chats receive a writer grant at creation. */
  direct: boolean;

  /** Counterpart for a direct chat. */
  recipient?: Principal;
}

/** A completed shell run is identified by the room it created. */
interface StartOutcome {
  /** Session recorded before the shell began creating the room. */
  session: number;

  /** Address returned by the shell, also used for callback retries. */
  root: string;

  /** Time of the first callback in seconds. */
  at: number;
}

/** The shell reports the new root and the exact grants it made. */
interface Created {
  /** Address of the room root. */
  root: string;

  /** Resolved by the host on the connection that sends the callback. */
  target?: InstanceRef<{ title: string }>;

  /** Grants in addition to the creator's ownership. */
  subjects: { role: string; subject: Principal }[];

  /** Text that the run gave the room's inputs, by input number. */
  texts?: { id: number; value: string }[];
}

/** Personal and session records for completed starts. */
export interface Starts {
  rooms: PerUser<Default<Conversation[], []>>;
  selected?: PerSession<Conversation>;
  name: PerSession<Default<string, "">>;
  recipient?: PerUser<Principal>;

  /** Completed starts shared by this owner's sessions, in commit order. */
  requests: PerUser<Default<StartOutcome[], []>>;

  /** Number of sessions that have started a conversation for this owner. */
  sessions: PerUser<Default<number, 0>>;

  /** Identifies this tab's starts even when the callback uses another connection. */
  startSession: PerSession<Default<number, 0>>;
}

/** Whether the shell granted precisely the reviewed direct counterpart. */
function grantsMatch(proposal: Proposal, subjects: Created["subjects"]) {
  return proposal.direct
    ? proposal.recipient !== undefined && subjects.length === 1 &&
      subjects.at(0)?.subject === proposal.recipient &&
      subjects.at(0)?.role === "writer"
    : subjects.length === 0;
}

/** Associates a session with its starts before handing off to the shell. */
export function beginStart(
  s: PatternState<Pick<Starts, "startSession" | "sessions" | "selected">>,
) {
  if (s.startSession === 0) {
    const next = s.sessions + 1;
    s.sessions = next;
    s.startSession = next;
  }
  s.selected = undefined;
  return s.startSession;
}

/** Begins the start of a new proposal and leaves room for it among the last
 * sixteen. The shell can still finish a creation whose proposal was discarded.
 */
export function reserveProposal(
  s: PatternState<
    Pick<Starts, "startSession" | "sessions" | "selected"> & {
      proposals: Proposal[];
    }
  >,
) {
  for (const old of s.proposals.slice(0, -15)) s.proposals.remove(old);
  return beginStart(s);
}

/** Returns this tab's latest sixteen results, newest first. */
export function outcomes(requests: StartOutcome[], session: number) {
  return requests.filter((r) => r.session === session).slice(-16)
    .toReversed();
}

/** Gives an explicit choice precedence over the last room this tab started. */
export function selection(
  rooms: Conversation[],
  selected: Conversation | undefined,
  last: StartOutcome | undefined,
) {
  return selected ??
    rooms.find((r) => !r.deleted && r.address === last?.root);
}

/** Prunes expired completions and reserves one slot for a new one. */
export function reserveStart(s: PatternState<Starts>, time: number) {
  const oldest = time - 5 * 86_400;
  for (const row of s.requests.filter((r) => r.at < oldest)) {
    s.requests.remove(row);
  }
  for (const row of s.requests.slice(0, -99)) s.requests.remove(row);
}

/** The manager owns proposal review. Completion only reads the proposal. */
type Completion = Starts & {
  /** Whether the manager still shows the latest proposal. */
  prepared: boolean;

  /** Proposals in the order of their review. */
  proposals: Proposal[];

  /** Number of the room's input that takes the title. */
  titleInput: number;
};

/** A callback stores a navigation address. It confers no authority on the target.
 * The shell can finish a run after its proposal was discarded and another one
 * was prepared, so the title and the grants select the proposal.
 */
export const created = handler<RequiresOwner<Created>, Completion>(
  ({ root, subjects, target, texts }, s, { time }) => {
    if (s.rooms.some((r) => r.address === root)) return;
    if (!root.startsWith("cf://") || !root.endsWith("/~root")) {
      throw new Error("Expected a room address.");
    }
    const input = (texts ?? []).find((b) => b.id === s.titleInput);
    const latest = s.prepared ? s.proposals.at(-1) : undefined;
    // An older shell does not say which title it gave the room.
    const proposal = input === undefined
      ? latest
      : s.proposals.findLast((p) =>
        p.title === input.value && grantsMatch(p, subjects)
      );
    if (proposal === undefined || !grantsMatch(proposal, subjects)) {
      throw new Error("Invitation differs from the reviewed proposal.");
    }
    s.rooms.push({
      address: root,
      target,
      title: proposal.title,
      peer: proposal.direct ? proposal.recipient : undefined,
      deleted: false,
    });
    if (proposal === latest) {
      s.prepared = false;
      s.recipient = undefined;
    }
    reserveStart(s, time);
    s.requests.push({ root, at: time, session: proposal.session });
  },
);

/** Only the room's trusted shell control can delete the space (CLIENT-93).
 * Removing a shortcut is personal and reversible, even after access ends.
 */
export const moveShortcut = handler<
  { room: Conversation; deleted: boolean },
  Pick<Starts, "rooms" | "selected">
>(({ room, deleted }, s) => {
  if (!s.rooms.includes(room)) throw new Error("Chat unavailable.");
  room.deleted = deleted;
  if (deleted && s.selected === room) s.selected = undefined;
});
