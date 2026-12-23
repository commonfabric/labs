/** Binds clipboard actions and local row links to renderer-delivered data. */

import { isPlainObject } from "@commonfabric/js-values/types";
import { forwardActivation } from "@commonfabric/ui-handles";

import { parseAddressStrict, rowPath } from "../address/mod.ts";
import { didFromDigest, parseDid } from "@commonfabric/identity/peer";
import { safeUrl, scalarText } from "../render/sinks.ts";
import {
  type Face,
  face,
  notInYourPeople,
  peopleFor,
  type PersonAnswer,
  type PersonReference,
  personReference,
} from "./people.ts";

/** Reads plain field values without invoking an accessor or coercing an object. */
function field(value: unknown, key: string): string {
  if (!isPlainObject(value)) return "";
  const data = Object.getOwnPropertyDescriptor(value, key)?.value;
  return typeof data === "string" ? data : "";
}

/** Limits image sources to HTTPS or an absolute path on the current origin. */
export function avatarSource(value: string) {
  if (!safeUrl(value)) return;
  if (value.startsWith("/")) return value;
  if (!/^https:\/\/[^/]/i.test(value)) return;
  const url = new URL(value);
  if (!url.username && !url.password) return url.href;
}

/** Returns a same-deployment route for a row address or instance handle. */
export function linkPath(value: unknown, spaceName: string, page: URL) {
  const base = "cf://" + page.host + "/";
  const embed = page.pathname.startsWith("/.embed/");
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
        const current = decodeURIComponent(page.pathname.split("/").at(-1)!);
        if (!current.startsWith(base)) return;
        space = parseAddressStrict(current).space ?? "";
      }
      if (/^[0-9a-f]{64}$/.test(space)) {
        space = didFromDigest(Uint8Array.fromHex(space));
      }
      if (!parseDid(space)) return;
      address = base + space + "/cfrow1:" + address.slice(-64);
    }
    if (!address.startsWith(base)) return;
    const target = parseAddressStrict(address);
    if (!target.entity || target.tokens.length) return;
    return rowPath(address, embed);
  } catch (error) {
    if (!(error instanceof TypeError || error instanceof URIError)) throw error;
  }
}

/** Registers controls that have no cell subscription or runtime dependency. */
export function registerRowControls() {
  if (
    ["cf-submit-input", "cf-copy-button", "cf-profile-badge", "cf-cell-link"]
      .every((tag) => customElements.get(tag))
  ) return;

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
      this.#button.addEventListener("click", () => this.#copy());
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

  /**
   * A person's face. Given `person`, a reference to a person
   * (`{ principal }` or `{ address }`), it asks the embedding host who that
   * is and draws the host's answer: a proved profile with its identity seal,
   * the viewer's own understanding, or not in the viewer's people. No other
   * property takes part in that drawing. Without `person` it is a plain
   * profile display, whose row values carry no identity verification and
   * never a seal.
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
        a[data-face] { padding:0; background:none; gap:.5em; width:11em;
          height:2em; flex:none; flex-direction:row; font-size:1em;
          font-weight:inherit; overflow:hidden }
        :host([variant=circle]) a[data-face] { width:2em }
        :host([variant=chip]) a[data-face] .avatar { display:grid }
        a[data-face] .avatar { display:grid; flex:none; box-sizing:border-box;
          width:2em; height:2em; padding:.16em; background:var(--ring,none) }
        a[data-face] .disc { display:grid; place-items:center; width:100%;
          height:100%; border-radius:50%; overflow:hidden; color:#fff;
          background:#555b63; font-size:.8em; font-weight:600 }
        a[data-face] .name { display:block; flex:1; min-width:0;
          overflow:hidden; text-overflow:ellipsis; white-space:nowrap }
        :host([variant=circle]) a[data-face] .name { display:none }
        a[data-face=unknown] .avatar { padding:0; border:.1em dashed #8a9099 }
        a[data-face=unknown] .disc, a[data-face=pending] .disc,
        a[data-face=unreadable] .disc { background:none }
        a[data-face=unknown] .name { color:#6b7280 }
        a[data-face=pending] .avatar, a[data-face=unreadable] .avatar {
          background:#8881 }
      `);
      this.#avatar.className = "avatar";
      this.#name.className = "name";
      this.#badge.append(this.#avatar, this.#name);
      this.shadowRoot!.append(this.#badge, document.createElement("slot"));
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
      if (!reference) return;
      const people = peopleFor(this);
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
      const initial = name[Symbol.iterator]().next().value ?? "?";
      this.#avatar.textContent = initial;
      const src = avatarSource(field(profile, "avatar"));
      if (src && this.variant !== "chip") {
        const image = document.createElement("img");
        image.alt = "";
        image.referrerPolicy = "no-referrer";
        image.onerror = () => image.replaceWith(initial);
        image.src = src;
        this.#avatar.replaceChildren(image);
      }
    }

    /** Attributes that change profile content or navigation. */
    static get observedAttributes() {
      return ["variant", "fallback-name", "nonavigate", "no-navigate"];
    }
  }

  /** A native link that only targets an instance in this deployment. */
  class CellLink extends Control {
    readonly #anchor = document.createElement("a");
    readonly #slot = document.createElement("slot");
    #cell: unknown;

    /** Constructs an instance with native keyboard and new-tab behavior. */
    constructor() {
      super("a { padding:.15em .45em; background:#8881 }");
      this.#anchor.append(this.#slot);
      this.shadowRoot!.append(this.#anchor);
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
      const path = linkPath(target, this.spaceName, new URL(location.href));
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

  for (
    const [tag, type] of Object.entries({
      "cf-submit-input": SubmitInput,
      "cf-copy-button": CopyButton,
      "cf-profile-badge": ProfileBadge,
      "cf-cell-link": CellLink,
    })
  ) {
    if (!customElements.get(tag)) customElements.define(tag, type);
  }
}
