import type { DID } from "@commonfabric/identity";
import { navigate } from "@commonfabric/navigation";
import type {
  SpaceInviteJoinResponse,
  SpaceInvitePreviewResponse,
} from "@commonfabric/runtime-client";
import { Task, TaskStatus } from "@lit/task";
import { css, html, nothing, type PropertyValues } from "lit";
import { property, state } from "lit/decorators.js";

import type { RuntimeInternals } from "../lib/runtime.ts";
import { BaseView } from "./BaseView.ts";
import { activateModalDialog } from "./pairing-dialog.ts";

/** The words the dialog says for each way an invitation can be refused. */
const REFUSALS: Readonly<Record<string, string>> = {
  "not-addressee": "This invitation is for someone else.",
  "invite-unavailable": "This invitation can no longer be used.",
  "invite-foreign-host": "This invitation is for another service.",
  "invalid-link": "This link is not an invitation.",
};

/** Returns the words the dialog says for `code`, a refusal. */
function refusalOf(code: string): string {
  return REFUSALS[code] ?? `This invitation can't be used (${code}).`;
}

/** What the worker says it did in joining the user to a space. */
type SpaceJoin = Extract<SpaceInviteJoinResponse, { space: DID }>["joined"];

/**
 * Returns the words the dialog says for what `joined`, a join that redeemed
 * its invitation, left undone, calling the space a `noun`, or `undefined`
 * when it left nothing undone.
 */
function shortfallOf(joined: SpaceJoin, noun: string): string | undefined {
  if (joined === undefined || !("listed" in joined)) {
    return joined?.decision === "registration-failed"
      ? `You've joined this ${noun}, but it may not have been added to your spaces.`
      : undefined;
  }
  if (joined.decision === "conflict" && joined.registration === undefined) {
    return `You've joined this ${noun}, but it couldn't be added to your spaces.`;
  }
  if (joined.accept === "missing") {
    return `You've joined this ${noun}, but it couldn't be added to your chats.`;
  }
  return undefined;
}

/** Returns what the dialog calls a space of `kind`, the kind it is said to be. */
function nounOf(kind: string | undefined): string {
  switch (kind) {
    case "fabrichat-room":
      return "chat";
    case "loom":
    case undefined:
      return "Loom";
    default:
      return "space";
  }
}

/**
 * The dialog offering the user the invitation the page was opened on. It
 * shows what the invitation says of itself, and redeems it, joining the user
 * to its space, only when the user presses Join: being opened on the link,
 * which anyone can send the user to, redeems nothing. It then opens the space
 * and puts itself away, unless the join left part of itself undone, which it
 * says, offering the space to open. An invitation for a space the user is in
 * already is offered as one to open, which joins without redeeming it.
 *
 * It takes its runtime only as a property, so one a rendered pattern mounts
 * has none and does nothing.
 */
export class XJoinView extends BaseView {
  static override styles = css`
    :host {
      display: contents;
    }

    dialog {
      display: grid;
      gap: 0.75rem;
      width: min(24rem, calc(100vw - 2rem));
      padding: 1.25rem;
      border: 1px solid
        var(--shell-divider, var(--cf-theme-color-border, #111));
      border-radius: 0.75rem;
      color: var(--font-color, var(--cf-theme-color-text, #111));
      background: var(--shell-surface, var(--cf-theme-color-surface, #fff));
      box-shadow: 0 0.5rem 1.5rem rgb(0 0 0 / 18%);
      font-size: 0.875rem;
    }

    dialog:not([open]) {
      display: none;
    }

    dialog::backdrop {
      background: rgb(0 0 0 / 35%);
    }

    h2 {
      margin: 0;
      font-size: 1.125rem;
    }

    p {
      margin: 0;
      line-height: 1.35;
    }

    .actions {
      display: flex;
      justify-content: flex-end;
      gap: 0.5rem;
    }

    .error {
      color: var(--cf-theme-color-error, #b00020);
    }
  `;

  /** The runtime the invitation is read and redeemed through. */
  @property({ attribute: false })
  accessor rt: RuntimeInternals | undefined = undefined;

  /** The invitation link the page was opened on, secret included. */
  @property({ attribute: false })
  accessor link: string | undefined = undefined;

  /** The `<dialog>` this element has shown in the top layer, if any. */
  #shown: HTMLDialogElement | null = null;

  /** Whether a join the user asked for has yet to be answered. */
  @state()
  private accessor _joining = false;

  /** Why the join the user asked for was refused, when it was. */
  @state()
  private accessor _refused: string | undefined = undefined;

  /**
   * The space a join the user asked for joined, and what the join left
   * undone, when it left something undone.
   */
  @state()
  private accessor _shortfall: { space: DID; said: string } | undefined =
    undefined;

  /** What the invitation shows, read without redeeming it. */
  #preview = new Task<
    [RuntimeInternals | undefined, string | undefined],
    SpaceInvitePreviewResponse | undefined
  >(this, {
    task: async ([rt, link]) => {
      if (rt === undefined || link === undefined) return undefined;
      return await rt.runtime().previewSpaceInvite(link);
    },
    autoRun: false,
  });

  protected override willUpdate(changed: PropertyValues<this>): void {
    if (changed.has("rt") || changed.has("link")) {
      this._refused = undefined;
      this._shortfall = undefined;
      void this.#preview.run([this.rt, this.link]);
    }
  }

  #close = (): void => {
    this.command({ type: "close-join" });
  };

  /** Opens `space`, and puts the dialog away. */
  #open(space: DID): void {
    navigate({ spaceDid: space });
    this.#close();
  }

  #join = async (): Promise<void> => {
    const { rt, link } = this;
    if (rt === undefined || link === undefined || this._joining) return;
    this._joining = true;
    this._refused = undefined;
    try {
      const joined = await rt.runtime().joinSpaceInvite(link);
      if ("refused" in joined) {
        this._refused = refusalOf(joined.refused);
        return;
      }
      const read = this.#preview.value;
      const said = shortfallOf(
        joined.joined,
        nounOf(
          read !== undefined && "preview" in read
            ? read.preview.spaceKind
            : undefined,
        ),
      );
      if (said !== undefined) {
        this._shortfall = { space: joined.space, said };
        return;
      }
      this.#open(joined.space);
    } catch (error) {
      console.error("[JoinView] Joining with the invitation failed:", error);
      this._refused = "Joining failed.";
    } finally {
      this._joining = false;
    }
  };

  #renderOffer(
    preview: Extract<SpaceInvitePreviewResponse, { preview: unknown }>,
  ) {
    const { spaceName, issuerName, spaceKind, access } = preview.preview;
    const noun = nounOf(spaceKind);
    const shortfall = this._shortfall;
    if (shortfall !== undefined) {
      return html`
        <h2>Joined ${spaceName ?? `this ${noun}`}</h2>
        <p class="error" role="alert" id="join-shortfall">${shortfall.said}</p>
        <div class="actions">
          <cf-button id="join-decline" variant="outline"
            @click="${this
              .#close}">Close</cf-button>
          <cf-button
            id="join-open-joined"
            @click="${() => this.#open(shortfall.space)}"
          >Open</cf-button>
        </div>
      `;
    }
    if (preview.member) {
      return html`
        <h2>You're in this ${noun} already</h2>
        ${spaceName === undefined ? nothing : html`
          <p>${spaceName}</p>
        `}
        ${this._refused === undefined ? nothing : html`
          <p class="error" role="alert">${this._refused}</p>
        `}
        <div class="actions">
          <cf-button id="join-decline" variant="outline"
            @click="${this
              .#close}">Close</cf-button>
          <cf-button
            id="join-open"
            ?disabled="${this._joining}"
            @click="${this.#join}"
          >Open</cf-button>
        </div>
      `;
    }
    return html`
      <h2>Join ${spaceName ?? `this ${noun}`}?</h2>
      ${issuerName === undefined ? nothing : html`
        <p>${issuerName} invited you.</p>
      `}
      <p>
        ${access === "READ"
          ? `You'll be able to read this ${noun}.`
          : `You'll be able to take part in this ${noun}.`}
      </p>
      ${this._refused === undefined ? nothing : html`
        <p class="error" role="alert">${this._refused}</p>
      `}
      <div class="actions">
        <cf-button
          id="join-decline"
          variant="outline"
          ?disabled="${this._joining}"
          @click="${this.#close}"
        >Not now</cf-button>
        <cf-button
          id="join-accept"
          ?disabled="${this._joining}"
          @click="${this.#join}"
        >Join</cf-button>
      </div>
    `;
  }

  #renderBody() {
    if (this.#preview.status === TaskStatus.ERROR) {
      return this.#renderRefusal("This invitation can't be read.");
    }
    const read = this.#preview.value;
    if (read === undefined) {
      return html`
        <p>Reading the invitation…</p>
        <div class="actions">
          <cf-button id="join-decline" variant="outline"
            @click="${this
              .#close}">Close</cf-button>
        </div>
      `;
    }
    if ("refused" in read) return this.#renderRefusal(refusalOf(read.refused));
    return this.#renderOffer(read);
  }

  #renderRefusal(said: string) {
    return html`
      <h2>Invitation</h2>
      <p class="error" role="alert" id="join-refused">${said}</p>
      <div class="actions">
        <cf-button id="join-decline" @click="${this.#close}">Close</cf-button>
      </div>
    `;
  }

  /**
   * Shows the dialog this element renders in the top layer, as the shell's
   * pairing dialogs are shown (`activateModalDialog()`), once for each
   * `<dialog>` it renders: the page behind it is then inert, focus starts and
   * stays inside it, and Escape puts it away, as Not now does.
   */
  protected override updated(): void {
    const dialog = this.renderRoot?.querySelector("dialog") ?? null;
    if (dialog === null || dialog === this.#shown) return;
    this.#shown = dialog;
    activateModalDialog(dialog, this.#close);
  }

  override render() {
    // One mounted with no runtime or no link, as a pattern can mount one,
    // shows nothing at all.
    if (this.rt === undefined || this.link === undefined) return nothing;
    return html`
      <dialog aria-label="Invitation">${this.#renderBody()}</dialog>
    `;
  }
}

globalThis.customElements.define("x-join-view", XJoinView);
