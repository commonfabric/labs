/** Lets the server confirm typed text before a page of the shell goes. */

/** How long a navigation waits. */
const holdMs = 5_000;

/** When the page says that it waits. Most answers come before. */
const noticeMs = 300;

/** The typed text of all views on a page. */
export interface TypedText {
  /**
   * Resolves once the server has the text, and rejects when the page shows
   * text that was not saved. Returns nothing when no text waits, and while
   * there is no connection to wait for.
   */
  saved(): Promise<void> | undefined;

  /**
   * Keeps in the tab what the server does not have, for the next page of its
   * space to send. Returns whether nothing is missing there.
   */
  keep(): boolean;

  /** Whether a text would be lost or forgotten if the tab closed now. */
  unsent(): boolean;

  /** Tells the person that the page waits, until the returned call. */
  waiting(): () => void;

  /** Tells the person why the page did not go. */
  stays(): void;
}

/** The parts of a page that a navigation needs. */
type Page = Pick<typeof globalThis, "location" | "addEventListener"> & {
  // Some browsers leave at once, because they lack this interface.
  readonly navigation?: Navigation;
};

/**
 * Holds a navigation to another page while `text` is not saved. After five
 * seconds, or when the person asks for a page again, it goes on, and the tab
 * keeps the text. It ends when a text was not saved, because only this page
 * shows it. Returns a function that stops this.
 */
export function holdNavigation(text: TypedText, page: Page = globalThis) {
  const { location, navigation } = page;
  const active = new AbortController();
  const { signal } = active;
  /** Ends the wait of the navigation that is held. */
  let held: AbortController | undefined;
  /** Whether the page that is about to open sends the text. */
  let kept = false;

  function navigate(event: NavigateEvent) {
    const { destination, navigationType } = event;
    if (destination.sameDocument || event.downloadRequest !== null) return;
    const wait = !held && event.cancelable && !event.formData &&
      navigationType !== "traverse" && text.saved();
    held?.abort();
    held = undefined;
    kept = false;
    if (!wait) {
      const { origin } = new URL(destination.url);
      kept = origin === location.origin && text.keep();
      return;
    }
    event.preventDefault();
    const hold = held = new AbortController();
    const { signal } = hold;
    let done: (() => void) | undefined;
    const go = () => {
      if (signal.aborted) return;
      // This starts another navigation, which finds this one and goes on.
      if (navigationType === "reload") location.reload();
      else if (navigationType === "replace") location.replace(destination.url);
      else location.assign(destination.url);
    };
    const timers = [
      setTimeout(() => done = text.waiting(), noticeMs),
      setTimeout(go, holdMs),
    ];
    signal.addEventListener("abort", () => {
      timers.forEach(clearTimeout);
      done?.();
    });
    wait.then(go, () => {
      if (signal.aborted) return;
      hold.abort();
      held = undefined;
      text.stays();
    });
  }

  /**
   * The editors ask the person to stay, which a kept text does not need. It
   * ends with the tab, and then no editor may be there to ask.
   */
  function unload(event: Event) {
    if (kept) event.stopImmediatePropagation();
    else if (text.unsent()) event.preventDefault();
    kept = false;
  }

  navigation?.addEventListener("navigate", navigate, { signal });
  page.addEventListener("beforeunload", unload, { capture: true, signal });
  return () => {
    active.abort();
    held?.abort();
  };
}
