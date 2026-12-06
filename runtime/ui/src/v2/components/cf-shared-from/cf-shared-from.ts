import { css, html, nothing, svg } from "lit";

import { BaseElement } from "../../core/base-element.ts";
// The mark draws a `cf-profile-badge` for a verified profile.
import "../cf-profile-badge/index.ts";

/** How much room the mark takes: see {@link CFSharedFrom.density}. */
export type CFSharedFromDensity = "panel" | "row" | "inline";

/**
 * What the renderer has told the element of its source: `mine` when the
 * viewer shared it, `theirs` when one other person did, and `unverified` when
 * nothing establishes whose it is.
 */
export type CFSharedFromState = "mine" | "theirs" | "unverified";

/** The chip's words where the viewer is the one who shared. */
const MINE = "Shared";

/** The chip's lead where someone else shared. */
const THEIRS = "From";

/** Who the share is from where no profile is verified for them. */
const SOMEONE = "someone here";

/** The glyph for two people, drawn so that it takes the text color. */
const people = svg`
  <svg
    class="glyph"
    viewBox="0 0 16 16"
    width="1em"
    height="1em"
    aria-hidden="true"
    focusable="false"
  >
    <circle cx="5.5" cy="5" r="2.5" fill="currentColor" />
    <circle cx="11" cy="6" r="2" fill="currentColor" />
    <path d="M1 14a4.5 4.5 0 0 1 9 0z" fill="currentColor" />
    <path d="M10.5 14a5.5 5.5 0 0 0-1-3.2A3.6 3.6 0 0 1 15 14z"
      fill="currentColor" />
  </svg>
`;

/**
 * Marks what it holds as one person's data, shared with everyone here: a
 * chip that reads "Shared" to the person who shared it and "From" and their
 * profile to everyone else.
 *
 * The element takes no owner from the pattern. The renderer checks that
 * `$source` is a standing share sheet, which names its owner in a label the
 * runtime wrote, and tells the element whether that owner is the viewer
 * (`shareState`). A pattern may hand it a `$profile` to show for that person,
 * and the renderer says whether that profile's own label represents them
 * (`profileVerified`); otherwise the mark names no one. While nothing is
 * established, the element draws no mark at all, and shows its content as any
 * element would.
 *
 * The mark names a share. It does not check what a pattern puts inside it,
 * which the display's ordinary rules decide.
 *
 * @element cf-shared-from
 *
 * @prop {unknown} source - Bound with `$source`: the shared copy. The
 *   renderer reads its label; the element does not read its value.
 * @prop {unknown} profile - Bound with `$profile`: the profile to show for
 *   the person who shared, drawn only once the renderer has verified it.
 * @prop {"mine"|"theirs"|"unverified"} shareState - Set by the renderer.
 * @prop {boolean} profileVerified - Set by the renderer.
 * @attr {"panel"|"row"|"inline"} density - `panel`, the default, draws the
 *   chip above the content. `row` draws it leading one row. `inline` is one
 *   line of text led by the chip's words.
 * @slot - The shared content.
 *
 * @example
 * <cf-shared-from $source={share} $profile={sharer}>
 *   <span>{share.key("title")}</span>
 * </cf-shared-from>
 */
export class CFSharedFrom extends BaseElement {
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

      .chip {
        display: inline-flex;
        align-items: center;
        gap: 0.375rem;
        margin: 0 0 0.375rem;
        padding: 0.125rem 0.5rem;
        border: 1px solid var(--cf-theme-color-border, hsl(220, 14%, 80%));
        border-radius: var(--cf-theme-border-radius-full, 999px);
        background: var(--cf-theme-color-background, hsl(0, 0%, 100%));
        color: var(--cf-theme-color-text, hsl(220, 14%, 12%));
        font-size: 0.8125rem;
        line-height: 1.4;
        min-block-size: 1.5rem;
      }

      .dot {
        inline-size: 0.5rem;
        block-size: 0.5rem;
        border-radius: 50%;
        background: var(--cf-theme-color-warning, hsl(45, 95%, 50%));
      }

      .glyph {
        flex: none;
      }

      :host([density="row"]) .frame {
        display: flex;
        flex-wrap: wrap;
        align-items: center;
        gap: 0.5rem;
      }

      :host([density="row"]) .chip {
        margin: 0;
      }

      :host([density="row"]) .content {
        flex: 1;
        min-width: 0;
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
    source: { attribute: false },
    profile: { attribute: false },
    shareState: { attribute: false },
    profileVerified: { attribute: false },
    density: { type: String, reflect: true },
  };

  declare source: unknown;
  declare profile: unknown;
  declare shareState: CFSharedFromState;
  declare profileVerified: boolean;
  declare density: CFSharedFromDensity;

  /**
   * Constructs an instance at the `panel` density that has been told nothing
   * of its source, and so draws no mark.
   */
  constructor() {
    super();
    this.shareState = "unverified";
    this.profileVerified = false;
    this.density = "panel";
  }

  override render() {
    if (this.shareState !== "mine" && this.shareState !== "theirs") {
      return html`
        <slot></slot>
      `;
    }
    const who = this.shareState === "mine"
      ? nothing
      : this.profileVerified && this.profile !== undefined
      ? html`
        <cf-profile-badge
          .profile="${this.profile}"
          size="xs"
          variant="chip"
        ></cf-profile-badge>
      `
      : SOMEONE;
    const words = this.shareState === "mine" ? MINE : html`
      ${THEIRS} ${who}
    `;
    if (this.density === "inline") {
      return html`
        <span class="lead">${words}</span><span
          aria-hidden="true"> · </span><slot></slot>
      `;
    }
    return html`
      <div class="frame">
        <span class="chip">
          <span class="dot" aria-hidden="true"></span>${people}<span
          >${words}</span>
        </span>
        <div class="content"><slot></slot></div>
      </div>
    `;
  }
}

globalThis.customElements.define("cf-shared-from", CFSharedFrom);
