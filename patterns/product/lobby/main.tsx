/** A durable meeting place keyed by the principal behind each profile. */

import {
  type AuthoredByCurrentUser,
  type BlobRef,
  type Default,
  handler,
  type InstanceRef,
  isUnavailable,
  myRole,
  pattern,
  type PatternState,
  type PerSession,
  type PerSpace,
  type Principal,
  principalOf,
  type RepresentsCurrentUser,
  type RequiresOwner,
  TITLE,
  type TrustedActionWrite,
  UI,
  type Verb,
  type Wish,
  type WritePolicyAnyOf,
} from "@commonfabric/pattern-language";

/** What a public profile space exports (`patterns/system/profile`). */
interface ProfileView {
  profile?: { principal: Principal; displayName: string; picture?: BlobRef };
}

/** Identity and fallback label captured on joining. */
interface Person {
  /** Authenticated profile subject. */
  principal: RepresentsCurrentUser<Principal>;
  /** Label that remains readable without a live profile. */
  name: AuthoredByCurrentUser<string>;
}

/** Explicit roles survive a temporary switch to open administration. */
interface Roster {
  people: PerSpace<Default<Person[], []>>;
  admins: PerSpace<
    WritePolicyAnyOf<Default<{ subject: Principal }[], []>, [
      TrustedActionWrite<unknown, typeof policy, "SetAdminPolicy", "Lobby">,
      TrustedActionWrite<unknown, typeof toggle, "ToggleAdmin", "Lobby">,
      TrustedActionWrite<unknown, typeof remove, "RemoveParticipant", "Lobby">,
      TrustedActionWrite<unknown, typeof leave, "LeaveLobby", "Lobby">,
    ]>
  >;
  open: PerSpace<
    WritePolicyAnyOf<Default<boolean, true>, [
      TrustedActionWrite<unknown, typeof policy, "SetAdminPolicy", "Lobby">,
      TrustedActionWrite<unknown, typeof reopen, "ReopenLobby", "Lobby">,
    ]>
  >;
}

/** The viewer may supply a name when Home has no matching profile. */
interface State extends Roster {
  profile?: Wish<InstanceRef<ProfileView>, "home", "profile">;
  draft: PerSession<Default<string, "">>;
}

const edit = handler<{ detail: { value: string } }, State>(({ detail }, s) => {
  s.draft = detail.value;
});

const join = handler<{ name: string }, Roster>(({ name }, s, { issuer }) => {
  const label = name.trim();
  if (label === "") throw new Error("Choose a display name.");
  if (!s.people.some((p) => p.principal === issuer)) {
    s.people.push({ principal: issuer, name: label });
  }
});

/** Checks current membership again when a previously displayed action runs. */
function requireAdmin(joined: boolean, allowed: boolean): void {
  if (!joined || !allowed) {
    throw new Error("Join as an admin to manage the lobby.");
  }
}

const leave: (s: Roster) => Verb<void> = handler<void, Roster>(
  (_, s, { issuer }) => {
    const me = s.people.find((p) => p.principal === issuer);
    if (me !== undefined) {
      const role = s.admins.find((a) => a.subject === me.principal);
      if (role !== undefined && s.admins.length > 1) s.admins.remove(role);
      s.people.remove(me);
    }
  },
);

const remove: (s: Roster) => Verb<{ person: Person }> = handler<
  { person: Person },
  Roster
>(
  ({ person }, s, { issuer }) => {
    requireAdmin(
      s.people.some((p) => p.principal === issuer),
      s.open || s.admins.length === 0 ||
        s.admins.some((a) => a.subject === issuer),
    );
    if (s.people.includes(person)) {
      const role = s.admins.find((a) => a.subject === person.principal);
      if (role !== undefined && s.admins.length > 1) s.admins.remove(role);
      s.people.remove(person);
    }
  },
);

const toggle: (s: Roster) => Verb<{ person: Person }> = handler<
  { person: Person },
  Roster
>(
  ({ person }, s, { issuer }) => {
    requireAdmin(
      s.people.some((p) => p.principal === issuer),
      s.open || s.admins.length === 0 ||
        s.admins.some((a) => a.subject === issuer),
    );
    if (
      s.open || s.admins.length === 0 || !s.people.includes(person)
    ) {
      throw new Error(
        "Select a participant under explicit administration.",
      );
    }
    const role = s.admins.find((a) => a.subject === person.principal);
    if (role === undefined) s.admins.push({ subject: person.principal });
    else if (s.admins.length > 1) s.admins.remove(role);
    else throw new Error("Keep at least one admin.");
  },
);

const policy: (s: Roster) => Verb<{ everyoneIsAdmin: boolean }> = handler<
  { everyoneIsAdmin: boolean },
  Roster
>(
  ({ everyoneIsAdmin }, s, { issuer }) => {
    requireAdmin(
      s.people.some((p) => p.principal === issuer),
      s.open || s.admins.length === 0 ||
        s.admins.some((a) => a.subject === issuer),
    );
    if (
      !everyoneIsAdmin &&
      !s.admins.some((a) => s.people.some((p) => p.principal === a.subject))
    ) s.admins.push({ subject: issuer });
    s.open = everyoneIsAdmin;
  },
);

const reopen: (s: Roster) => Verb<void> = handler<RequiresOwner<void>, Roster>(
  (_, s) => {
    s.open = true;
  },
);

/** Exposes names and roles separately from the actionable roster. */
export default pattern((s: PatternState<State>, { viewer }) => {
  const editable = myRole() === "owner" || myRole() === "writer";
  const joined = s.people.some((p) => p.principal === viewer);
  const open = s.open || s.admins.length === 0;
  const admin = joined && (open || s.admins.some((a) => a.subject === viewer));
  const participants = s.people.map((p) => ({
    name: p.name,
    isAdmin: open || s.admins.some((a) => a.subject === p.principal),
  }));
  const record = s.profile !== undefined && !isUnavailable(s.profile.profile)
    ? s.profile.profile
    : undefined;
  const ownProfile = record !== undefined &&
      principalOf(record.principal, "represents-principal") === viewer
    ? record
    : undefined;
  const name = ownProfile !== undefined ? ownProfile.displayName : s.draft;
  const add = join(s);
  const discard = remove(s);
  const change = toggle(s);
  const set = policy(s);
  const restore = reopen(s);
  return {
    roster: s.people,
    participants,
    allParticipants: participants,
    participantCount: s.people.length,
    joined,
    currentUserIsAdmin: admin,
    everyoneIsAdmin: open,
    join: add,
    leave: leave(s),
    removeParticipant: discard,
    toggleParticipantAdmin: change,
    setEveryoneIsAdmin: set,
    reopen: restore,
    [TITLE]: "Lobby",
    [UI]: (
      <cf-theme>
        <cf-vstack gap="3">
          <h2>Lobby · {s.people.length} here</h2>
          {editable && (joined
            ? (
              <button
                type="button"
                data-ui-pattern="Lobby"
                data-ui-event-integrity="Lobby"
                data-ui-action="LeaveLobby"
                onClick={leave(s)}
              >
                Leave lobby
              </button>
            )
            : (
              <div>
                {ownProfile === undefined && (
                  <cf-input
                    aria-label="Display name"
                    value={s.draft}
                    oncf-input={edit(s)}
                  />
                )}
                {name.trim() !== "" && (
                  <button
                    type="button"
                    onClick={() => add({ name })}
                  >
                    Join lobby
                  </button>
                )}
              </div>
            ))}
          <h3>Who’s here</h3>
          {s.people.length === 0 && <p>No one is here yet.</p>}
          {s.people.map((p) => {
            const isAdmin = open ||
              s.admins.some((a) => a.subject === p.principal);
            const roleAction = isAdmin ? "Demote" : "Promote";
            return (
              <cf-hstack gap="2">
                <strong>{p.name}</strong>
                <cf-principal value={p.principal} />
                {p.principal === viewer && <span>You</span>}
                {isAdmin && <span>Admin</span>}
                {editable && admin && !open &&
                  (!isAdmin || s.admins.length > 1) && (
                  <button
                    type="button"
                    data-ui-pattern="Lobby"
                    data-ui-event-integrity="Lobby"
                    data-ui-action="ToggleAdmin"
                    discloses={[roleAction, p.name]}
                    onClick={() => change({ person: p })}
                  >
                    {roleAction} {p.name}
                  </button>
                )}
                {editable && admin && p.principal !== viewer && (
                  <button
                    type="button"
                    data-ui-pattern="Lobby"
                    data-ui-event-integrity="Lobby"
                    data-ui-action="RemoveParticipant"
                    discloses={[p.name]}
                    onClick={() => discard({ person: p })}
                  >
                    Remove {p.name}
                  </button>
                )}
              </cf-hstack>
            );
          })}
          <p>
            {open
              ? "Everyone who joins is an admin."
              : "Only named admins can manage the lobby."}
          </p>
          {editable && admin && (open
            ? (
              <button
                type="button"
                data-ui-pattern="Lobby"
                data-ui-event-integrity="Lobby"
                data-ui-action="SetAdminPolicy"
                onClick={() => set({ everyoneIsAdmin: false })}
              >
                Use explicit admins
              </button>
            )
            : (
              <button
                type="button"
                data-ui-pattern="Lobby"
                data-ui-event-integrity="Lobby"
                data-ui-action="SetAdminPolicy"
                onClick={() => set({ everyoneIsAdmin: true })}
              >
                Make everyone admin
              </button>
            ))}
          {!open && !admin && myRole() === "owner" && (
            <button
              type="button"
              data-ui-pattern="Lobby"
              data-ui-event-integrity="Lobby"
              data-ui-action="ReopenLobby"
              onClick={restore}
            >
              Reopen lobby
            </button>
          )}
        </cf-vstack>
      </cf-theme>
    ),
  };
});
