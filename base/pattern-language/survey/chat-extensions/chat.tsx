// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** A conversation mounts posted instances and instantiates installed references. */

// deno-lint-ignore cf-package/no-self-import -- This survey exercises the public authoring entry point.
import {
  type Confidential,
  type Default,
  handler,
  type InstanceRef,
  isUnavailable,
  pattern,
  type PatternState,
  type PerSession,
  type PerSpace,
  type Principal,
  type RequiresIntegrity,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";

import type {
  Adoption,
  Installation,
  InstallTarget,
  Message,
  MessageBody,
  ModeratorAuthored,
  Participants,
  Private,
  Reaction,
  ReactionRow,
} from "./interfaces.ts";

/** One choice in this host's picker. */
interface Entry extends Installation {}

/** Destination supplied by the participant's conversation directory. */
interface Destination {
  /** Name displayed on the confirmation surface. */
  name: string;

  /** Only the receiving operation is needed. */
  chat: InstanceRef<InstallTarget>;
}

/** Conversation membership and installation rights are separate. */
type Access = {
  /** Principals allowed to read and participate. */
  participants: Principal[];
};

/** State shared across the two lists and the bounded queries. */
interface Room extends Access {
  /** Principals allowed to extend the picker. */
  installers: Principal[];

  /** Conversations available for adoption. */
  destinations: Destination[];

  /** Ordered occurrences with participant-readable membership. */
  messages: PerSpace<
    Confidential<Default<Message<string>[], []>, Participants>
  >;

  /** Configured choices in installation order. */
  installed: PerSpace<Confidential<Default<Entry[], []>, Participants>>;

  /** Draft and published statements about specific occurrences. */
  reactions: PerSpace<Confidential<Default<ReactionRow[], []>, Participants>>;

  /** Instance ownership for removal with the last occurrence (DATA-80). */
  instances: PerSpace<
    Confidential<Default<InstanceRef<Reaction>[], []>, Participants>
  >;

  /** Search string in this session. */
  needle: PerSession<Private<Default<string, "">>>;

  /** Number of newer items beyond this window. */
  offset: PerSession<Default<number, 0>>;
}

/** Refuses a send by anyone outside the conversation. */
function requireParticipant(room: Access, issuer: Principal) {
  if (!room.participants.includes(issuer)) {
    throw new Error("Join this chat first.");
  }
}

const post = handler<
  { body: InstanceRef<MessageBody<string>> },
  Pick<Room, "messages" | "participants">
>(({ body }, room, { issuer }) => {
  requireParticipant(room, issuer);
  room.messages.push({ poster: issuer, body });
});

const install = handler<
  Installation,
  Pick<Room, "installed" | "participants" | "installers">
>(({ name, kind }, room, { issuer }) => {
  requireParticipant(room, issuer);
  if (!room.installers.includes(issuer)) {
    throw new Error("Installation refused.");
  }
  if (!room.installed.some((entry) => entry.kind === kind)) {
    room.installed.push({ name, kind });
  }
});

/** Checks the issuer and session of an outstanding draft. */
function requireDraft(row: ReactionRow, issuer: Principal) {
  if (row.issuer !== issuer || row.published || !row.openHere) {
    throw new Error("Draft unavailable.");
  }
}

const publishOnce = handler<
  void,
  { row: ReactionRow; participants: Principal[] }
>((_, state, { issuer }) => {
  requireParticipant(state, issuer);
  const row = state.row;
  if (row.published) return;
  requireDraft(row, issuer);
  row.published = true;
  row.openHere = false;
});

/** Arguments supplied by a picker beside an occurrence. */
type Choice = { message: Message<string>; entry: Entry };

const open = handler<Choice, Room>(({ message, entry }, room, { issuer }) => {
  requireParticipant(room, issuer);
  if (!room.messages.includes(message) || !room.installed.includes(entry)) {
    throw new Error("Choice unavailable.");
  }
  room.reactions.push({
    message,
    name: entry.name,
    kind: entry.kind,
    published: false,
    openHere: true,
  });
  const row = room.reactions.at(-1);
  if (row === undefined) throw new Error("Missing draft.");
  const instance = entry.kind({
    message: message.body,
    publish: publishOnce({ row, participants: room.participants }),
  });
  row.reaction = instance;
  room.instances.push(instance);
});

const cancel = handler<
  { reaction: ReactionRow },
  Pick<Room, "participants" | "instances" | "reactions">
>(({ reaction }, room, { issuer }) => {
  requireParticipant(room, issuer);
  requireDraft(reaction, issuer);
  const instance = reaction.reaction;
  if (instance === undefined || !room.reactions.includes(reaction)) {
    throw new Error("Draft unavailable.");
  }
  room.reactions.remove(reaction);
  room.instances.remove(instance);
});

const adopt = handler<Adoption, Pick<Room, "participants" | "reactions">>(
  ({ reaction, destination }, room, { issuer }) => {
    requireParticipant(room, issuer);
    if (!room.reactions.includes(reaction) || !reaction.published) {
      throw new Error("Reaction unavailable.");
    }
    // RULING-PENDING(LABEL-94) Only the reviewed gesture can release the choice.
    destination.install({ name: reaction.name, kind: reaction.kind });
  },
);

/** Target passed by an occurrence's controls. */
type Target = { item: Message<string> };

const hide = handler<Target, Access>(({ item }, room, { issuer }) => {
  requireParticipant(room, issuer);
  item.hidden = true;
});

const expand = handler<Target, Access>(({ item }, room, { issuer }) => {
  requireParticipant(room, issuer);
  item.expanded = !item.expanded;
});

const pin = handler<Target, Access>(({ item }, room, { issuer }) => {
  requireParticipant(room, issuer);
  item.body.pinned?.set(true);
});

/** Admission requires evidence on the referenced field before execution. */
type Feature = { item: Message<RequiresIntegrity<string, ModeratorAuthored>> };

// RULING-PENDING(LABEL-93) The event type checks evidence before any write.
const feature = handler<Feature, Access>(({ item }, room, { issuer }) => {
  requireParticipant(room, issuer);
  item.featured = true;
});

const page = handler<{ older: boolean }, Pick<Room, "offset" | "messages">>(
  ({ older }, room) => {
    room.offset = older
      ? Math.min(Math.max(0, room.messages.length - 50), room.offset + 50)
      : Math.max(0, room.offset - 50);
  },
);

const search = handler<{ detail: { value: string } }, Pick<Room, "needle">>(
  ({ detail }, state) => {
    state.needle = detail.value;
  },
);

/** Occurrence frame with the host's bound controls. */
interface Frame {
  /** Shared source of row identity and local display flags. */
  item: Message<string>;

  /** Choices currently installed in this conversation. */
  installed: Entry[];

  /** Reactions joined to this occurrence. */
  reactions: ReactionRow[];

  /** Named destinations for the confirmation control. */
  destinations: Destination[];

  /** Starts a fresh draft. */
  open: Verb<Choice>;

  /** Discards the session's draft. */
  cancel: Verb<{ reaction: ReactionRow }>;

  /** Sends the reference to the chosen conversation. */
  adopt: Verb<Adoption>;

  /** Suppresses this item for its reader. */
  hide: Verb<Target>;

  /** Toggles session detail. */
  expand: Verb<Target>;

  /** Writes through the provider's optional field. */
  pin: Verb<Target>;

  /** Marks a verified message. */
  feature: Verb<Feature>;
}

const MessageItem = pattern((state: PatternState<Frame>, { viewer }) => {
  const {
    item,
    installed,
    reactions,
    destinations,
    open,
    cancel,
    adopt,
    hide,
    expand,
    pin,
    feature,
  } = state;
  const body = item.body;
  const unavailable = isUnavailable(body) || isUnavailable(body[UI]) ||
    isUnavailable(body.summary);
  return {
    [UI]: (
      <article>
        {!item.hidden && (unavailable ? <p>Unavailable</p> : (
          <section>
            {body[UI] === undefined ? <p>{body.summary}</p> : <div>{body}</div>}
            {item.featured && <strong>Featured</strong>}
            <button type="button" onClick={() => expand({ item })}>
              {item.expanded ? "Collapse" : "Expand"}
            </button>
            {item.expanded && <p>{body.summary}</p>}
            <button type="button" onClick={() => hide({ item })}>Hide</button>
            {body.pinned !== undefined && (
              <button
                type="button"
                onClick={() => pin({ item })}
              >
                Pin
              </button>
            )}
            <button type="button" onClick={() => feature({ item })}>
              Feature
            </button>
            {installed.map((entry) => (
              <button
                type="button"
                onClick={() => open({ message: item, entry })}
              >
                {entry.name}
              </button>
            ))}
            {reactions.map((reaction) =>
              reaction.published
                ? (
                  <div>
                    {reaction.reaction}
                    <details>
                      <summary>ⓘ {reaction.name}</summary>
                      <div
                        data-ui-pattern="ChatAdoption"
                        data-ui-event-integrity="ChatAdoption"
                      >
                        {destinations.map((destination) => (
                          <cf-pattern-install
                            patternTitle={reaction.name}
                            destinationName={destination.name}
                            data-ui-action="Adopt"
                            onClick={() =>
                              adopt({
                                reaction,
                                destination: destination.chat,
                              })}
                          />
                        ))}
                      </div>
                    </details>
                  </div>
                )
                : reaction.issuer === viewer && reaction.openHere && (
                  <div>
                    {reaction.reaction}
                    <button type="button" onClick={() => cancel({ reaction })}>
                      Cancel
                    </button>
                  </div>
                )
            )}
          </section>
        ))}
      </article>
    ),
  };
});

/** Open conversation with a scrolling message window and independent projections. */
export const Chat = pattern((state: PatternState<Room>, { viewer, utcDay }) => {
  const { messages, installed, reactions, offset, destinations } = state;
  const end = Math.max(0, messages.length - offset);
  const window = messages.slice(Math.max(0, end - 50), end);
  const active = messages.toSorted((a, b) => b.body.activity - a.body.activity)
    .slice(0, 50);
  const latest = messages.slice(-20);
  // LANG-29 requests listing skip here. The available read is strict.
  const matches = latest.filter((item) =>
    item.body.summary.includes(state.needle)
  );
  const weekly = latest.filter((item) =>
    item.body.activity >= (utcDay - 6) * 86400 &&
    item.body.activity < (utcDay + 1) * 86400
  ).length;
  // RULING-PENDING(LABEL-92) This listing also needs the LANG-29 skip request.
  const announcements: RequiresIntegrity<string, ModeratorAuthored>[] = latest
    .map((item) =>
      item.body.summary
    );
  const announcement = announcements.at(-1);
  const earlier = page(state);
  return {
    post: post(state),
    install: install(state),
    adopt: adopt(state),
    open: open(state),
    cancel: cancel(state),
    hide: hide(state),
    pin: pin(state),
    feature: feature(state),
    [UI]: (
      <section>
        {state.participants.includes(viewer) && (
          <div>
            <h2>Messages</h2>
            {end > 50 && (
              <button
                type="button"
                onClick={() => earlier({ older: true })}
              >
                Earlier
              </button>
            )}
            {window.map((item) => (
              <MessageItem
                item={item}
                installed={installed}
                reactions={reactions.filter((row) => row.message === item)}
                destinations={destinations}
                open={open(state)}
                cancel={cancel(state)}
                adopt={adopt(state)}
                hide={hide(state)}
                expand={expand(state)}
                pin={pin(state)}
                feature={feature(state)}
              />
            ))}
            {offset > 0 && (
              <button
                type="button"
                onClick={() => earlier({ older: false })}
              >
                Later
              </button>
            )}
            <h2>Active</h2>
            {active.map((item) => <p>{item.body.summary}</p>)}
            <h2>Search</h2>
            <cf-input value={state.needle} oncf-input={search(state)} />
            {matches.map((item) => <p>{item.body.summary}</p>)}
            <p>Weekly count {weekly}</p>
            <p>From moderators {announcement}</p>
          </div>
        )}
      </section>
    ),
  };
});
