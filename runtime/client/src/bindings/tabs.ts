/** Binds scalar tab selections without a cell controller. */

/** Registers the tab controls when the renderer takes ownership of the DOM. */
export function registerTabs() {
  const tags = ["cf-tabs", "cf-tab-list", "cf-tab", "cf-tab-panel"];
  if (tags.some((tag) => customElements.get(tag))) return;

  /** A control identified by its reflected value. */
  abstract class Item extends HTMLElement {
    /** Updates selection for both parsed markup and renderer deliveries. */
    static get observedAttributes() {
      return ["value"];
    }

    /** Synchronizes a changed key with the rest of its group. */
    attributeChangedCallback() {
      this.sync();
    }

    /** Applies the current selection to this control. */
    abstract sync(): void;

    /** Checks the group even while its custom element is upgrading. */
    protected get active() {
      return !!this.value &&
        this.closest("cf-tabs")?.getAttribute("value") === this.value;
    }

    /** Returns the key shared by a tab and its panel. */
    get value() {
      return this.getAttribute("value") ?? "";
    }

    set value(value: string) {
      this.setAttribute("value", value);
    }
  }

  /** A focusable button with the label supplied by the template. */
  class Tab extends Item {
    readonly #button = document.createElement("button");

    /** Keeps button styling local to each tab. */
    constructor() {
      super();
      const style = document.createElement("style");
      style.textContent = `
        :host { display:inline-flex }
        ::slotted(button) { font:inherit; color:inherit; background:transparent;
          border:none; padding:.5rem .8rem; border-radius:.5rem; cursor:pointer }
        :host([data-selected]) ::slotted(button) { background:var(--cf-theme-color-primary, #17574f);
          color:white; font-weight:600 }
        ::slotted(button:disabled) { opacity:.5; cursor:default }
      `;
      this.#button.type = "button";
      this.attachShadow({ mode: "open" }).append(
        style,
        document.createElement("slot"),
      );
    }

    /** Wraps the label once the renderer has bound its nodes. */
    connectedCallback() {
      if (!this.#button.parentNode) {
        while (this.firstChild) this.#button.append(this.firstChild);
        this.append(this.#button);
      }
      this.role = "tab";
      this.sync();
    }

    /** Updates the roving focus target when a tab joins the list. */
    sync() {
      this.selected = this.active;
    }

    /** Returns whether navigation skips this tab. */
    get disabled() {
      return this.#button.disabled;
    }

    set disabled(value: boolean) {
      this.#button.disabled = value;
      this.ariaDisabled = String(value);
    }

    /** Reflects selection and keeps one tab in the keyboard focus order. */
    get selected() {
      return this.ariaSelected === "true";
    }

    set selected(value: boolean) {
      this.ariaSelected = String(value);
      this.#button.tabIndex = value ? 0 : -1;
      if (value) this.dataset.selected = "true";
      else delete this.dataset.selected;
    }

    /** Routes keyboard activation through the same click as pointer input. */
    activate() {
      this.#button.focus();
      this.#button.click();
    }
  }

  /** A group whose selection changes silently on core deliveries. */
  class Tabs extends Item {
    /** Listens only to controls in this tab group. */
    constructor() {
      super();
      this.addEventListener("click", (event) => {
        const tab = this.#target(event);
        if (!tab || !tab.value || tab.value === this.value) return;
        const oldValue = this.value;
        this.value = tab.value;
        this.dispatchEvent(
          new CustomEvent("cf-change", {
            detail: { value: this.value, oldValue },
            bubbles: true,
            composed: true,
          }),
        );
      });
      this.addEventListener("keydown", (event) => {
        const tab = this.#target(event);
        if (!tab) return;
        const tabs = this.#tabs().filter((item) => !item.disabled);
        const index = tabs.indexOf(tab);
        const vertical = this.orientation === "vertical";
        const destinations: Record<string, number> = {
          Home: 0,
          End: tabs.length - 1,
          [vertical ? "ArrowDown" : "ArrowRight"]: (index + 1) % tabs.length,
          [vertical ? "ArrowUp" : "ArrowLeft"]: (index + tabs.length - 1) %
            tabs.length,
        };
        if (!Object.hasOwn(destinations, event.key)) return;
        event.preventDefault();
        tabs[destinations[event.key]]?.activate();
      });
    }

    /** Returns the layout axis used by keyboard navigation. */
    get orientation() {
      return this.getAttribute("orientation") ?? "horizontal";
    }

    set orientation(value: string) {
      this.setAttribute("orientation", value);
    }

    /** Updates only direct panels and the tabs in their list. */
    sync() {
      for (const tab of this.#tabs()) tab.sync();
      for (
        const panel of this.querySelectorAll<Item>(":scope > cf-tab-panel")
      ) {
        panel.sync();
      }
    }

    /** Excludes tabs inside a nested panel. */
    #tabs() {
      return Array.from(
        this.querySelectorAll<Tab>(":scope > cf-tab-list > cf-tab"),
      );
    }

    /** Resolves clicks on the label and keys pressed on the button. */
    #target(event: Event) {
      const tab = event.target instanceof Element
        ? event.target.closest<Tab>("cf-tab")
        : null;
      return tab && !tab.disabled &&
          tab.parentElement?.localName === "cf-tab-list" &&
          tab.parentElement.parentElement === this
        ? tab
        : null;
    }
  }

  customElements.define("cf-tab", Tab);
  customElements.define(
    "cf-tab-list",
    class extends HTMLElement {
      /** Groups the controls for assistive technology. */
      connectedCallback() {
        this.role = "tablist";
      }
    },
  );
  customElements.define(
    "cf-tab-panel",
    class extends Item {
      /** Applies the current selection to a newly mounted panel. */
      connectedCallback() {
        this.role = "tabpanel";
        this.tabIndex = 0;
        this.sync();
      }

      /** Keeps visibility and accessibility state in agreement. */
      sync() {
        this.hidden = !this.active;
        this.ariaHidden = String(this.hidden);
        if (this.hidden) delete this.dataset.selected;
        else this.dataset.selected = "true";
      }
    },
  );
  customElements.define("cf-tabs", Tabs);
}
