/** Tells a person that an action did nothing, until a later one succeeds. */

/** What the message needs of its element. */
type Alert = Pick<Element, "remove" | "setAttribute" | "textContent">;

/** The message about the last refused action, above the view it belongs to. */
export class RefusalNotice<A extends Alert> {
  readonly #root: { prepend(alert: A): void };
  readonly #alert: A;
  #shownAt = 0;

  /** Constructs an instance that shows its message in `alert` within `root`. */
  constructor(root: { prepend(alert: NoInfer<A>): void }, alert: A) {
    alert.setAttribute("role", "alert");
    this.#root = root;
    this.#alert = alert;
  }

  /** Shows a message in place of the one before it. */
  show(message: string): void {
    this.#shownAt = Date.now();
    this.#alert.textContent = message;
    this.#root.prepend(this.#alert);
  }

  /**
   * Removes the message if the person made the committed event after it
   * appeared. The answer to something that they did before does not take it
   * away.
   */
  committed(createdAtMs: number | undefined): void {
    if (createdAtMs !== undefined && createdAtMs > this.#shownAt) this.remove();
  }

  /** Removes the message, for example when its view closes. */
  remove(): void {
    this.#alert.remove();
  }
}
