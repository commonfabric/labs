/** The shell's space picker, current title and per-space tools. */

import { action, element } from "./controls.ts";
import type { RowLocation } from "./location.ts";
import { appearanceControl } from "./theme.ts";

const paths = {
  chevron: "m6 9 6 6 6-6",
  members:
    "M15 20v-1a5 5 0 0 0-5-5H7a5 5 0 0 0-5 5v1 M12 7.5a3.5 3.5 0 1 1-7 0 3.5 3.5 0 1 1 7 0 M16 4.5a3.5 3.5 0 0 1 0 6.5 M17 14a5 5 0 0 1 5 5v1",
  history: "M3 5v5h5 M3.5 10a9 9 0 1 1 2 8 M12 7v5l3 2",
  inspector:
    "M9 4H5a1 1 0 0 0-1 1v4 M15 4h4a1 1 0 0 1 1 1v4 M4 15v4a1 1 0 0 0 1 1h4 M15 20h4a1 1 0 0 0 1-1v-4 M8 8l5 11 1.5-4.5L19 13z",
  house: "m3 10 9-7 9 7v10H3z M9 20v-7h6v7",
  plus: "M12 5v14 M5 12h14",
};

function icon(name: keyof typeof paths) {
  const ns = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(ns, "svg");
  svg.setAttribute("viewBox", "0 0 24 24");
  svg.setAttribute("aria-hidden", "true");
  const path = document.createElementNS(ns, "path");
  path.setAttribute("d", paths[name]);
  svg.append(path);
  return svg;
}

/** The four shapes of the Common Fabric mark. */
export function brandMark() {
  const mark = element("span");
  mark.setAttribute("aria-hidden", "true");
  mark.innerHTML =
    `<svg width="28" height="28" viewBox="0 0 32 32" fill="white">
    <rect width="32" height="32" rx="7" fill="#12685c"/>
    <circle cx="9.5" cy="9.5" r="4"/>
    <path d="M18 6h9l-4.5 8z" stroke="white" stroke-linejoin="round"/>
    <rect x="6" y="19" width="7.5" height="7.5" rx="1.8"/>
    <path d="m22.5 17 1.7 3.4 3.8-.5-2.1 3.1 2.1 3.2-3.8-.6-1.7 3.4-1.7-3.4-3.8.6 2.1-3.2-2.1-3.1 3.8.5z"/>
  </svg>`;
  return mark;
}

/** Keeps the pattern title inside its space link, separate from shell actions. */
export function spaceNavigation(
  panel: RowLocation["panel"],
  personal: boolean,
  home: string,
  create: () => Promise<void>,
  href: (panel?: RowLocation["panel"]) => string,
) {
  const nav = element("nav");
  nav.setAttribute("aria-label", "Space navigation");
  const menu = element("aside");
  menu.popover = "auto";
  menu.setAttribute("aria-label", "My Spaces");
  const picker = element("button");
  picker.title = "My Spaces";
  picker.setAttribute("aria-label", picker.title);
  picker.popoverTargetElement = menu;
  picker.append(brandMark(), icon("chevron"));

  const space = element("a");
  space.href = href();
  const name = element("span", personal ? "Personal space" : "Space");
  const title = element("bdi");
  space.append(name, title);
  if (!panel) space.setAttribute("aria-current", "page");
  nav.append(picker, space);
  const historyLink = element("a");
  for (const tool of ["members", "history", "inspector"] as const) {
    const link = tool === "history" ? historyLink : element("a");
    link.href = href(tool);
    link.title = tool[0].toUpperCase() + tool.slice(1);
    link.setAttribute("aria-label", link.title);
    if (panel === tool) link.setAttribute("aria-current", "page");
    link.append(icon(tool), element("span", link.title));
    nav.append(link);
  }
  const personalLink = element("a");
  const personalTitle = element("span", "Personal space");
  personalLink.href = home;
  personalLink.append(icon("house"), personalTitle);
  if (personal) personalLink.setAttribute("aria-current", "location");
  const list = element("div");
  const identities = element("div");
  menu.append(element("h2", "My Spaces"), personalLink);
  action(menu, "Create a space", create).prepend(icon("plus"));
  menu.append(list, identities, appearanceControl());
  return {
    nav,
    menu,
    title,
    list,
    identities,
    historyLink,
    personalLink,
    personalTitle,
  };
}

/** Shell styles stay outside the pattern's controls and embedded hosts. */
export const shellStyles = `
.row-shell {
  display:flex; flex-direction:column;
  font:16px/1.6 system-ui; overflow-wrap:anywhere;
  &, > [role=status] { &:has(~ .row-interruption) { display:none } }
  > main, > header, > section {
    width:100%; max-width:64rem; margin-inline:auto; padding-inline:clamp(12px, 3vw, 32px)
  }
  > main {
    flex:1 0 auto; display:flex; flex-direction:column; min-height:0;
    padding-block:24px 48px
  }
  > main:not(.row-panel):has(
    > cf-theme > cf-iframe,
    > cf-theme > cf-theme > cf-iframe,
    > cf-theme > :where(cf-vstack, div:only-child) > cf-iframe,
    > cf-theme > cf-theme > :where(cf-vstack, div:only-child) > cf-iframe
  ) {
    padding-block:12px
  }
  > main:not(.row-panel):not(:has(> :not(cf-theme))):has(
    > cf-theme:only-of-type > :is(cf-iframe, cf-screen):only-child,
    > cf-theme:only-of-type > cf-theme:only-child > :is(cf-iframe, cf-screen):only-child
  ) {
    max-width:none; padding:0; flex:1 0 0; min-height:min(32rem, calc(100dvh - 58px));
  }
  > main:not(.row-panel) {
    & :where(cf-iframe) { min-height:min(28rem, 65dvh) }
    & > cf-theme > :where(cf-vstack, div:only-child):not([data-cf-sized]):has(> cf-iframe),
    & > cf-theme > cf-theme > :where(cf-vstack, div:only-child):not([data-cf-sized]):has(> cf-iframe) {
      flex:1 0 auto; display:flex; flex-direction:column; min-height:0
    }
    & > cf-theme > cf-iframe,
    & > cf-theme > cf-theme > cf-iframe,
    & > cf-theme > :where(cf-vstack, div:only-child):not([data-cf-sized]) > cf-iframe,
    & > cf-theme > cf-theme > :where(cf-vstack, div:only-child):not([data-cf-sized]) > cf-iframe {
      flex:1 0 0; min-height:max(min(28rem, 65dvh), calc(100dvh - 11rem))
    }
    & [data-cf-sized]:has(> cf-iframe) {
      display:flex; flex-direction:column; min-height:0
    }
    & [data-cf-sized] > cf-iframe { flex:1 1 0; min-height:0 }
  }
  > main:not(.row-panel):not(:has(> :not(cf-theme))) {
    & > cf-theme:only-of-type > :is(cf-iframe, cf-screen):only-child,
    & > cf-theme:only-of-type > cf-theme:only-child > :is(cf-iframe, cf-screen):only-child {
      flex:1 1 0; min-height:0
    }
  }
  > [role=status] {
    position:fixed; inset:auto 0 16px; z-index:4; box-sizing:border-box;
    width:fit-content; max-width:calc(100vw - 24px); margin:0 auto; padding:8px 14px;
    color:var(--font-color); background:var(--shell-surface);
    border:1px solid var(--shell-divider); border-radius:8px; font:14px/1.5 system-ui;
    &:empty { padding:0; border:0 }
  }
  > :where(nav, aside, section, .row-messages, .row-panel, [role=status]) {
    color:var(--font-color); font:14px/1.5 system-ui;
    & a { color:inherit; text-decoration:none }
    & button, & input, & select, & textarea {
      box-sizing:border-box; max-width:100%; color:inherit; font:inherit;
      background:var(--shell-surface); border:1px solid var(--shell-divider); border-radius:8px;
      padding:7px 11px; margin:4px 4px 4px 0
    }
    & button { cursor:pointer; font-weight:550 }
    & button:disabled { opacity:.55; cursor:default }
    & :focus-visible { outline:2px solid var(--shell-accent); outline-offset:2px }
    & button:enabled:hover, & a:hover { background:var(--shell-surface-hover) }
    & output:not(:empty) { display:block; margin:6px 0; color:var(--shell-danger) }
    & pre { white-space:pre-wrap; font-size:13px }
  }
  > nav {
    flex:none; display:flex; align-items:center; gap:4px; min-height:58px;
    padding:0 clamp(12px, 2vw, 32px); background:var(--shell-surface);
    position:sticky; top:0; z-index:3; border-bottom:1px solid var(--shell-divider);
    & button, & a {
      display:flex; flex:none; align-items:center; justify-content:center;
      gap:7px; margin:0; padding:0 11px; min-height:36px; border:none;
      border-radius:8px; font-size:13px; font-weight:520; color:var(--shell-text-muted)
    }
    & button { background:transparent; padding:6px; gap:5px }
    & a:first-of-type { min-width:0; flex:0 1 auto; margin-right:auto }
    & a:first-of-type span { display:flex; align-items:center; gap:10px }
    & a:has(bdi:not(:empty)) span::after { content:"/"; color:#a5b4b1 }
    & bdi { overflow:hidden; text-overflow:ellipsis; white-space:nowrap;
      font-size:14px; font-weight:600; color:var(--font-color) }
    & bdi:empty { display:none }
    & a:not(:first-of-type):is([aria-current],[aria-expanded=true]) { color:var(--shell-accent); background:var(--shell-highlight) }
    & a:hover { color:var(--font-color) }
  }
  > .row-messages {
    flex:none; display:flex; align-items:flex-start; gap:12px;
    position:sticky; top:58px; z-index:2; padding:10px clamp(12px, 3vw, 32px);
    color:var(--shell-danger); background:var(--shell-surface);
    border-bottom:1px solid var(--shell-divider);
    & > [role=alert] { flex:1; min-width:0; max-height:30dvh; overflow:auto }
    & p + p { margin-top:6px }
    & > button { flex:none; margin:0; padding:2px 10px }
  }
  > :is(nav,aside) svg { display:block }
  > :is(nav,aside) :is(button,a) > svg {
    width:17px; flex:none; fill:none; stroke:currentColor;
    stroke-width:1.7; stroke-linecap:round; stroke-linejoin:round
  }
  > nav button > svg { width:14px }
  > aside {
    position:fixed; inset:53px auto auto clamp(12px, 2vw, 32px);
    box-sizing:border-box; width:min(23rem,100vw - 24px); max-height:calc(100dvh - 70px);
    margin:0; padding:8px; border:1px solid var(--shell-divider); border-radius:14px;
    background:var(--shell-surface); box-shadow:0 14px 46px #1025221a,0 2px 6px #1025220a;
    & h2 { margin:6px 10px; font-size:12px; color:var(--shell-text-muted); font-weight:550 }
    & a, & > button { display:flex; gap:10px; align-items:center; border:0;
      border-radius:8px; padding:10px; font-weight:550; margin:0 }
    & > button { width:100%; color:var(--shell-accent) }
    & > div:not(:empty) { border-top:1px solid var(--shell-divider); margin-top:4px; padding-top:4px }
    & p { display:grid; grid-template-columns:1fr auto; align-items:center;
      margin:3px 0; padding-right:5px; border-radius:8px }
    & p:has([aria-current]) { background:var(--shell-highlight); color:var(--shell-accent) }
    & p a { display:block; font-size:13px; padding:0; white-space:nowrap;
      overflow:hidden; text-overflow:ellipsis }
    & p a:hover { text-decoration:underline; background:transparent }
    & p span { min-width:0; padding:8px 10px }
    & small { display:block; font-size:12px; font-weight:400; color:var(--shell-text-muted) }
    & p button { border:0; background:transparent; font-size:12px; color:var(--shell-text-muted) }
    & p button:enabled:hover { color:var(--shell-danger); background:light-dark(#ffede9,#452820) }
    & > label {
      display:flex; align-items:center; justify-content:space-between;
      margin-top:6px; padding:8px 10px 0; border-top:1px solid var(--shell-divider);
      font-size:13px; font-weight:500
    }
    & > label select { margin:0; cursor:pointer }
    & p output { grid-column:1/-1; padding-inline:10px }
  }
  > header {
    position:fixed; z-index:2; inset:auto 0 max(12px,env(safe-area-inset-bottom));
    max-width:44rem; max-height:48dvh; overflow:auto; padding:0;
    width:calc(100% - 24px); border-radius:18px;
    box-shadow:0 8px 36px #0f172a28,0 2px 6px #0f172a12
  }
  &:has(> header:not([hidden]) > :not([hidden])) > main {
    margin-bottom:calc(var(--history-space, 14rem) + 12px + max(12px,env(safe-area-inset-bottom)))
  }
  > section { padding-block:16px }
  > section:empty, > section:has(> section:only-child:empty) { display:none }
  > .row-panel {
    & h2 { margin:24px 0 14px; font-size:21px; letter-spacing:-.025em }
    & p { margin:8px 0 }
    & .history-output ol { list-style:none; padding:0 }
    & .history-output span { display:block; white-space:pre-wrap; line-height:2 }
    & .member, & .grant, & .invite {
      display:flex; align-items:center; flex-wrap:wrap; gap:8px
    }
    & .member { border-bottom:1px solid var(--shell-divider); padding-bottom:12px }
    & .member span { flex:1; min-width:10rem }
    & .member button { color:var(--shell-danger) }
    & .grant { padding-top:8px }
    & .grant input { flex:1 1 18rem }
    & .grant button { background:var(--shell-action); color:white; border-color:transparent }
    & .grant button:enabled:hover { background:#0c574d }
    & .invite label { flex:1 1 12rem; font-weight:550; font-size:13px }
    & .invite input { display:block; width:100%; font:14px/1.5 system-ui }
    & .invite + .invite { margin-top:16px }
    & :is(.grant,.invite,.member) :is(input,select,button) { margin:0; min-height:40px }
    & .invite label input { margin-top:6px }
    & :is(.grant,.invite,.member) output:empty { display:none }
    & :is(.grant,.invite,.member) output:not(:empty) { flex-basis:100% }
    & input[readonly] { width:100%; margin-top:12px }
    & details { padding:12px 0; border-bottom:1px solid var(--shell-divider) }
    & summary { cursor:pointer; font-weight:550 }
  }
  @media (max-width:700px) {
    > nav { gap:0; min-height:54px }
    > .row-messages { top:54px }
    > nav a { padding:0 10px; min-height:40px }
    > nav a:not(:first-of-type) span, > nav a:has(bdi:not(:empty)) span { display:none }
    > nav a > svg { width:19px }
    > main { padding-block:16px 32px }
    > main:not(.row-panel):not(:has(> :not(cf-theme))):has(
      > cf-theme:only-of-type > :is(cf-iframe, cf-screen):only-child,
      > cf-theme:only-of-type > cf-theme:only-child > :is(cf-iframe, cf-screen):only-child
    ) { padding:0; min-height:min(32rem, calc(100dvh - 54px)) }
    > .row-panel .grant select { flex:1 }
    > .row-panel .invite button { width:100% }
  }
}
`;
