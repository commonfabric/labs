/** File selection and download for a compiled view. */

import { css, html, nothing } from "lit";
import { BaseElement } from "../../core/base-element.ts";

/** The events that tell a listener outside what a person does in a field. */
const FIELD_EVENTS = [
  "beforeinput",
  "change",
  "compositionend",
  "compositionstart",
  "compositionupdate",
  "copy",
  "cut",
  "dragover",
  "drop",
  "input",
  "keydown",
  "keypress",
  "keyup",
  "paste",
  "submit",
];

/**
 * Stops an event of the address field at the shadow root. Tab and Escape say
 * nothing about the address, and a dialog around the picker needs them.
 */
function keepInside(event: Event) {
  const { target } = event;
  if (!(target instanceof Element) || !target.closest("form")) return;
  const key = "key" in event ? event.key : undefined;
  if (key !== "Tab" && key !== "Escape") event.stopPropagation();
}

/**
 * The host turns a local selection into one event with admitted files. It
 * does the same with a picture that a person adds by its web address. The
 * address stays between the person and the host: it is in no attribute or
 * event of this element, because the server requests what it names, and a
 * pattern could otherwise put its data into that request.
 * A source binding switches this control to a download button.
 * @element cf-file
 * @attr name Suggested download name.
 * @fires cf-files A selection of files for the host to upload.
 */
export class CFFile extends BaseElement {
  /** Suggested file name for the browser's save dialog. */
  declare name?: string;

  /** An empty location disables download while the host checks the source. */
  declare downloadUrl?: string;

  /** Local progress and any refusal messages from the host. */
  declare transfer?: { progress: string; errors: string[] };

  /**
   * Adds the picture at an address, and says whether it did. The field for the
   * address shows only while the host has set this.
   */
  declare addPicture?: (address: string) => Promise<boolean>;

  protected override createRenderRoot() {
    const root = super.createRenderRoot();
    for (const type of FIELD_EVENTS) root.addEventListener(type, keepInside);
    return root;
  }

  override render() {
    const url = this.downloadUrl;
    return html`
      ${url === undefined
        ? html`
          <label>
            Choose files
            <input type="file" multiple ?disabled=${!!this.transfer
              ?.progress} @change=${this.#pick} />
          </label>
          ${this.addPicture ? this.#addressForm() : nothing}
        `
        : html`
          <button type="button" ?disabled=${!url}
            @click=${this.#save}>Download ${this.name}</button>
        `}
      <span role="status">${this.transfer?.progress}</span>
      ${this.transfer?.errors.map((message) =>
        html`<div role="alert">${message}</div>`
      )}
    `;
  }

  #pick(event: Event) {
    const input = event.currentTarget as HTMLInputElement;
    const files = Array.from(input.files ?? []);
    input.value = "";
    if (files.length) {
      this.emit("cf-files", { files }, { bubbles: false, composed: false });
    }
  }

  #addressForm() {
    const busy = !!this.transfer?.progress;
    return html`
      <details>
        <summary>Add a picture from the web</summary>
        <form @submit=${this.#add}>
          <label>
            Picture address
            <input type="url" name="address" required maxlength="8192"
              autocomplete="off" placeholder="https://" ?disabled=${busy} />
          </label>
          <button type="submit" ?disabled=${busy}>Add picture</button>
        </form>
      </details>
    `;
  }

  async #add(event: Event) {
    event.preventDefault();
    const form = event.currentTarget as HTMLFormElement;
    const input = form.querySelector("input")!;
    const address = input.value.trim();
    // A refused address stays, so that the person can correct it.
    if (address && await this.addPicture?.(address)) input.value = "";
  }

  #save() {
    if (!this.downloadUrl?.startsWith("blob:")) return;
    const link = this.ownerDocument.createElement("a");
    link.download = this.name || "download";
    link.href = this.downloadUrl;
    link.click();
  }

  static override properties = {
    name: { type: String },
    downloadUrl: { attribute: false },
    transfer: { attribute: false },
    addPicture: { attribute: false },
  };

  static override styles = [
    BaseElement.baseStyles,
    css`
      :host {
        display: inline-block;
        box-sizing: border-box;
      }
      * {
        box-sizing: inherit;
        font: inherit;
      }
      label {
        display: flex;
        flex-wrap: wrap;
        align-items: center;
        gap: .5rem;
      }
      input {
        max-width: 100%;
      }
      summary {
        cursor: pointer;
        padding-block: .4em;
      }
      form {
        display: flex;
        flex-wrap: wrap;
        align-items: center;
        gap: .5rem;
      }
      input[type="url"] {
        padding: .4em .6em;
        border-radius: var(--cf-theme-border-radius, .5rem);
        border: 1px solid currentColor;
        color: inherit;
        background: transparent;
      }
      button,
      input::file-selector-button {
        font: inherit;
        padding: .4em .8em;
        border-radius: var(--cf-theme-border-radius, .5rem);
        border: 1px solid currentColor;
        color: inherit;
        background: transparent;
        cursor: pointer;
      }
      button:disabled {
        cursor: default;
        opacity: .6;
      }
      [role="alert"] {
        color: var(--cf-theme-color-error, #b42318);
      }
    `,
  ];
}
