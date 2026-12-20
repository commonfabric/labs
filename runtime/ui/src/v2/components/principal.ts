/** Principal controls for a compiled row template. */

import { html, LitElement } from "lit";

import { parseDid } from "@commonfabric/identity/peer";

/** The light DOM contains only the server-cleared text hole. */
export class CFPrincipal extends LitElement {
  override render() {
    return html`<slot></slot><button type="button" @click=${this.#copy}>Copy</button>`;
  }

  #copy() {
    const did = this.textContent ?? "";
    if (parseDid(did)) void navigator.clipboard.writeText(did);
  }
}

/** Commits one canonical DID on change. Raw input stays in the shadow tree. */
export class CFPrincipalInput extends LitElement {
  override render() {
    return html`
      <input aria-label="Principal DID" autocomplete="off" spellcheck="false"
        @input=${this.#stop} @change=${this.#commit} />
    `;
  }

  #stop(event: Event) {
    event.stopPropagation();
  }

  #commit(event: Event) {
    event.stopPropagation();
    const input = event.currentTarget;
    if (!(input instanceof HTMLInputElement) || !parseDid(input.value)) return;
    this.dispatchEvent(
      new CustomEvent("cf-change", {
        detail: { value: input.value },
      }),
    );
  }
}
