/** Hosts a sandboxed frame supplied by the row client. */
import type { IframePresentation } from "@commonfabric/iframe-sandbox";
import { createContext } from "@lit/context";
import { css, html } from "lit";

import { BaseElement } from "../../core/base-element.ts";

/** Host presentation inherited by `cf-iframe` descendants. */
export const iframePresentationContext = createContext<
  IframePresentation | null
>(
  "cf-iframe-presentation",
);

/** Accepts one guest at a time. */
export class RowCFIframe extends BaseElement {
  static override styles = [
    BaseElement.baseStyles,
    css`
      :host {
        display: block;
        width: 100%;
        height: 100%;
      }
    `,
  ];

  declare context?: unknown;
  declare bridge?: unknown;
  declare src?: string;

  #guest?: HTMLIFrameElement;

  /** Hosts a shell-configured row guest until its owner detaches it. */
  mountGuest(frame: HTMLIFrameElement): () => void {
    const sandbox = frame.getAttribute("sandbox");
    if (
      this.#guest || this.context || this.bridge || this.src ||
      (sandbox !== "allow-scripts" &&
        sandbox !== "allow-scripts allow-pointer-lock")
    ) {
      throw new Error("Expected an unused guest host and a sandboxed frame");
    }
    this.#guest = frame;
    this.requestUpdate();
    return () => {
      if (this.#guest !== frame) return;
      frame.remove();
      this.#guest = undefined;
      this.requestUpdate();
    };
  }

  override render() {
    if (this.#guest) return html`${this.#guest}`;
    return html``;
  }
}
