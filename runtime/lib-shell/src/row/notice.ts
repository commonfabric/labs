/**
 * Shows messages about the views of a page at the top of its window, where a
 * person sees them at any scroll position.
 */

/** Class of the column that holds the messages of every view on the page. */
const columnClass = "cf-notices";

/** The message a view has for the person using it. */
export interface Notice {
  /** Shows `text` in place of an earlier message of this notice. */
  show(text: string): void;

  /** Removes the message, if there is one. */
  hide(): void;
}

/**
 * Returns a notice with no message yet. Messages of several notices stack
 * without covering each other. A screen reader announces each one as it
 * appears, and the person can dismiss it.
 */
export function pageNotice(): Notice {
  let card: HTMLElement | undefined;
  const hide = () => {
    const column = card?.parentElement;
    card?.remove();
    card = undefined;
    if (!column?.childElementCount) column?.remove();
  };
  return {
    hide,
    show(text) {
      hide();
      // Inserting a new alert announces a repeated message again.
      const message = document.createElement("p");
      message.setAttribute("role", "alert");
      message.textContent = text;
      message.style.cssText = "flex:1; min-width:0; margin:0;" +
        "max-height:40dvh; overflow:auto; overflow-wrap:anywhere";
      const dismiss = document.createElement("button");
      dismiss.type = "button";
      dismiss.textContent = "Dismiss";
      dismiss.style.cssText = "flex:none; margin:0; padding:6px 12px;" +
        "border:1px solid; border-radius:8px; background:transparent;" +
        "color:inherit; font:inherit; cursor:pointer";
      dismiss.onclick = hide;
      card = document.createElement("div");
      // The system colors keep the text readable in either color scheme.
      card.style.cssText = "display:flex; align-items:center; gap:12px;" +
        "box-sizing:border-box; max-width:min(36rem,100%); padding:10px 12px;" +
        "border:1px solid; border-inline-start:4px solid" +
        " light-dark(#953820,#ffab98); border-radius:12px;" +
        "background:Canvas; color:CanvasText; font:14px/1.5 system-ui;" +
        "box-shadow:0 8px 36px #0004; pointer-events:auto";
      card.append(message, dismiss);
      column().append(card);
    },
  };
}

/** Returns the page's column of messages, adding it when there is none. */
function column() {
  const existing = document.querySelector<HTMLElement>(
    "body > ." + columnClass,
  );
  if (existing) return existing;
  const element = document.createElement("div");
  element.className = columnClass;
  // A page that keeps a bar at its top reserves the bar's height as scroll
  // padding. The messages start below it.
  const { scrollPaddingTop } = getComputedStyle(document.documentElement);
  const bar = scrollPaddingTop === "auto" ? "0px" : scrollPaddingTop;
  // The column is above everything a pattern can draw, whose own `z-index`
  // is at most 1000. It stays out of the top layer, because a message can
  // hold a pattern's text and must not cover a review dialog.
  element.style.cssText = "position:fixed; z-index:2000;" +
    `top:max(12px,env(safe-area-inset-top,0px),${bar}); inset-inline:12px;` +
    "display:flex; flex-direction:column; align-items:center; gap:8px;" +
    "pointer-events:none";
  document.body.append(element);
  return element;
}
