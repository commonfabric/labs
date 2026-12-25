/** Appearance of the standalone shell and the patterns it displays. */

import { GUEST_BASE_SHEET } from "../../../ui/src/v2/components/cf-theme/guest-base-sheet.ts";
import { element } from "./controls.ts";

const preference = "cf-theme-preference";

/** Installs page defaults before sign-in, including on a verified build update. */
export function installTheme() {
  try {
    const saved = localStorage.getItem(preference);
    if (saved === "light" || saved === "dark") {
      document.documentElement.dataset.theme = saved;
    }
  } catch {
    // A page without storage follows the system.
  }
  const style = element("style", pageStyles);
  style.id = "row-theme";
  document.getElementById(style.id)?.remove();
  document.head.append(style);
  // Let the stylesheet take over from the initial page's inline scheme.
  document.documentElement.style.removeProperty("color-scheme");
}

/** A system preference leaves both CSS and cf-theme following the device. */
export function appearanceControl() {
  const label = element("label", "Appearance");
  const select = element("select");
  for (
    const [value, name] of [
      ["auto", "System"],
      ["light", "Light"],
      ["dark", "Dark"],
    ]
  ) {
    const option = element("option", name);
    option.value = value;
    select.append(option);
  }
  const root = document.documentElement;
  select.value = root.dataset.theme ?? "auto";
  select.onchange = () => {
    const choice = select.value;
    if (choice === "auto") delete root.dataset.theme;
    else root.dataset.theme = choice;
    try {
      if (choice === "auto") localStorage.removeItem(preference);
      else localStorage.setItem(preference, choice);
    } catch {
      // The selection still applies to this page.
    }
    document.dispatchEvent(
      new CustomEvent("theme-preference-changed", { detail: choice }),
    );
  };
  label.append(select);
  return label;
}

const pageStyles = `
:root {
  color-scheme:light dark;
  --font-primary:"JetBrains Mono",ui-monospace,monospace;
  --font-color:light-dark(#000,#e2e8f0);
  --bg-primary:light-dark(#f3f3f3,#0f172a);
  --bg-secondary:light-dark(#f9fafb,#1e293b);
  --border-color:light-dark(#000,#475569);
  --border-width:2px;
  --dot-color:light-dark(#ccc,#1e293b);
  --dot-size:1px;
  --dot-spacing:10px;
  --padding-desktop:15px;
  --padding-mobile:5px;
  --shell-surface:light-dark(white,#1e293b);
  --shell-surface-hover:light-dark(#0000000a,#ffffff0f);
  --shell-text-muted:light-dark(#59696c,#a6b6ca);
  --shell-divider:light-dark(#e1e3e8,#334155);
  --shell-highlight:light-dark(#f0f4ff,#263348);
  --shell-overlay-bg:light-dark(#0d121880,#0009);
  --shell-accent:light-dark(#12685c,#85e1ce);
  --shell-action:light-dark(#12685c,#11685e);
  --shell-danger:light-dark(#953820,#ffab98);
  font:1rem/1.5 system-ui,sans-serif;
  text-rendering:optimizeLegibility;
  -webkit-font-smoothing:antialiased;
  -moz-osx-font-smoothing:grayscale;
  scroll-padding-top:64px;
}
:root[data-theme=light] { color-scheme:light }
:root[data-theme=dark] { color-scheme:dark }
body {
  margin:0; color:var(--font-color); overscroll-behavior:none;
  background:var(--bg-primary) radial-gradient(var(--dot-color) var(--dot-size),transparent var(--dot-size))
    0 0 / var(--dot-spacing) var(--dot-spacing);
}
@layer reset {
  *, *::before, *::after { box-sizing:border-box }
  :where(.row-shell, .row-shell *) { margin:0 }
}
.row-shell { min-height:100dvh; background:var(--shell-surface) }
.row-shell > main { isolation:isolate }
/* The shell's own messages. The page before them can fill the window, and no
   layer of the view may cover them. */
.row-shell ~ .row-messages {
  position:sticky; bottom:0; z-index:5; display:flex; align-items:flex-start; gap:12px;
  padding:10px clamp(12px, 3vw, 32px); font:14px/1.5 system-ui; overflow-wrap:anywhere;
  color:var(--shell-danger); background:var(--shell-surface);
  border-top:1px solid var(--shell-divider);
  & > [role=alert] { flex:1; min-width:0; max-height:30dvh; overflow:auto }
  & p { margin:0 }
  & p + p { margin-top:6px }
  & > button {
    display:block; flex:none; padding:2px 10px; cursor:pointer; font:inherit;
    color:var(--font-color); background:transparent;
    border:1px solid var(--shell-divider); border-radius:8px;
  }
}
/* Without a page, the messages are all that the window shows. */
.row-messages > button { display:none }
.row-shell > main > cf-theme {
  color:var(--cf-theme-color-text);
  font-size:var(--cf-theme-font-size);
  line-height:1.5;
}
@scope (.row-shell > main > cf-theme) {
  ${GUEST_BASE_SHEET}
  @layer cf-guest-base {
    h1, h2, h3, h4, h5, h6 { color:inherit; font-family:inherit }
    button:enabled[aria-pressed=true] {
      color:var(--cf-theme-color-primary-foreground);
      background:var(--cf-theme-color-primary);
      border-color:transparent;
    }
  }
}
`;
