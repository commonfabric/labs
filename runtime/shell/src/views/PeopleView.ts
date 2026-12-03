import type { DID } from "@commonfabric/identity";
import { isDID } from "@commonfabric/identity/did";
import {
  type CellHandle,
  isCellHandle,
  type SocialSpaceDescribeResponse,
  type SocialSpaceOfferResponse,
  type SpaceAclCapability,
} from "@commonfabric/runtime-client";
import { Task, TaskStatus } from "@lit/task";
import { css, html, nothing, type PropertyValues } from "lit";
import { property, state } from "lit/decorators.js";

import { iconClose } from "../components/icons.ts";
import type { RuntimeInternals } from "../lib/runtime.ts";
import { BaseView } from "./BaseView.ts";

/** One member of the space, as the panel lists them. */
export type PanelMember = {
  /** The member's principal. */
  principal: DID;

  /** The level the space's access list grants them. */
  level: string;

  /** The first of the roster's profiles that are theirs, when there is one. */
  profile?: CellHandle<unknown>;
};

/**
 * What the panel reads of the space's root: its `members`, the member set the
 * root derives for its reader (`memberSet()` in pattern code), each with the
 * roster's profiles of their own as handles.
 */
const MEMBERS_SCHEMA = {
  type: "object",
  properties: {
    members: {
      type: "array",
      items: {
        type: "object",
        properties: {
          principal: { type: "string" },
          level: { type: "string" },
          profiles: { type: "array", items: { asCell: ["cell"] } },
        },
      },
    },
  },
} as const;

/** What the panel reads of a profile: the name it shows. */
const PROFILE_NAME_SCHEMA = {
  type: "object",
  properties: { name: { type: "string" } },
} as const;

/** The names of the panel's fields. */
const FIELD_NAMES = [
  "add-profile",
  "add-access",
  "link-profile",
  "link-access",
] as const;

/** The name of one of the panel's fields. */
type FieldName = typeof FIELD_NAMES[number];

/** Whether `name` names one of the panel's fields. */
function isFieldName(name: string): name is FieldName {
  return (FIELD_NAMES as readonly string[]).includes(name);
}

/** The words the panel says for each way an offer can fail. */
const OFFER_PROBLEMS: Readonly<Record<string, string>> = {
  "not-a-profile": "That space holds no profile of one person.",
  "profile-unavailable": "That profile can't be read.",
  "profile-principal-mismatch":
    "That profile doesn't say it belongs to one person.",
  "inbox-unavailable": "That profile's inbox can't be read.",
  "no-inbox": "That profile has no inbox to send the offer to.",
  "actor-entry": "That profile is your own.",
  "grant": "Their access couldn't be granted.",
  "roster": "They were granted access, but couldn't be listed here.",
  "deliver": "They were granted access, but the offer wasn't delivered.",
  "unconfirmed":
    "They were granted access, but the offer couldn't be confirmed.",
};

/** The words the panel says for each way a removal can be refused. */
const REMOVAL_PROBLEMS: Readonly<Record<string, string>> = {
  "actor-entry": "You can't remove yourself here.",
  "no-concrete-owner": "The space needs another owner first.",
  "not-owner": "Only an owner can remove someone.",
};

/** Returns the words the panel says for `code`, from `words`. */
function problemOf(words: Readonly<Record<string, string>>, code: string) {
  return words[code] ?? `It was refused (${code}).`;
}

/**
 * Returns `did` short enough for a line of the member list: its method and
 * the start and end of its identifier.
 */
function shortDid(did: string): string {
  return did.length <= 24 ? did : `${did.slice(0, 14)}…${did.slice(-6)}`;
}

/** Returns the key the panel keeps the name `profile` shows under. */
function profileKey(profile: CellHandle<unknown>): string {
  return `${profile.space()}/${profile.id()}`;
}

/**
 * Returns the members `value`, the root's members as read, lists, or
 * `undefined` while the root holds no list of them, as it holds none before
 * it has derived one for its reader.
 */
function membersOf(value: unknown): PanelMember[] | undefined {
  const members = (value as { members?: unknown } | undefined)?.members;
  if (!Array.isArray(members)) return undefined;
  return members.flatMap((member): PanelMember[] => {
    const { principal, level, profiles } = member ?? {};
    if (!isDID(principal) || typeof level !== "string") return [];
    const profile = Array.isArray(profiles)
      ? profiles.find((each) => isCellHandle(each))
      : undefined;
    return [{ principal, level, ...(profile ? { profile } : {}) }];
  });
}

/**
 * The panel listing the people of the viewed space, when it is a social space
 * (a FabriChat room's or a Loom's), and, for an `OWNER` of the space, adding
 * someone by their profile, removing a member, and making an invitation link,
 * open or addressed to a profile. It is the shell's own chrome, outside every
 * pattern, and acts only when its reader presses one of its buttons.
 *
 * It takes its runtime only as a property, so one a rendered pattern mounts
 * has none and does nothing.
 */
export class XPeopleView extends BaseView {
  static override styles = css`
    :host {
      position: fixed;
      z-index: 999;
      top: 4rem;
      right: 1rem;
      bottom: 1rem;
      display: flex;
      flex-direction: column;
      width: min(22rem, calc(100vw - 2rem));
      border: 1px solid
        var(--shell-divider, var(--cf-theme-color-border, #111));
      border-radius: 0.75rem;
      color: var(--font-color, var(--cf-theme-color-text, #111));
      background: var(--shell-surface, var(--cf-theme-color-surface, #fff));
      box-shadow: 0 0.5rem 1.5rem rgb(0 0 0 / 18%);
      font-size: 0.875rem;
      overflow-y: auto;
    }

    header {
      display: flex;
      align-items: center;
      gap: 0.5rem;
      padding: 0.75rem;
    }

    h2 {
      flex: 1;
      margin: 0;
      font-size: 1rem;
    }

    h3 {
      margin: 0;
      font-size: 0.875rem;
    }

    button {
      font: inherit;
      color: inherit;
      background: none;
      border: 0;
      cursor: pointer;
    }

    .icon-button {
      width: 1.5rem;
      height: 1.5rem;
      padding: 0.125rem;
    }

    ul {
      margin: 0;
      padding: 0;
      list-style: none;
      border-top: 1px solid
        var(--shell-divider, var(--cf-theme-color-border, #111));
    }

    li {
      display: flex;
      align-items: center;
      gap: 0.5rem;
      padding: 0.5rem 0.75rem;
    }

    .who {
      display: grid;
      flex: 1;
      min-width: 0;
    }

    .detail {
      opacity: 0.65;
      font-size: 0.75rem;
      overflow: hidden;
      text-overflow: ellipsis;
    }

    section {
      display: grid;
      gap: 0.5rem;
      padding: 0.75rem;
      border-top: 1px solid
        var(--shell-divider, var(--cf-theme-color-border, #111));
    }

    input,
    select {
      font: inherit;
      min-width: 0;
    }

    .row {
      display: flex;
      gap: 0.5rem;
    }

    .row input {
      flex: 1;
    }

    .note {
      margin: 0;
      padding: 0.75rem;
      opacity: 0.75;
    }

    section .note {
      padding: 0;
    }

    .error {
      color: var(--cf-theme-color-error, #b00020);
    }
  `;

  /** The runtime of the space whose people this lists. */
  @property({ attribute: false })
  accessor rt: RuntimeInternals | undefined = undefined;

  @property({ attribute: false })
  accessor space: DID | undefined = undefined;

  /** The principal the shell acts as. */
  @property({ attribute: false })
  accessor principal: DID | undefined = undefined;

  /** The members of the space, once its root has said who they are. */
  @state()
  private accessor _members: readonly PanelMember[] | undefined = undefined;

  /**
   * The name each profile a member is shown by shows, keyed by the profile
   * (`profileKey()`), once read. A name is read once for each profile the
   * panel shows, so an edit to a name shows when the panel lists the space
   * again.
   */
  @state()
  private accessor _names: ReadonlyMap<string, string> = new Map();

  /** Whether an act the panel asked for has yet to be answered. */
  @state()
  private accessor _busy = false;

  /** What the last act came to, for the panel to say. */
  @state()
  private accessor _outcome: { error: boolean; text: string } | undefined =
    undefined;

  /** The last invitation link the panel made. */
  @state()
  private accessor _link: string | undefined = undefined;

  /** Stops following the space's members, while they are followed. */
  #stopFollowing: (() => void) | undefined = undefined;

  /** What the panel's fields hold, as their reader last left them. */
  #fields: Record<FieldName, string> = {
    "add-profile": "",
    "add-access": "WRITE",
    "link-profile": "",
    "link-access": "WRITE",
  };

  /**
   * Reads what kind of social space the space is, and then follows its
   * members, as its root derives them for this reader.
   */
  #describe = new Task<
    [RuntimeInternals | undefined, DID | undefined],
    SocialSpaceDescribeResponse | undefined
  >(this, {
    task: async ([rt, space]) => {
      this.#stopFollowing?.();
      this.#stopFollowing = undefined;
      this._members = undefined;
      this._names = new Map();
      if (rt === undefined || space === undefined) return undefined;
      const described = await rt.runtime().describeSocialSpace(space);
      if (!("kind" in described)) return described;
      const root = await rt.getSpaceRootPattern(space);
      if (root === undefined || this.rt !== rt || this.space !== space) {
        return described;
      }
      this.#follow(root.cell().asSchema(MEMBERS_SCHEMA));
      return described;
    },
    autoRun: false,
  });

  override disconnectedCallback(): void {
    super.disconnectedCallback();
    this.#stopFollowing?.();
    this.#stopFollowing = undefined;
  }

  protected override willUpdate(changed: PropertyValues<this>): void {
    if (changed.has("rt") || changed.has("space")) {
      this._outcome = undefined;
      this._link = undefined;
      void this.#describe.run([this.rt, this.space]);
    }
  }

  /**
   * Helper for `#describe`, which follows the members `root`, a handle on the
   * space's root, lists, and reads the name of each one's first profile. It
   * reads the root once as well, since a subscription hears of nothing the
   * handle has not read until something changes.
   */
  #follow(root: CellHandle<unknown>): void {
    const update = (value: unknown) => {
      const members = membersOf(value);
      this._members = members;
      for (const { profile } of members ?? []) {
        if (profile === undefined) continue;
        const key = profileKey(profile);
        if (!this._names.has(key)) void this.#readName(key, profile);
      }
    };
    this.#stopFollowing = root.subscribe(update, {
      onRefused: () => {
        this._members = [];
      },
    });
    root.sync().catch((error) => {
      console.warn("[PeopleView] Reading the space's members failed:", error);
    });
  }

  /**
   * Helper for `#follow`, which reads the name `profile` shows, and keeps it
   * under `key`, the profile's own, leaving none for a profile that shows
   * none or cannot be read.
   */
  async #readName(key: string, profile: CellHandle<unknown>): Promise<void> {
    try {
      const shown = await profile.asSchema<{ name?: string }>(
        PROFILE_NAME_SCHEMA,
      ).sync();
      const name = shown?.name;
      if (typeof name !== "string" || name === "") return;
      this._names = new Map([...this._names, [key, name]]);
    } catch {
      // A profile that can't be read is shown by its principal alone.
    }
  }

  /** Whether the shell's principal is an `OWNER` of the space. */
  get #owner(): boolean {
    return this._members?.some((member) =>
      member.principal === this.principal && member.level === "OWNER"
    ) ?? false;
  }

  #close = (): void => {
    this.command({ type: "set-config", key: "showPeopleView", value: false });
  };

  /** Runs `act`, an act on the space, saying what it came to. */
  async #act(act: () => Promise<{ error: boolean; text: string }>) {
    this._busy = true;
    this._outcome = undefined;
    try {
      this._outcome = await act();
    } catch (error) {
      console.error("[PeopleView] An act on the space failed:", error);
      this._outcome = { error: true, text: "Something went wrong." };
    } finally {
      this._busy = false;
    }
  }

  /** Keeps what the field `event` comes from holds, by the field's name. */
  #keep = (event: Event): void => {
    const field = event.target as HTMLInputElement | HTMLSelectElement | null;
    if (field !== null && isFieldName(field.name)) {
      this.#fields[field.name] = field.value;
    }
  };

  /**
   * Returns the profile DID the field `name` holds: `undefined` when it holds
   * nothing, and `false` when it holds something that is no DID.
   */
  #profileIn(name: "add-profile" | "link-profile"): DID | undefined | false {
    const value = this.#fields[name].trim();
    if (value === "") return undefined;
    return isDID(value) ? value : false;
  }

  #add = (): void => {
    const { rt, space } = this;
    if (rt === undefined || space === undefined) return;
    const profile = this.#profileIn("add-profile");
    if (!profile) {
      this._outcome = { error: true, text: "Name a profile by its space DID." };
      return;
    }
    const access: SpaceAclCapability = this.#fields["add-access"] === "OWNER"
      ? "OWNER"
      : "WRITE";
    void this.#act(async () => {
      const outcome = await rt.runtime().offerSocialSpace(
        space,
        profile,
        access,
      );
      return offerOutcomeText(outcome);
    });
  };

  #remove(principal: DID): void {
    const { rt, space } = this;
    if (rt === undefined || space === undefined) return;
    void this.#act(async () => {
      const removal = await rt.runtime().removeFromSocialSpace(
        space,
        principal,
      );
      if ("refused" in removal) {
        return {
          error: true,
          text: problemOf(REMOVAL_PROBLEMS, removal.refused),
        };
      }
      return {
        error: false,
        text: removal.removed ? "Removed." : "They weren't on the access list.",
      };
    });
  }

  #makeLink = (): void => {
    const { rt, space } = this;
    if (rt === undefined || space === undefined) return;
    const profile = this.#profileIn("link-profile");
    if (profile === false) {
      this._outcome = { error: true, text: "Name a profile by its space DID." };
      return;
    }
    const access = this.#fields["link-access"] === "READ" ? "READ" : "WRITE";
    this._link = undefined;
    void this.#act(async () => {
      const made = await rt.runtime().inviteToSocialSpace(
        space,
        access,
        new URL(globalThis.location.href).origin,
        profile === undefined ? {} : { profile },
      );
      if ("refused" in made) {
        return {
          error: true,
          text: `No link was made (${made.refused}).`,
        };
      }
      this._link = made.link;
      return {
        error: false,
        text: profile === undefined
          ? "Anyone with this link can join."
          : "Only that profile's owner can join with this link.",
      };
    });
  };

  #renderMember(member: PanelMember, owner: boolean) {
    const name = member.profile === undefined
      ? undefined
      : this._names.get(profileKey(member.profile));
    const self = member.principal === this.principal;
    return html`
      <li data-principal="${member.principal}">
        <span class="who">
          <span>${name ?? shortDid(member.principal)}${self
            ? " (you)"
            : ""}</span>
          <span class="detail" title="${member.principal}">
            ${member.level === "OWNER"
              ? "Owner"
              : member.level === "WRITE"
              ? "Member"
              : "Reader"}${name === undefined
              ? ""
              : ` · ${shortDid(member.principal)}`}
          </span>
        </span>
        ${owner && !self
          ? html`
            <cf-button
              class="remove"
              variant="outline"
              size="sm"
              ?disabled="${this._busy}"
              @click="${() => this.#remove(member.principal)}"
            >Remove</cf-button>
          `
          : nothing}
      </li>
    `;
  }

  #renderOwnerActs() {
    return html`
      <section id="people-add" aria-label="Add a person">
        <h3>Add a person</h3>
        <div class="row">
          <input
            name="add-profile"
            placeholder="Profile space DID"
            aria-label="Profile space DID"
            @input="${this.#keep}"
          />
          <select name="add-access" aria-label="Access" @change="${this
            .#keep}">
            <option value="WRITE">Member</option>
            <option value="OWNER">Owner</option>
          </select>
        </div>
        <cf-button
          id="people-add-button"
          ?disabled="${this._busy}"
          @click="${this.#add}"
        >Add</cf-button>
      </section>
      <section id="people-link" aria-label="Invitation link">
        <h3>Invitation link</h3>
        <div class="row">
          <input
            name="link-profile"
            placeholder="For a profile (optional)"
            aria-label="Profile space DID the link is for"
            @input="${this.#keep}"
          />
          <select name="link-access" aria-label="Link access" @change="${this
            .#keep}">
            <option value="WRITE">Member</option>
            <option value="READ">Reader</option>
          </select>
        </div>
        <cf-button
          id="people-link-button"
          variant="outline"
          ?disabled="${this._busy}"
          @click="${this.#makeLink}"
        >Make a link</cf-button>
        ${this._link === undefined ? nothing : html`
          <input
            id="people-link-value"
            readonly
            aria-label="Invitation link"
            .value="${this._link}"
          />
        `}
      </section>
    `;
  }

  #renderBody() {
    const described = this.#describe.value;
    if (this.#describe.status === TaskStatus.ERROR) {
      return html`
        <p class="note error" role="alert">This space's people can't be read.</p>
      `;
    }
    if (described === undefined) {
      return html`
        <p class="note">Reading this space…</p>
      `;
    }
    if (!("kind" in described)) {
      return html`
        <p class="note" id="people-not-social">
          Only a chat room or a Loom has people to show here.
        </p>
      `;
    }
    const members = this._members;
    if (members === undefined) {
      return html`
        <p class="note">Reading who belongs…</p>
      `;
    }
    const owner = this.#owner;
    return html`
      <ul aria-label="Members of this space">
        ${members.map((member) => this.#renderMember(member, owner))}
      </ul>
      ${owner ? this.#renderOwnerActs() : nothing}
    `;
  }

  override render() {
    return html`
      <header>
        <h2>People</h2>
        <button
          class="icon-button"
          aria-label="Close people"
          @click="${this.#close}"
        >${iconClose()}</button>
      </header>
      ${this._outcome === undefined ? nothing : html`
        <p
          class="note ${this._outcome.error ? "error" : ""}"
          id="people-outcome"
          role="status"
        >${this._outcome.text}</p>
      `}
      ${this.#renderBody()}
    `;
  }
}

/** Returns what the panel says of `outcome`, what came of an offer. */
function offerOutcomeText(
  outcome: SocialSpaceOfferResponse,
): { error: boolean; text: string } {
  if (outcome.error !== undefined) {
    const problem = problemOf(OFFER_PROBLEMS, outcome.error);
    return {
      error: true,
      text: outcome.detail === undefined
        ? problem
        : `${problem} ${outcome.detail}`,
    };
  }
  if (!outcome.granted) {
    return { error: true, text: "Their access couldn't be granted." };
  }
  return { error: false, text: "Added. The offer is in their inbox." };
}

globalThis.customElements.define("x-people-view", XPeopleView);
