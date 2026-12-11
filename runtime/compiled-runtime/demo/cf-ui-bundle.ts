/**
 * Lazy in-memory browser bundler for Common UI v2 (`@commonfabric/ui`) `cf-*`
 * custom elements served by the compiled-runtime demo host at
 * `GET /assets/cf-ui.js`.
 *
 * When subprocess execution permission (`--allow-run`) is granted, this module
 * bundles the real Lit `@commonfabric/ui` v2 component suite once per process
 * using `@commonfabric/felt` with `write: false` (mutating neither disk nor
 * `deno.lock`). When `--allow-run` is omitted (such as sandboxed unit-test or
 * `deno task demo` invocations), it emits a self-contained Shadow-DOM custom
 * element fallback implementing the same `cf-*` tag, token, property, and event
 * contract.
 */

import { fromFileUrl } from "@std/path";

import { build } from "@commonfabric/felt";

const REPO_ROOT = fromFileUrl(new URL("../../../", import.meta.url));
const UI_SRC_BASE_URL = new URL("../../ui/src/", import.meta.url);
const TEXT_ENCODER = new TextEncoder();

const CF_UI_V2_COMPONENT_MODULES: readonly string[] = [
  "v2/components/cf-theme/index.ts",
  "v2/components/cf-accordion/index.ts",
  "v2/components/cf-accordion-item/index.ts",
  "v2/components/cf-alert/index.ts",
  "v2/components/cf-aspect-ratio/index.ts",
  "v2/components/cf-avatar/index.ts",
  "v2/components/cf-badge/index.ts",
  "v2/components/cf-button/index.ts",
  "v2/components/cf-card/index.ts",
  "v2/components/cf-cfc-authorship/index.ts",
  "v2/components/cf-cfc-label/index.ts",
  "v2/components/cf-checkbox/index.ts",
  "v2/components/cf-chevron-button/index.ts",
  "v2/components/cf-chip/index.ts",
  "v2/components/cf-collapsible/index.ts",
  "v2/components/cf-copy-button/index.ts",
  "v2/components/cf-empty-state/index.ts",
  "v2/components/cf-fab/index.ts",
  "v2/components/cf-field/index.ts",
  "v2/components/cf-fragment/index.ts",
  "v2/components/cf-grid/index.ts",
  "v2/components/cf-heading/index.ts",
  "v2/components/cf-hgroup/index.ts",
  "v2/components/cf-hscroll/index.ts",
  "v2/components/cf-hstack/index.ts",
  "v2/components/cf-image/index.ts",
  "v2/components/cf-input/index.ts",
  "v2/components/cf-kbd/index.ts",
  "v2/components/cf-label/index.ts",
  "v2/components/cf-list-item/index.ts",
  "v2/components/cf-loader/index.ts",
  "v2/components/cf-markdown/index.ts",
  "v2/components/cf-message-input/index.ts",
  "v2/components/cf-modal/index.ts",
  "v2/components/cf-profile-badge/index.ts",
  "v2/components/cf-progress/index.ts",
  "v2/components/cf-radio/index.ts",
  "v2/components/cf-radio-group/index.ts",
  "v2/components/cf-screen/index.ts",
  "v2/components/cf-scroll-area/index.ts",
  "v2/components/cf-select/index.ts",
  "v2/components/cf-separator/index.ts",
  "v2/components/cf-skeleton/index.ts",
  "v2/components/cf-slider/index.ts",
  "v2/components/cf-submit-input/index.ts",
  "v2/components/cf-switch/index.ts",
  "v2/components/cf-tab/index.ts",
  "v2/components/cf-tab-bar/index.ts",
  "v2/components/cf-tab-list/index.ts",
  "v2/components/cf-tab-panel/index.ts",
  "v2/components/cf-table/index.ts",
  "v2/components/cf-tabs/index.ts",
  "v2/components/cf-tags/index.ts",
  "v2/components/cf-text/index.ts",
  "v2/components/cf-textarea/index.ts",
  "v2/components/cf-tile/index.ts",
  "v2/components/cf-toast/index.ts",
  "v2/components/cf-toggle/index.ts",
  "v2/components/cf-toggle-group/index.ts",
  "v2/components/cf-toolbar/index.ts",
  "v2/components/cf-vgroup/index.ts",
  "v2/components/cf-vscroll/index.ts",
  "v2/components/cf-vstack/index.ts",
  "v2/components/form/index.ts",
];

/**
 * Self-contained Shadow-DOM Common UI v2 custom element registration script
 * used when `--allow-run` is unavailable for `esbuild`.
 */
const FALLBACK_CF_UI_SCRIPT = `
(() => {
  if (typeof customElements === "undefined") return;

  const SPACING = {
    "0": "0px",
    "1": "0.25rem",
    "2": "0.5rem",
    "3": "0.75rem",
    "4": "1rem",
    "5": "1.25rem",
    "6": "1.5rem",
    "8": "2rem",
    xs: "0.25rem",
    sm: "0.5rem",
    md: "0.75rem",
    lg: "1rem",
    xl: "1.5rem",
  };

  function resolveSpace(raw, fallback) {
    if (raw === null || raw === undefined || raw === "") return fallback;
    const key = String(raw).trim();
    return Object.prototype.hasOwnProperty.call(SPACING, key)
      ? SPACING[key]
      : key;
  }

  function resolveAlign(raw, fallback) {
    const map = {
      start: "flex-start",
      end: "flex-end",
      center: "center",
      stretch: "stretch",
      baseline: "baseline",
    };
    return map[String(raw || "")] || fallback;
  }

  function resolveJustify(raw, fallback) {
    const map = {
      start: "flex-start",
      end: "flex-end",
      center: "center",
      between: "space-between",
      around: "space-around",
      evenly: "space-evenly",
    };
    return map[String(raw || "")] || fallback;
  }

  function initialsFromName(name) {
    const parts = String(name || "").trim().split(/\\s+/).filter(Boolean);
    if (parts.length === 0) return "?";
    if (parts.length === 1) return parts[0].slice(0, 2).toUpperCase();
    return (parts[0][0] + parts[parts.length - 1][0]).toUpperCase();
  }

  function defineOnce(name, ctor) {
    if (!customElements.get(name)) {
      customElements.define(name, ctor);
    }
  }

  class CfThemeElement extends HTMLElement {
    connectedCallback() {
      this.style.display = "contents";
    }
  }

  class CfScreenElement extends HTMLElement {
    constructor() {
      super();
      const root = this.attachShadow({ mode: "open" });
      root.innerHTML =
        "<style>:host{display:flex;flex-direction:column;gap:0.85rem;width:100%;min-height:0;box-sizing:border-box;}header,footer{flex-shrink:0;}.main{display:flex;flex-direction:column;gap:0.85rem;flex:1 1 auto;min-width:0;}</style>" +
        '<header part="header"><slot name="header"></slot></header>' +
        '<div class="main" part="main"><slot></slot></div>' +
        '<footer part="footer"><slot name="footer"></slot></footer>';
    }
  }

  class CfStackElement extends HTMLElement {
    static get observedAttributes() {
      return ["gap", "padding", "align", "justify", "wrap", "reverse"];
    }
    constructor(direction, defaultGap) {
      super();
      this._dir = direction;
      this._defaultGap = defaultGap;
      const root = this.attachShadow({ mode: "open" });
      root.innerHTML =
        "<style>:host{display:block;box-sizing:border-box;min-width:0;}.stack{display:flex;box-sizing:border-box;min-width:0;width:100%;}</style>" +
        '<div class="stack" part="stack"><slot></slot></div>';
    }
    connectedCallback() {
      this._sync();
    }
    attributeChangedCallback() {
      this._sync();
    }
    _sync() {
      const box = this.shadowRoot && this.shadowRoot.querySelector(".stack");
      if (!box) return;
      const rev = this.hasAttribute("reverse");
      box.style.flexDirection = this._dir === "row"
        ? (rev ? "row-reverse" : "row")
        : (rev ? "column-reverse" : "column");
      box.style.gap = resolveSpace(this.getAttribute("gap"), this._defaultGap);
      box.style.padding = resolveSpace(this.getAttribute("padding"), "0px");
      box.style.alignItems = resolveAlign(
        this.getAttribute("align"),
        this._dir === "row" ? "center" : "stretch",
      );
      box.style.justifyContent = resolveJustify(
        this.getAttribute("justify"),
        "flex-start",
      );
      box.style.flexWrap = this.hasAttribute("wrap") ? "wrap" : "nowrap";
    }
  }

  class CfVStackElement extends CfStackElement {
    constructor() {
      super("column", "0.75rem");
    }
  }

  class CfHStackElement extends CfStackElement {
    constructor() {
      super("row", "0.5rem");
    }
  }

  class CfCardElement extends HTMLElement {
    constructor() {
      super();
      const root = this.attachShadow({ mode: "open" });
      root.innerHTML =
        "<style>:host{display:block;box-sizing:border-box;background:var(--cf-theme-color-surface,#ffffff);border:1px solid var(--cf-theme-color-border,#cbd5e1);border-radius:var(--cf-theme-border-radius,0.5rem);padding:1rem;box-shadow:0 1px 2px rgba(15,23,42,0.04);}:host([variant=subtle]),:host([accent]){background:var(--cf-theme-color-surface-subtle,#f8fafc);}.body{display:block;min-width:0;}header:empty,footer:empty{display:none;}</style>" +
        '<header part="header"><slot name="header"></slot><slot name="title"></slot></header>' +
        '<div class="body" part="content"><slot></slot><slot name="content"></slot></div>' +
        '<footer part="footer"><slot name="footer"></slot></footer>';
    }
  }

  class CfButtonElement extends HTMLElement {
    static get observedAttributes() {
      return ["variant", "color", "size", "disabled"];
    }
    constructor() {
      super();
      const root = this.attachShadow({ mode: "open" });
      root.innerHTML =
        "<style>:host{display:inline-block;vertical-align:middle;outline:none;box-sizing:border-box;}:host(:focus-visible) button{outline:2px solid var(--cf-theme-color-primary,#2563eb);outline-offset:2px;}button{width:100%;box-sizing:border-box;font:inherit;font-size:0.78rem;font-weight:600;display:inline-flex;align-items:center;justify-content:center;gap:0.35rem;min-height:2rem;padding:0.38rem 0.72rem;border-radius:var(--cf-theme-border-radius-sm,7px);border:1px solid var(--cf-theme-color-border,#cbd5e1);background:var(--cf-theme-color-primary,#2563eb);color:#ffffff;cursor:pointer;white-space:nowrap;transition:background-color 100ms ease,border-color 100ms ease,opacity 100ms ease;}button[data-size=xs]{min-height:1.35rem;padding:0.14rem 0.42rem;font-size:0.7rem;}button[data-size=sm]{min-height:1.6rem;padding:0.22rem 0.56rem;font-size:0.74rem;}button[data-size=lg]{min-height:2.45rem;padding:0.52rem 1rem;font-size:0.9rem;}button[data-tone=neutral]{background:var(--cf-theme-color-secondary,#f1f5f9);color:var(--cf-theme-color-text,#0f172a);border-color:var(--cf-theme-color-border,#cbd5e1);}button[data-tone=accent]{background:var(--cf-theme-color-accent,#4f46e5);color:#ffffff;border-color:var(--cf-theme-color-accent,#4f46e5);}button[data-tone=danger]{background:var(--cf-theme-color-error,#dc2626);color:#ffffff;border-color:var(--cf-theme-color-error,#dc2626);}button[data-variant=outline]{background:transparent;color:var(--cf-theme-color-text,#0f172a);border-color:var(--cf-theme-color-border,#cbd5e1);}button[data-variant=outline][data-tone=primary]{color:var(--cf-theme-color-primary,#2563eb);border-color:var(--cf-theme-color-primary,#2563eb);}button[data-variant=outline][data-tone=accent]{color:var(--cf-theme-color-accent,#4f46e5);border-color:var(--cf-theme-color-accent,#4f46e5);}button[data-variant=outline][data-tone=danger]{color:var(--cf-theme-color-error,#dc2626);border-color:var(--cf-theme-color-error,#dc2626);}button[data-variant=ghost]{background:transparent;border-color:transparent;color:var(--cf-theme-color-text-muted,#475569);}button[data-variant=ghost][data-tone=primary]{color:var(--cf-theme-color-primary,#2563eb);}button[data-variant=ghost][data-tone=accent]{color:var(--cf-theme-color-accent,#4f46e5);}button[data-variant=ghost][data-tone=danger]{color:var(--cf-theme-color-error,#dc2626);}button:hover:not(:disabled){filter:brightness(0.96);}button[data-variant=outline]:hover:not(:disabled),button[data-variant=ghost]:hover:not(:disabled){filter:none;background:var(--cf-theme-color-surface-hover,#f1f5f9);}button[data-variant=outline][data-tone=danger]:hover:not(:disabled),button[data-variant=ghost][data-tone=danger]:hover:not(:disabled){background:var(--cf-theme-color-danger-subtle,rgba(220,38,38,0.08));}button:disabled{opacity:0.5;cursor:not-allowed;}</style>" +
        '<button type="button" part="button" tabindex="-1" aria-hidden="true"><slot></slot></button>';
      this.addEventListener(
        "click",
        (ev) => {
          if (this.disabled) {
            ev.preventDefault();
            ev.stopImmediatePropagation();
          }
        },
        true,
      );
      this.addEventListener("keydown", (ev) => {
        if (this.disabled) return;
        if (ev.key === "Enter" || ev.key === " ") {
          ev.preventDefault();
          this.click();
        }
      });
    }
    get disabled() {
      return this.hasAttribute("disabled");
    }
    set disabled(val) {
      if (val) this.setAttribute("disabled", "");
      else this.removeAttribute("disabled");
    }
    connectedCallback() {
      if (!this.hasAttribute("role")) this.setAttribute("role", "button");
      this._sync();
    }
    attributeChangedCallback() {
      this._sync();
    }
    _sync() {
      this.tabIndex = this.disabled ? -1 : 0;
      this.setAttribute("aria-disabled", String(this.disabled));
      const btn = this.shadowRoot && this.shadowRoot.querySelector("button");
      if (!btn) return;
      const rawVar = (this.getAttribute("variant") || "solid").toLowerCase();
      const rawCol = (this.getAttribute("color") || "").toLowerCase();
      let variant = "solid";
      let tone = rawCol || "primary";
      if (rawVar === "outline" || rawVar === "ghost" || rawVar === "solid") {
        variant = rawVar;
        if (!rawCol && (rawVar === "outline" || rawVar === "ghost")) {
          tone = "neutral";
        }
      } else if (rawVar === "secondary" || rawVar === "neutral") {
        tone = "neutral";
      } else if (rawVar === "danger" || rawVar === "destructive") {
        tone = "danger";
      }
      btn.dataset.variant = variant;
      btn.dataset.tone = tone;
      btn.dataset.size = (this.getAttribute("size") || "md").toLowerCase();
      btn.disabled = this.disabled;
    }
  }

  class CfInputElement extends HTMLElement {
    static get observedAttributes() {
      return ["value", "placeholder", "disabled", "readonly", "type"];
    }
    constructor() {
      super();
      this._value = "";
      const root = this.attachShadow({ mode: "open" });
      root.innerHTML =
        "<style>:host{display:block;width:100%;min-width:0;}input{width:100%;box-sizing:border-box;font:inherit;font-size:0.86rem;color:var(--cf-theme-color-text,#0f172a);background:var(--cf-theme-color-surface,#ffffff);border:1px solid var(--cf-theme-color-border,#cbd5e1);border-radius:var(--cf-theme-border-radius-sm,7px);padding:0.44rem 0.68rem;}input:focus{outline:none;border-color:var(--cf-theme-color-primary,#2563eb);box-shadow:0 0 0 3px rgba(37,99,235,0.16);}input:disabled{opacity:0.55;cursor:not-allowed;}</style>" +
        '<input part="input" type="text" />';
      const inp = root.querySelector("input");
      inp.addEventListener("input", () => {
        const oldValue = this._value;
        this._value = inp.value;
        this.dispatchEvent(
          new CustomEvent("cf-input", {
            detail: { value: inp.value, oldValue },
            bubbles: true,
            composed: true,
          }),
        );
      });
      inp.addEventListener("change", () => {
        this._value = inp.value;
        this.dispatchEvent(
          new CustomEvent("cf-change", {
            detail: { value: inp.value },
            bubbles: true,
            composed: true,
          }),
        );
      });
    }
    get value() {
      return this._value;
    }
    set value(next) {
      const str = next === null || next === undefined ? "" : String(next);
      this._value = str;
      const inp = this.shadowRoot && this.shadowRoot.querySelector("input");
      if (inp && inp.value !== str) inp.value = str;
    }
    get disabled() {
      return this.hasAttribute("disabled");
    }
    set disabled(val) {
      if (val) this.setAttribute("disabled", "");
      else this.removeAttribute("disabled");
    }
    get readOnly() {
      return this.hasAttribute("readonly");
    }
    set readOnly(val) {
      if (val) this.setAttribute("readonly", "");
      else this.removeAttribute("readonly");
    }
    connectedCallback() {
      if (!this.hasAttribute("role")) this.setAttribute("role", "textbox");
      if (!this._value && this.hasAttribute("value")) {
        this._value = this.getAttribute("value") || "";
      }
      this._sync();
    }
    attributeChangedCallback(name, _oldVal, newVal) {
      if (name === "value" && newVal !== null) {
        this.value = newVal;
      }
      this._sync();
    }
    _sync() {
      this.tabIndex = this.disabled ? -1 : 0;
      const inp = this.shadowRoot && this.shadowRoot.querySelector("input");
      if (!inp) return;
      inp.type = this.getAttribute("type") || "text";
      inp.placeholder = this.getAttribute("placeholder") || "";
      inp.disabled = this.disabled;
      inp.readOnly = this.readOnly;
      if (inp.value !== this._value) inp.value = this._value;
    }
  }

  class CfTextareaElement extends HTMLElement {
    static get observedAttributes() {
      return ["value", "placeholder", "disabled", "readonly", "rows"];
    }
    constructor() {
      super();
      this._value = "";
      const root = this.attachShadow({ mode: "open" });
      root.innerHTML =
        "<style>:host{display:block;width:100%;min-width:0;}textarea{width:100%;min-height:76px;box-sizing:border-box;font:inherit;font-size:0.86rem;color:var(--cf-theme-color-text,#0f172a);background:var(--cf-theme-color-surface,#ffffff);border:1px solid var(--cf-theme-color-border,#cbd5e1);border-radius:var(--cf-theme-border-radius-sm,7px);padding:0.48rem 0.68rem;resize:vertical;}textarea:focus{outline:none;border-color:var(--cf-theme-color-primary,#2563eb);box-shadow:0 0 0 3px rgba(37,99,235,0.16);}textarea:disabled{opacity:0.55;cursor:not-allowed;}</style>" +
        '<textarea part="textarea"></textarea>';
      const ta = root.querySelector("textarea");
      ta.addEventListener("input", () => {
        const oldValue = this._value;
        this._value = ta.value;
        this.dispatchEvent(
          new CustomEvent("cf-input", {
            detail: { value: ta.value, oldValue },
            bubbles: true,
            composed: true,
          }),
        );
      });
      ta.addEventListener("change", () => {
        this._value = ta.value;
        this.dispatchEvent(
          new CustomEvent("cf-change", {
            detail: { value: ta.value },
            bubbles: true,
            composed: true,
          }),
        );
      });
    }
    get value() {
      return this._value;
    }
    set value(next) {
      const str = next === null || next === undefined ? "" : String(next);
      this._value = str;
      const ta = this.shadowRoot && this.shadowRoot.querySelector("textarea");
      if (ta && ta.value !== str) ta.value = str;
    }
    get disabled() {
      return this.hasAttribute("disabled");
    }
    set disabled(val) {
      if (val) this.setAttribute("disabled", "");
      else this.removeAttribute("disabled");
    }
    get readOnly() {
      return this.hasAttribute("readonly");
    }
    set readOnly(val) {
      if (val) this.setAttribute("readonly", "");
      else this.removeAttribute("readonly");
    }
    connectedCallback() {
      if (!this.hasAttribute("role")) this.setAttribute("role", "textbox");
      if (!this._value && this.hasAttribute("value")) {
        this._value = this.getAttribute("value") || "";
      }
      this._sync();
    }
    attributeChangedCallback(name, _oldVal, newVal) {
      if (name === "value" && newVal !== null) {
        this.value = newVal;
      }
      this._sync();
    }
    _sync() {
      this.tabIndex = this.disabled ? -1 : 0;
      const ta = this.shadowRoot && this.shadowRoot.querySelector("textarea");
      if (!ta) return;
      ta.placeholder = this.getAttribute("placeholder") || "";
      ta.disabled = this.disabled;
      ta.readOnly = this.readOnly;
      const rows = Number(this.getAttribute("rows") || "0");
      if (rows > 0) ta.rows = rows;
      if (ta.value !== this._value) ta.value = this._value;
    }
  }

  class CfCheckboxElement extends HTMLElement {
    static get observedAttributes() {
      return ["checked", "disabled"];
    }
    constructor() {
      super();
      this._checked = false;
      const root = this.attachShadow({ mode: "open" });
      root.innerHTML =
        "<style>:host{display:inline-flex;align-items:center;gap:0.42rem;cursor:pointer;}label{display:inline-flex;align-items:center;gap:0.42rem;cursor:inherit;font-size:0.86rem;}input{width:1rem;height:1rem;margin:0;accent-color:var(--cf-theme-color-primary,#2563eb);}</style>" +
        '<label><input type="checkbox" /><slot></slot></label>';
      const cb = root.querySelector("input");
      cb.addEventListener("change", () => {
        this._checked = cb.checked;
        this.dispatchEvent(
          new CustomEvent("cf-change", {
            detail: { checked: cb.checked },
            bubbles: true,
            composed: true,
          }),
        );
      });
    }
    get checked() {
      return this._checked;
    }
    set checked(val) {
      this._checked = Boolean(val);
      const cb = this.shadowRoot && this.shadowRoot.querySelector("input");
      if (cb) cb.checked = this._checked;
    }
    get disabled() {
      return this.hasAttribute("disabled");
    }
    set disabled(val) {
      if (val) this.setAttribute("disabled", "");
      else this.removeAttribute("disabled");
    }
    connectedCallback() {
      if (this.hasAttribute("checked")) this._checked = true;
      this._sync();
    }
    attributeChangedCallback() {
      this._sync();
    }
    _sync() {
      const cb = this.shadowRoot && this.shadowRoot.querySelector("input");
      if (!cb) return;
      cb.disabled = this.disabled;
      cb.checked = this._checked;
    }
  }

  class CfSelectElement extends HTMLElement {
    static get observedAttributes() {
      return ["disabled"];
    }
    constructor() {
      super();
      this._items = [];
      this._value = "";
      const root = this.attachShadow({ mode: "open" });
      root.innerHTML =
        "<style>:host{display:block;min-width:140px;}select{width:100%;font:inherit;font-size:0.86rem;padding:0.42rem 0.65rem;border-radius:var(--cf-theme-border-radius-sm,7px);border:1px solid var(--cf-theme-color-border,#cbd5e1);background:var(--cf-theme-color-surface,#ffffff);color:var(--cf-theme-color-text,#0f172a);}</style>" +
        "<select></select>";
      const sel = root.querySelector("select");
      sel.addEventListener("change", () => {
        const oldValue = this._value;
        this._value = sel.value;
        this.dispatchEvent(
          new CustomEvent("cf-change", {
            detail: { value: sel.value, oldValue, items: this._items },
            bubbles: true,
            composed: true,
          }),
        );
      });
    }
    get items() {
      return this._items;
    }
    set items(next) {
      this._items = Array.isArray(next) ? next : [];
      this._renderOptions();
    }
    get value() {
      return this._value;
    }
    set value(next) {
      this._value = next === null || next === undefined ? "" : String(next);
      const sel = this.shadowRoot && this.shadowRoot.querySelector("select");
      if (sel && sel.value !== this._value) sel.value = this._value;
    }
    get disabled() {
      return this.hasAttribute("disabled");
    }
    set disabled(val) {
      if (val) this.setAttribute("disabled", "");
      else this.removeAttribute("disabled");
    }
    connectedCallback() {
      this._renderOptions();
    }
    attributeChangedCallback() {
      const sel = this.shadowRoot && this.shadowRoot.querySelector("select");
      if (sel) sel.disabled = this.disabled;
    }
    _renderOptions() {
      const sel = this.shadowRoot && this.shadowRoot.querySelector("select");
      if (!sel) return;
      sel.innerHTML = "";
      for (let i = 0; i < this._items.length; i++) {
        const item = this._items[i];
        if (!item) continue;
        const opt = document.createElement("option");
        opt.value = String(item.value ?? "");
        opt.textContent = String(item.label ?? item.value ?? "");
        opt.disabled = Boolean(item.disabled);
        sel.appendChild(opt);
      }
      sel.disabled = this.disabled;
      sel.value = this._value;
    }
  }

  class CfBadgeElement extends HTMLElement {
    constructor() {
      super();
      const root = this.attachShadow({ mode: "open" });
      root.innerHTML =
        "<style>:host{display:inline-flex;align-items:center;gap:0.25rem;padding:0.14rem 0.52rem;border-radius:999px;font-size:0.72rem;font-weight:600;border:1px solid transparent;background:var(--cf-theme-color-secondary,#f1f5f9);color:var(--cf-theme-color-text,#0f172a);box-sizing:border-box;}:host([size=xs]){padding:0.08rem 0.4rem;font-size:0.66rem;}:host([color=primary]),:host([variant=primary]){background:#dbeafe;border-color:#93c5fd;color:#1d4ed8;}:host([color=accent]),:host([variant=accent]){background:#e0e7ff;border-color:#a5b4fc;color:#4338ca;}:host([color=danger]),:host([variant=danger]){background:#fee2e2;border-color:#fca5a5;color:#b91c1c;}:host([variant=outline]){background:transparent;border-color:var(--cf-theme-color-border,#cbd5e1);color:var(--cf-theme-color-text,#0f172a);}:host([variant=outline][color=primary]){background:transparent;border-color:var(--cf-theme-color-primary,#2563eb);color:var(--cf-theme-color-primary,#2563eb);}:host([variant=outline][color=accent]){background:transparent;border-color:var(--cf-theme-color-accent,#4f46e5);color:var(--cf-theme-color-accent,#4f46e5);}:host([variant=outline][color=danger]){background:transparent;border-color:var(--cf-theme-color-error,#dc2626);color:var(--cf-theme-color-error,#dc2626);}</style><slot></slot>";
    }
  }

  class CfChipElement extends HTMLElement {
    constructor() {
      super();
      const root = this.attachShadow({ mode: "open" });
      root.innerHTML =
        "<style>:host{display:inline-flex;align-items:center;gap:0.3rem;padding:0.18rem 0.58rem;border-radius:999px;font-size:0.75rem;font-weight:600;border:1px solid var(--cf-theme-color-border,#cbd5e1);background:var(--cf-theme-color-surface,#ffffff);color:var(--cf-theme-color-text,#0f172a);box-sizing:border-box;}:host([size=xs]){padding:0.1rem 0.44rem;font-size:0.68rem;}:host([interactive]){cursor:pointer;}:host([selected]),:host([color=primary]){background:#eff6ff;border-color:#93c5fd;color:#1d4ed8;}</style><slot></slot>";
      this.addEventListener("click", () => {
        if (this.hasAttribute("interactive") && !this.hasAttribute("disabled")) {
          this.dispatchEvent(
            new CustomEvent("cf-click", { bubbles: true, composed: true }),
          );
        }
      });
    }
  }

  class CfAvatarElement extends HTMLElement {
    static get observedAttributes() {
      return ["name", "fallback", "src", "size", "shape"];
    }
    constructor() {
      super();
      const root = this.attachShadow({ mode: "open" });
      root.innerHTML =
        "<style>:host{display:inline-flex;align-items:center;justify-content:center;width:2rem;height:2rem;border-radius:999px;background:var(--cf-theme-color-secondary,#f1f5f9);color:var(--cf-theme-color-secondary-foreground,#0f172a);font-size:0.95rem;font-weight:700;overflow:hidden;flex-shrink:0;box-sizing:border-box;}:host([size=xs]){width:1.25rem;height:1.25rem;font-size:0.65rem;}:host([size=sm]){width:1.5rem;height:1.5rem;font-size:0.78rem;}:host([size=lg]){width:2.75rem;height:2.75rem;font-size:1.3rem;}:host([size=xl]){width:4rem;height:4rem;font-size:1.75rem;}:host([shape=square]){border-radius:6px;}img{width:100%;height:100%;object-fit:cover;}</style><span class='txt' part='avatar'></span>";
    }
    connectedCallback() {
      this._sync();
    }
    attributeChangedCallback() {
      this._sync();
    }
    _sync() {
      const span = this.shadowRoot && this.shadowRoot.querySelector(".txt");
      if (!span) return;
      const src = (this.getAttribute("src") || "").trim();
      const textChild = (this.textContent || "").trim();
      const label = (src && src.indexOf("http") !== 0 && src.indexOf("/") !== 0
        ? src
        : "") ||
        this.getAttribute("fallback") ||
        textChild ||
        initialsFromName(this.getAttribute("name") || "");
      span.textContent = label;
    }
  }

  class CfProfileBadgeElement extends HTMLElement {
    static get observedAttributes() {
      return ["fallback-name", "show-name"];
    }
    constructor() {
      super();
      const root = this.attachShadow({ mode: "open" });
      root.innerHTML =
        "<style>:host{display:inline-flex;align-items:center;vertical-align:middle;}.badge{display:inline-flex;align-items:center;gap:0.4rem;padding:0.18rem 0.55rem 0.18rem 0.22rem;border-radius:999px;background:var(--cf-theme-color-surface-subtle,#f8fafc);border:1px solid var(--cf-theme-color-border,#e2e8f0);font-size:0.78rem;font-weight:600;color:var(--cf-theme-color-text,#0f172a);}.av{display:inline-flex;align-items:center;justify-content:center;width:1.35rem;height:1.35rem;border-radius:999px;background:#dbeafe;color:#1e40af;font-size:0.66rem;font-weight:700;}</style>" +
        '<span class="badge"><span class="av"></span><span class="nm"></span></span>';
    }
    connectedCallback() {
      this._sync();
    }
    attributeChangedCallback() {
      this._sync();
    }
    _sync() {
      const name = this.getAttribute("fallback-name") || "Active Viewer";
      const av = this.shadowRoot && this.shadowRoot.querySelector(".av");
      const nm = this.shadowRoot && this.shadowRoot.querySelector(".nm");
      if (av) av.textContent = initialsFromName(name);
      if (nm) nm.textContent = name;
    }
  }

  function isSafeHref(raw) {
    const trimmed = String(raw || "").trim();
    if (!trimmed) return false;
    return /^(https?:\\/\\/|mailto:|\\/|#)/i.test(trimmed);
  }

  function appendInlineMarkdown(parent, text) {
    const src = String(text || "");
    const tokenRe = /\\\`([^\\\`]+)\\\`|\\*\\*([^*]+)\\*\\*|\\[([^\\]]+)\\]\\(([^)]+)\\)|(?<!\\*)\\*([^*\\n]+)\\*(?!\\*)/g;
    let last = 0;
    let match;
    while ((match = tokenRe.exec(src)) !== null) {
      if (match.index > last) {
        parent.appendChild(document.createTextNode(src.slice(last, match.index)));
      }
      if (match[1] !== undefined) {
        const code = document.createElement("code");
        code.textContent = match[1];
        parent.appendChild(code);
      } else if (match[2] !== undefined) {
        const strong = document.createElement("strong");
        appendInlineMarkdown(strong, match[2]);
        parent.appendChild(strong);
      } else if (match[3] !== undefined && match[4] !== undefined) {
        if (isSafeHref(match[4])) {
          const a = document.createElement("a");
          a.href = match[4].trim();
          appendInlineMarkdown(a, match[3]);
          parent.appendChild(a);
        } else {
          appendInlineMarkdown(parent, match[3]);
        }
      } else if (match[5] !== undefined) {
        const em = document.createElement("em");
        appendInlineMarkdown(em, match[5]);
        parent.appendChild(em);
      }
      last = tokenRe.lastIndex;
    }
    if (last < src.length) {
      parent.appendChild(document.createTextNode(src.slice(last)));
    }
  }

  function splitPipeRow(line) {
    let trimmed = line.trim();
    if (trimmed.startsWith("|")) trimmed = trimmed.slice(1);
    if (trimmed.endsWith("|")) trimmed = trimmed.slice(0, -1);
    return trimmed.split("|").map((cell) => cell.trim());
  }

  function isTableDelimiterLine(line) {
    const t = line.trim();
    if (t.indexOf("|") < 0) return false;
    const cells = splitPipeRow(t);
    return cells.length > 0 &&
      cells.every((cell) => /^:?-{3,}:?$/.test(cell));
  }

  function renderFallbackMarkdownInto(container, rawSource) {
    container.textContent = "";
    const text = String(rawSource || "").replace(/\\r\\n/g, "\\n");
    if (!text) return;
    const lines = text.split("\\n");
    let i = 0;
    while (i < lines.length) {
      const line = lines[i];
      const trimmed = line.trim();
      if (!trimmed) {
        i++;
        continue;
      }
      if (trimmed.startsWith("\`\`\`")) {
        const codeLines = [];
        i++;
        while (i < lines.length && !lines[i].trim().startsWith("\`\`\`")) {
          codeLines.push(lines[i]);
          i++;
        }
        if (i < lines.length) i++;
        const pre = document.createElement("pre");
        const code = document.createElement("code");
        code.textContent = codeLines.join("\\n");
        pre.appendChild(code);
        container.appendChild(pre);
        continue;
      }
      if (
        line.indexOf("|") >= 0 &&
        i + 1 < lines.length &&
        isTableDelimiterLine(lines[i + 1])
      ) {
        const headers = splitPipeRow(line);
        i += 2;
        const wrap = document.createElement("div");
        wrap.className = "table-scroll";
        const table = document.createElement("table");
        const thead = document.createElement("thead");
        const headTr = document.createElement("tr");
        for (let h = 0; h < headers.length; h++) {
          const th = document.createElement("th");
          appendInlineMarkdown(th, headers[h]);
          headTr.appendChild(th);
        }
        thead.appendChild(headTr);
        table.appendChild(thead);
        const tbody = document.createElement("tbody");
        while (
          i < lines.length &&
          lines[i].trim().length > 0 &&
          lines[i].indexOf("|") >= 0
        ) {
          const cells = splitPipeRow(lines[i]);
          const tr = document.createElement("tr");
          for (let c = 0; c < headers.length; c++) {
            const td = document.createElement("td");
            appendInlineMarkdown(td, cells[c] || "");
            tr.appendChild(td);
          }
          tbody.appendChild(tr);
          i++;
        }
        table.appendChild(tbody);
        wrap.appendChild(table);
        container.appendChild(wrap);
        continue;
      }
      const headingMatch = /^(#{1,6})\\s+(.+)$/.exec(trimmed);
      if (headingMatch) {
        const level = headingMatch[1].length;
        const hEl = document.createElement("h" + level);
        appendInlineMarkdown(hEl, headingMatch[2]);
        container.appendChild(hEl);
        i++;
        continue;
      }
      if (/^(-{3,}|\\*{3,})$/.test(trimmed)) {
        container.appendChild(document.createElement("hr"));
        i++;
        continue;
      }
      if (trimmed.startsWith(">")) {
        const quoteLines = [];
        while (i < lines.length && lines[i].trim().startsWith(">")) {
          quoteLines.push(lines[i].trim().replace(/^>\\s?/, ""));
          i++;
        }
        const bq = document.createElement("blockquote");
        appendInlineMarkdown(bq, quoteLines.join("\\n"));
        container.appendChild(bq);
        continue;
      }
      if (/^([-*+]\\s+|\\d+\\.\\s+)/.test(trimmed)) {
        const ordered = /^\\d+\\.\\s+/.test(trimmed);
        const listEl = document.createElement(ordered ? "ol" : "ul");
        while (
          i < lines.length &&
          (ordered
            ? /^\\d+\\.\\s+/.test(lines[i].trim())
            : /^[-*+]\\s+/.test(lines[i].trim()))
        ) {
          const li = document.createElement("li");
          const itemText = lines[i].trim().replace(/^([-*+]|\\d+\\.)\\s+/, "");
          appendInlineMarkdown(li, itemText);
          listEl.appendChild(li);
          i++;
        }
        container.appendChild(listEl);
        continue;
      }
      const paraLines = [];
      while (
        i < lines.length &&
        lines[i].trim().length > 0 &&
        !lines[i].trim().startsWith("\`\`\`") &&
        !/^(#{1,6})\\s+/.test(lines[i].trim()) &&
        !lines[i].trim().startsWith(">") &&
        !/^([-*+]\\s+|\\d+\\.\\s+)/.test(lines[i].trim()) &&
        !(
          lines[i].indexOf("|") >= 0 &&
          i + 1 < lines.length &&
          isTableDelimiterLine(lines[i + 1])
        )
      ) {
        paraLines.push(lines[i]);
        i++;
      }
      const p = document.createElement("p");
      appendInlineMarkdown(p, paraLines.join("\\n"));
      container.appendChild(p);
    }
  }

  class CfMarkdownElement extends HTMLElement {
    static get observedAttributes() {
      return ["content", "compact", "variant", "streaming"];
    }
    constructor() {
      super();
      this._content = undefined;
      const root = this.attachShadow({ mode: "open" });
      root.innerHTML =
        "<style>:host{display:block;box-sizing:border-box;min-width:0;max-width:100%;line-height:1.6;color:var(--cf-theme-color-text,#0f172a);font-family:var(--cf-theme-font-family,system-ui,sans-serif);}.markdown-content{word-wrap:break-word;}.markdown-content.inverse{color:#ffffff;}.markdown-content h1,.markdown-content h2,.markdown-content h3,.markdown-content h4,.markdown-content h5,.markdown-content h6{margin:1.1em 0 0.45em;font-weight:600;line-height:1.25;}.markdown-content :is(h1,h2,h3,h4,h5,h6):first-child{margin-top:0;}.markdown-content p{margin:0;white-space:pre-wrap;}.markdown-content p:not(:last-child){margin-bottom:0.75rem;}.markdown-content.compact p:not(:last-child){margin-bottom:0.25rem;}.markdown-content a{color:var(--cf-theme-color-primary,#2563eb);text-decoration:none;}.markdown-content a:hover{text-decoration:underline;}.markdown-content code{background:var(--cf-theme-color-surface,#f1f5f9);padding:0.16em 0.38em;border-radius:0.35rem;font-family:var(--cf-theme-mono-font-family,ui-monospace,monospace);font-size:0.875em;}.markdown-content pre{background:var(--cf-theme-color-surface,#f1f5f9);padding:0.7rem;border-radius:0.5rem;border:1px solid var(--cf-theme-color-border,#cbd5e1);overflow-x:auto;margin:0.65rem 0;white-space:pre;}.markdown-content pre code{background:transparent;padding:0;}.markdown-content blockquote{border-left:4px solid var(--cf-theme-color-border,#cbd5e1);margin:0.65rem 0;padding-left:0.75rem;color:var(--cf-theme-color-text-muted,#64748b);white-space:pre-wrap;}.markdown-content ul,.markdown-content ol{margin:0.6rem 0;padding-left:1.6rem;}.markdown-content li{margin-bottom:0.2rem;}.markdown-content hr{border:none;border-top:1px solid var(--cf-theme-color-border,#cbd5e1);margin:1rem 0;}.markdown-content .table-scroll{overflow-x:auto;max-width:100%;margin:0.65rem 0;}.markdown-content table{border-collapse:collapse;width:auto;min-width:100%;margin:0;font-size:0.86rem;}.markdown-content th,.markdown-content td{border:1px solid var(--cf-theme-color-border,#cbd5e1);padding:0.45em 0.85em;text-align:left;min-width:var(--cf-markdown-table-col-min-width,6.5rem);}.markdown-content th{background:var(--cf-theme-color-surface,#f1f5f9);font-weight:600;}</style>" +
        '<div class="markdown-content" part="content"></div>';
    }
    get content() {
      return this._content !== undefined
        ? this._content
        : (this.getAttribute("content") || "");
    }
    set content(next) {
      this._content = next === null || next === undefined ? "" : String(next);
      this._sync();
    }
    connectedCallback() {
      this._sync();
    }
    attributeChangedCallback() {
      this._sync();
    }
    _sync() {
      const box = this.shadowRoot &&
        this.shadowRoot.querySelector(".markdown-content");
      if (!box) return;
      const cls = ["markdown-content"];
      if (this.hasAttribute("compact")) cls.push("compact");
      if ((this.getAttribute("variant") || "") === "inverse") cls.push("inverse");
      box.className = cls.join(" ");
      const raw = this._content !== undefined
        ? this._content
        : (this.getAttribute("content") || "");
      if (box.__lastRendered === raw) return;
      box.__lastRendered = raw;
      renderFallbackMarkdownInto(box, raw);
    }
  }

  defineOnce("cf-theme", CfThemeElement);
  defineOnce("cf-screen", CfScreenElement);
  defineOnce("cf-vstack", CfVStackElement);
  defineOnce("cf-vgroup", class extends CfVStackElement {});
  defineOnce("cf-hstack", CfHStackElement);
  defineOnce("cf-hgroup", class extends CfHStackElement {});
  defineOnce("cf-card", CfCardElement);
  defineOnce("cf-button", CfButtonElement);
  defineOnce("cf-input", CfInputElement);
  defineOnce("cf-submit-input", class extends CfInputElement {});
  defineOnce("cf-textarea", CfTextareaElement);
  defineOnce("cf-message-input", class extends CfTextareaElement {});
  defineOnce("cf-checkbox", CfCheckboxElement);
  defineOnce("cf-select", CfSelectElement);
  defineOnce("cf-badge", CfBadgeElement);
  defineOnce("cf-chip", CfChipElement);
  defineOnce("cf-avatar", CfAvatarElement);
  defineOnce("cf-profile-badge", CfProfileBadgeElement);
  defineOnce("cf-markdown", CfMarkdownElement);
})();
`;

let cachedBundlePromise: Promise<Uint8Array<ArrayBuffer>> | null = null;

/** Checks whether Deno currently grants subprocess execution (`--allow-run`). */
function canSpawnBundlerSubprocess(): boolean {
  try {
    return Deno.permissions.querySync({ name: "run" }).state === "granted";
  } catch {
    return false;
  }
}

/** Builds the `@commonfabric/ui` v2 browser bundle in memory via `felt`. */
async function buildFeltCfUiBundle(): Promise<Uint8Array<ArrayBuffer>> {
  const entrySource = CF_UI_V2_COMPONENT_MODULES.map((relPath) =>
    `import ${JSON.stringify(new URL(relPath, UI_SRC_BASE_URL).href)};`
  ).join("\n");

  const result = await build({
    stdin: {
      contents: entrySource,
      loader: "ts",
      resolveDir: REPO_ROOT,
    },
    write: false,
    minify: true,
    target: "es2022",
    supported: {
      using: false,
    },
    tsconfigRaw: {
      compilerOptions: {
        useDefineForClassFields: false,
      },
    },
  });

  const output = result.outputFiles?.[0]?.contents;
  if (output === undefined || output.byteLength === 0) {
    throw new Error("Common UI browser bundle produced empty output");
  }
  return new Uint8Array(output);
}

/**
 * Returns the UTF-8 JavaScript module bytes registering Common UI v2 `cf-*`
 * custom elements, building lazily once per process and caching in memory.
 */
export function getCfUiBrowserBundle(): Promise<Uint8Array<ArrayBuffer>> {
  if (cachedBundlePromise !== null) {
    return cachedBundlePromise;
  }

  const nextPromise = (async (): Promise<Uint8Array<ArrayBuffer>> => {
    if (!canSpawnBundlerSubprocess()) {
      return new Uint8Array(TEXT_ENCODER.encode(FALLBACK_CF_UI_SCRIPT));
    }
    return await buildFeltCfUiBundle();
  })();

  cachedBundlePromise = nextPromise.catch((err) => {
    cachedBundlePromise = null;
    throw err;
  });

  return cachedBundlePromise;
}
