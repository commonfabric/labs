import { forwardActivation } from "@commonfabric/ui-handles";
import { css, html } from "lit";
import { ifDefined } from "lit/directives/if-defined.js";
import { BaseElement } from "../../core/base-element.ts";

/**
 * CFMessageInput - Input component with send button for messages/chat interfaces
 *
 * @element cf-message-input
 *
 * @attr {string} placeholder - Placeholder text for the input
 * @attr {string} aria-label - Name of the input for a screen reader (default: the placeholder)
 * @attr {string} buttonText - Text for the send button (default: "Send")
 * @attr {boolean} disabled - Whether the input and button are disabled
 * @attr {string} value - Current input value
 * @attr {string} size - Coordinated control size: "xs" | "sm" | "md" | "lg" | "xl" (default: "lg")
 *
 * @fires cf-send - Fired when send button is clicked or Enter is pressed. detail: { message: string, restore: () => void }.
 *   The input is empty by then. Call `restore()` if the message was not sent. It puts the text back into the empty
 *   input, or shows it below the text that the person has typed since.
 *
 * @example
 * <cf-message-input
 *   placeholder="Type a message..."
 *   button-text="Send"
 *   @cf-send="${(e) => console.log(e.detail.message)}"
 * ></cf-message-input>
 */
export class CFMessageInput extends BaseElement {
  static override styles = [
    BaseElement.baseStyles,
    css`
      :host {
        display: block;
        width: 100%;
      }

      .container {
        display: grid;
        grid-template-columns: 1fr auto;
        gap: var(--cf-message-input-gap, var(--cf-spacing-2, 0.5rem));
        align-items: stretch;
      }

      cf-input {
        width: 100%;
      }

      cf-button {
        white-space: nowrap;
      }

      .unsent {
        display: flex;
        gap: var(--cf-spacing-2, 0.5rem);
        align-items: center;
        margin-top: var(--cf-spacing-2, 0.5rem);
      }

      .unsent span {
        flex: 1;
        min-width: 0;
        overflow-wrap: anywhere;
      }
    `,
  ];

  static override properties = {
    placeholder: { type: String },
    label: { type: String, attribute: "aria-label" },
    buttonText: { type: String, attribute: "button-text" },
    disabled: { type: Boolean, reflect: true },
    value: { type: String },
    size: { type: String, reflect: true },
    unsent: { state: true },
  };

  declare placeholder: string;
  declare label: string | null;
  declare buttonText: string;
  declare disabled: boolean;
  declare value: string;
  declare size: "xs" | "sm" | "md" | "lg" | "xl";

  /** Messages that were not sent while the input held a newer text. */
  declare private unsent: readonly string[];

  private _inputElement?: HTMLElement;

  constructor() {
    super();
    this.placeholder = "";
    this.label = null;
    this.buttonText = "Send";
    this.disabled = false;
    this.value = "";
    this.size = "lg";
    this.unsent = [];
  }

  override firstUpdated() {
    this._inputElement = this.shadowRoot?.querySelector(
      "cf-input",
    ) as HTMLElement;
  }

  private _handleSend(event: Event) {
    event.preventDefault();

    const input = this._inputElement as any;
    if (!input || !input.value?.trim()) return;

    const message = input.value;

    this.#setText("");

    forwardActivation(
      this,
      event,
      new CustomEvent("cf-send", {
        detail: { message, restore: () => this.#restore(message) },
        bubbles: true,
        composed: true,
      }),
    );

    // Restore focus to input for rapid entry (chat, list-building workflows)
    input.focus();
  }

  /** Changes the text here and in the input, which keeps a value of its own. */
  #setText(text: string) {
    Object.assign(this._inputElement!, { value: text });
    this.value = text;
  }

  /** Puts an unsent message back, below a newer text if there is one. */
  #restore(message: string) {
    const { value } = this._inputElement as HTMLElement & { value?: string };
    if (value) this.unsent = [...this.unsent, message];
    else this.#setText(message);
  }

  /** Removes an unsent message from the list, and can add it to the input. */
  #settle(index: number, putBack: boolean) {
    const message = this.unsent[index]!;
    this.unsent = this.unsent.toSpliced(index, 1);
    if (putBack) {
      this.#setText(this.value ? `${this.value} ${message}` : message);
    }
    this._inputElement!.focus();
  }

  private _handleKeyDown(event: KeyboardEvent) {
    if (event.key !== "Enter" || event.shiftKey || event.isComposing) return;
    event.preventDefault();
    if (!event.repeat) this._handleSend(event);
  }

  private _handleInput(event: CustomEvent) {
    this.value = event.detail.value;
  }

  override render() {
    return html`
      <div class="container">
        <cf-input
          type="text"
          size="${this.size}"
          .placeholder="${this.placeholder}"
          aria-label="${ifDefined(
            this.label || this.placeholder || undefined,
          )}"
          .value="${this.value}"
          ?disabled="${this.disabled}"
          @cf-change="${this._handleInput}"
          @keydown="${this._handleKeyDown}"
          part="input"
          timingStrategy="immediate"
        ></cf-input>
        <cf-button
          id="cf-message-input-send-button"
          size="${this.size}"
          ?disabled="${this.disabled}"
          @click="${this._handleSend}"
          part="button"
        >
          ${this.buttonText}
        </cf-button>
      </div>
      <div role="status">
        ${this.unsent.map((message, index) =>
          html`
            <div class="unsent" data-local>
              <span>Not sent: ${message}</span>
              ${["Put back", "Discard"].map((label, choice) =>
                html`
                  <cf-button
                    size="sm"
                    variant="outline"
                    @click="${() => this.#settle(index, choice === 0)}"
                  >${label}</cf-button>
                `
              )}
            </div>
          `
        )}
      </div>
    `;
  }
}
