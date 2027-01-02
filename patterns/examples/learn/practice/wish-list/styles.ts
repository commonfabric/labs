/** The look of the page: paper notes with a strip of tape. */

/**
 * A light color that works on white and on black paper. Each sticker has its
 * own.
 */
function tint(sticker: string): string {
  switch (sticker) {
    case "🧸":
      return "rgb(214 140 69 / 0.2)";
    case "📚":
      return "rgb(74 144 217 / 0.2)";
    case "🎨":
      return "rgb(214 92 160 / 0.2)";
    case "⚽":
      return "rgb(79 170 92 / 0.2)";
    case "🚲":
      return "rgb(38 172 176 / 0.2)";
    case "🎮":
      return "rgb(135 104 214 / 0.2)";
    case "👕":
      return "rgb(232 112 90 / 0.2)";
    default:
      return "rgb(240 186 50 / 0.24)";
  }
}

export const page =
  "display:grid;grid-template-columns:minmax(0, 1fr);gap:1.75rem;box-sizing:border-box;width:100%;max-width:58rem;margin:0 auto;padding:1rem 1rem 3rem";
export const stack = "display:grid;gap:0.75rem;min-width:0";
export const row = "display:flex;flex-wrap:wrap;align-items:center;gap:0.5rem";
export const right = "display:flex;justify-content:flex-end";

/** The place of a button and, on the other side, of the one that undoes it. */
export function side(other: boolean): string {
  return `display:flex;justify-content:${other ? "flex-end" : "flex-start"}`;
}

export const heading = "margin:0;font-size:1.25rem;font-weight:700";
export const quiet =
  "margin:0;color:var(--cf-theme-color-text-muted);overflow-wrap:anywhere";
export const notes =
  "display:grid;grid-template-columns:repeat(auto-fill, minmax(16rem, 1fr));gap:1.5rem 1.25rem;align-items:start;padding-top:0.5rem";

export function note(sticker: string, crossed: boolean): string {
  const turn = sticker === "📚" || sticker === "🚲" || sticker === "👕"
    ? "0.7"
    : "-0.7";
  return `position:relative;display:grid;gap:0.625rem;min-width:0;padding:1.5rem 1rem 1rem;border-radius:3px;box-shadow:0 2px 8px #0003;background-color:${
    tint(sticker)
  };transform:rotate(${turn}deg);opacity:${crossed ? "0.7" : "1"}`;
}

export const tape =
  "position:absolute;top:-0.5rem;left:50%;width:5rem;height:1.1rem;transform:translateX(-50%) rotate(-2deg);background-color:rgb(150 150 150 / 0.35)";

export const big = "flex:none;font-size:2.5rem;line-height:1";

export function wishTitle(crossed: boolean): string {
  return `margin:0;min-width:0;font-size:1.25rem;line-height:1.25;overflow-wrap:anywhere;text-decoration:${
    crossed ? "line-through" : "none"
  }`;
}

/** What only the people who give can see, as a parcel tag under the wish. */
export const tag =
  "display:grid;gap:0.5rem;min-width:0;padding:0.75rem;border:2px dashed var(--cf-theme-color-primary);border-radius:0.75rem;background-color:var(--cf-theme-color-surface)";

/** A button in a row that also shows a promise, where a `cf-button` is refused. */
export function small(pressed: boolean): string {
  const ink = pressed
    ? "background-color:var(--cf-theme-color-primary);color:var(--cf-theme-color-primary-foreground)"
    : "background-color:transparent;color:var(--cf-theme-color-primary)";
  return `min-height:2.25rem;padding:0.25rem 0.75rem;border:2px solid var(--cf-theme-color-primary);border-radius:999px;font-family:inherit;font-size:0.875rem;font-weight:600;cursor:pointer;${ink}`;
}

/** The same button while there is nothing to take back. */
export function faint(nothing: boolean): string {
  return `${small(false)};opacity:${nothing ? "0.5" : "1"}`;
}

/** The sheet with the sentence "I wish for …". */
export const sheet =
  "display:grid;gap:1rem;min-width:0;padding:1.25rem;border-radius:1rem;border:3px solid var(--cf-theme-color-primary);background-color:var(--cf-theme-color-surface)";
export const line =
  "box-sizing:border-box;width:100%;min-width:0;padding:0.375rem 0.25rem;border:0;border-bottom:3px dotted var(--cf-theme-color-primary);border-radius:0;background:transparent;color:inherit;font-family:inherit;font-size:1.25rem";

export function choice(pressed: boolean): string {
  return `min-width:3rem;min-height:3rem;padding:0.25rem;border:3px solid ${
    pressed ? "var(--cf-theme-color-primary)" : "transparent"
  };border-radius:0.75rem;background-color:${
    pressed ? "var(--cf-theme-color-accent-soft)" : "transparent"
  };color:inherit;font-size:1.5rem;line-height:1;cursor:pointer`;
}

export const submit =
  "padding:0.75rem 1.25rem;border:0;border-radius:999px;background-color:var(--cf-theme-color-primary);color:var(--cf-theme-color-primary-foreground);font-family:inherit;font-size:1rem;font-weight:700;cursor:pointer";
