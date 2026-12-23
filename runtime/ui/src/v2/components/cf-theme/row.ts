/** Shared cf-theme rendering with scalar bindings for row hosts. */

import { ContextConsumer, provide } from "@lit/context";
import { css, html } from "lit";
import { property } from "lit/decorators.js";

import { BaseElement } from "../../core/base-element.ts";
import { iframePresentationContext } from "../cf-iframe/row.ts";
import {
  applyThemeToElement,
  type CFTheme,
  cfThemeContext,
  defaultTheme,
  mergeWithDefaultTheme,
  resolveColorScheme,
  tokenAround,
} from "../theme-context.ts";
import {
  computedThemeValues,
  guestPresentation,
  safeThemeValue,
  sameGuestPresentation,
} from "./guest-presentation.ts";

/** Host defaults for a row mount, with optional overrides of individual tokens. */
export type HostTheme = Partial<Omit<CFTheme, "colors">> & {
  /** Semantic colors, optionally including light and dark variants. */
  colors?: Partial<CFTheme["colors"]>;
  /** CSS overrides restricted to the published theme properties. */
  tokens?: Readonly<Record<string, string>>;
};

/**
 * cf-theme — Provides a theme to a subtree and applies CSS vars.
 *
 * Usage:
 * <cf-theme .theme=${partialTheme}><slot/></cf-theme>
 *
 * The component merges the
 * result over the enclosing `cf-theme`'s theme, or over the defaults when there
 * is none, provides it via context, and sets CSS custom properties on the host
 * so descendants pick up tokens. A nested instance sets only the properties
 * its partial changes, and the rest inherit from the enclosing one. An
 * outermost instance sets them all, unless a host already has `--cf-theme-*`
 * tokens in effect by CSS: then it sets only what its partial changes from
 * the defaults. `mergeWithDefaultTheme()` ignores an entry that is not
 * self-contained and a word that its property does not accept.
 *
 * It also provides `iframePresentationContext`, so every `cf-iframe` beneath
 * it that has no `presentation` of its own themes its guest: the
 * `--cf-theme-*` values computed on this element, which include a host's CSS
 * overrides of them, followed by the guest base sheet, with the resolved
 * color scheme as the guest root's `data-color-scheme`. It reads them again
 * whenever it recomputes, including on `theme-preference-changed`, the event
 * a host dispatches on `document` after changing the tokens by CSS, since a
 * custom property changes without one; an unchanged reading provides nothing
 * new.
 *
 * @element cf-theme
 */
export class RowCFThemeProvider extends BaseElement {
  static override styles = css`
    :host {
      display: contents; /* do not add extra layout */
    }
  `;

  /** A row receives an already resolved theme. */
  protected get resolvedTheme(): unknown {
    return this.theme;
  }

  /** Partial or full theme object (pattern-style supported) */
  @property({ attribute: false })
  accessor theme: unknown = {};

  /** Computed full theme that is provided to children */
  @provide({ context: cfThemeContext })
  @property({ attribute: false })
  accessor _computedTheme: CFTheme = defaultTheme;

  /**
   * The presentation provided to `cf-iframe` guests beneath, `null` until the
   * first computation; a guest receives the latest one when it loads.
   */
  @provide({ context: iframePresentationContext })
  @property({ attribute: false })
  accessor _guestPresentation: ReturnType<typeof guestPresentation> | null =
    null;

  #tokens: Readonly<Record<string, string>> = {};

  /** The enclosing `cf-theme`'s theme, or `undefined` for an outermost one. */
  #enclosing: CFTheme | undefined;

  private _mediaQuery?: MediaQueryList;
  private _onMediaChange = () => this._recomputeAndApply();
  private _onThemePreferenceChanged = () => this._recomputeAndApply();

  constructor() {
    super();
    // A provider ignores requests from its own host, so this one is answered
    // by the enclosing `cf-theme`, if there is one.
    new ContextConsumer(this, {
      context: cfThemeContext,
      subscribe: true,
      callback: (theme) => {
        this.#enclosing = theme;
        if (this.hasUpdated) this._recomputeAndApply();
      },
    });
  }

  /** Replaces this mount's host defaults without remounting its descendants. */
  setHostTheme(theme: HostTheme = {}) {
    for (const name of Object.keys(this.#tokens)) {
      this.style.removeProperty(name);
    }
    const { tokens = {}, ...defaults } = theme;
    this.#tokens = Object.fromEntries(
      Object.entries(tokens).filter(([name, value]) =>
        safeThemeValue(name, value)
      ),
    );
    this.theme = defaults;
  }

  override connectedCallback(): void {
    // Reconnected elsewhere, it is outermost unless a provider answers again.
    this.#enclosing = undefined;
    super.connectedCallback();
    if (this.hasUpdated) this._recomputeAndApply();
    // Re-resolve when user toggles theme preference (data-theme attribute)
    document.addEventListener(
      "theme-preference-changed",
      this._onThemePreferenceChanged,
    );
  }

  override updated(changed: Map<string | number | symbol, unknown>) {
    super.updated(changed);
    if (changed.has("theme")) {
      this._recomputeAndApply();
    }
  }

  private _recomputeAndApply() {
    // Under a host's tokens an outermost instance is a tint: it writes what
    // its partial changes from the defaults, and the host's values stand
    // wherever the partial is silent.
    const around = this.#enclosing ??
      (tokenAround(this, "--cf-theme-color-text") ? defaultTheme : undefined);
    const computed = mergeWithDefaultTheme(
      this.resolvedTheme,
      this.#enclosing,
    );
    // Styles first: a consumer told of the new theme reads them at once.
    applyThemeToElement(this, computed, around);
    this.style.colorScheme = resolveColorScheme(computed.colorScheme);
    this.dataset.density = computed.density;
    for (const [name, value] of Object.entries(this.#tokens)) {
      this.style.setProperty(name, value);
    }
    this._computedTheme = computed;
    this.#provideGuestPresentation();

    // Follow the system scheme for an `auto` theme while connected.
    if (this.isConnected && this._computedTheme.colorScheme === "auto") {
      if (
        !this._mediaQuery && typeof globalThis !== "undefined" &&
        globalThis.matchMedia
      ) {
        this._mediaQuery = globalThis.matchMedia(
          "(prefers-color-scheme: dark)",
        );
        this._mediaQuery.addEventListener("change", this._onMediaChange);
      }
    } else {
      if (this._mediaQuery) {
        this._mediaQuery.removeEventListener("change", this._onMediaChange);
        this._mediaQuery = undefined;
      }
    }
  }

  /** Provides the guest presentation read now, unless it reads as before. */
  #provideGuestPresentation() {
    const next = guestPresentation(
      computedThemeValues(this),
      resolveColorScheme(this._computedTheme.colorScheme),
      this._computedTheme.density,
    );
    const held = this._guestPresentation;
    if (held && sameGuestPresentation(held, next)) return;
    this._guestPresentation = next;
  }

  override disconnectedCallback(): void {
    super.disconnectedCallback();
    if (this._mediaQuery) {
      this._mediaQuery.removeEventListener("change", this._onMediaChange);
      this._mediaQuery = undefined;
    }
    document.removeEventListener(
      "theme-preference-changed",
      this._onThemePreferenceChanged,
    );
  }

  override render() {
    return html`
      <slot></slot>
    `;
  }
}
