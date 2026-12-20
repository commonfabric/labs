/** File selection and download for a compiled view. */

import { css, html } from "lit";
import { BaseElement } from "../../core/base-element.ts";

/**
 * The host turns a local selection into one event with admitted files.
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
