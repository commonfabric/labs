import { css, html, nothing, svg } from "lit";

import { BaseElement } from "../../core/base-element.ts";

/** How much room a Shelf's chip takes: see {@link CFShelf.density}. */
export type CFShelfDensity = "panel" | "row" | "inline";

/** The words the chip carries, and the lead of the one-line form. */
const CHIP_WORDS = "Only you";

/** The name the Shelf has as a group, and the chip's name where it is bare. */
const GROUP_NAME = "Private. Only you can see this.";

/** The line the chip opens. */
const DETAIL = "Only you can see this. Each person here sees their own.";

/** What the Shelf says while the renderer has refused something inside. */
const BLOCKED_DETAIL = "A part that isn't private is not shown here.";

/** The lock glyph, drawn so that it takes the text color it sits in. */
const lock = svg`
  <svg
    class="glyph"
    viewBox="0 0 16 16"
    width="1em"
    height="1em"
    aria-hidden="true"
    focusable="false"
  >
    <rect x="3" y="7" width="10" height="7" rx="1.5" fill="currentColor" />
    <path
      d="M5.5 7V5a2.5 2.5 0 0 1 5 0v2"
      fill="none"
      stroke="currentColor"
      stroke-width="1.5"
    />
  </svg>
`;

/**
 * A Shelf: a surface that holds what is private to its viewer, with a chip
 * that says so. It makes nothing private. The renderer shows a value inside
 * one only if no one but the viewer can read it, and puts a placeholder where
 * it refuses one; the Shelf is the look that goes with that check, and the
 * place a person learns what the look means.
 *
 * The chip is a lock and the words "Only you": each says it alone, and no
 * color carries it. Opening the chip shows one line of explanation in the
 * flow of the Shelf, above its content.
 *
 * A single private field in a row everyone shares takes the same look from
 * the `shelfMark` prop on the field, which every component draws
 * (`BaseElement`), and needs no `cf-shelf`.
 *
 * @element cf-shelf
 *
 * @attr {"panel"|"row"|"inline"} density - `panel`, the default, draws the
 *   chip with its words in the top trailing corner. `row` covers one row of a
 *   list and draws the lock alone, with the words as its name. `inline` is
 *   one line of text led by the chip's words, with no surface and nothing to
 *   open.
 * @prop {boolean} blockedInside - Set by the renderer while it has refused a
 *   value inside this Shelf. The Shelf then says, above its content, that a
 *   part is not shown, since a prop or a binding the renderer withholds
 *   leaves no placeholder of its own.
 * @slot - What the Shelf holds.
 * @csspart surface - The Shelf's surface.
 * @csspart detail - The line the chip opens.
 * @csspart blocked - The line shown while a value inside is refused.
 *
 * @example
 * <cf-shelf>
 *   <cf-textarea $value={draft}></cf-textarea>
 * </cf-shelf>
 */
export class CFShelf extends BaseElement {
  static override styles = [
    BaseElement.baseStyles,
    css`
      :host {
        display: block;
        box-sizing: border-box;
      }

      *,
      *::before,
      *::after {
        box-sizing: inherit;
      }

      .surface {
        position: relative;
        border-radius: var(
          --cf-shelf-radius,
          var(--cf-theme-border-radius, 0.5rem)
        );
        border: 1px dashed var(
          --cf-shelf-border,
          var(--cf-theme-color-border, hsl(220, 14%, 80%))
        );
        background: var(
          --cf-shelf-surface,
          var(--cf-theme-color-surface, hsl(220, 20%, 97%))
        );
        color: var(--cf-theme-color-text, hsl(220, 14%, 12%));
        padding: var(--cf-shelf-padding, 0.5rem 0.75rem 0.75rem);
      }

      .header {
        position: relative;
        z-index: 1;
        display: flex;
        justify-content: flex-end;
      }

      .chip {
        display: inline-flex;
        align-items: center;
        gap: 0.375rem;
        margin: 0;
        padding: 0.125rem 0.5rem;
        border: 1px solid var(
          --cf-shelf-chip-border,
          var(--cf-theme-color-border, hsl(220, 14%, 80%))
        );
        border-radius: var(--cf-theme-border-radius-full, 999px);
        background: var(
          --cf-shelf-chip-surface,
          var(--cf-theme-color-background, hsl(0, 0%, 100%))
        );
        color: inherit;
        font: inherit;
        font-size: 0.8125rem;
        line-height: 1.4;
        min-block-size: 1.5rem;
        cursor: pointer;
      }

      .chip:focus-visible {
        outline: 2px solid var(
          --cf-theme-color-primary,
          hsl(220, 90%, 50%)
        );
        outline-offset: 2px;
      }

      .glyph {
        flex: none;
      }

      .caret {
        font-size: 0.75em;
      }

      /* Kept in the layout while empty, so that its words arriving is a
        change to a live region already there. */
      .blocked-line {
        margin: 0;
      }

      .blocked:not(:empty) {
        display: block;
        margin: 0.375rem 0 0.5rem;
        font-size: 0.8125rem;
        line-height: 1.4;
      }

      :host([density="inline"]) .blocked:not(:empty) {
        display: inline;
        margin: 0;
        margin-inline-end: 0.375rem;
      }

      .detail {
        margin: 0.375rem 0 0.5rem;
        font-size: 0.8125rem;
        line-height: 1.4;
      }

      .end {
        position: absolute;
        width: 1px;
        height: 1px;
        overflow: hidden;
        clip-path: inset(50%);
        white-space: nowrap;
      }

      :host([density="row"]) .surface {
        display: flex;
        flex-wrap: wrap;
        align-items: center;
        gap: 0.5rem;
        padding: var(--cf-shelf-row-padding, 0.125rem 0.5rem);
      }

      :host([density="row"]) .content {
        flex: 1;
        min-width: 0;
      }

      :host([density="row"]) .header {
        order: 1;
      }

      :host([density="row"]) .detail,
      :host([density="row"]) .blocked-line {
        order: 2;
        flex-basis: 100%;
      }

      /* An empty status line takes no room in a row, and stays a live region. */
      :host([density="row"]) .blocked-line:has(.blocked:empty) {
        position: absolute;
      }

      :host([density="inline"]) {
        display: inline;
      }

      .lead {
        font-weight: 600;
      }
    `,
  ];

  static override properties = {
    density: { type: String, reflect: true },
    blockedInside: {
      type: Boolean,
      attribute: "blocked-inside",
      reflect: true,
    },
  };

  declare density: CFShelfDensity;
  declare blockedInside: boolean;

  /** Whether the chip's detail line is showing. */
  #open = false;

  /** Constructs an instance at the `panel` density, with its chip closed. */
  constructor() {
    super();
    this.density = "panel";
    this.blockedInside = false;
  }

  override connectedCallback(): void {
    super.connectedCallback();
    this.setAttribute("role", "group");
    this.setAttribute("aria-label", GROUP_NAME);
  }

  override render() {
    // The status line is always there, and holds its words only while a
    // value is refused, so that their arrival is what gets announced.
    const blocked = html`
      <span class="blocked" part="blocked" role="status">${this
          .blockedInside
        ? BLOCKED_DETAIL
        : nothing}</span>
    `;
    if (this.density === "inline") {
      return html`
        <span class="lead">${CHIP_WORDS}</span><span aria-hidden="true"
        > · </span>${blocked}<slot></slot>
      `;
    }
    const bare = this.density === "row";
    return html`
      <div class="surface" part="surface">
        <div class="header">
          <button
            class="chip"
            type="button"
            aria-expanded="${this.#open ? "true" : "false"}"
            aria-controls="detail"
            aria-label="${bare ? CHIP_WORDS : nothing}"
            title="${bare ? CHIP_WORDS : nothing}"
            @click="${this.#toggle}"
          >
            ${lock}${bare ? nothing : html`
              <span>${CHIP_WORDS}</span>
            `}<span class="caret" aria-hidden="true">${this.#open
              ? "▴"
              : "▾"}</span>
          </button>
        </div>
        <p
          class="detail"
          part="detail"
          id="detail"
          ?hidden="${!this.#open}"
        >
          ${DETAIL}
        </p>
        <p class="blocked-line">${blocked}</p>
        <div class="content"><slot></slot></div>
        <span class="end">End of private</span>
      </div>
    `;
  }

  /** Shows the detail line when it is hidden, and hides it when shown. */
  #toggle = (): void => {
    this.#open = !this.#open;
    this.requestUpdate();
  };
}
