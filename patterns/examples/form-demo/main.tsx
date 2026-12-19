/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** A people directory with a separate form buffer for each open session. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSession,
  UI,
} from "@commonfabric/pattern-language";

/** A directory entry keeps its identity through edits to any field. */
export interface Person {
  /** Display name, which may coincide with another person's name. */
  name: string;

  /** Address on the person's card. */
  email: string;

  /** Role shown on the badge. */
  role: Default<"admin" | "user", "user">;
}

type State = {
  people: Default<Person[], []>;
  // A removal can shift a position while a different session edits the list.
  revision: Default<number, 0>;
  selectedRevision: PerSession<Default<number, 0>>;
  // Zero opens a fresh card. A positive value is a one-based position.
  selected: PerSession<Default<number, 0>>;
  modalOpen: PerSession<Default<boolean, false>>;
  nameDraft: PerSession<Default<string, "">>;
  emailDraft: PerSession<Default<string, "">>;
  roleDraft: PerSession<Default<"admin" | "user", "user">>;
};

// deno-lint-ignore ban-types -- An empty event carries no form data.
type Click = {};

const start = handler<Click, State>((_, s) => {
  if (s.modalOpen) throw new Error("Finish editing first.");
  s.selected = 0;
  s.modalOpen = true;
  s.nameDraft = "";
  s.emailDraft = "";
  s.roleDraft = "user";
});

const edit = handler<{ person: Person }, State>(({ person }, s) => {
  if (s.modalOpen || !s.people.includes(person)) {
    throw new Error("Person unavailable.");
  }
  s.selected = s.people.indexOf(person) + 1;
  s.selectedRevision = s.revision;
  s.modalOpen = true;
  s.nameDraft = person.name;
  s.emailDraft = person.email;
  s.roleDraft = person.role;
});

const remove = handler<{ person: Person }, State>(({ person }, s) => {
  if (s.modalOpen || !s.people.includes(person)) {
    throw new Error("Person unavailable.");
  }
  s.people.remove(person);
  s.revision += 1;
});

const cancel = handler<Click, State>((_, s) => {
  s.selected = 0;
  s.modalOpen = false;
  s.nameDraft = "";
  s.emailDraft = "";
  s.roleDraft = "user";
});

const submit = handler<Click, State>((_, s) => {
  if (!s.modalOpen) throw new Error("Open the form first.");
  if (s.selected === 0) {
    s.people.push({
      name: s.nameDraft,
      email: s.emailDraft,
      role: s.roleDraft,
    });
  } else {
    const person = s.people.at(s.selected - 1);
    if (s.revision !== s.selectedRevision || person === undefined) {
      throw new Error("Person unavailable.");
    }
    person.name = s.nameDraft;
    person.email = s.emailDraft;
    person.role = s.roleDraft;
    s.selected = 0;
  }
  s.modalOpen = false;
  s.nameDraft = "";
  s.emailDraft = "";
  s.roleDraft = "user";
});

const nameChanged = handler<{ value: string }, State>(({ value }, s) => {
  if (s.modalOpen) s.nameDraft = value;
});

const emailChanged = handler<{ value: string }, State>(({ value }, s) => {
  if (s.modalOpen) s.emailDraft = value;
});

const roleChanged = handler<{ value: string }, State>(({ value }, s) => {
  if (!s.modalOpen) return;
  if (value === "admin") s.roleDraft = "admin";
  else if (value === "user") s.roleDraft = "user";
  else throw new Error("Choose an available role.");
});

function roleName(role: "admin" | "user"): string {
  return role === "admin" ? "admin" : "user";
}

function badgeStyle(role: "admin" | "user"): string {
  const color = role === "admin" ? "#1750b5" : "#566070";
  return `justify-self:start;padding:0.15rem 0.45rem;border:1px solid;border-radius:1rem;color:${color}`;
}

function badgeColor(role: "admin" | "user"): string {
  return role === "admin" ? "primary" : "neutral";
}

function displayName(name: string): string {
  return name === "" ? "(unnamed)" : name;
}

/** Buffers edits until the form submits, rejecting stale positions when cards move. */
export const EditPerson = pattern((s: PatternState<State>) => {
  const open = start(s);
  const choose = edit(s);
  const discard = cancel(s);
  const save = submit(s);
  const erase = remove(s);
  const title = s.selected === 0 ? "Add Person" : "Edit Person";
  const submitLabel = s.selected === 0 ? "Create" : "Save";
  const count = s.people.length;
  const total = `${count} ${count === 1 ? "person" : "people"}`;
  const empty = "No people yet. Click Add Person to create one!";
  return {
    name: `People Directory (${count})`,
    people: s.people.map((person) => ({
      name: person.name,
      email: person.email,
      role: roleName(person.role),
    })),
    badges: s.people.map((person) => badgeColor(person.role)),
    modalOpen: s.modalOpen,
    title,
    submitLabel,
    nameDraft: s.nameDraft,
    emailDraft: s.emailDraft,
    roleDraft: roleName(s.roleDraft),
    [UI]: (
      <section style="display:grid;gap:1rem;padding:1rem">
        <header>
          <h2>People Directory</h2>
          <span role="status">{total}</span>
        </header>
        {s.people.map((person) => (
          <article style="display:flex;gap:1rem">
            <button
              type="button"
              style="display:grid;gap:0.25rem;flex:1;text-align:left;padding:1rem"
              aria-label={`Edit ${displayName(person.name)} ${
                s.people.indexOf(person) + 1
              }`}
              disabled={s.modalOpen}
              onClick={() => choose({ person })}
            >
              <strong>{displayName(person.name)}</strong>
              <span role="note">{person.email}</span>
              <cf-badge
                variant="outline"
                size="sm"
                color={badgeColor(person.role) === "primary"
                  ? "primary"
                  : "neutral"}
                style={badgeStyle(person.role)}
              >
                {roleName(person.role)}
              </cf-badge>
            </button>
            <button
              type="button"
              aria-label={`Delete ${displayName(person.name)} ${
                s.people.indexOf(person) + 1
              }`}
              disabled={s.modalOpen}
              onClick={() => erase({ person })}
            >
              ×
            </button>
          </article>
        ))}
        {count === 0 && <p role="status">{empty}</p>}
        <button type="button" disabled={s.modalOpen} onClick={() => open({})}>
          + Add Person
        </button>
        {s.modalOpen && (
          <section
            role="dialog"
            aria-label={title}
            style="position:absolute;inset:0;display:grid;place-items:center;background:#0005"
          >
            <div style="background:white;padding:1.5rem;color:#182435;border-radius:0.5rem">
              <h3>{title}</h3>
              <button type="button" onClick={() => discard({})}>Dismiss</button>
              <form
                role="form"
                aria-label={submitLabel}
                onSubmit={() => save({})}
                style="display:grid;gap:1rem"
              >
                <label>
                  Name<input
                    aria-label="Name"
                    name="name"
                    value={s.nameDraft}
                    onChange={nameChanged(s)}
                    placeholder="Enter full name"
                  />
                </label>
                <label>
                  Email<input
                    aria-label="Email"
                    name="email"
                    type="email"
                    value={s.emailDraft}
                    onChange={emailChanged(s)}
                    placeholder="email@example.com"
                  />
                </label>
                <label>
                  Role<select
                    aria-label="Role"
                    name="role"
                    value={roleName(s.roleDraft)}
                    onChange={roleChanged(s)}
                  >
                    <option value="user">User</option>
                    <option value="admin">Admin</option>
                  </select>
                </label>
                <button type="button" onClick={() => discard({})}>
                  Cancel
                </button>
                <button
                  type="submit"
                  disabled={s.nameDraft.trim() === "" ||
                    s.emailDraft.trim() === ""}
                >
                  {submitLabel}
                </button>
              </form>
            </div>
          </section>
        )}
      </section>
    ),
  };
});

export default EditPerson;
