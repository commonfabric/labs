/**
 * Shows messages about the views of a page at the top of its window, where a
 * person sees them at any scroll position.
 */

/** Class of the column that holds the messages of the views in one layer. */
const columnClass = "cf-notices";

/** The message a view has for the person using it. */
export interface Notice {
  /** Shows `text` in place of an earlier message of this notice. */
  show(text: string): void;

  /** Removes the message, if there is one. */
  hide(): void;
}

/**
 * Returns a notice for the view drawn in `root`, with no message yet.
 * Messages of several views stack without covering each other. A screen
 * reader announces each one as it appears, and the person can dismiss it.
 * A message also goes when `root` leaves the page.
 */
export function pageNotice(root: HTMLElement): Notice {
  let card: HTMLElement | undefined;
  let before: Element | null;
  const removal = new MutationObserver(() => {
    if (!root.isConnected) hide();
  });
  function hide() {
    if (!card) return;
    const column = card.parentElement;
    const focused = card.contains(focusedElement());
    removal.disconnect();
    card.remove();
    card = undefined;
    if (!column?.childElementCount) column?.remove();
    // Removing the focused button would leave the keyboard without a place.
    if (focused && before instanceof HTMLElement) {
      before.focus({ preventScroll: true });
    }
  }
  return {
    hide,
    show(text) {
      hide();
      before = focusedElement();
      // Inserting a new alert announces a repeated message again.
      const message = document.createElement("p");
      message.id = "cf-notice-" + crypto.randomUUID();
      message.setAttribute("role", "alert");
      message.textContent = text;
      message.style.cssText = "all:unset; flex:1; min-width:0;" +
        "max-height:40dvh; overflow:auto; overflow-wrap:anywhere";
      const dismiss = document.createElement("button");
      dismiss.type = "button";
      dismiss.textContent = "Dismiss";
      dismiss.setAttribute("aria-describedby", message.id);
      dismiss.style.cssText = "flex:none; margin:0; padding:6px 12px;" +
        "border:1px solid; border-radius:8px; background:transparent;" +
        "color:inherit; font:inherit; cursor:pointer";
      // A pointer press leaves the focus, and a text selection, in place.
      dismiss.onmousedown = (event) => event.preventDefault();
      dismiss.onclick = hide;
      card = document.createElement("div");
      // The system colors keep the text readable in either color scheme.
      card.style.cssText = "all:unset; display:flex; flex:none;" +
        "align-items:center; gap:12px; box-sizing:border-box;" +
        "max-width:min(36rem,100%); padding:10px 12px; border:1px solid;" +
        "border-inline-start:4px solid light-dark(#953820,#ffab98);" +
        "border-radius:12px; background:Canvas; color:CanvasText;" +
        "font:14px/1.5 system-ui; box-shadow:0 4px 16px #0004;" +
        "pointer-events:auto";
      card.append(message, dismiss);
      columnIn(layerOf(root)).append(card);
      // A view without a size of its own can leave the page too, so this
      // watches each tree that holds the view and not the view's size.
      for (let at: Element | undefined = root; at;) {
        const tree = at.getRootNode();
        removal.observe(tree, { childList: true, subtree: true });
        at = tree instanceof ShadowRoot ? tree.host : undefined;
      }
    },
  };
}

/** Returns the element with the keyboard focus, also in a shadow tree. */
function focusedElement() {
  let at = document.activeElement;
  while (at?.shadowRoot?.activeElement) at = at.shadowRoot.activeElement;
  return at;
}

/**
 * Returns the element that holds the messages of the view in `root`. An open
 * modal dialog, popover or fullscreen element covers the rest of the page, so
 * a view that is drawn inside one has its messages there.
 */
function layerOf(root: Element): Element {
  for (let at: Element | null = root; at;) {
    if (at.matches(":is(dialog:modal, :popover-open, :fullscreen)")) return at;
    const tree = at.getRootNode();
    at = at.assignedSlot ?? at.parentElement ??
      (tree instanceof ShadowRoot ? tree.host : null);
  }
  return document.body;
}

/** Returns the column of messages in `layer`, adding it when there is none. */
function columnIn(layer: Element) {
  const existing = layer.querySelector<HTMLElement>(
    ":scope > ." + columnClass,
  );
  if (existing) return existing;
  const column = document.createElement("div");
  column.className = columnClass;
  // A page that keeps a bar at its top reserves the bar's height as scroll
  // padding. The messages start below it.
  const { scrollPaddingTop } = getComputedStyle(document.documentElement);
  const bar = scrollPaddingTop === "auto" ? "0px" : scrollPaddingTop;
  const top = `max(12px,env(safe-area-inset-top,0px),${bar})`;
  // The column is above any `z-index` that a pattern's style may set. It is
  // not in the top layer itself, because a message can hold a pattern's text
  // and must not cover a review dialog.
  column.style.cssText = "all:initial; color-scheme:inherit;" +
    `position:fixed; z-index:2000; top:${top}; inset-inline:0;` +
    `box-sizing:border-box; max-height:calc(100dvh - ${top});` +
    "padding:0 12px 20px; overflow-y:auto; display:flex;" +
    "flex-direction:column; align-items:center; gap:8px; pointer-events:none";
  layer.append(column);
  return column;
}
