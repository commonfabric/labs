import { type Bound, viewRefusalMessage } from "@commonfabric/client/protocol";

/**
 * Shows above a view the text that was not saved. It stays until the mount
 * closes, so that the person can copy it.
 */
export function unsavedNotices(root: HTMLElement) {
  let alerts: HTMLElement[] = [];
  let closed = false;
  return {
    show(notice: HTMLElement) {
      if (closed) return;
      const alert = root.ownerDocument.createElement("div");
      alert.setAttribute("role", "alert");
      alert.append(notice);
      alerts.unshift(alert);
      root.prepend(alert);
    },
    /** A fresh subscription to the same address keeps the notices. */
    replaceView(...view: HTMLElement[]) {
      if (closed) return;
      alerts = alerts.filter((alert) => alert.parentNode === root);
      root.replaceChildren(...alerts, ...view);
    },
    close() {
      closed = true;
      for (const alert of alerts.splice(0)) alert.remove();
    },
  };
}

/** The part of the status element that a limit notice uses. */
type Status = Pick<
  Element,
  "remove" | "setAttribute" | "textContent" | "isConnected"
>;

/** The message in the place of a view that needs more than the server allows. */
export class LimitNotice<A extends Status> {
  readonly #root: { prepend(status: A): void };
  readonly #status: A;

  /** Constructs an instance that shows its message in `status` within `root`. */
  constructor(root: { prepend(status: NoInfer<A>): void }, status: A) {
    status.setAttribute("role", "status");
    this.#root = root;
    this.#status = status;
  }

  /** Whether the page has the message now. */
  get shown(): boolean {
    return this.#status.isConnected;
  }

  /** Names the limit that the view reached. */
  show(bound: Bound): void {
    this.#status.textContent = viewRefusalMessage(bound);
    this.#root.prepend(this.#status);
  }

  /**
   * Removes the message once the server has answered. If the answer is another
   * refusal, the message is shown again.
   */
  update(loading: boolean): void {
    if (!loading) this.remove();
  }

  /** Removes the message, for example when its view closes. */
  remove(): void {
    this.#status.remove();
  }
}
