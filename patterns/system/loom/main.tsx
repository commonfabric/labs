// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/**
 * A Loom: a shared workspace that is one space. The space's member relation
 * says who belongs; this root keeps the title, the panels, and one row per
 * member saying how that member appears here.
 */

import {
  type AdmitsSender,
  type BlobRef,
  type Confidential,
  type CurrentPrincipal,
  type Default,
  handler,
  type InstanceRef,
  isRefused,
  isUnavailable,
  members,
  myRole,
  pattern,
  type PatternState,
  type PerSession,
  type PerUser,
  type Principal,
  principalOf,
  type RepresentsCurrentUser,
  type RequiresOwner,
  space,
  TITLE,
  UI,
  type Wish,
} from "@commonfabric/pattern-language";

import { Note } from "./note.tsx";

type Private<T> = Confidential<
  T,
  readonly [{
    type: "https://commonfabric.org/cfc/atom/User";
    subject: CurrentPrincipal;
  }]
>;

/** What a member's public profile exports (`patterns/system/profile`). */
export interface ProfileView {
  profile?: { principal: Principal; displayName: string; picture?: BlobRef };
}

/** Panels use their own labels and require no exports from the target. */
// deno-lint-ignore no-empty-interface -- The compiler checks this empty set of exports structurally.
export interface Shown {}

/** A panel points at an instance in this space or in another one. */
export interface Panel {
  label: string;
  piece: InstanceRef<Shown>;
  addedBy: RepresentsCurrentUser<Principal>;
}

/** How one member appears here. Only that member writes it. */
export interface Member {
  principal: RepresentsCurrentUser<Principal>;
  displayName: string;
  profile?: InstanceRef<ProfileView>;
}

interface Hidden {
  panel: Panel;
}

export interface LoomState {
  title: Default<string, "Untitled">;
  style: Default<string, "plain">;
  panels: Default<Panel[], []>;
  people: Default<Member[], []>;
  profile?: Wish<InstanceRef<ProfileView>, "home", "profile">;
  hidden: PerUser<Private<Default<Hidden[], []>>>;
  draft: PerSession<Default<string, "">>;
  invitee?: PerSession<Principal>;
}

type Panels = Pick<LoomState, "panels">;

/** An owner of this space, by its member relation (LANG-129). */
function isOwner(principal: Principal): boolean {
  return members().some((m) => m.subject === principal && m.role === "owner");
}

/** The name of the member's own profile where it names them, else the copy. */
function shownName(row: Member): string {
  if (row.profile === undefined) return row.displayName;
  // Check availability before reading the profile in the viewer's session.
  if (isUnavailable(row.profile.profile)) return row.displayName;
  const record = row.profile.profile;
  if (record === undefined) return row.displayName;
  if (principalOf(record.principal, "represents-principal") === row.principal) {
    return record.displayName;
  }
  return row.displayName;
}

/** The adder of a panel, or an owner, may change it. */
function mayChange(panel: Panel, principal: Principal): void {
  if (panel.addedBy !== principal && !isOwner(principal)) {
    throw new Error(
      "Only whoever added this panel, or an owner, can change it.",
    );
  }
}

const retitle = handler<
  RequiresOwner<{ title: string }>,
  Pick<LoomState, "title">
>(
  ({ title }, state) => {
    const text = title.trim();
    if (text === "") throw new Error("Enter a title.");
    state.title = text;
  },
);

const restyle = handler<
  RequiresOwner<{ style: string }>,
  Pick<LoomState, "style">
>(
  ({ style }, state) => {
    state.style = style;
  },
);

const addPanel = handler<{ label: string; piece: InstanceRef<Shown> }, Panels>(
  ({ label, piece }, state, { issuer }) => {
    const text = label.trim();
    if (text === "") throw new Error("Enter a label.");
    state.panels.push({ label: text, piece, addedBy: issuer });
  },
);

/** Makes a note in this Loom's space and adds it, so every member can open it. */
const newPanel = handler<{ label: string }, Panels>(
  ({ label }, state, { issuer }) => {
    const text = label.trim();
    if (text === "") throw new Error("Enter a label.");
    const piece: InstanceRef<Shown> = Note({ title: text });
    state.panels.push({ label: text, piece, addedBy: issuer });
  },
);

const relabelPanel = handler<{ panel: Panel; label: string }, Panels>(
  ({ panel, label }, state, { issuer }) => {
    mayChange(panel, issuer);
    const text = label.trim();
    if (text === "" || !state.panels.includes(panel)) {
      throw new Error("Enter a label for a panel of this Loom.");
    }
    panel.label = text;
  },
);

const movePanel = handler<{ panel: Panel; after: Panel }, Panels>(
  ({ panel, after }, state, { issuer }) => {
    mayChange(panel, issuer);
    if (!state.panels.includes(panel) || !state.panels.includes(after)) {
      throw new Error("Both panels must belong to this Loom.");
    }
    state.panels.moveAfter(panel, after);
  },
);

const removePanel = handler<{ panel: Panel }, Panels>(
  ({ panel }, state, { issuer }) => {
    mayChange(panel, issuer);
    if (state.panels.includes(panel)) state.panels.remove(panel);
  },
);

/**
 * Writes or refreshes the sender's own row. A profile is kept only when it
 * names the sender, so nobody shows another principal's profile here.
 */
const join = handler<
  AdmitsSender<{ displayName?: string; profile?: InstanceRef<ProfileView> }>,
  Pick<LoomState, "people" | "profile">
>(({ displayName, profile }, state, { issuer }) => {
  const ref = profile ?? state.profile;
  let fallback = (displayName ?? "").trim();
  if (ref !== undefined) {
    const record = ref.profile;
    if (
      record === undefined ||
      principalOf(record.principal, "represents-principal") !== issuer
    ) {
      if (profile !== undefined) {
        throw new Error("That profile does not name you.");
      }
    } else if (fallback === "") {
      fallback = record.displayName.trim();
    }
  }
  if (fallback === "") throw new Error("Enter a name.");
  const verified = ref !== undefined && ref.profile !== undefined &&
      principalOf(ref.profile.principal, "represents-principal") === issuer
    ? ref
    : undefined;
  const mine = state.people.find((m) => m.principal === issuer);
  if (mine !== undefined) state.people.remove(mine);
  state.people.push({
    principal: issuer,
    displayName: fallback,
    profile: verified,
  });
});

/** Removes the row of a principal the member relation no longer lists. */
const forget = handler<
  RequiresOwner<{ member: Member }>,
  Pick<LoomState, "people">
>(
  ({ member }, state) => {
    if (members().some((m) => m.subject === member.principal)) {
      throw new Error("That person is still a member.");
    }
    if (state.people.includes(member)) state.people.remove(member);
  },
);

const hide = handler<{ panel: Panel }, Pick<LoomState, "hidden">>(
  ({ panel }, state) => {
    if (!state.hidden.some((h) => h.panel === panel)) {
      state.hidden.push({ panel });
    }
  },
);

const unhide = handler<
  { panel: Panel },
  Pick<LoomState, "hidden">
>(
  ({ panel }, state) => {
    for (const h of state.hidden) {
      if (h.panel === panel) state.hidden.remove(h);
    }
  },
);

const inviteMember = handler<
  RequiresOwner<void>,
  Pick<LoomState, "invitee">
>((_, state) => {
  const subject = state.invitee;
  if (subject === undefined) throw new Error("Pick a person first.");
  space().give(subject, "writer");
  state.invitee = undefined;
});

const removeMember = handler<
  RequiresOwner<{ subject: Principal }>,
  Pick<LoomState, "people">
>(({ subject }, state) => {
  space().take(subject);
  const row = state.people.find((person) => person.principal === subject);
  if (row !== undefined) state.people.remove(row);
});

const editDraft = handler<
  { detail: { value: string } },
  Pick<LoomState, "draft">
>(
  ({ detail }, state) => {
    state.draft = detail.value;
  },
);

const pickInvitee = handler<{ value: Principal }, Pick<LoomState, "invitee">>(
  ({ value }, state) => {
    state.invitee = value;
  },
);

/** Members with more rights come first. */
const rank = (role: string) =>
  ["owner", "writer", "reader", "sender"].indexOf(role);

export const Loom = pattern((state: PatternState<LoomState>, { viewer }) => {
  const me = viewer;
  const shown = state.panels.filter((p) =>
    !state.hidden.some((h) => h.panel === p)
  );
  const roster = members().map((entry) => {
    const row = state.people.find((p) => p.principal === entry.subject);
    return {
      subject: entry.subject,
      role: entry.role,
      joined: row !== undefined,
      name: row === undefined ? "" : shownName(row),
    };
  }).toSorted((a, b) =>
    rank(a.role) - rank(b.role) || Number(b.joined) - Number(a.joined) ||
    (a.name < b.name ? -1 : a.name > b.name ? 1 : 0)
  );
  const remove = removeMember(state);
  const admission = {
    act: "give",
    subject: state.invitee ?? me,
    role: "writer",
    space: "here",
  } as const;
  const rename = retitle(state);
  return {
    [TITLE]: state.title,
    title: state.title,
    style: state.style,
    role: myRole(),
    canAdminister: myRole() === "owner",
    panels: shown.map((p) => ({
      piece: p.piece,
      label: p.label,
      addedBy: p.addedBy,
      mine: p.addedBy === me,
      open: !isRefused(myRole(p.piece)),
    })),
    rows: shown,
    hiddenRows: state.panels.filter((p) =>
      state.hidden.some((h) => h.panel === p)
    ),
    people: state.people.map((p) => ({
      principal: p.principal,
      displayName: p.displayName,
    })),
    peopleRows: state.people,
    roster,
    retitle: rename,
    restyle: restyle(state),
    addPanel: addPanel(state),
    newPanel: newPanel(state),
    relabelPanel: relabelPanel(state),
    movePanel: movePanel(state),
    removePanel: removePanel(state),
    join: join(state),
    forget: forget(state),
    hide: hide(state),
    unhide: unhide(state),
    [UI]: (
      <section>
        <h2>{state.title}</h2>
        {myRole() === "owner" && (
          <div>
            <cf-input
              aria-label="Loom title"
              value={state.draft}
              oncf-input={editDraft(state)}
            />
            <button
              type="button"
              onClick={() => rename({ title: state.draft })}
            >
              Rename
            </button>
          </div>
        )}
        {shown.map((p) =>
          isRefused(myRole(p.piece))
            ? <p>{p.label}: only some members can open this</p>
            : (
              <details>
                <summary>{p.label}</summary>
                {p.piece}
              </details>
            )
        )}
        <h3>Members</h3>
        {roster.map((m) => {
          const removal = {
            act: "take",
            subject: m.subject ?? me,
            space: "here",
          } as const;
          return (
            <p>
              {m.joined ? m.name : "Not yet joined"} {m.role}{" "}
              {m.subject !== undefined && <cf-principal value={m.subject} />}
              {myRole() === "owner" && m.subject !== undefined &&
                m.subject !== me && (
                <button
                  type="button"
                  data-ui-pattern="Loom"
                  data-ui-event-integrity="Loom"
                  data-ui-action="Remove"
                  discloses={[removal]}
                  onClick={() => remove({ subject: removal.subject })}
                >
                  <cf-access value={removal} />
                </button>
              )}
            </p>
          );
        })}
        {myRole() === "owner" && (
          <details>
            <summary>Invite a writer</summary>
            <cf-person-input
              placeholder="Find a person"
              allowAddress={false}
              oncf-pick-principal={pickInvitee(state)}
            />
            {state.invitee !== undefined && (
              <button
                type="button"
                data-ui-pattern="Loom"
                data-ui-event-integrity="Loom"
                data-ui-action="Invite"
                discloses={[admission]}
                onClick={inviteMember(state)}
              >
                <cf-access value={admission} />
              </button>
            )}
          </details>
        )}
      </section>
    ),
  };
});

export default Loom;
