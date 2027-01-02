/** Binds clipboard actions and row links to renderer-delivered data. */

import { isPlainObject } from "@commonfabric/js-values/types";
import { forwardActivation } from "@commonfabric/ui-handles";

import {
  type AccessFace,
  accessStyle,
  drawAccess,
} from "../../../ui/src/v2/components/access.ts";
import { parseAddressStrict, readRowPath, rowPath } from "../address/mod.ts";
import { recordAccess } from "../render/access.ts";
import { didFromDigest, parseDid } from "@commonfabric/identity/peer";
import { bindLinkPress } from "../render/links.ts";
import { scalarText } from "../render/sinks.ts";
import {
  distinctPeople,
  type Face,
  face,
  groupShown,
  notInYourPeople,
  type People,
  peopleFor,
  type PersonAnswer,
  type PersonReference,
  personReference,
  type PersonResult,
  referenceKey,
  unreadableList,
} from "./people.ts";

/** The most of a pattern's hint a finder shows. */
const HINT_LIMIT = 80;

/** The most references a group asks its host to resolve, and so draws. */
const GROUP_LIMIT = 200;

/** Reads plain field values without invoking an accessor or coercing an object. */
function field(value: unknown, key: string): string {
  if (!isPlainObject(value)) return "";
  const data = Object.getOwnPropertyDescriptor(value, key)?.value;
  return typeof data === "string" ? data : "";
}

/** Returns a same-deployment route for a row address or instance handle. */
export function linkPath(value: unknown, spaceName: string, page: URL) {
  return linkTarget(value, spaceName, page)?.path;
}

function linkTarget(value: unknown, spaceName: string, page: URL) {
  const base = "cf://" + page.host + "/";
  let address = typeof value === "string"
    ? value
    : field(value, "address") || field(value, "handle") ||
      field(value, "instance");
  try {
    if (address.startsWith("/space/")) {
      address = base + address.slice("/space/".length);
    } else if (/^(?:cfrow1:)?[0-9a-f]{64}$/.test(address)) {
      let space = field(value, "space") || spaceName;
      if (!space) {
        const current = readRowPath(page.pathname, page.host).address;
        if (!current.startsWith(base)) return;
        space = parseAddressStrict(current).space ?? "";
      }
      if (/^[0-9a-f]{64}$/.test(space)) {
        space = didFromDigest(Uint8Array.fromHex(space));
      }
      if (!parseDid(space)) return;
      address = base + space + "/cfrow1:" + address.slice(-64);
    }
    const target = parseAddressStrict(address);
    if (!target.entity || target.tokens.length) return;
    const embed = page.pathname.startsWith("/.embed/");
    const path = address.startsWith(base)
      ? rowPath(address, embed, page.host)
      : undefined;
    return { address, path };
  } catch (error) {
    if (!(error instanceof TypeError || error instanceof URIError)) throw error;
  }
}

/** The tags registered here: each has its class in `registerRowControls`. */
const ROW_CONTROLS = [
  "cf-access",
  "cf-submit-input",
  "cf-copy-button",
  "cf-profile-badge",
  "cf-person-input",
  "cf-people",
  "cf-cell-link",
] as const;

/** Registers controls that have no cell subscription or runtime dependency. */
export function registerRowControls() {
  if (ROW_CONTROLS.every((tag) => customElements.get(tag))) return;

  /** Common styling and attribute updates for a template-owned control. */
  abstract class Control extends HTMLElement {
    /** Constructs an instance with a persistent shadow tree. */
    constructor(css: string) {
      super();
      const style = document.createElement("style");
      style.textContent = `
        :host { display:inline-flex; vertical-align:middle; font-size:1em }
        :host([hidden]) { display:none }
        :host([size=xs]) { font-size:.75em }
        :host([size=sm]), :host([size=s]) { font-size:.875em }
        :host([size=lg]), :host([size=l]) { font-size:1.125em }
        :host([size=xl]) { font-size:1.25em }
        a, button { font:inherit; color:inherit; display:inline-flex;
          align-items:center; gap:.45em; border-radius:.5em }
        a[href] { color:var(--cf-theme-color-primary,#17574f) }
      ` + css;
      this.attachShadow({ mode: "open" }).append(style);
    }

    /** The control's scale relative to surrounding text. */
    get size() {
      return this.getAttribute("size") ?? "md";
    }
    set size(value: string) {
      this.setAttribute("size", value);
    }

    /** The presentation selected by the template. */
    get variant() {
      return this.getAttribute("variant") ?? "";
    }
    set variant(value: string) {
      this.setAttribute("variant", value);
    }

    /** Plain text for unlabeled slots. */
    get label() {
      return this.getAttribute("label") ?? "";
    }
    set label(value: string) {
      this.setAttribute("label", value);
    }

    /** Applies initial markup on upgrade. */
    connectedCallback() {
      this.render();
    }

    /** Refreshes displayed values after an attribute delivery. */
    attributeChangedCallback() {
      if (this.isConnected) this.render();
    }

    /** Updates only nodes owned by this control. */
    abstract render(): void;
  }

  /** Emit one plain text payload for both Enter and the submit button. */
  class SubmitInput extends Control {
    readonly #input = document.createElement("input");
    readonly #button = document.createElement("button");

    constructor() {
      super(
        "input {font:inherit;min-width:0;flex:1} form {display:flex;gap:.5em;width:100%}",
      );
      const form = document.createElement("form");
      this.#button.type = "submit";
      form.append(this.#input, this.#button);
      // Enter activates the form's default button. Forward its original
      // click because a form can also be submitted programmatically.
      form.addEventListener("submit", (event) => event.preventDefault());
      this.#button.addEventListener("click", (event) => {
        event.preventDefault();
        if (this.#input.disabled) return;
        const text = this.#input.value;
        forwardActivation(
          this,
          event,
          new CustomEvent("submit", {
            bubbles: true,
            composed: true,
            cancelable: true,
            detail: { text, value: text },
          }),
        );
      });
      this.shadowRoot!.append(form);
    }
    get value() {
      return this.#input.value;
    }
    set value(text: string) {
      this.#input.value = text;
    }
    set placeholder(text: string) {
      this.#input.placeholder = text;
    }
    set buttonText(text: string) {
      this.#button.textContent = text;
    }
    set disabled(value: boolean) {
      this.#input.disabled = value;
      this.#button.disabled = value;
    }
    render() {
      this.#input.setAttribute("aria-label", this.label || "Message");
      if (!this.#button.textContent) this.#button.textContent = "Submit";
    }
  }

  /** A single clipboard write with feedback scoped to the bound text. */
  class CopyButton extends Control {
    readonly #button = document.createElement("button");
    readonly #slot = document.createElement("slot");
    readonly #status = document.createElement("span");
    #reset?: ReturnType<typeof setTimeout>;
    #attempt = 0;
    #busy = false;

    /** Constructs an instance with a native keyboard target. */
    constructor() {
      super(`
        button { background:#8882; border:1px solid transparent; padding:.4em .7em; cursor:pointer }
        button[data-icon]::before { content:"⧉" }
        button:disabled { opacity:.55; cursor:default }
        :host([variant=primary]) button { background:#17574f; color:white }
        :host([variant=destructive]) button { background:#ab2737; color:white }
        :host([variant=outline]) button { border-color:currentColor; background:none }
        :host([variant=ghost]) button, :host([variant=link]) button { background:none }
        :host([variant=link]) button { text-decoration:underline }
        :host([variant=pill]) button { border-radius:2em }
        :host([size=icon]) button { padding:.4em }
      `);
      this.#button.type = "button";
      this.#status.setAttribute("aria-live", "polite");
      this.#button.append(this.#slot, this.#status);
      // Only the person's own press copies, not a click that a script makes.
      this.#button.addEventListener("click", (event) => {
        if (event.isTrusted) this.#copy();
      });
      this.shadowRoot!.append(this.#button);
    }

    /** Plain text selected for the next click. */
    get text(): string {
      return this.getAttribute("text") ?? "";
    }
    set text(value: unknown) {
      this.setAttribute(
        "text",
        typeof value === "string" ? value : field(value, "text/plain"),
      );
    }

    /** Whether the template disables the control. */
    get disabled() {
      return this.hasAttribute("disabled");
    }
    set disabled(value: boolean) {
      this.toggleAttribute("disabled", value);
    }

    /** Whether only the icon is visible. */
    get iconOnly() {
      return this.hasAttribute("icon-only") || this.hasAttribute("icononly");
    }
    set iconOnly(value: boolean) {
      this.toggleAttribute("icon-only", value);
    }

    /** Duration of success or failure feedback in milliseconds. */
    get feedbackDuration() {
      const ms = Number(this.getAttribute("feedback-duration") ?? 2000);
      return Number.isFinite(ms) && ms >= 0 ? Math.min(ms, 2147483647) : 2000;
    }
    set feedbackDuration(value: number) {
      this.setAttribute("feedback-duration", String(value));
    }

    /** Discards feedback belonging to an earlier binding. */
    disconnectedCallback() {
      this.#clearFeedback();
    }

    /** @inheritDoc */
    override attributeChangedCallback(name?: string) {
      if (name === "text") this.#clearFeedback();
      super.attributeChangedCallback();
    }

    /** @inheritDoc */
    render() {
      const feedback = this.#status.textContent;
      const icon = this.iconOnly || this.size === "icon";
      this.#button.disabled = this.disabled || !this.text || this.#busy;
      this.#button.title = feedback || this.label || "Copy to clipboard";
      this.#slot.textContent = this.label || "Copy";
      if (icon || feedback) {
        this.#button.setAttribute("aria-label", this.#button.title);
        this.#slot.remove();
      } else {
        this.#button.removeAttribute("aria-label");
        this.#button.prepend(this.#slot);
      }
      this.#button.toggleAttribute("data-icon", icon && !feedback);
    }

    #clearFeedback() {
      clearTimeout(this.#reset);
      this.#attempt++;
      this.#busy = false;
      this.#status.textContent = "";
    }

    /** Reports the result only while the initiating binding is current. */
    async #copy() {
      if (this.#button.disabled) return;
      const attempt = ++this.#attempt;
      const text = this.text;
      clearTimeout(this.#reset);
      this.#busy = true;
      this.render();
      let event: CustomEvent;
      try {
        await navigator.clipboard.writeText(text);
        event = new CustomEvent("cf-copy-success", {
          bubbles: true,
          composed: true,
          detail: { text, length: text.length },
        });
      } catch (error) {
        event = new CustomEvent("cf-copy-error", {
          bubbles: true,
          composed: true,
          detail: { text, error },
        });
      }
      if (attempt !== this.#attempt) return;
      this.#busy = false;
      this.#status.textContent = event.type === "cf-copy-success"
        ? "Copied!"
        : "Copy failed";
      this.render();
      this.#reset = setTimeout(() => {
        this.#status.textContent = "";
        this.render();
      }, this.feedbackDuration);
      this.dispatchEvent(event);
    }

    /** Attributes that change the button or its accessible name. */
    static get observedAttributes() {
      return ["text", "disabled", "label", "icon-only", "icononly", "size"];
    }
  }

  /** A disclosure whose names come only from the viewer's host. */
  class Access extends Control {
    readonly #fields = new Map<string, unknown>();
    #space?: string;
    #face?: AccessFace;
    #stop?: () => void;
    #generation = 0;

    constructor() {
      super(accessStyle);
    }

    #here?: string;

    /** The host binds the local space from the subscription. */
    set accessHere(value: string | undefined) {
      if (this.#here === value) return;
      this.#here = value && /^[0-9a-f]{64}$/.test(value)
        ? didFromDigest(Uint8Array.fromHex(value))
        : value;
      if (this.isConnected) this.#follow();
    }

    #destination() {
      const space = this.#fields.get("accessSpace");
      return space === "here"
        ? this.#here
        : typeof space === "string"
        ? space
        : undefined;
    }

    /** The compiler projects each part into a separate reviewed hole. */
    set accessAct(value: unknown) {
      this.#set("accessAct", value);
    }
    set accessSubject(value: unknown) {
      this.#set("accessSubject", value);
    }
    set accessSpace(value: unknown) {
      this.#set("accessSpace", value);
    }
    set accessRole(value: unknown) {
      this.#set("accessRole", value);
    }
    set accessUntil(value: unknown) {
      this.#set("accessUntil", value);
    }
    set accessLimit(value: unknown) {
      this.#set("accessLimit", value);
    }
    set accessMembers(value: unknown) {
      this.#set("accessMembers", value);
    }

    override connectedCallback() {
      this.#follow();
    }

    disconnectedCallback() {
      this.#generation++;
      this.#stop?.();
    }

    #set(name: string, value: unknown) {
      // A union supplies false for the fields its current act lacks.
      if (value === undefined || value === false) {
        if (!this.#fields.delete(name)) return;
      } else {
        if (this.#fields.get(name) === value) return;
        this.#fields.set(name, value);
      }
      if (!this.isConnected) return;
      if (name === "accessSubject" || name === "accessSpace") this.#follow();
      else this.render();
    }

    /** Discard late answers after the template replaces either reference. */
    #follow() {
      this.#stop?.();
      const generation = ++this.#generation;
      this.#stop = undefined;
      this.#face = undefined;
      this.#space = undefined;
      const people = peopleFor(this);
      const subject = this.#fields.get("accessSubject");
      const space = this.#destination();
      if (typeof subject === "string" && parseDid(subject)) {
        const reference = { principal: subject };
        const show = (answer: PersonAnswer) => {
          if (generation !== this.#generation) return;
          const known = answer.state === "yours" ||
            (answer.state === "proved" &&
              (!answer.principal || answer.principal === subject));
          const shown = face(
            reference,
            known
              ? {
                ...answer,
                name: answer.yourName?.trim() || answer.name,
              }
              : notInYourPeople,
          );
          this.#face = {
            ...shown,
            name: known ? shown.name : "",
            unfamiliar: known && answer.state === "proved" && !answer.inPeople,
          };
          this.render();
        };
        if (people) this.#stop = people.watch(reference, show);
        else show(notInYourPeople);
      }
      if (typeof space === "string" && parseDid(space)) {
        const show = (name?: string) => {
          if (generation !== this.#generation) return;
          this.#space = name?.trim();
          this.render();
        };
        if (people) {
          const stopFace = this.#stop;
          const stopSpace = people.watchSpace(space, show);
          this.#stop = () => {
            stopFace?.();
            stopSpace();
          };
        } else show();
      }
      this.render();
    }

    /** Replacing the display invalidates a press even if a name changes back. */
    override render() {
      const next = drawAccess(this.#fields, this.#space, this.#face);
      recordAccess(
        this,
        this.#fields,
        next.hasAttribute("data-shown") ? this.#destination() : undefined,
      );
      const previous = this.shadowRoot!.querySelector("article");
      if (previous?.isEqualNode(next)) return;
      previous?.remove();
      this.shadowRoot!.append(next);
    }
  }

  /**
   * A person's face. Given `person`, a reference to a person
   * (`{ principal }` or `{ address }`), it asks the embedding host who that
   * is and draws the host's answer: a proved profile with its identity seal,
   * the viewer's own understanding, or not in the viewer's people. No other
   * property takes part in that drawing, and a click asks the host to open
   * that person. A face is drawn as a `chip` (circle and name, the default)
   * or a `circle`; the other variants are for a profile and draw a face as
   * a chip. Without `person` it is a plain profile display, whose row
   * values carry no identity verification and never a seal.
   */
  class ProfileBadge extends Control {
    readonly #badge = document.createElement("a");
    readonly #avatar = document.createElement("span");
    readonly #name = document.createElement("span");
    #profile: unknown;
    #person: unknown;
    #followed = "";
    #unfollow: (() => void) | undefined;
    #answer: PersonAnswer | undefined;
    #people: People | undefined;
    #reference: PersonReference | undefined;

    /** Constructs an instance with a slot for template-supplied content. */
    constructor() {
      super(`
        a { padding:.2em .5em; border-radius:2em; background:#8881 }
        .avatar { display:grid; place-items:center; width:2em; height:2em;
          border-radius:50%; background:#8882; overflow:hidden }
        img { width:100%; height:100%; object-fit:cover }
        :host([variant=chip]) .avatar, :host([variant=circle]) .name { display:none }
        :host([variant=circle]) a { padding:0 }
        :host([variant=hero]) a { flex-direction:column; font-size:1.35em;
          background:none; font-weight:600 }
        :host([variant=hero]) .avatar { width:3.5em; height:3.5em }
        /* A face reserves its whole box before the host answers, and a long
           name is cut, so layout says nothing of the viewer's private name. */
        :host a[data-face] { padding:0; background:none; gap:.5em;
          width:11em; height:2em; flex:none; flex-direction:row;
          font-size:1em; font-weight:inherit; overflow:hidden;
          cursor:pointer }
        :host([variant=circle]) a[data-face] { width:2em }
        :host a[data-face] .avatar { display:grid; flex:none;
          box-sizing:border-box; width:2em; height:2em; padding:.16em;
          background:var(--ring,none) }
        a[data-face] .disc { display:grid; place-items:center; width:100%;
          height:100%; border-radius:50%; overflow:hidden; color:#fff;
          background:#555b63; font-size:.8em; font-weight:600 }
        :host a[data-face] .name { display:block; flex:1; min-width:0;
          overflow:hidden; text-overflow:ellipsis; white-space:nowrap }
        :host([variant=circle]) a[data-face] .name { display:none }
        :host a[data-face=unknown] .avatar { padding:0;
          border:.1em dashed #8a9099 }
        a[data-face=unknown] .disc, a[data-face=pending] .disc,
        a[data-face=unreadable] .disc { background:none }
        a[data-face=unknown] .name { color:#6b7280 }
        :host a[data-face=pending] .avatar,
        :host a[data-face=unreadable] .avatar { background:#8881 }
        a[data-face=pending], a[data-face=unreadable] { cursor:default }
      `);
      this.#avatar.className = "avatar";
      this.#name.className = "name";
      this.#badge.append(this.#avatar, this.#name);
      this.shadowRoot!.append(this.#badge, document.createElement("slot"));
      // A click on a face asks the host to open that person. The pattern
      // hears nothing of it: the click stops here.
      this.#badge.addEventListener("click", (event) => {
        // A profile display is not a face: its link is the pattern's own.
        if (this.#person === undefined) return;
        // A click on a face never reaches the pattern, answered or not.
        event.preventDefault();
        event.stopPropagation();
        if (
          this.#reference && this.#answer &&
          this.#answer.state !== "unreadable"
        ) this.#people?.open(this.#reference);
      });
    }

    /** Profile record or scalar display value. */
    get profile() {
      return this.#profile;
    }
    set profile(value: unknown) {
      this.#profile = value;
      if (this.isConnected) this.render();
    }

    /** Who the face is of: a principal, or an address as written. */
    get person() {
      return this.#person;
    }
    set person(value: unknown) {
      this.#person = value;
      if (this.isConnected) this.render();
    }

    /** Stops following the host's answer while out of the page. */
    disconnectedCallback() {
      this.#follow(undefined);
    }

    /** Follows the host's answer for `reference`, once per reference. */
    #follow(reference: PersonReference | undefined) {
      const key = reference ? JSON.stringify(reference) : "";
      if (key === this.#followed) return;
      this.#unfollow?.();
      this.#unfollow = undefined;
      this.#followed = key;
      this.#answer = undefined;
      this.#reference = reference;
      this.#people = undefined;
      if (!reference) return;
      const people = this.#people = peopleFor(this);
      if (!people) {
        this.#answer = notInYourPeople;
        return;
      }
      this.#unfollow = people.watch(reference, (answer) => {
        this.#answer = answer;
        if (this.isConnected && this.#followed === key) this.#draw(reference);
      });
    }

    #blank() {
      this.#show(face({ address: "" }, { state: "unreadable" }));
    }

    /** Draws the host's answer. Only `variant` and `size` come from the template. */
    #draw(reference: PersonReference) {
      this.#show(face(reference, this.#answer));
    }

    #show(drawn: Face) {
      this.#badge.dataset.face = drawn.state;
      this.#badge.removeAttribute("href");
      this.#badge.title = drawn.title;
      if (drawn.title) this.#badge.setAttribute("aria-label", drawn.title);
      else this.#badge.removeAttribute("aria-label");
      this.#name.textContent = drawn.name;
      this.#avatar.style.setProperty("--ring", drawn.ring || "none");
      const disc = document.createElement("span");
      disc.className = "disc";
      disc.textContent = drawn.initial;
      if (drawn.picture) {
        const image = document.createElement("img");
        image.alt = "";
        image.referrerPolicy = "no-referrer";
        image.onerror = () => image.replaceWith(drawn.initial);
        image.src = drawn.picture;
        disc.replaceChildren(image);
      }
      this.#avatar.replaceChildren(disc);
    }

    /** Label when a profile has no name. */
    get fallbackName() {
      return this.getAttribute("fallback-name") ?? "";
    }
    set fallbackName(value: string) {
      this.setAttribute("fallback-name", value);
    }

    /** Whether to present the profile without a link. */
    get noNavigate() {
      return this.hasAttribute("nonavigate") ||
        this.hasAttribute("no-navigate");
    }
    set noNavigate(value: boolean) {
      this.toggleAttribute("nonavigate", value);
    }

    /** @inheritDoc */
    render() {
      const profile = this.profile;
      if (this.#person !== undefined) {
        // A value that names no one is drawn as a blank, never as a profile.
        const reference = personReference(this.#person);
        this.#follow(reference);
        if (reference) this.#draw(reference);
        else this.#blank();
        return;
      }
      this.#follow(undefined);
      delete this.#badge.dataset.face;
      this.#avatar.style.removeProperty("--ring");
      const did = field(profile, "did");
      const name = field(profile, "name") || scalarText(profile) ||
        this.fallbackName || did || "Unknown";
      this.#name.textContent = name;
      this.#badge.setAttribute("aria-label", name);
      this.#badge.title = name;
      this.#badge.removeAttribute("href");
      if (!this.noNavigate && parseDid(did)) {
        const path = linkPath(
          "/space/" + did + "/~root",
          "",
          new URL(location.href),
        );
        if (path) this.#badge.href = path;
      }
      this.#avatar.textContent = name[Symbol.iterator]().next().value ?? "?";
    }

    /** Attributes that change profile content or navigation. */
    static get observedAttributes() {
      return ["variant", "fallback-name", "nonavigate", "no-navigate"];
    }
  }

  /**
   * A finder for one person. The viewer types a name or an address, the
   * embedding host says who that names among the viewer's people, and the
   * viewer picks a row. Only then does the pattern hear anything, and what
   * it hears is one reference: `cf-pick-address` with `{ address }`, or
   * `cf-pick-principal` with `{ value }`, a principal. The typed text, the
   * rows and the viewer's names for people stay in this shadow tree: there
   * is no value to read, and nothing is sent on typing, highlight or blur.
   *
   * Events, each sent once, on an explicit pick (a click on a row, or
   * Enter on the highlighted one) and at no other time:
   * - `cf-pick-address`, `{ address }`: the viewer picked a person by an
   *   address, or picked the address they typed.
   * - `cf-pick-principal`, `{ value }`: the viewer picked a person by a
   *   principal. A handler takes it as a `Principal`.
   *
   * `excludeAddresses` and `excludePrincipals` name the people the page
   * already holds, which the host leaves out by whichever reference it
   * holds each; they are two lists because a list in a pattern holds one
   * kind of reference. With `allowAddress`, the host offers typed text
   * that is an address of no one found as that address. The viewer
   * themself is offered only with `includeSelf`. Each row is a face, drawn
   * by the same control as any other, and under it says in full what
   * picking it adds: that line is what the viewer agrees to hand over.
   */
  class PersonInput extends Control {
    readonly #input = document.createElement("input");
    readonly #list = document.createElement("ul");
    readonly #status = document.createElement("div");
    #results: PersonResult[] = [];
    #highlighted = -1;
    #search = 0;
    #asking: AbortController | undefined;

    /** People the page already holds by an address, for the host to leave out. */
    excludeAddresses: readonly PersonReference[] = [];

    /** People the page already holds by a principal, for the host to leave out. */
    excludePrincipals: readonly PersonReference[] = [];

    /** Constructs the field, its list of rows and its status line. */
    constructor() {
      super(`
        :host { position:relative; display:inline-block; width:18em }
        input { box-sizing:border-box; width:100%; font:inherit;
          padding:.45em .7em; border:1px solid #8886; border-radius:.5em;
          background:var(--cf-theme-color-surface,#fff); color:inherit }
        ul { position:absolute; z-index:10; left:0; right:0; top:100%;
          margin:.2em 0 0; padding:.25em; list-style:none;
          border:1px solid #8886; border-radius:.5em;
          background:var(--cf-theme-color-surface,#fff);
          box-shadow:0 .3em 1em #0002 }
        ul[hidden], div[hidden] { display:none }
        li { display:block; padding:.3em .4em; border-radius:.4em;
          cursor:pointer }
        li[aria-selected=true] { background:#8883 }
        li cf-profile-badge { display:flex; pointer-events:none }
        /* What a pick hands over, whole: it sits under the name and wraps,
           and is never cut. */
        .adds { display:block; margin-left:2.5em; color:#6b7280;
          font-size:.85em; overflow-wrap:anywhere }
        div { position:absolute; left:0; right:0; top:100%; margin:.2em 0 0;
          padding:.4em .7em; color:#6b7280; font-size:.85em }
      `);
      this.#input.type = "text";
      this.#input.autocomplete = "off";
      this.#input.spellcheck = false;
      this.#input.setAttribute("role", "combobox");
      this.#input.setAttribute("aria-autocomplete", "list");
      this.#input.setAttribute("aria-expanded", "false");
      this.#list.id = "results";
      this.#list.setAttribute("role", "listbox");
      this.#input.setAttribute("aria-controls", "results");
      this.#list.hidden = this.#status.hidden = true;
      this.#status.setAttribute("role", "status");
      this.shadowRoot!.append(this.#input, this.#list, this.#status);
      this.#input.addEventListener("input", (event) => {
        // The typed text is the viewer's own. It goes to the host and to
        // no listener of the pattern's.
        event.stopPropagation();
        this.#ask();
      });
      for (
        const type of [
          "change",
          "keyup",
          "keypress",
          "beforeinput",
          "compositionstart",
          "compositionupdate",
          "compositionend",
          "paste",
          "cut",
          "copy",
          "select",
        ]
      ) this.#input.addEventListener(type, (e) => e.stopPropagation());
      // Where the viewer's focus and pointer are inside the control says
      // when they type and what they look at: none of it leaves the tree.
      for (
        const type of [
          "focusin",
          "focusout",
          "pointerdown",
          "pointerup",
          "mousedown",
          "mouseup",
          "click",
          "dblclick",
          "contextmenu",
        ]
      ) this.shadowRoot!.addEventListener(type, (e) => e.stopPropagation());
      this.#input.addEventListener("keydown", (event) => this.#key(event));
      // A press on a row picks it. Holding the press off the field keeps
      // the field's focus, so the list does not close under the click.
      this.#list.addEventListener("mousedown", (e) => e.preventDefault());
      this.#list.addEventListener("click", (event) => {
        const row = event.composedPath().find((at) =>
          at instanceof HTMLLIElement
        );
        const index = row
          ? [...this.#list.children].indexOf(row as Element)
          : -1;
        event.stopPropagation();
        if (index >= 0) this.#pick(index);
      });
      this.#input.addEventListener("blur", () => this.#close());
    }

    /** Whether typed text that is an address of no one found is offered. */
    get allowAddress() {
      return this.hasAttribute("allow-address");
    }
    set allowAddress(value: boolean) {
      this.toggleAttribute("allow-address", !!value);
    }

    /** Whether the viewer themself is offered. */
    get includeSelf() {
      return this.hasAttribute("include-self");
    }
    set includeSelf(value: boolean) {
      this.toggleAttribute("include-self", !!value);
    }

    /** The hint shown in the empty field. */
    get placeholder() {
      return this.getAttribute("placeholder") ?? "";
    }
    set placeholder(value: string) {
      this.setAttribute("placeholder", value ?? "");
    }

    /** @inheritDoc */
    render() {
      // The hint is the pattern's text, beside a field the host answers:
      // it is kept short, so it cannot stand in for an answer.
      const hint = this.placeholder.slice(0, HINT_LIMIT);
      this.#input.placeholder = hint;
      this.#input.setAttribute(
        "aria-label",
        this.label.slice(0, HINT_LIMIT) || hint || "Find a person",
      );
    }

    /** Asks the host who the typed text names, and draws its newest answer. */
    #ask() {
      const search = ++this.#search;
      // The search this one replaces is told to stop.
      this.#asking?.abort();
      this.#asking = undefined;
      // What the last search found does not answer this one: it is cleared,
      // so nothing found for the older text can be picked meanwhile.
      this.#say("");
      const text = this.#input.value.trim();
      if (!text) return;
      const people = peopleFor(this);
      if (!people) return this.#say("People are not available here");
      const asking = this.#asking = new AbortController();
      people.search(text, {
        signal: asking.signal,
        exclude: [...this.excludePrincipals, ...this.excludeAddresses],
        allowAddress: this.allowAddress,
        includeSelf: this.includeSelf,
      }).then(
        (results) => {
          // An older search that settles late must not replace a newer one.
          if (search !== this.#search) return;
          // Text too short to search says nothing: not "No one found".
          if (results) this.#show(results);
          else this.#say("");
        },
        () => {
          if (search === this.#search) {
            this.#say("Could not search your people");
          }
        },
      );
    }

    #say(text: string) {
      this.#results = [];
      this.#highlighted = -1;
      this.#list.replaceChildren();
      this.#list.hidden = true;
      this.#status.textContent = text;
      this.#status.hidden = !text;
      this.#input.setAttribute("aria-expanded", "false");
      this.#input.removeAttribute("aria-activedescendant");
    }

    #close() {
      this.#search++;
      this.#asking?.abort();
      this.#asking = undefined;
      this.#say("");
    }

    #show(results: PersonResult[]) {
      if (!results.length) return this.#say("No one found");
      this.#say("");
      this.#results = results;
      this.#list.replaceChildren(...results.map((result, index) => {
        const row = document.createElement("li");
        row.id = "result-" + index;
        row.setAttribute("role", "option");
        // The same face as anywhere else: it asks the host who this is.
        const face = document.createElement("cf-profile-badge");
        Reflect.set(face, "person", result.reference);
        const adds = document.createElement("span");
        adds.className = "adds";
        adds.textContent = "Adds " + result.adds;
        row.append(face, adds);
        return row;
      }));
      this.#list.hidden = false;
      this.#input.setAttribute("aria-expanded", "true");
      this.#highlight(0);
    }

    #highlight(index: number) {
      this.#highlighted = index;
      for (const [at, row] of [...this.#list.children].entries()) {
        row.setAttribute("aria-selected", String(at === index));
      }
      if (index >= 0) {
        this.#input.setAttribute("aria-activedescendant", "result-" + index);
      } else this.#input.removeAttribute("aria-activedescendant");
    }

    #key(event: KeyboardEvent) {
      // Keys in the field are the viewer's typing: none reaches the pattern.
      event.stopPropagation();
      const count = this.#results.length;
      if (event.key === "Escape") {
        if (count || !this.#status.hidden) event.preventDefault();
        return this.#close();
      }
      if (!count) return;
      if (event.key === "ArrowDown" || event.key === "ArrowUp") {
        event.preventDefault();
        const step = event.key === "ArrowDown" ? 1 : count - 1;
        this.#highlight((Math.max(this.#highlighted, 0) + step) % count);
      } else if (event.key === "Enter" && !event.isComposing) {
        event.preventDefault();
        if (this.#highlighted >= 0) this.#pick(this.#highlighted);
      }
    }

    /** Hands the pattern the one reference the viewer picked. */
    #pick(index: number) {
      const picked = this.#results[index]?.reference;
      if (!picked) return;
      this.#input.value = "";
      this.#close();
      this.dispatchEvent(
        "principal" in picked
          ? new CustomEvent("cf-pick-principal", {
            detail: { value: picked.principal },
          })
          : new CustomEvent("cf-pick-address", {
            detail: { address: picked.address },
          }),
      );
    }

    /** Attributes that change the field's hint or what a search offers. */
    static get observedAttributes() {
      return ["placeholder", "label", "allow-address", "include-self"];
    }
  }

  /**
   * A group of people, as a row of faces. `principals` and `addresses` are
   * references to its people (two lists, because a list in a pattern holds
   * one kind of reference; principals are drawn first). The embedding host
   * says who each is, in the same batch as every other face, and which
   * references are one person: such a person is drawn once, so the faces
   * and the count are of people, and the pattern is not told.
   *
   * It draws up to `max` faces (5 unless given), or one fewer and "+N" for
   * the rest. Each face is 28px and overlaps the one before by 8px. Its
   * height is fixed, and its width depends only on how many it shows,
   * never on a name. Before the host answers, every reference has a place,
   * so the group only ever narrows, by the references the host knows as
   * one person. That width may depend on the host's answer because a
   * pattern has no sink that reads layout: a compiled template cannot
   * measure an element, and nothing here reaches an attribute or an event.
   * A control that gave patterns such a sink would have to fix this width.
   *
   * A reference whose answer could not be read is a person of their own,
   * drawn blank. A list none of whose answers could be read is one quiet
   * line, with no face and no count. The host is asked who the first 200
   * references are, and only those are drawn; each further one is counted
   * as one more person. A click, or Enter or Space on the row, asks the
   * host to open the list, and that list is the whole group, those past
   * the first 200 too; the pattern hears nothing.
   */
  class PeopleGroup extends Control {
    readonly #faces = document.createElement("span");
    readonly #more = document.createElement("span");
    readonly #quiet = document.createElement("span");
    readonly #watched = new Map<
      string,
      { reference: PersonReference; answer?: PersonAnswer; stop: () => void }
    >();
    #people: People | undefined;
    #references: PersonReference[] = [];
    #listed: PersonReference[] = [];
    #unasked = 0;
    #drawn = "";
    #principals: readonly PersonReference[] = [];
    #addresses: readonly PersonReference[] = [];

    /** Constructs the row of faces, its count and its quiet line. */
    constructor() {
      super(`
        /* Its own width, also where a column would stretch it. */
        :host { display:inline-flex; align-items:center; height:28px;
          vertical-align:middle; cursor:pointer; white-space:nowrap;
          align-self:flex-start; flex:none }
        .faces { display:inline-flex; height:28px; border-radius:14px }
        .faces:focus-visible { outline:2px solid var(--cf-theme-color-primary,#4979fa); outline-offset:2px }
        /* Each face is backed and edged by the surface, so the one before
           it does not show through where they overlap. */
        .faces cf-profile-badge { font-size:14px; pointer-events:none;
          flex:none; border-radius:50%; position:relative;
          background:var(--cf-theme-color-surface,#fff);
          box-shadow:0 0 0 1.5px var(--cf-theme-color-surface,#fff) }
        .faces cf-profile-badge + cf-profile-badge { margin-left:-8px }
        .more { margin-left:6px; font-size:12px; font-weight:600;
          color:#6b7280; font-variant-numeric:tabular-nums }
        .quiet { font-size:12px; color:#6b7280; cursor:default }
        [hidden] { display:none }
      `);
      this.#faces.className = "faces";
      this.#faces.setAttribute("role", "button");
      this.#more.className = "more";
      this.#quiet.className = "quiet";
      this.#quiet.textContent = "A group you can't see";
      this.#more.hidden = this.#quiet.hidden = true;
      this.shadowRoot!.append(this.#faces, this.#more, this.#quiet);
      this.shadowRoot!.addEventListener("click", (event) => {
        // The click is the viewer's, for their host. It stops inside the
        // shadow tree, before the element a template could listen on.
        event.preventDefault();
        event.stopPropagation();
        this.#open();
      });
      // The row of faces is a button for the keyboard too.
      this.#faces.addEventListener("keydown", (event) => {
        if (event.key !== "Enter" && event.key !== " ") return;
        event.preventDefault();
        this.#open();
      });
      for (
        const type of ["keydown", "keyup", "keypress", "focusin", "focusout"]
      ) this.shadowRoot!.addEventListener(type, (e) => e.stopPropagation());
    }

    #open() {
      if (!this.#quiet.hidden || !this.#references.length) return;
      // The whole group, those past the most the host is asked about too.
      this.#people?.openList(this.#listed);
    }

    /** The people named by a principal. */
    get principals() {
      return this.#principals;
    }
    set principals(value: readonly PersonReference[]) {
      this.#principals = Array.isArray(value) ? value : [];
      if (this.isConnected) this.render();
    }

    /** The people named by an address. */
    get addresses() {
      return this.#addresses;
    }
    set addresses(value: readonly PersonReference[]) {
      this.#addresses = Array.isArray(value) ? value : [];
      if (this.isConnected) this.render();
    }

    /** The most places drawn: faces, or faces and the count of the rest. */
    get max() {
      const max = Number(this.getAttribute("max") ?? 5);
      return Number.isInteger(max) && max >= 1 && max <= 12 ? max : 5;
    }
    set max(value: number) {
      this.setAttribute("max", String(value));
    }

    /** Stops following the host's answers while out of the page. */
    disconnectedCallback() {
      for (const watched of this.#watched.values()) watched.stop();
      this.#watched.clear();
      this.#drawn = "";
    }

    /** @inheritDoc */
    render() {
      const references = new Map<string, PersonReference>();
      const unasked = new Map<string, PersonReference>();
      for (const one of [...this.#principals, ...this.#addresses]) {
        const reference = personReference(one);
        if (!reference) continue;
        const key = referenceKey(reference);
        if (references.has(key)) continue;
        if (references.size < GROUP_LIMIT) references.set(key, reference);
        else unasked.set(key, reference);
      }
      this.#references = [...references.values()];
      this.#listed = [...this.#references, ...unasked.values()];
      if (unasked.size !== this.#unasked) this.#drawn = "";
      this.#unasked = unasked.size;
      this.#people = peopleFor(this);
      for (const [key, watched] of this.#watched) {
        if (references.has(key)) continue;
        watched.stop();
        this.#watched.delete(key);
      }
      for (const [key, reference] of references) {
        if (this.#watched.has(key)) continue;
        const watched = {
          reference,
          answer: this.#people ? undefined : notInYourPeople,
          stop: () => {},
        };
        this.#watched.set(key, watched);
        // The same batch as every other face drawn in this task.
        watched.stop = this.#people?.watch(reference, (answer) => {
          watched.answer = answer;
          if (this.isConnected) this.#draw();
        }) ?? watched.stop;
      }
      this.#draw();
    }

    #draw() {
      const answers = this.#references.map((reference) =>
        this.#watched.get(referenceKey(reference))?.answer
      );
      const quiet = unreadableList(answers);
      const people = quiet ? [] : distinctPeople(
        this.#references.map((reference, index) =>
          [reference, answers[index]] as const
        ),
      );
      // References past the most the host is asked about are counted, each
      // as a person of their own, and never dropped: the count may be high
      // by those the host would have known as one, and is never low.
      const count = quiet ? 0 : people.length + this.#unasked;
      const shown = groupShown(count, this.max);
      const faces = people.slice(0, shown.faces);
      const drawn = JSON.stringify([quiet, shown.more, faces]);
      if (drawn === this.#drawn) return;
      this.#drawn = drawn;
      this.#quiet.hidden = !quiet;
      this.#more.hidden = !shown.more;
      this.#more.textContent = shown.more ? "+" + shown.more : "";
      // Said inside the shadow tree: nothing of the host's answer is put
      // on the element the pattern's template holds.
      this.#faces.setAttribute(
        "aria-label",
        quiet ? "" : "A group of " + count + ". Open the list.",
      );
      this.#faces.tabIndex = quiet || !count ? -1 : 0;
      this.#faces.replaceChildren(...faces.map((reference) => {
        // The same face as anywhere else: it asks the host who this is.
        const one = document.createElement("cf-profile-badge");
        one.setAttribute("variant", "circle");
        Reflect.set(one, "person", reference);
        return one;
      }));
    }

    /** Attributes that change how many places are drawn. */
    static get observedAttributes() {
      return ["max"];
    }
  }

  /** An instance link with a native path on the current server. */
  class CellLink extends Control {
    readonly #anchor = document.createElement("a");
    readonly #slot = document.createElement("slot");
    #cell: unknown;
    #target: ReturnType<typeof linkTarget>;
    #unbind?: () => void;

    /** Constructs an instance with native keyboard and new-tab behavior. */
    constructor() {
      super(`a { padding:.15em .45em; background:#8881 }
        a[role=link] { color:var(--cf-theme-color-primary,#17574f);
          text-decoration:underline; cursor:pointer }`);
      this.#anchor.append(this.#slot);
      this.shadowRoot!.append(this.#anchor);
    }

    /** Lets the host open the current address on a press. */
    set openAddress(
      open: ((address: string, newTab: boolean) => void) | undefined,
    ) {
      this.#unbind?.();
      this.#unbind = open && bindLinkPress(this.#anchor, (newTab) => {
        if (this.#target) open(this.#target.address, newTab);
      }, () => this.#target?.path);
      if (this.isConnected) this.render();
    }

    /** Instance handle supplied by the core. */
    get cell() {
      return this.#cell;
    }
    set cell(value: unknown) {
      this.#cell = value;
      if (this.isConnected) this.render();
    }

    /** Explicit address, taking precedence over an instance handle. */
    get link() {
      return this.getAttribute("link") ?? undefined;
    }
    set link(value: string | undefined) {
      if (value === undefined) this.removeAttribute("link");
      else this.setAttribute("link", typeof value === "string" ? value : "");
    }

    /** Space for a bare instance identifier. */
    get spaceName() {
      return this.getAttribute("space-name") ?? "";
    }
    set spaceName(value: string) {
      this.setAttribute("space-name", value);
    }

    /** Whether to suppress dragging while retaining navigation. */
    get static() {
      return this.hasAttribute("static");
    }
    set static(value: boolean) {
      this.toggleAttribute("static", value);
    }

    /** @inheritDoc */
    render() {
      const target = this.link ?? this.cell;
      const link = linkTarget(target, this.spaceName, new URL(location.href));
      const path = link?.path;
      this.#target = link;
      if (link && !path && this.#unbind) {
        this.#anchor.setAttribute("role", "link");
        this.#anchor.tabIndex = 0;
      } else {
        this.#anchor.removeAttribute("role");
        this.#anchor.removeAttribute("tabindex");
      }
      this.#slot.textContent = this.label || field(this.cell, "name") ||
        this.spaceName || this.link || "Open";
      if (path) this.#anchor.href = path;
      else this.#anchor.removeAttribute("href");
      this.#anchor.draggable = !!path && !this.static;
    }

    /** Attributes that change the target, label or drag behavior. */
    static get observedAttributes() {
      return ["link", "label", "space-name", "static"];
    }
  }

  const types: Record<
    typeof ROW_CONTROLS[number],
    CustomElementConstructor
  > = {
    "cf-access": Access,
    "cf-submit-input": SubmitInput,
    "cf-copy-button": CopyButton,
    "cf-profile-badge": ProfileBadge,
    "cf-person-input": PersonInput,
    "cf-people": PeopleGroup,
    "cf-cell-link": CellLink,
  };
  for (const tag of ROW_CONTROLS) {
    if (!customElements.get(tag)) customElements.define(tag, types[tag]);
  }
}
