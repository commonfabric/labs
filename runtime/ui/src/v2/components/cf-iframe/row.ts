/** Hosts a sandboxed frame supplied by the row client. */
import { ContextConsumer, createContext } from "@lit/context";
import { css, html } from "lit";

import { BaseElement } from "../../core/base-element.ts";

import type { guestPresentation } from "../cf-theme/guest-presentation.ts";

/** Host presentation inherited by `cf-iframe` descendants. */
export const iframePresentationContext = createContext<
  ReturnType<typeof guestPresentation> | null
>(
  "cf-iframe-presentation",
);

/** Accepts one guest at a time. */
export class RowCFIframe extends BaseElement {
  static override styles = [
    BaseElement.baseStyles,
    css`
      :host {
        display: flex;
        flex-direction: column;
        width: 100%;
        height: 100%;
        min-height: 0;
      }

      iframe {
        display: block;
        flex: 1 1 auto;
        width: 100%;
        height: 100%;
        min-height: inherit;
        border: 0;
        background: transparent;
      }
    `,
  ];

  declare context?: unknown;
  declare bridge?: unknown;
  declare src?: string;

  #guest?: HTMLIFrameElement;
  #refresh?: () => void;
  #presentation = new ContextConsumer(this, {
    context: iframePresentationContext,
    subscribe: true,
    callback: () => this.#refresh?.(),
  });

  /** Resolved public tokens for this frame's initial and incremental snapshots. */
  get guestTheme() {
    return this.#presentation.value?.theme;
  }

  /** Hosts a shell-configured row guest until its owner detaches it. */
  mountGuest(frame: HTMLIFrameElement, refresh?: () => void): () => void {
    const sandbox = frame.getAttribute("sandbox");
    if (
      this.#guest || this.context || this.bridge || this.src ||
      (sandbox !== "allow-scripts" &&
        sandbox !== "allow-scripts allow-pointer-lock")
    ) {
      throw new Error("Expected an unused guest host and a sandboxed frame");
    }
    this.#guest = frame;
    this.#refresh = refresh;
    this.requestUpdate();
    return () => {
      if (this.#guest !== frame) return;
      frame.remove();
      this.#guest = undefined;
      this.#refresh = undefined;
      this.requestUpdate();
    };
  }

  override render() {
    if (this.#guest) return html`${this.#guest}`;
    return html``;
  }
}
