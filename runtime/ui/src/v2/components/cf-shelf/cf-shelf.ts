import { css, html, nothing, svg } from "lit";

import { BaseElement } from "../../core/base-element.ts";
import {
  SHELF_LOCK_BODY,
  SHELF_LOCK_SHACKLE,
  SHELF_LOCK_STROKE,
  shelfAccent,
  shelfEdge,
  shelfInk,
  shelfTint,
} from "../../core/shelf-look.ts";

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
    <rect
      x="${SHELF_LOCK_BODY.x}"
      y="${SHELF_LOCK_BODY.y}"
      width="${SHELF_LOCK_BODY.width}"
      height="${SHELF_LOCK_BODY.height}"
      rx="${SHELF_LOCK_BODY.rx}"
      fill="currentColor"
    />
    <path
      d="${SHELF_LOCK_SHACKLE}"
      fill="none"
      stroke="currentColor"
      stroke-width="${SHELF_LOCK_STROKE}"
    />
  </svg>
`;

/** The chevron that says the chip opens, turned over while it is open. */
const chevron = svg`
  <svg
    class="caret"
    viewBox="0 0 16 16"
    width="0.75em"
    height="0.75em"
    aria-hidden="true"
    focusable="false"
  >
    <path
      d="M4 6l4 4 4-4"
      fill="none"
      stroke="currentColor"
      stroke-width="1.75"
      stroke-linecap="round"
      stroke-linejoin="round"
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
 * color carries it. It sits on the surface's top edge. Opening it shows one
 * line of explanation in the flow of the Shelf, above its content. The
 * surface is a tint and an edge made from the theme's primary color, which
 * `--cf-shelf-accent` replaces.
 *
 * A single private field in a row everyone shares takes the same look from
 * the `shelfMark` prop on the field, which every component draws
 * (`BaseElement`), and needs no `cf-shelf`.
 *
 * @element cf-shelf
 *
 * @attr {"panel"|"row"|"inline"} density - `panel`, the default, draws the
 *   chip with its words at the trailing end of the top edge. `row` covers
 *   one row of a list: the tint with no edge, and the lock alone at the
 *   trailing end, with the words as its name. `inline` is one line of text,
 *   tinted and led by the lock and the chip's words, with nothing to open.
 * @prop {boolean} blockedInside - Set by the renderer while it has refused a
 *   value inside this Shelf. The Shelf then says that a part is not shown,
 *   since a prop or a binding the renderer withholds leaves no placeholder
 *   of its own: above its content in a panel, beside it in a row, and after
 *   it in a line.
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
        /* Room for the half of the chip that sits above the surface. */
        padding-block-start: 0.75rem;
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
        border: 1px solid ${shelfEdge};
        background: ${shelfTint};
        color: var(--cf-theme-color-text, hsl(220, 14%, 12%));
        padding: var(--cf-shelf-padding, 0.875rem 0.75rem 0.75rem);
      }

      /* The chip sits on the surface's top edge, as a legend does, so that
        it takes no line of the content's room. Its fill is opaque, to break
        the edge behind it. */
      .chip {
        position: absolute;
        inset-block-start: 0;
        inset-inline-end: 0.625rem;
        transform: translateY(-50%);
        display: inline-flex;
        align-items: center;
        gap: 0.25rem;
        margin: 0;
        padding: 0 0.5rem;
        border: 1px solid ${shelfEdge};
        border-radius: var(--cf-theme-border-radius-full, 999px);
        background:
          linear-gradient(${shelfTint}, ${shelfTint}),
          var(--cf-shelf-chip-surface, var(--cf-theme-color-surface, #fff));
        color: ${shelfInk};
        font: inherit;
        font-size: 0.75rem;
        font-weight: 500;
        line-height: 1;
        min-block-size: 1.5rem;
        cursor: pointer;
      }

      .chip:hover {
        border-color: ${shelfAccent};
      }

      .chip:focus-visible {
        outline: 2px solid ${shelfAccent};
        outline-offset: 2px;
      }

      .glyph {
        flex: none;
      }

      .caret {
        flex: none;
        opacity: 0.7;
      }

      .chip[aria-expanded="true"] .caret {
        transform: rotate(180deg);
      }

      .detail,
      .blocked {
        font-size: 0.75rem;
        line-height: 1.4;
      }

      .detail {
        margin: 0 0 0.5rem;
        color: ${shelfInk};
      }

      /* Kept in the layout while empty, so that its words arriving is a
      change to a live region already there. */
      .blocked-line {
        margin: 0;
      }

      .blocked {
        color: var(--cf-theme-color-text-muted, hsl(220, 5%, 46%));
      }

      .blocked:not(:empty) {
        display: block;
        margin: 0 0 0.5rem;
      }

      .end {
        position: absolute;
        width: 1px;
        height: 1px;
        overflow: hidden;
        clip-path: inset(50%);
        white-space: nowrap;
      }

      /* A row is the tint alone, with no edge, so that a list of them
      reads as a list. The lock sits in room kept at the trailing edge. */
      :host([density="row"]) {
        padding-block-start: 0;
      }

      :host([density="row"]) .surface {
        display: flex;
        flex-wrap: wrap;
        align-items: center;
        column-gap: 0.75rem;
        min-block-size: 1.75rem;
        border: 0;
        border-radius: var(--cf-shelf-row-radius, 0.375rem);
        padding-block: 0.125rem;
        padding-inline: 0.5rem 2rem;
      }

      :host([density="row"]) .chip {
        inset-block-start: 0.125rem;
        inset-inline-end: 0.25rem;
        transform: none;
        justify-content: center;
        inline-size: 1.5rem;
        padding: 0;
        border-color: transparent;
        border-radius: var(--cf-shelf-row-radius, 0.375rem);
        background: none;
        font-size: 0.8125rem;
      }

      :host([density="row"]) .chip:hover {
        background: ${shelfTint};
      }

      :host([density="row"]) .content {
        flex: 1 1 12rem;
        min-width: 0;
      }

      :host([density="row"]) .detail {
        order: 2;
        flex-basis: 100%;
        margin: 0.125rem 0 0.25rem;
      }

      /* The status shares the row's line where there is room for it, and
      takes the next one where there is not. */
      :host([density="row"]) .blocked-line {
        order: 1;
      }

      :host([density="row"]) .blocked:not(:empty) {
        margin: 0;
      }

      /* An empty status line takes no room in a row, and stays a live
      region. */
      :host([density="row"]) .blocked-line:has(.blocked:empty) {
        position: absolute;
      }

      /* One line of text carries the tint as a highlight does. */
      :host([density="inline"]) {
        display: inline;
        padding: 0.0625em 0.3125em;
        border-radius: 0.25em;
        background: ${shelfTint};
        -webkit-box-decoration-break: clone;
        box-decoration-break: clone;
      }

      /* A flex line, which drops the white space around the glyph. */
      .lead {
        display: inline-flex;
        align-items: baseline;
        gap: 0.25em;
        color: ${shelfInk};
        font-weight: 600;
      }

      .lead .glyph {
        align-self: center;
      }

      .dot {
        color: ${shelfInk};
        opacity: 0.6;
      }

      :host([density="inline"]) .blocked:not(:empty) {
        display: inline;
        margin: 0;
        margin-inline-start: 0.375em;
        font-size: 0.85em;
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
    const said = this.blockedInside ? BLOCKED_DETAIL : nothing;
    const blocked =
      html`<span class="blocked" part="blocked" role="status">${said}</span>`;
    if (this.density === "inline") {
      // Each piece is a template with no white space at its ends, since
      // white space here would show as a gap inside the line.
      return [
        html`<span class="lead">${lock}${CHIP_WORDS}</span>`,
        html`<span class="dot" aria-hidden="true"> · </span>`,
        html`<slot></slot>`,
        blocked,
      ];
    }
    const bare = this.density === "row";
    return html`
      <div class="surface" part="surface">
        <button
          class="chip"
          type="button"
          aria-expanded="${this.#open ? "true" : "false"}"
          aria-controls="detail"
          aria-label="${bare ? CHIP_WORDS : nothing}"
          title="${bare ? CHIP_WORDS : nothing}"
          @click="${this.#toggle}"
        >
          ${lock} ${bare ? nothing : html`
            <span>${CHIP_WORDS}</span>
            ${chevron}
          `}
        </button>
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
