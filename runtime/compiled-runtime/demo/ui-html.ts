/**
 * Self-contained, zero-CDN, pattern-agnostic browser shell for
 * `@commonfabric/compiled-runtime`: dynamically mounts spaces and identities
 * from `/api/bootstrap`, evaluates declarative `UiNode` / `UiValueExpr` /
 * `UiCondExpr` / `UiActionSpec` trees into real DOM elements with focus-safe
 * reconciliation, streams live WebSocket surface updates, and provides an
 * interactive `.tsx` `PlanBundle` compiler and telemetry inspector.
 */

const DEMO_STYLES = `
/*
** Theme tokens and base reset
*/

:root {
  color-scheme: light;
  --cf-bg: #f3f5f8;
  --cf-surface: #ffffff;
  --cf-surface-subtle: #f8fafc;
  --cf-surface-active: #eff6ff;
  --cf-border: #d1d5db;
  --cf-border-soft: #e5e7eb;
  --cf-fg: #0f172a;
  --cf-muted: #64748b;
  --cf-primary: #2563eb;
  --cf-primary-hover: #1d4ed8;
  --cf-primary-fg: #ffffff;
  --cf-secondary: #e2e8f0;
  --cf-secondary-fg: #0f172a;
  --cf-ok: #15803d;
  --cf-ok-bg: #dcfce7;
  --cf-ok-border: #86efac;
  --cf-warn: #b45309;
  --cf-warn-bg: #fef3c7;
  --cf-warn-border: #fcd34d;
  --cf-err: #b91c1c;
  --cf-err-bg: #fee2e2;
  --cf-err-border: #fca5a5;
  --cf-info: #0369a1;
  --cf-info-bg: #e0f2fe;
  --cf-info-border: #7dd3fc;
  --cf-radius: 10px;
  --cf-radius-sm: 7px;
  --cf-mono: ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace;
  --cf-sans: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif;
  --cf-theme-font-family: var(--cf-sans);
  --cf-theme-mono-font-family: var(--cf-mono);
  --cf-theme-font-mono: var(--cf-mono);
  --cf-theme-font-size: 1rem;
  --cf-theme-border-radius: 0.5rem;
  --cf-theme-border-radius-sm: 7px;
  --cf-theme-border-radius-full: 9999px;
  --cf-theme-animation-duration: 150ms;
  --cf-theme-color-primary: #2563eb;
  --cf-theme-color-primary-foreground: #ffffff;
  --cf-theme-color-primary-text: #ffffff;
  --cf-theme-color-primary-pressed: #1d4ed8;
  --cf-theme-color-primary-soft: rgba(37, 99, 235, 0.18);
  --cf-theme-color-primary-subtle: rgba(37, 99, 235, 0.10);
  --cf-theme-color-primary-light: #e0ebff;
  --cf-theme-color-secondary: #f1f5f9;
  --cf-theme-color-secondary-foreground: #0f172a;
  --cf-theme-color-secondary-text: #0f172a;
  --cf-theme-color-accent: #4f46e5;
  --cf-theme-color-accent-foreground: #ffffff;
  --cf-theme-color-accent-text: #ffffff;
  --cf-theme-color-accent-pressed: #4338ca;
  --cf-theme-color-accent-soft: rgba(79, 70, 229, 0.18);
  --cf-theme-color-accent-subtle: rgba(79, 70, 229, 0.10);
  --cf-theme-color-brand: #7c3aed;
  --cf-theme-color-brand-foreground: #ffffff;
  --cf-theme-color-error: #dc2626;
  --cf-theme-color-error-foreground: #ffffff;
  --cf-theme-color-error-surface: #fef2f2;
  --cf-theme-color-error-light: #fee2e2;
  --cf-theme-color-danger: #dc2626;
  --cf-theme-color-danger-text: #ffffff;
  --cf-theme-color-danger-pressed: #b91c1c;
  --cf-theme-color-danger-soft: rgba(220, 38, 38, 0.18);
  --cf-theme-color-danger-subtle: rgba(220, 38, 38, 0.08);
  --cf-theme-color-success: #15803d;
  --cf-theme-color-success-foreground: #ffffff;
  --cf-theme-color-success-light: #dcfce7;
  --cf-theme-color-warning: #d97706;
  --cf-theme-color-warning-foreground: #ffffff;
  --cf-theme-color-background: #f8fafc;
  --cf-theme-color-surface: #ffffff;
  --cf-theme-color-surface-subtle: #f8fafc;
  --cf-theme-color-surface-hover: #f1f5f9;
  --cf-theme-color-surface-pressed: rgba(15, 23, 42, 0.08);
  --cf-theme-color-surface-tertiary: #e2e8f0;
  --cf-theme-color-surface-disabled: #e2e8f0;
  --cf-theme-color-surface-inverse: #0f172a;
  --cf-theme-color-muted: #e2e8f0;
  --cf-theme-color-text: #0f172a;
  --cf-theme-color-text-muted: #64748b;
  --cf-theme-color-text-secondary: #64748b;
  --cf-theme-color-text-tertiary: #94a3b8;
  --cf-theme-color-text-disabled: rgba(15, 23, 42, 0.35);
  --cf-theme-color-text-on-color-secondary: rgba(255, 255, 255, 0.7);
  --cf-theme-color-text-on-inverse: #ffffff;
  --cf-theme-color-text-pressed: #0f172a;
  --cf-theme-color-border: #cbd5e1;
  --cf-theme-color-border-muted: #e2e8f0;
  --cf-theme-color-status-info: #2563eb;
  --cf-theme-color-status-info-pressed: #1d4ed8;
  --cf-theme-color-status-info-soft: rgba(37, 99, 235, 0.18);
  --cf-theme-color-status-info-subtle: rgba(37, 99, 235, 0.10);
  --cf-theme-color-status-info-foreground: #ffffff;
  --cf-theme-color-status-success: #15803d;
  --cf-theme-color-status-success-pressed: #166534;
  --cf-theme-color-status-success-soft: rgba(21, 128, 61, 0.18);
  --cf-theme-color-status-success-subtle: rgba(21, 128, 61, 0.10);
  --cf-theme-color-status-success-foreground: #ffffff;
  --cf-theme-color-status-warning: #d97706;
  --cf-theme-color-status-warning-pressed: #b45309;
  --cf-theme-color-status-warning-soft: rgba(217, 119, 6, 0.18);
  --cf-theme-color-status-warning-subtle: rgba(217, 119, 6, 0.10);
  --cf-theme-color-status-warning-foreground: #ffffff;
  --cf-theme-color-status-error: #dc2626;
  --cf-theme-color-status-error-pressed: #b91c1c;
  --cf-theme-color-status-error-soft: rgba(220, 38, 38, 0.18);
  --cf-theme-color-status-error-subtle: rgba(220, 38, 38, 0.08);
  --cf-theme-color-status-error-foreground: #ffffff;
  --cf-theme-background: #f8fafc;
  --cf-theme-border: #cbd5e1;
  --cf-theme-border-muted: #e2e8f0;
  --cf-theme-error: #dc2626;
  --cf-theme-primary: #2563eb;
  --cf-theme-success: #15803d;
  --cf-theme-surface: #ffffff;
  --cf-theme-surface-hover: #f1f5f9;
  --cf-theme-text: #0f172a;
  --cf-theme-text-muted: #64748b;
  --cf-theme-spacing-xs: 0.25rem;
  --cf-theme-spacing-sm: 0.5rem;
  --cf-theme-spacing-md: 0.75rem;
  --cf-theme-spacing-lg: 1rem;
  --cf-theme-spacing-xl: 1.5rem;
  --cf-theme-spacing-tight: 0.25rem;
  --cf-theme-spacing-normal: 0.5rem;
  --cf-theme-spacing-relaxed: 0.75rem;
  --cf-theme-spacing-loose: 1rem;
  --cf-theme-spacing-padding-message: 0.875rem;
  --cf-theme-spacing-padding-code: 0.25rem;
  --cf-theme-spacing-padding-block: 0.5rem;
  --cf-theme-spacing: 0.5rem;
  --cf-theme-spacing-compact: 0.25rem;
  --cf-theme-padding: 0.5rem;
  --cf-spacing-0: 0px;
  --cf-spacing-1: 0.25rem;
  --cf-spacing-2: 0.5rem;
  --cf-spacing-3: 0.75rem;
  --cf-spacing-4: 1rem;
  --cf-spacing-5: 1.25rem;
  --cf-spacing-6: 1.5rem;
  --cf-spacing-8: 2rem;
  --cf-spacing-10: 2.5rem;
  --cf-spacing-12: 3rem;
  --cf-spacing-16: 4rem;
  --cf-spacing-20: 5rem;
  --cf-spacing-24: 6rem;
  --cf-spacing-xs: 0.125rem;
  --cf-spacing-sm: 0.25rem;
  --cf-spacing-md: 0.5rem;
  --cf-spacing-lg: 0.75rem;
  --cf-spacing-xl: 1rem;
  font-family: var(--cf-sans);
  font-size: 14px;
}

*, *::before, *::after {
  box-sizing: border-box;
}

[hidden] {
  display: none !important;
}

body {
  margin: 0;
  padding: 0.75rem;
  background: var(--cf-bg);
  color: var(--cf-fg);
  line-height: 1.48;
  -webkit-font-smoothing: antialiased;
}

/*
** Host chrome layout and telemetry strip
*/

.host-shell {
  max-width: 1380px;
  margin-inline: auto;
  display: flex;
  flex-direction: column;
  gap: 0.75rem;
}

.host-chrome {
  background: var(--cf-surface);
  border: 1px solid var(--cf-border-soft);
  border-radius: var(--cf-radius);
  padding: 0.8rem 1rem;
  display: flex;
  flex-direction: column;
  gap: 0.65rem;
  box-shadow: 0 1px 4px rgba(15, 23, 42, 0.05);
}

.chrome-top {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: 0.65rem;
}

.brand-title {
  margin: 0;
  font-size: 1.08rem;
  font-weight: 700;
  letter-spacing: -0.015em;
}

.brand-sub {
  font-size: 0.77rem;
  color: var(--cf-muted);
}

.chrome-controls {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 0.45rem;
}

.ctrl-label {
  display: inline-flex;
  align-items: center;
  gap: 0.3rem;
  font-size: 0.76rem;
  font-weight: 600;
  color: var(--cf-muted);
}

.ctrl-label select {
  padding: 0.24rem 0.48rem;
  font-size: 0.78rem;
}

.identity-bar {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 0.38rem;
}

.identity-btn {
  display: inline-flex;
  align-items: center;
  gap: 0.35rem;
  padding: 0.3rem 0.62rem;
  border-radius: 999px;
  border: 1px solid var(--cf-border);
  background: var(--cf-surface-subtle);
  color: var(--cf-fg);
  cursor: pointer;
  font-size: 0.8rem;
  font-weight: 600;
  transition: background-color 100ms ease, border-color 100ms ease;
}

.identity-btn:hover {
  border-color: #94a3b8;
}

.identity-btn.is-active {
  background: #0f172a;
  color: #ffffff;
  border-color: #0f172a;
}

.identity-btn.is-active .cf-pill {
  background: rgba(255, 255, 255, 0.16);
  color: #f8fafc;
  border-color: rgba(255, 255, 255, 0.28);
}

.space-tabs {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 0.42rem;
  border-top: 1px solid var(--cf-border-soft);
  padding-top: 0.55rem;
}

.space-tab-btn {
  display: inline-flex;
  align-items: center;
  gap: 0.4rem;
  padding: 0.44rem 0.8rem;
  border-radius: 8px;
  border: 1px solid var(--cf-border-soft);
  background: var(--cf-surface-subtle);
  color: var(--cf-fg);
  cursor: pointer;
  font-size: 0.84rem;
  font-weight: 600;
  transition: background-color 100ms ease, border-color 100ms ease;
}

.space-tab-btn:hover {
  border-color: var(--cf-border);
}

.space-tab-btn[aria-selected="true"] {
  background: var(--cf-primary);
  color: var(--cf-primary-fg);
  border-color: var(--cf-primary);
}

.space-tab-btn[aria-selected="true"] .tab-meta {
  background: rgba(255, 255, 255, 0.18);
  color: #ffffff;
}

.tab-meta {
  font-family: var(--cf-mono);
  font-size: 0.7rem;
  font-weight: 600;
  padding: 0.08rem 0.36rem;
  border-radius: 5px;
  background: var(--cf-secondary);
  color: var(--cf-muted);
}

.telemetry-strip {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 0.38rem;
  border-top: 1px solid var(--cf-border-soft);
  padding-top: 0.5rem;
  font-family: var(--cf-mono);
  font-size: 0.73rem;
  color: var(--cf-muted);
}

.telemetry-chip {
  display: inline-flex;
  align-items: center;
  gap: 0.25rem;
  background: var(--cf-surface-subtle);
  border: 1px solid var(--cf-border-soft);
  border-radius: 6px;
  padding: 0.15rem 0.45rem;
}

.telemetry-chip strong {
  color: var(--cf-fg);
}

/*
** Inspector drawer
*/

.inspector-drawer {
  background: var(--cf-surface);
  border: 1px solid var(--cf-border-soft);
  border-radius: var(--cf-radius);
  padding: 0.6rem 0.9rem;
}

.inspector-drawer > summary {
  cursor: pointer;
  font-weight: 600;
  font-size: 0.84rem;
  color: var(--cf-fg);
  user-select: none;
}

.inspector-body {
  margin-top: 0.75rem;
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: 0.85rem;
}

.inspector-pane {
  display: flex;
  flex-direction: column;
  gap: 0.5rem;
  min-width: 0;
}

.inspector-pre {
  margin: 0;
  padding: 0.65rem;
  border-radius: var(--cf-radius-sm);
  border: 1px solid var(--cf-border-soft);
  background: #0f172a;
  color: #e2e8f0;
  font-family: var(--cf-mono);
  font-size: 0.74rem;
  max-height: 340px;
  overflow: auto;
  white-space: pre-wrap;
  word-break: break-word;
}

.compiler-textarea {
  width: 100%;
  min-height: 185px;
  font-family: var(--cf-mono);
  font-size: 0.76rem;
  resize: vertical;
}

/*
** Semantic HTML defaults and cf-* declarative elements
*/

.surface-stage {
  background: var(--cf-surface);
  border: 1px solid var(--cf-border-soft);
  border-radius: var(--cf-radius);
  padding: 1rem;
  min-height: 320px;
}

cf-theme {
  display: contents;
}

cf-screen {
  display: flex;
  flex-direction: column;
  height: auto;
  min-height: 0;
  overflow: visible;
}

cf-screen::part(main) {
  gap: 0.85rem;
  overflow: visible;
}

cf-screen:not(:defined) {
  gap: 0.85rem;
}

cf-vstack,
cf-vgroup,
cf-hstack,
cf-hgroup,
cf-grid,
cf-card,
cf-markdown,
cf-input,
cf-textarea,
cf-select,
cf-submit-input,
cf-message-input {
  min-width: 0;
}

cf-markdown {
  display: block;
  max-width: 100%;
  font-size: 0.9rem;
  --cf-theme-color-surface: #f1f5f9;
}

/*
 * Neutralize the browser UA presentational hint for legacy HTML [align="..."],
 * which otherwise applies text-align: -webkit-center on <cf-hstack align="center">
 * and inherits across Shadow DOM into nested stacks, headings, and textareas.
 */
:is(cf-hstack, cf-vstack, cf-hgroup, cf-vgroup, cf-grid)[align],
cf-markdown,
cf-input,
cf-textarea,
cf-select {
  text-align: start;
}

:is(cf-hstack, cf-vstack)::part(stack) {
  width: 100%;
}

:is(cf-hstack, cf-hgroup) > :is(
  cf-input,
  cf-textarea,
  cf-select,
  cf-submit-input,
  cf-message-input
) {
  flex: 1 1 180px;
  width: auto;
}

cf-vstack:not(:defined),
cf-vgroup:not(:defined) {
  display: flex;
  flex-direction: column;
  gap: 0.75rem;
}

cf-hstack:not(:defined),
cf-hgroup:not(:defined) {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 0.5rem;
}

:is(cf-vstack, cf-vgroup, cf-hstack, cf-hgroup):not(:defined)[gap="0"] {
  gap: 0;
}

:is(cf-vstack, cf-vgroup, cf-hstack, cf-hgroup):not(:defined)[gap="1"] {
  gap: 0.25rem;
}

:is(cf-vstack, cf-vgroup, cf-hstack, cf-hgroup):not(:defined)[gap="2"] {
  gap: 0.5rem;
}

:is(cf-vstack, cf-vgroup, cf-hstack, cf-hgroup):not(:defined)[gap="3"] {
  gap: 0.75rem;
}

:is(cf-vstack, cf-vgroup, cf-hstack, cf-hgroup):not(:defined)[gap="4"] {
  gap: 1rem;
}

:is(cf-vstack, cf-vgroup, cf-hstack, cf-hgroup):not(:defined)[gap="6"] {
  gap: 1.5rem;
}

:is(cf-vstack, cf-vgroup, cf-hstack, cf-hgroup):not(:defined)[justify="between"] {
  justify-content: space-between;
}

cf-card:not(:defined) {
  display: block;
  background: var(--cf-theme-color-surface);
  border: 1px solid var(--cf-theme-color-border-muted);
  border-radius: var(--cf-theme-border-radius);
  padding: 0.9rem 1rem;
}

cf-card:not(:defined) > :not([slot]) + :not([slot]) {
  margin-top: 0.6rem;
}

cf-button {
  --cf-size-xs-height: 22px;
  --cf-size-xs-radius: 5px;
  --cf-size-xs-padding-h: 8px;
  --cf-size-xs-padding-v: 2px;
  --cf-size-xs-font-size: 11px;
  --cf-size-xs-line-height: 15px;
  --cf-size-sm-height: 28px;
  --cf-size-sm-radius: 6px;
  --cf-size-sm-padding-h: 10px;
  --cf-size-sm-padding-v: 4px;
  --cf-size-sm-font-size: 12px;
  --cf-size-md-padding-h: 12px;
  --cf-size-md-font-size: 13px;
}

cf-button:not(:defined) {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: 0.32rem;
  padding: 0.38rem 0.75rem;
  border-radius: var(--cf-theme-border-radius-sm);
  border: 1px solid var(--cf-theme-color-primary);
  background: var(--cf-theme-color-primary);
  color: var(--cf-theme-color-primary-text);
  font-size: 0.82rem;
  font-weight: 600;
  cursor: pointer;
}

cf-badge:not(:defined),
cf-chip:not(:defined),
cf-avatar:not(:defined),
cf-profile-badge:not(:defined) {
  display: inline-flex;
  align-items: center;
  gap: 0.35rem;
  padding: 0.14rem 0.52rem;
  border-radius: 999px;
  border: 1px solid var(--cf-theme-color-border-muted);
  background: var(--cf-theme-color-surface-subtle);
  font-size: 0.76rem;
  font-weight: 600;
}

cf-input:not(:defined),
cf-textarea:not(:defined),
cf-select:not(:defined) {
  display: block;
  width: 100%;
  min-height: 2.15rem;
  border: 1px solid var(--cf-theme-color-border);
  border-radius: var(--cf-theme-border-radius-sm);
  background: var(--cf-theme-color-surface);
  padding: 0.4rem 0.65rem;
}

/*
** Generic semantic multi-pane workspace shells inside mounted surfaces
*/

.surface-stage :is(div, section):has(> aside):has(> main) {
  display: grid;
  grid-template-columns: minmax(240px, 290px) minmax(0, 1fr);
  gap: 1rem;
  align-items: start;
}

.surface-stage :is(div, section):has(> aside ~ main ~ aside) {
  grid-template-columns: minmax(220px, 270px) minmax(0, 1fr) minmax(250px, 310px);
}

.surface-stage aside {
  min-width: 0;
  display: flex;
  flex-direction: column;
  gap: 0.75rem;
  background: var(--cf-surface-subtle);
  border: 1px solid var(--cf-border-soft);
  border-radius: var(--cf-radius);
  padding: 0.85rem;
}

.surface-stage main {
  min-width: 0;
  display: flex;
  flex-direction: column;
  gap: 0.85rem;
}

.surface-stage section {
  min-width: 0;
}

.surface-stage header,
.surface-stage footer {
  min-width: 0;
}

.surface-stage h1,
.surface-stage h2,
.surface-stage h3,
.surface-stage h4 {
  margin: 0 0 0.35rem 0;
  line-height: 1.25;
}

.surface-stage p {
  margin: 0 0 0.45rem 0;
}

.surface-stage p:last-child {
  margin-bottom: 0;
}

.surface-stage :is(cf-hstack, cf-hgroup, cf-vstack, cf-vgroup) > :is(
  h1,
  h2,
  h3,
  h4,
  p
) {
  margin: 0;
}

.surface-stage ul,
.surface-stage ol {
  margin: 0.25rem 0;
  padding-left: 1.25rem;
}

.surface-stage pre {
  margin: 0.35rem 0;
  padding: 0.6rem;
  border-radius: var(--cf-radius-sm);
  background: var(--cf-surface-subtle);
  border: 1px solid var(--cf-border-soft);
  font-family: var(--cf-mono);
  font-size: 0.8rem;
  overflow-x: auto;
  white-space: pre-wrap;
}

.surface-stage code {
  font-family: var(--cf-mono);
  font-size: 0.86em;
  background: var(--cf-surface-subtle);
  padding: 0.08rem 0.3rem;
  border-radius: 4px;
}

.surface-stage blockquote {
  margin: 0.3rem 0;
  padding: 0.3rem 0.65rem;
  border-left: 3px solid #93c5fd;
  background: var(--cf-surface-subtle);
  color: var(--cf-muted);
  border-radius: 0 6px 6px 0;
}

.surface-stage hr {
  border: 0;
  border-top: 1px solid var(--cf-border-soft);
  margin: 0.65rem 0;
}

.surface-stage table {
  width: 100%;
  border-collapse: collapse;
  font-size: 0.84rem;
}

.surface-stage th,
.surface-stage td {
  text-align: left;
  padding: 0.45rem 0.6rem;
  border-bottom: 1px solid var(--cf-border-soft);
}

.surface-stage th {
  font-weight: 600;
  color: var(--cf-muted);
  background: var(--cf-surface-subtle);
}

input,
textarea,
select,
.cf-input,
.cf-textarea,
.cf-select {
  font: inherit;
  color: var(--cf-fg);
  background: var(--cf-surface);
  border: 1px solid var(--cf-border);
  border-radius: var(--cf-radius-sm);
  padding: 0.4rem 0.65rem;
}

input:focus,
textarea:focus,
select:focus {
  outline: 2px solid rgba(37, 99, 235, 0.25);
  border-color: var(--cf-primary);
}

textarea,
.cf-textarea {
  min-height: 74px;
  resize: vertical;
}

input[type="checkbox"],
.cf-checkbox {
  width: 1rem;
  height: 1rem;
  padding: 0;
  accent-color: var(--cf-primary);
}

button,
.cf-btn {
  font: inherit;
  font-size: 0.82rem;
  font-weight: 600;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: 0.32rem;
  padding: 0.38rem 0.72rem;
  border-radius: var(--cf-radius-sm);
  border: 1px solid var(--cf-border);
  background: var(--cf-surface);
  color: var(--cf-fg);
  cursor: pointer;
  text-decoration: none;
  white-space: nowrap;
  transition: background-color 90ms ease, border-color 90ms ease;
}

button:hover,
.cf-btn:hover {
  background: var(--cf-surface-subtle);
}

button:disabled,
.cf-btn:disabled {
  opacity: 0.5;
  cursor: not-allowed;
}

/*
** Pattern-agnostic utility classes
*/

.cf-stack:not(cf-vstack):not(cf-hstack):not(cf-vgroup):not(cf-hgroup) {
  display: flex;
  flex-direction: column;
  gap: 0.65rem;
}

.cf-row:not(cf-vstack):not(cf-hstack):not(cf-vgroup):not(cf-hgroup) {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 0.5rem;
}

.cf-row-between:not(cf-vstack):not(cf-hstack):not(cf-vgroup):not(cf-hgroup) {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: 0.5rem;
}

.cf-split {
  display: grid;
  grid-template-columns: 300px minmax(0, 1fr);
  gap: 0.9rem;
  align-items: start;
}

.cf-grid-2 {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: 0.75rem;
}

.cf-grid-3 {
  display: grid;
  grid-template-columns: repeat(3, minmax(0, 1fr));
  gap: 0.75rem;
}

.cf-grow {
  flex: 1 1 200px;
  min-width: 0;
}

.cf-feed-scroll {
  max-height: 70vh;
  overflow-y: auto;
  padding-right: 0.25rem;
}

.cf-panel {
  background: var(--cf-surface-subtle);
  border: 1px solid var(--cf-border-soft);
  border-radius: var(--cf-radius);
  padding: 0.85rem;
}

.cf-card {
  background: var(--cf-surface);
  border: 1px solid var(--cf-border-soft);
  border-radius: var(--cf-radius);
  padding: 0.8rem 0.95rem;
}

.cf-card-interactive {
  cursor: pointer;
  transition: border-color 110ms ease, box-shadow 110ms ease;
}

.cf-card-interactive:hover {
  border-color: #93c5fd;
  box-shadow: 0 1px 4px rgba(37, 99, 235, 0.08);
}

.cf-card-active {
  border-color: var(--cf-primary);
  background: var(--cf-surface-active);
  box-shadow: 0 0 0 1px var(--cf-primary);
}

.cf-banner {
  padding: 0.65rem 0.85rem;
  border-radius: var(--cf-radius-sm);
  border: 1px solid var(--cf-border);
  background: var(--cf-surface-subtle);
  font-size: 0.84rem;
}

.cf-banner-success {
  background: var(--cf-ok-bg);
  border-color: var(--cf-ok-border);
  color: var(--cf-ok);
}

.cf-banner-warn {
  background: var(--cf-warn-bg);
  border-color: var(--cf-warn-border);
  color: var(--cf-warn);
}

.cf-banner-err,
.cf-banner-danger,
.cf-banner-error {
  background: var(--cf-err-bg);
  border-color: var(--cf-err-border);
  color: var(--cf-err);
}

.cf-banner-info {
  background: var(--cf-info-bg);
  border-color: var(--cf-info-border);
  color: var(--cf-info);
}

.cf-banner-muted {
  background: var(--cf-surface-subtle);
  border-color: var(--cf-border-soft);
  color: var(--cf-muted);
}

.cf-badge,
.cf-pill {
  display: inline-flex;
  align-items: center;
  gap: 0.25rem;
  padding: 0.12rem 0.48rem;
  border-radius: 999px;
  font-size: 0.73rem;
  font-weight: 600;
  border: 1px solid var(--cf-border);
  background: var(--cf-surface-subtle);
  color: var(--cf-fg);
}

.cf-pill-ok {
  color: var(--cf-ok);
  background: var(--cf-ok-bg);
  border-color: var(--cf-ok-border);
}

.cf-pill-warn {
  color: var(--cf-warn);
  background: var(--cf-warn-bg);
  border-color: var(--cf-warn-border);
}

.cf-pill-err {
  color: var(--cf-err);
  background: var(--cf-err-bg);
  border-color: var(--cf-err-border);
}

.cf-pill-info {
  color: var(--cf-info);
  background: var(--cf-info-bg);
  border-color: var(--cf-info-border);
}

.cf-mono {
  font-family: var(--cf-mono);
}

.cf-muted {
  color: var(--cf-muted);
}

.cf-avatar-chip {
  display: inline-flex;
  align-items: center;
  gap: 0.35rem;
  padding: 0.18rem 0.55rem;
  border-radius: 999px;
  background: var(--cf-surface-subtle);
  border: 1px solid var(--cf-border-soft);
  font-size: 0.79rem;
  font-weight: 600;
}

.cf-btn-primary {
  background: var(--cf-primary);
  color: var(--cf-primary-fg);
  border-color: var(--cf-primary);
}

.cf-btn-primary:hover {
  background: var(--cf-primary-hover);
  border-color: var(--cf-primary-hover);
}

.cf-btn-secondary {
  background: var(--cf-secondary);
  color: var(--cf-secondary-fg);
  border-color: var(--cf-border);
}

.cf-btn-secondary:hover {
  background: #cbd5e1;
}

.cf-btn-ghost {
  background: transparent;
  border-color: transparent;
  color: var(--cf-muted);
}

.cf-btn-ghost:hover {
  background: var(--cf-surface-subtle);
  color: var(--cf-fg);
}

.cf-btn-danger {
  background: var(--cf-err-bg);
  color: var(--cf-err);
  border-color: var(--cf-err-border);
}

.cf-btn-danger:hover {
  background: #fecaca;
}

.cf-btn-warn {
  background: var(--cf-warn-bg);
  color: var(--cf-warn);
  border-color: var(--cf-warn-border);
}

.cf-btn-sm {
  padding: 0.22rem 0.52rem;
  font-size: 0.76rem;
}

.cf-btn-active {
  background: #0f172a;
  color: #ffffff;
  border-color: #0f172a;
}

.cf-btn-active:hover {
  background: #1e293b;
  color: #ffffff;
}

@media (max-width: 960px) {
  .cf-split,
  .cf-grid-2,
  .cf-grid-3,
  .inspector-body,
  .surface-stage :is(div, section):has(> aside):has(> main),
  .surface-stage :is(div, section):has(> aside ~ main ~ aside) {
    grid-template-columns: minmax(0, 1fr);
  }
}
`;

const DEMO_CLIENT_SCRIPT = `
(function () {
  "use strict";

  var GENERIC_SAMPLE_SOURCE = [
    'import {',
    '  defineHandler,',
    '  defineRelation,',
    '  defineView,',
    '  pattern,',
    '  scan,',
    '  UI,',
    '} from "../src/stdlib/pattern-dsl.ts";',
    '',
    'const Entries = defineRelation("entries", {',
    '  primaryKey: "id",',
    '  writeAuthorizedPrincipals: ["*"],',
    '  columns: { id: "utf8", label: "utf8" },',
    '});',
    '',
    'const allEntries = defineView("allEntries", scan(Entries));',
    '',
    'export const saveEntry = defineHandler(',
    '  "saveEntry",',
    '  { params: [{ name: "id", kind: "utf8" }, { name: "label", kind: "utf8" }] },',
    '  ({ id, label }) => {',
    '    Entries.set(id, { id, label });',
    '  },',
    ');',
    '',
    'export default pattern(() => ({',
    '  [UI]: <div class="cf-card">Compiled Sample Surface</div>,',
    '  allEntries,',
    '  saveEntry,',
    '}));'
  ].join("\\n");

  var FORBIDDEN_SKIP_SAMPLE_SOURCE = [
    'const Records = defineRelation("records", {',
    '  primaryKey: "id",',
    '  columns: { id: "utf8", refCap: "cap_read" },',
    '});',
    'const GuardedNotes = defineStatement("guardedNotes", {',
    '  skipPolicy: "forbidden",',
    '  columns: { note: "utf8" },',
    '});',
    '',
    'const rejectedView = scan(Records).withAspect(GuardedNotes, {',
    '  rowMode: "cleared",',
    '});'
  ].join("\\n");

  var BOOLEAN_ATTRS = {
    disabled: true,
    checked: true,
    readonly: true,
    required: true,
    hidden: true,
    open: true,
    selected: true,
    multiple: true,
    autofocus: true,
    wrap: true,
    reverse: true,
    clickable: true,
    interactive: true,
    compact: true,
    streaming: true
  };

  var state = {
    identities: [],
    spaces: [],
    compilationStats: [],
    activeSpaceId: "",
    activeViewerDid: "",
    tz: "UTC",
    rowMode: "cleared",
    rttMs: 0,
    spaceUiState: {},
    currentSnapshot: null,
    currentSnapshotContextKey: "",
    runtimeMetrics: null,
    lastOp: null,
    ws: null,
    wsStatus: "connecting",
    surfaceFetchInFlight: false,
    surfaceFetchQueued: false
  };

  var els = {
    identityBar: document.getElementById("identity-bar"),
    spaceTabs: document.getElementById("space-tabs"),
    ctrlTz: document.getElementById("ctrl-tz"),
    ctrlRowMode: document.getElementById("ctrl-row-mode"),
    ctrlRtt: document.getElementById("ctrl-rtt"),
    btnRefresh: document.getElementById("btn-refresh"),
    telemetryStrip: document.getElementById("telemetry-strip"),
    toastBanner: document.getElementById("toast-banner"),
    toastText: document.getElementById("toast-text"),
    toastDismiss: document.getElementById("toast-dismiss"),
    skipBanner: document.getElementById("skip-banner"),
    surfaceMount: document.getElementById("surface-mount"),
    inspectorSpaceButtons: document.getElementById("inspector-space-buttons"),
    compilerInput: document.getElementById("compiler-source"),
    btnCompileRun: document.getElementById("btn-compile-run"),
    btnPresetValid: document.getElementById("btn-preset-valid"),
    btnPresetForbidden: document.getElementById("btn-preset-forbidden"),
    compilerOutput: document.getElementById("compiler-output"),
    snapshotInspector: document.getElementById("snapshot-inspector")
  };

  function getClientUiState(spaceId) {
    if (!spaceId) return {};
    if (!Object.prototype.hasOwnProperty.call(state.spaceUiState, spaceId)) {
      state.spaceUiState[spaceId] = {};
    }
    return state.spaceUiState[spaceId];
  }

  function buildEffectiveUiState(snapshot, spaceId) {
    var base = (snapshot && snapshot.initialUiState) ? snapshot.initialUiState : {};
    var overrides = getClientUiState(spaceId);
    return Object.assign({}, base, overrides);
  }

  function showToast(message, variant) {
    if (!els.toastBanner || !els.toastText) return;
    if (!message) {
      els.toastBanner.hidden = true;
      els.toastText.textContent = "";
      return;
    }
    els.toastBanner.className = "cf-banner cf-row-between " +
      (variant === "ok" ? "cf-banner-success" : "cf-banner-err");
    els.toastText.textContent = message;
    els.toastBanner.hidden = false;
  }

  function isDecimalNumericString(str) {
    var trimmed = str.trim();
    if (trimmed.length === 0) return false;
    var i = 0;
    if (trimmed.charCodeAt(0) === 45) {
      if (trimmed.length === 1) return false;
      i = 1;
    }
    var sawDigit = false;
    var sawDot = false;
    for (; i < trimmed.length; i++) {
      var c = trimmed.charCodeAt(i);
      if (c >= 48 && c <= 57) {
        sawDigit = true;
      } else if (c === 46 && !sawDot) {
        sawDot = true;
        if (i === trimmed.length - 1) return false;
      } else {
        return false;
      }
    }
    return sawDigit;
  }

  function toFiniteNumber(val) {
    if (typeof val === "number") {
      return Number.isFinite(val) ? val : undefined;
    }
    if (typeof val === "string") {
      if (!isDecimalNumericString(val)) return undefined;
      var parsed = Number(val.trim());
      return Number.isFinite(parsed) ? parsed : undefined;
    }
    return undefined;
  }

  function formatUiScalarText(val) {
    if (val === null || val === undefined) return "";
    if (typeof val === "string") return val;
    if (typeof val === "number" || typeof val === "boolean") {
      return String(val);
    }
    return JSON.stringify(val);
  }

  function evalUiValueExpr(expr, ctx) {
    if (!expr || typeof expr !== "object") return null;
    switch (expr.kind) {
      case "literal":
        return expr.value;
      case "field": {
        var target = expr.itemVar !== undefined
          ? (ctx.items ? ctx.items[expr.itemVar] : undefined)
          : ctx.defaultItem;
        if (!target || !Object.prototype.hasOwnProperty.call(target, expr.field)) {
          return null;
        }
        return target[expr.field];
      }
      case "uiState": {
        if (ctx.uiState && Object.prototype.hasOwnProperty.call(ctx.uiState, expr.key)) {
          return ctx.uiState[expr.key];
        }
        return expr.fallback !== undefined ? expr.fallback : "";
      }
      case "viewCount": {
        if (ctx.viewCounts && Object.prototype.hasOwnProperty.call(ctx.viewCounts, expr.viewName)) {
          return ctx.viewCounts[expr.viewName];
        }
        var viewSnap = ctx.views ? ctx.views[expr.viewName] : undefined;
        return (viewSnap && Array.isArray(viewSnap.records)) ? viewSnap.records.length : 0;
      }
      case "length": {
        var lenVal = evalUiValueExpr(expr.target, ctx);
        return lenVal === null || lenVal === undefined ? 0 : formatUiScalarText(lenVal).length;
      }
      case "concat": {
        var parts = Array.isArray(expr.parts) ? expr.parts : [];
        var acc = "";
        for (var i = 0; i < parts.length; i++) {
          acc += formatUiScalarText(evalUiValueExpr(parts[i], ctx));
        }
        return acc;
      }
      case "coalesce": {
        var candidates = Array.isArray(expr.candidates) ? expr.candidates : [];
        var last = null;
        for (var j = 0; j < candidates.length; j++) {
          var v = evalUiValueExpr(candidates[j], ctx);
          last = v;
          if (v !== null && v !== undefined && v !== "") {
            return v;
          }
        }
        return last;
      }
      case "ternary":
        return evalUiCondExpr(expr.cond, ctx)
          ? evalUiValueExpr(expr.whenTrue, ctx)
          : evalUiValueExpr(expr.whenFalse, ctx);
      default:
        return null;
    }
  }

  function evalUiCondExpr(cond, ctx) {
    if (!cond || typeof cond !== "object") return false;
    switch (cond.kind) {
      case "truthy": {
        var val = evalUiValueExpr(cond.value, ctx);
        return Boolean(val);
      }
      case "not":
        return !evalUiCondExpr(cond.inner, ctx);
      case "logic": {
        var items = Array.isArray(cond.items) ? cond.items : [];
        if (cond.op === "and") {
          for (var i = 0; i < items.length; i++) {
            if (!evalUiCondExpr(items[i], ctx)) return false;
          }
          return true;
        }
        for (var j = 0; j < items.length; j++) {
          if (evalUiCondExpr(items[j], ctx)) return true;
        }
        return false;
      }
      case "cmp": {
        var lhs = evalUiValueExpr(cond.lhs, ctx);
        var rhs = evalUiValueExpr(cond.rhs, ctx);
        if (cond.op === "eq" || cond.op === "neq") {
          var equal = Object.is(lhs, rhs);
          if (!equal && lhs !== null && rhs !== null) {
            var lnEq = toFiniteNumber(lhs);
            var rnEq = toFiniteNumber(rhs);
            if (
              lnEq !== undefined &&
              rnEq !== undefined &&
              (typeof lhs === "number" || typeof rhs === "number")
            ) {
              equal = lnEq === rnEq;
            }
          }
          return cond.op === "eq" ? equal : !equal;
        }
        var ln = toFiniteNumber(lhs);
        var rn = toFiniteNumber(rhs);
        var cmp = 0;
        if (ln !== undefined && rn !== undefined) {
          cmp = ln < rn ? -1 : (ln > rn ? 1 : 0);
        } else {
          var ls = formatUiScalarText(lhs);
          var rs = formatUiScalarText(rhs);
          cmp = ls < rs ? -1 : (ls > rs ? 1 : 0);
        }
        if (cond.op === "gt") return cmp > 0;
        if (cond.op === "gte") return cmp >= 0;
        if (cond.op === "lt") return cmp < 0;
        return cmp <= 0;
      }
      default:
        return false;
    }
  }

  function exprReferencesUiStateKey(expr, targetKey) {
    if (!expr || typeof expr !== "object") return false;
    if (expr.kind === "uiState") return expr.key === targetKey;
    if (expr.kind === "length") return exprReferencesUiStateKey(expr.target, targetKey);
    if (expr.kind === "concat" && Array.isArray(expr.parts)) {
      return expr.parts.some(function (p) {
        return exprReferencesUiStateKey(p, targetKey);
      });
    }
    if (expr.kind === "coalesce" && Array.isArray(expr.candidates)) {
      return expr.candidates.some(function (c) {
        return exprReferencesUiStateKey(c, targetKey);
      });
    }
    if (expr.kind === "ternary") {
      return condReferencesUiStateKey(expr.cond, targetKey) ||
        exprReferencesUiStateKey(expr.whenTrue, targetKey) ||
        exprReferencesUiStateKey(expr.whenFalse, targetKey);
    }
    return false;
  }

  function condReferencesUiStateKey(cond, targetKey) {
    if (!cond || typeof cond !== "object") return false;
    if (cond.kind === "truthy") return exprReferencesUiStateKey(cond.value, targetKey);
    if (cond.kind === "not") return condReferencesUiStateKey(cond.inner, targetKey);
    if (cond.kind === "cmp") {
      return exprReferencesUiStateKey(cond.lhs, targetKey) ||
        exprReferencesUiStateKey(cond.rhs, targetKey);
    }
    if (cond.kind === "logic" && Array.isArray(cond.items)) {
      return cond.items.some(function (item) {
        return condReferencesUiStateKey(item, targetKey);
      });
    }
    return false;
  }

  function treeUsesUiStateInViewParams(node, targetKey) {
    if (!node || typeof node !== "object") return false;
    if (node.kind === "repeat") {
      if (node.viewParams) {
        var paramKeys = Object.keys(node.viewParams);
        for (var i = 0; i < paramKeys.length; i++) {
          if (exprReferencesUiStateKey(node.viewParams[paramKeys[i]], targetKey)) {
            return true;
          }
        }
      }
      var rChildren = node.children || [];
      for (var j = 0; j < rChildren.length; j++) {
        if (treeUsesUiStateInViewParams(rChildren[j], targetKey)) return true;
      }
      var eChildren = node.emptyChildren || [];
      for (var k = 0; k < eChildren.length; k++) {
        if (treeUsesUiStateInViewParams(eChildren[k], targetKey)) return true;
      }
      return false;
    }
    if (node.kind === "element") {
      var children = node.children || [];
      for (var m = 0; m < children.length; m++) {
        if (treeUsesUiStateInViewParams(children[m], targetKey)) return true;
      }
      return false;
    }
    if (node.kind === "cond") {
      var tChildren = node.thenChildren || [];
      for (var n = 0; n < tChildren.length; n++) {
        if (treeUsesUiStateInViewParams(tChildren[n], targetKey)) return true;
      }
      var fChildren = node.elseChildren || [];
      for (var p = 0; p < fChildren.length; p++) {
        if (treeUsesUiStateInViewParams(fChildren[p], targetKey)) return true;
      }
      return false;
    }
    return false;
  }

  function isSafeUrlValue(rawUrl) {
    var trimmed = String(rawUrl || "").trim().toLowerCase();
    if (trimmed.indexOf("javascript:") === 0) return false;
    if (trimmed.indexOf("vbscript:") === 0) return false;
    if (trimmed.indexOf("data:text/html") === 0) return false;
    return true;
  }

  function isBooleanTruthyValue(val) {
    if (val === true) return true;
    if (val === false || val === null || val === undefined || val === "") {
      return false;
    }
    if (typeof val === "string") {
      var lower = val.trim().toLowerCase();
      return lower !== "false" && lower !== "0";
    }
    if (typeof val === "number") return val !== 0;
    return Boolean(val);
  }

  function resolveDomTag(rawTag) {
    var lower = String(rawTag || "div").toLowerCase();
    return {
      tag: lower,
      baseClass: "",
      defaultType: "",
      isCfCustom: lower.indexOf("cf-") === 0
    };
  }

  function isCfTextEntryTag(tagLower) {
    return tagLower === "cf-input" ||
      tagLower === "cf-textarea" ||
      tagLower === "cf-submit-input" ||
      tagLower === "cf-message-input";
  }

  function isCheckboxControlTag(tagLower, el) {
    if (tagLower === "cf-checkbox" || tagLower === "cf-switch") return true;
    if (tagLower === "input") {
      var t = el && (el.type || el.getAttribute("type") || "");
      return String(t).toLowerCase() === "checkbox";
    }
    return false;
  }

  function isSelectControlTag(tagLower) {
    return tagLower === "select" || tagLower === "cf-select";
  }

  function isTextEntryControlTag(tagLower, el) {
    if (isCfTextEntryTag(tagLower)) return true;
    if (tagLower === "textarea") return true;
    if (tagLower === "input") {
      return !isCheckboxControlTag(tagLower, el);
    }
    return false;
  }

  function isDisableableControlTag(tagLower) {
    return tagLower === "button" ||
      tagLower === "input" ||
      tagLower === "textarea" ||
      tagLower === "select" ||
      tagLower === "cf-button" ||
      tagLower === "cf-input" ||
      tagLower === "cf-textarea" ||
      tagLower === "cf-select" ||
      tagLower === "cf-checkbox" ||
      tagLower === "cf-switch" ||
      tagLower === "cf-submit-input" ||
      tagLower === "cf-message-input" ||
      tagLower === "cf-chip";
  }

  function isReadonlyControlTag(tagLower) {
    return tagLower === "input" ||
      tagLower === "textarea" ||
      isCfTextEntryTag(tagLower);
  }

  function getShadowFormControl(el) {
    if (!el || !el.shadowRoot) return null;
    return el.shadowRoot.querySelector("input, textarea, select");
  }

  function readLiveControlValue(el) {
    if (!el) return "";
    var inner = getShadowFormControl(el);
    if (inner && typeof inner.value === "string") {
      return inner.value;
    }
    if (typeof el.getValue === "function") {
      var got = el.getValue();
      return got === null || got === undefined ? "" : String(got);
    }
    return el.value === null || el.value === undefined ? "" : String(el.value);
  }

  function readLiveControlChecked(el) {
    if (!el) return false;
    var inner = getShadowFormControl(el);
    if (inner && typeof inner.checked === "boolean") {
      return Boolean(inner.checked);
    }
    if (typeof el.getChecked === "function") {
      return Boolean(el.getChecked());
    }
    return Boolean(el.checked);
  }

  function isElementFocused(el) {
    if (!el) return false;
    if (document.activeElement === el) return true;
    if (el.shadowRoot && el.shadowRoot.activeElement) return true;
    if (typeof el.matches === "function") {
      try {
        if (el.matches(":focus-within")) return true;
      } catch (_err) {
        // Ignore unsupported pseudo-class errors in minimal DOM stubs.
      }
    }
    return false;
  }

  function isElementDisabled(el) {
    if (!el) return false;
    return Boolean(el.disabled || el.hasAttribute("disabled"));
  }

  function applyControlValueToDom(el, desiredVal) {
    var nextStr = desiredVal === null || desiredVal === undefined
      ? ""
      : String(desiredVal);
    if (el.__cfIsComposing) {
      el.__cfPendingRemoteValue = nextStr;
      return;
    }
    var tagLower = String(el.tagName || "").toLowerCase();
    var focused = isElementFocused(el);
    var liveVal = readLiveControlValue(el);
    if (focused && liveVal === nextStr) {
      return;
    }
    if (liveVal !== nextStr || el.value !== nextStr) {
      el.value = nextStr;
      var inner = getShadowFormControl(el);
      if (inner && inner.value !== nextStr) {
        inner.value = nextStr;
      }
      if (typeof el.requestUpdate === "function") {
        el.requestUpdate();
      }
      if (
        focused &&
        tagLower === "input" &&
        typeof el.setSelectionRange === "function"
      ) {
        var endPos = nextStr.length;
        try {
          el.setSelectionRange(endPos, endPos);
        } catch (_err) {
          // Non-text input types do not support selection ranges.
        }
      }
    }
    if (tagLower !== "textarea" && tagLower !== "select") {
      if (el.getAttribute("value") !== nextStr) {
        el.setAttribute("value", nextStr);
      }
    }
  }

  function applyControlCheckedToDom(el, desiredChecked) {
    var on = Boolean(desiredChecked);
    var liveChecked = readLiveControlChecked(el);
    if (liveChecked !== on || Boolean(el.checked) !== on) {
      el.checked = on;
      var inner = getShadowFormControl(el);
      if (inner && typeof inner.checked === "boolean" && inner.checked !== on) {
        inner.checked = on;
      }
      if (typeof el.requestUpdate === "function") {
        el.requestUpdate();
      }
    }
    if (on) {
      if (!el.hasAttribute("checked")) el.setAttribute("checked", "");
    } else if (el.hasAttribute("checked")) {
      el.removeAttribute("checked");
    }
  }

  function resolveActiveViewerDisplayName() {
    for (var i = 0; i < state.identities.length; i++) {
      if (state.identities[i].did === state.activeViewerDid) {
        return String(state.identities[i].label || "");
      }
    }
    return "";
  }

  function extractSelectItemsFromOptions(el) {
    var items = [];
    var kids = el.children || [];
    for (var i = 0; i < kids.length; i++) {
      var child = kids[i];
      if (child && String(child.tagName || "").toLowerCase() === "option") {
        var label = child.textContent || "";
        var value = child.hasAttribute("value")
          ? (child.getAttribute("value") || "")
          : label;
        items.push({
          label: label,
          value: value,
          disabled: Boolean(child.disabled || child.hasAttribute("disabled"))
        });
      }
    }
    return items;
  }

  function setManagedAttr(el, name, val) {
    if (!el.__cfManagedAttrs) {
      el.__cfManagedAttrs = Object.create(null);
    }
    el.__cfManagedAttrs[name] = true;
    el.setAttribute(name, val);
  }

  function normalizeCfVariantAndColor(tagLower, el, hasExplicitColor) {
    if (hasExplicitColor) return;
    if (tagLower !== "cf-button" && tagLower !== "cf-badge") return;
    var rawVar = (el.getAttribute("variant") || "").trim().toLowerCase();
    if (!rawVar) return;
    if (rawVar === "secondary" || rawVar === "neutral") {
      setManagedAttr(el, "color", "neutral");
      setManagedAttr(el, "variant", "solid");
    } else if (rawVar === "danger" || rawVar === "destructive" || rawVar === "error") {
      setManagedAttr(el, "color", "danger");
      setManagedAttr(el, "variant", "solid");
    } else if (rawVar === "primary" || rawVar === "accent") {
      setManagedAttr(el, "color", rawVar);
      setManagedAttr(el, "variant", "solid");
    }
  }

  function ensureDelegatedListeners(el) {
    if (el.__cfDelegatedBound) return;
    el.__cfDelegatedBound = true;

    el.addEventListener("compositionstart", function () {
      el.__cfIsComposing = true;
    });

    el.addEventListener("compositionend", function (ev) {
      el.__cfIsComposing = false;
      if (el.__cfPendingRemoteValue !== undefined) {
        var pending = el.__cfPendingRemoteValue;
        el.__cfPendingRemoteValue = undefined;
        applyControlValueToDom(el, pending);
      }
      if (el.__cfHandlers && el.__cfHandlers.compositionend) {
        el.__cfHandlers.compositionend(ev);
      }
    });

    el.addEventListener("cf-click", function (ev) {
      if (isElementDisabled(el)) return;
      if (el.__cfHandlers && el.__cfHandlers.click) {
        el.__cfSuppressNextNativeClick = true;
        Promise.resolve().then(function () {
          el.__cfSuppressNextNativeClick = false;
        });
        el.__cfHandlers.click(ev);
      }
    });

    el.addEventListener("click", function (ev) {
      if (el.__cfSuppressNextNativeClick) {
        el.__cfSuppressNextNativeClick = false;
        return;
      }
      if (isElementDisabled(el)) return;
      if (el.__cfHandlers && el.__cfHandlers.click) {
        el.__cfHandlers.click(ev);
      }
    });

    el.addEventListener("submit", function (ev) {
      if (el.__cfHandlers && el.__cfHandlers.submit) {
        el.__cfHandlers.submit(ev);
      }
    });

    el.addEventListener("cf-submit", function (ev) {
      if (isElementDisabled(el)) return;
      if (el.__cfHandlers) {
        if (
          el.__cfHandlers.textInput &&
          ev &&
          ev.detail &&
          ev.detail.value !== undefined
        ) {
          el.__cfHandlers.textInput(String(ev.detail.value), false);
        }
        if (el.__cfHandlers.submit) {
          el.__cfHandlers.submit(ev);
        }
      }
    });

    el.addEventListener("cf-send", function (ev) {
      if (isElementDisabled(el)) return;
      if (el.__cfHandlers) {
        if (
          el.__cfHandlers.textInput &&
          ev &&
          ev.detail &&
          ev.detail.message !== undefined
        ) {
          el.__cfHandlers.textInput(String(ev.detail.message), false);
        }
        if (el.__cfHandlers.submit) {
          el.__cfHandlers.submit(ev);
        }
      }
    });

    el.addEventListener("cf-input", function (ev) {
      if (!el.__cfHandlers || !el.__cfHandlers.textInput) return;
      var nextVal = (ev && ev.detail && ev.detail.value !== undefined)
        ? String(ev.detail.value)
        : readLiveControlValue(el);
      el.__cfHandlers.textInput(nextVal, Boolean(el.__cfIsComposing));
    });

    el.addEventListener("input", function (ev) {
      var tagUpper = String(el.tagName || "");
      if (tagUpper.indexOf("CF-") === 0 && tagUpper !== "CF-SUBMIT-INPUT") {
        return;
      }
      if (el.__cfHandlers && el.__cfHandlers.textInput) {
        el.__cfHandlers.textInput(
          readLiveControlValue(el),
          Boolean((ev && ev.isComposing) || el.__cfIsComposing)
        );
      }
    });

    el.addEventListener("cf-change", function (ev) {
      if (!el.__cfHandlers) return;
      var tagLower = String(el.tagName || "").toLowerCase();
      if (isCheckboxControlTag(tagLower, el)) {
        var nextChecked = (ev && ev.detail && typeof ev.detail.checked === "boolean")
          ? ev.detail.checked
          : readLiveControlChecked(el);
        if (el.__cfHandlers.valueChange) {
          el.__cfHandlers.valueChange(nextChecked ? "true" : "false");
        }
        return;
      }
      var nextVal = (ev && ev.detail && ev.detail.value !== undefined)
        ? formatUiScalarText(ev.detail.value)
        : readLiveControlValue(el);
      if (el.__cfHandlers.valueChange) {
        el.__cfHandlers.valueChange(nextVal);
      } else if (el.__cfHandlers.textInput) {
        el.__cfHandlers.textInput(nextVal, false);
      }
    });

    el.addEventListener("change", function () {
      if (String(el.tagName || "").indexOf("CF-") === 0) {
        return;
      }
      if (!el.__cfHandlers || !el.__cfHandlers.valueChange) return;
      var tagLower = String(el.tagName || "").toLowerCase();
      var nextVal = isCheckboxControlTag(tagLower, el)
        ? (readLiveControlChecked(el) ? "true" : "false")
        : readLiveControlValue(el);
      el.__cfHandlers.valueChange(nextVal);
    });

    el.addEventListener("keydown", function (ev) {
      if (el.__cfHandlers && el.__cfHandlers.keydown) {
        el.__cfHandlers.keydown(ev);
      }
    });
  }

  function mountUiNode(node, evalCtx) {
    if (!node || typeof node !== "object") return [];

    if (node.kind === "text") {
      var textStr = formatUiScalarText(evalUiValueExpr(node.value, evalCtx));
      return [document.createTextNode(textStr)];
    }

    if (node.kind === "cond") {
      var branch = evalUiCondExpr(node.cond, evalCtx)
        ? (node.thenChildren || [])
        : (node.elseChildren || []);
      var condOut = [];
      for (var i = 0; i < branch.length; i++) {
        var mountedCond = mountUiNode(branch[i], evalCtx);
        for (var j = 0; j < mountedCond.length; j++) {
          condOut.push(mountedCond[j]);
        }
      }
      return condOut;
    }

    if (node.kind === "repeat") {
      var viewSnap = evalCtx.views ? evalCtx.views[node.viewName] : undefined;
      if (viewSnap && viewSnap.status === "refused") {
        var refusedBox = document.createElement("div");
        refusedBox.className = "cf-banner cf-banner-err";
        refusedBox.setAttribute("data-refused-view", node.viewName);
        refusedBox.textContent = "View " + node.viewName +
          " refused under CFC policy: " +
          (viewSnap.reason || "insufficient confidentiality clearance");
        return [refusedBox];
      }
      if (
        node.viewParams &&
        viewSnap &&
        viewSnap.params &&
        typeof viewSnap.params === "object"
      ) {
        var paramNames = Object.keys(node.viewParams);
        var paramsStale = false;
        for (var pIdx = 0; pIdx < paramNames.length; pIdx++) {
          var pKey = paramNames[pIdx];
          if (Object.prototype.hasOwnProperty.call(viewSnap.params, pKey)) {
            var desiredParam = formatUiScalarText(
              evalUiValueExpr(node.viewParams[pKey], evalCtx)
            );
            var snapParam = formatUiScalarText(viewSnap.params[pKey]);
            if (desiredParam !== snapParam) {
              paramsStale = true;
              break;
            }
          }
        }
        if (paramsStale) {
          var pendingBox = document.createElement("p");
          pendingBox.className = "cf-muted";
          pendingBox.setAttribute("data-pending-view", node.viewName);
          pendingBox.textContent = "Loading...";
          return [pendingBox];
        }
      }
      var records = (viewSnap && Array.isArray(viewSnap.records))
        ? viewSnap.records
        : [];
      if (records.length === 0) {
        var emptyList = node.emptyChildren || [];
        var emptyOut = [];
        for (var eIdx = 0; eIdx < emptyList.length; eIdx++) {
          var mountedEmpty = mountUiNode(emptyList[eIdx], evalCtx);
          for (var eSub = 0; eSub < mountedEmpty.length; eSub++) {
            emptyOut.push(mountedEmpty[eSub]);
          }
        }
        return emptyOut;
      }

      var repeatOut = [];
      var rChildren = node.children || [];
      for (var rIdx = 0; rIdx < records.length; rIdx++) {
        var row = records[rIdx];
        var nextItems = Object.assign({}, evalCtx.items || {});
        nextItems[node.itemVar] = row;
        var rowKeyVal = (row && node.keyField && Object.prototype.hasOwnProperty.call(row, node.keyField))
          ? formatUiScalarText(row[node.keyField])
          : String(rIdx);
        var childCtx = {
          uiState: evalCtx.uiState,
          views: evalCtx.views,
          viewCounts: evalCtx.viewCounts,
          items: nextItems,
          defaultItem: row,
          repeatScope: (evalCtx.repeatScope ? evalCtx.repeatScope + "/" : "") +
            node.viewName + ":" + rowKeyVal
        };
        for (var cIdx = 0; cIdx < rChildren.length; cIdx++) {
          var mountedRowNodes = mountUiNode(rChildren[cIdx], childCtx);
          for (var mIdx = 0; mIdx < mountedRowNodes.length; mIdx++) {
            var rNode = mountedRowNodes[mIdx];
            if (
              rNode.nodeType === 1 &&
              !rNode.hasAttribute("data-repeat-key")
            ) {
              setManagedAttr(
                rNode,
                "data-repeat-key",
                node.viewName + ":" + rowKeyVal + ":" + cIdx + ":" + mIdx
              );
            }
            repeatOut.push(rNode);
          }
        }
      }
      return repeatOut;
    }

    if (node.kind === "element") {
      var spec = resolveDomTag(node.tag);
      var el = document.createElement(spec.tag);
      el.__cfManagedAttrs = Object.create(null);
      if (spec.tag !== String(node.tag).toLowerCase()) {
        setManagedAttr(el, "data-cf-tag", node.tag);
      }
      if (spec.defaultType && !el.getAttribute("type")) {
        setManagedAttr(el, "type", spec.defaultType);
      }

      var explicitValueAttr = null;
      var hasExplicitType = false;
      var hasExplicitColor = false;
      var hasExplicitVariant = false;
      var hasExplicitSize = false;
      var hasExplicitGap = false;
      var hasExplicitAlign = false;
      var hasExplicitJustify = false;
      var hasExplicitWrap = false;
      var classListParts = spec.baseClass ? [spec.baseClass] : [];

      if (node.attrs) {
        var attrNames = Object.keys(node.attrs);
        for (var aIdx = 0; aIdx < attrNames.length; aIdx++) {
          var attrName = attrNames[aIdx];
          var rawVal = evalUiValueExpr(node.attrs[attrName], evalCtx);
          if (attrName === "class" || attrName === "className") {
            var clsText = formatUiScalarText(rawVal).trim();
            if (clsText.length > 0) classListParts.push(clsText);
            continue;
          }
          if (attrName === "type") hasExplicitType = true;
          if (attrName === "color") hasExplicitColor = true;
          if (attrName === "variant") hasExplicitVariant = true;
          if (attrName === "size") hasExplicitSize = true;
          if (attrName === "gap") hasExplicitGap = true;
          if (attrName === "align") hasExplicitAlign = true;
          if (attrName === "justify") hasExplicitJustify = true;
          if (attrName === "wrap") hasExplicitWrap = true;
          if (spec.tag === "cf-theme" && attrName === "theme") {
            if (rawVal && typeof rawVal === "object") {
              el.theme = rawVal;
              el.__cfThemeObj = rawVal;
            }
            continue;
          }
          if (spec.tag === "cf-profile-badge" && attrName === "profile") {
            if (rawVal && typeof rawVal === "object") {
              el.profile = rawVal;
            }
            continue;
          }
          if (spec.tag === "cf-markdown" && attrName === "content") {
            var mdText = formatUiScalarText(rawVal);
            setManagedAttr(el, "content", mdText);
            el.content = mdText;
            el.__cfMarkdownContent = mdText;
            continue;
          }
          if (BOOLEAN_ATTRS[attrName]) {
            var on = isBooleanTruthyValue(rawVal);
            if (on) {
              setManagedAttr(el, attrName, "");
              if (attrName === "disabled") el.disabled = true;
              if (attrName === "checked") el.checked = true;
              if (attrName === "readonly") el.readOnly = true;
              if (attrName === "hidden") el.hidden = true;
              if (attrName === "selected") el.selected = true;
            }
            continue;
          }
          if (attrName === "href" || attrName === "src" || attrName === "action") {
            var urlStr = formatUiScalarText(rawVal);
            if (urlStr.length > 0 && isSafeUrlValue(urlStr)) {
              setManagedAttr(el, attrName, urlStr);
            }
            continue;
          }
          if (attrName === "value") {
            explicitValueAttr = formatUiScalarText(rawVal);
            setManagedAttr(el, "value", explicitValueAttr);
            continue;
          }
          if (rawVal !== null && rawVal !== undefined && rawVal !== false) {
            setManagedAttr(el, attrName, formatUiScalarText(rawVal));
          }
        }
      }

      if (classListParts.length > 0) {
        el.className = classListParts.join(" ");
        el.__cfManagedAttrs["class"] = true;
      }

      var joinedClass = " " + el.className + " ";

      if (spec.tag === "cf-vstack" && !hasExplicitGap) {
        setManagedAttr(el, "gap", "3");
      } else if (spec.tag === "cf-hstack") {
        if (!hasExplicitGap) setManagedAttr(el, "gap", "2");
        if (!hasExplicitAlign) setManagedAttr(el, "align", "center");
        if (!hasExplicitWrap) setManagedAttr(el, "wrap", "");
        if (!hasExplicitJustify && joinedClass.indexOf(" cf-row-between ") >= 0) {
          setManagedAttr(el, "justify", "between");
        }
      }

      if (spec.tag === "cf-button") {
        if (!hasExplicitSize && joinedClass.indexOf(" cf-btn-sm ") >= 0) {
          setManagedAttr(el, "size", "sm");
          hasExplicitSize = true;
        }
        if (!hasExplicitVariant && !hasExplicitColor) {
          if (joinedClass.indexOf(" cf-btn-primary ") >= 0) {
            setManagedAttr(el, "color", "primary");
            setManagedAttr(el, "variant", "solid");
            hasExplicitColor = true;
            hasExplicitVariant = true;
          } else if (joinedClass.indexOf(" cf-btn-danger ") >= 0) {
            setManagedAttr(el, "color", "danger");
            setManagedAttr(el, "variant", "solid");
            hasExplicitColor = true;
            hasExplicitVariant = true;
          } else if (joinedClass.indexOf(" cf-btn-ghost ") >= 0) {
            setManagedAttr(el, "color", "neutral");
            setManagedAttr(el, "variant", "ghost");
            hasExplicitColor = true;
            hasExplicitVariant = true;
          } else if (joinedClass.indexOf(" cf-btn-secondary ") >= 0) {
            setManagedAttr(el, "color", "neutral");
            setManagedAttr(el, "variant", "solid");
            hasExplicitColor = true;
            hasExplicitVariant = true;
          }
        }
      }

      normalizeCfVariantAndColor(spec.tag, el, hasExplicitColor);

      if (spec.tag === "cf-button") {
        if (!el.hasAttribute("color")) setManagedAttr(el, "color", "primary");
        if (!el.hasAttribute("variant")) setManagedAttr(el, "variant", "solid");
        if (!el.hasAttribute("size")) setManagedAttr(el, "size", "md");
      }

      if (spec.tag === "cf-profile-badge" && !el.hasAttribute("fallback-name")) {
        var viewerName = resolveActiveViewerDisplayName();
        if (viewerName.length > 0) {
          setManagedAttr(el, "fallback-name", viewerName);
          el.fallbackName = viewerName;
        }
      }

      if (spec.tag === "button" && !hasExplicitType && node.onClick) {
        setManagedAttr(el, "type", "button");
      }

      var elChildren = node.children || [];
      for (var chIdx = 0; chIdx < elChildren.length; chIdx++) {
        var mountedKids = mountUiNode(elChildren[chIdx], evalCtx);
        for (var kIdx = 0; kIdx < mountedKids.length; kIdx++) {
          el.appendChild(mountedKids[kIdx]);
        }
      }

      if (
        spec.tag === "cf-avatar" &&
        !el.hasAttribute("src") &&
        !el.hasAttribute("name")
      ) {
        var avatarGlyph = (el.textContent || "").trim();
        if (avatarGlyph.length > 0 && isSafeUrlValue(avatarGlyph)) {
          setManagedAttr(el, "src", avatarGlyph);
        }
      }

      if (spec.tag === "cf-select") {
        var selectItems = extractSelectItemsFromOptions(el);
        if (selectItems.length > 0) {
          el.items = selectItems;
          el.__cfSelectItems = selectItems;
        }
      }

      var bindKey = node.uiStateBindKey || node.onChangeSetUiStateKey || "";
      if (bindKey.length > 0) {
        setManagedAttr(el, "data-ui-bind-key", bindKey);
        if (evalCtx.repeatScope) {
          setManagedAttr(el, "data-repeat-scope", evalCtx.repeatScope);
        }
      }

      var isCheckboxCtrl = isCheckboxControlTag(spec.tag, el);
      var isTextCtrl = isTextEntryControlTag(spec.tag, el);
      var isSelectCtrl = isSelectControlTag(spec.tag);

      if (node.uiStateBindKey) {
        var boundVal = Object.prototype.hasOwnProperty.call(
          evalCtx.uiState,
          node.uiStateBindKey
        )
          ? String(evalCtx.uiState[node.uiStateBindKey])
          : "";
        if (isCheckboxCtrl) {
          var isChecked = isBooleanTruthyValue(boundVal);
          el.__cfHasBoundChecked = true;
          el.__cfDesiredChecked = isChecked;
          applyControlCheckedToDom(el, isChecked);
        } else if (isTextCtrl || isSelectCtrl) {
          el.__cfHasBoundValue = true;
          el.__cfDesiredValue = boundVal;
          el.value = boundVal;
          if (spec.tag !== "textarea" && spec.tag !== "select") {
            setManagedAttr(el, "value", boundVal);
          }
        }
      } else if (isCheckboxCtrl) {
        var attrChecked = el.hasAttribute("checked");
        el.__cfHasBoundChecked = true;
        el.__cfDesiredChecked = attrChecked;
        el.checked = attrChecked;
      } else if (explicitValueAttr !== null && (isTextCtrl || isSelectCtrl)) {
        el.__cfHasBoundValue = true;
        el.__cfDesiredValue = explicitValueAttr;
        el.value = explicitValueAttr;
      }

      var handlers = {};
      var hasHandler = false;

      var targetStateKey = node.onChangeSetUiStateKey || node.uiStateBindKey;
      if (targetStateKey && (isCheckboxCtrl || isSelectCtrl || isTextCtrl)) {
        hasHandler = true;
        if (isCheckboxCtrl || isSelectCtrl) {
          handlers.valueChange = function (nextVal) {
            var uiMap = getClientUiState(state.activeSpaceId);
            if (uiMap[targetStateKey] === nextVal) return;
            uiMap[targetStateKey] = nextVal;
            renderCurrentSnapshot();
            sendWsSubscribe();
            refreshActiveSurface();
          };
        } else {
          handlers.textInput = function (nextVal, composing) {
            var uiMap = getClientUiState(state.activeSpaceId);
            uiMap[targetStateKey] = String(nextVal);
            if (!composing) {
              renderCurrentSnapshot();
            }
            if (
              state.currentSnapshot &&
              treeUsesUiStateInViewParams(state.currentSnapshot.uiTree, targetStateKey)
            ) {
              sendWsSubscribe();
              refreshActiveSurface();
            }
          };
          handlers.valueChange = function (nextVal) {
            var uiMap = getClientUiState(state.activeSpaceId);
            var nextStr = String(nextVal);
            if (uiMap[targetStateKey] === nextStr) return;
            uiMap[targetStateKey] = nextStr;
            renderCurrentSnapshot();
            if (
              state.currentSnapshot &&
              treeUsesUiStateInViewParams(state.currentSnapshot.uiTree, targetStateKey)
            ) {
              sendWsSubscribe();
              refreshActiveSurface();
            }
          };
          handlers.compositionend = function () {
            renderCurrentSnapshot();
          };
        }
      }

      if (node.onClick) {
        hasHandler = true;
        var clickAction = node.onClick;
        handlers.click = function (ev) {
          if (spec.tag === "a" && ev && typeof ev.preventDefault === "function") {
            ev.preventDefault();
          }
          if (ev && typeof ev.stopPropagation === "function") {
            ev.stopPropagation();
          }
          executeUiAction(clickAction, evalCtx);
        };
      }

      if (node.onSubmit) {
        hasHandler = true;
        var submitAction = node.onSubmit;
        if (spec.tag === "form") {
          handlers.submit = function (ev) {
            if (ev && typeof ev.preventDefault === "function") ev.preventDefault();
            if (ev && typeof ev.stopPropagation === "function") ev.stopPropagation();
            executeUiAction(submitAction, evalCtx);
          };
        } else if (isTextCtrl) {
          handlers.submit = function (ev) {
            if (ev && typeof ev.preventDefault === "function") ev.preventDefault();
            executeUiAction(submitAction, evalCtx);
          };
          handlers.keydown = function (ev) {
            if (ev.key === "Enter" && !ev.shiftKey && !ev.isComposing && !el.__cfIsComposing) {
              ev.preventDefault();
              executeUiAction(submitAction, evalCtx);
            }
          };
        }
      }

      if (hasHandler) {
        el.__cfHandlers = handlers;
        ensureDelegatedListeners(el);
      }

      return [el];
    }

    return [];
  }

  function nodeMatchSignature(domNode) {
    if (!domNode) return "";
    if (domNode.nodeType === 3) return "#text";
    if (domNode.nodeType !== 1) return "#other";
    var spaceRoot = domNode.getAttribute("data-space-root") || "";
    if (spaceRoot.length > 0) {
      return domNode.tagName + "::space::" + spaceRoot;
    }
    var bindKey = domNode.getAttribute("data-ui-bind-key") || "";
    var repeatScope = domNode.getAttribute("data-repeat-scope") || "";
    var repeatKey = domNode.getAttribute("data-repeat-key") || "";
    if (bindKey.length > 0) {
      return domNode.tagName + "::bind::" + repeatScope + "::" + bindKey;
    }
    if (repeatKey.length > 0) {
      return domNode.tagName + "::rep::" + repeatKey;
    }
    return "";
  }

  function syncElementAttributes(existing, desired) {
    var tagLower = String(existing.tagName || "").toLowerCase();
    var isTextCtrl = isTextEntryControlTag(tagLower, existing);
    var isCheckboxCtrl = isCheckboxControlTag(tagLower, existing);
    var isSelectCtrl = isSelectControlTag(tagLower);
    var managesValueProp = Boolean(
      (isTextCtrl || isSelectCtrl) && desired.__cfHasBoundValue
    );

    var prevManaged = existing.__cfManagedAttrs;
    var nextManaged = desired.__cfManagedAttrs || Object.create(null);

    if (prevManaged) {
      var prevNames = Object.keys(prevManaged);
      for (var i = 0; i < prevNames.length; i++) {
        var name = prevNames[i];
        if (managesValueProp && name === "value") continue;
        if (isCheckboxCtrl && name === "checked") continue;
        if (!nextManaged[name] && existing.hasAttribute(name)) {
          existing.removeAttribute(name);
        }
      }
    } else {
      var oldAttrs = existing.attributes;
      for (var k = oldAttrs.length - 1; k >= 0; k--) {
        var oldName = oldAttrs[k].name;
        if (managesValueProp && oldName === "value") continue;
        if (isCheckboxCtrl && oldName === "checked") continue;
        if (
          oldName === "role" ||
          oldName === "tabindex" ||
          oldName === "exportparts" ||
          oldName.indexOf("aria-") === 0
        ) {
          continue;
        }
        if (!desired.hasAttribute(oldName)) {
          existing.removeAttribute(oldName);
        }
      }
    }

    var newAttrs = desired.attributes;
    for (var j = 0; j < newAttrs.length; j++) {
      var attr = newAttrs[j];
      if (managesValueProp && attr.name === "value") continue;
      if (isCheckboxCtrl && attr.name === "checked") continue;
      if (existing.getAttribute(attr.name) !== attr.value) {
        existing.setAttribute(attr.name, attr.value);
      }
    }
    existing.__cfManagedAttrs = nextManaged;

    if (tagLower === "cf-theme" && desired.__cfThemeObj) {
      existing.theme = desired.__cfThemeObj;
      existing.__cfThemeObj = desired.__cfThemeObj;
    }
    if (tagLower === "cf-profile-badge" && desired.hasAttribute("fallback-name")) {
      existing.fallbackName = desired.getAttribute("fallback-name");
    }
    if (tagLower === "cf-markdown") {
      var nextMd = Object.prototype.hasOwnProperty.call(desired, "__cfMarkdownContent")
        ? desired.__cfMarkdownContent
        : (desired.getAttribute("content") || "");
      if (existing.content !== nextMd) {
        existing.content = nextMd;
      }
      existing.__cfMarkdownContent = nextMd;
    }

    existing.__cfHandlers = desired.__cfHandlers;
    if (desired.__cfHandlers) {
      ensureDelegatedListeners(existing);
    }

    if (isDisableableControlTag(tagLower)) {
      existing.disabled = Boolean(desired.disabled || desired.hasAttribute("disabled"));
    }
    if (isReadonlyControlTag(tagLower)) {
      existing.readOnly = Boolean(desired.readOnly || desired.hasAttribute("readonly"));
    }
    if (isCheckboxCtrl && desired.__cfHasBoundChecked) {
      applyControlCheckedToDom(existing, desired.__cfDesiredChecked);
    } else if (managesValueProp) {
      applyControlValueToDom(existing, desired.__cfDesiredValue);
    }
  }

  function canPatchElementInPlace(existing, desired) {
    if (!existing || !desired) return false;
    if (existing.nodeType !== desired.nodeType) return false;
    if (existing.nodeType === 3) return true;
    if (existing.nodeType !== 1) return false;
    if (existing.tagName !== desired.tagName) return false;
    if ((existing.getAttribute("type") || "") !== (desired.getAttribute("type") || "")) {
      return false;
    }
    var sigA = nodeMatchSignature(existing);
    var sigB = nodeMatchSignature(desired);
    return sigA === sigB;
  }

  function reconcileNodeInPlace(existing, desired) {
    if (existing.nodeType === 3 && desired.nodeType === 3) {
      if (existing.nodeValue !== desired.nodeValue) {
        existing.nodeValue = desired.nodeValue;
      }
      return;
    }
    if (existing.nodeType === 1 && desired.nodeType === 1) {
      var tagLower = String(existing.tagName || "").toLowerCase();
      var isNativeSelect = tagLower === "select";
      var isCfSelect = tagLower === "cf-select";
      var desiredSelectVal = (isNativeSelect || isCfSelect)
        ? (desired.__cfHasBoundValue ? desired.__cfDesiredValue : desired.value)
        : "";
      var hadGeneratedButtonLabel = tagLower === "cf-button" &&
        !(desired.__cfManagedAttrs && desired.__cfManagedAttrs["aria-label"]) &&
        existing.getAttribute("aria-label") === (existing.textContent || "").trim();
      syncElementAttributes(existing, desired);
      var nextChildren = Array.prototype.slice.call(desired.childNodes);
      reconcileChildren(existing, nextChildren);
      if (hadGeneratedButtonLabel) {
        var nextBtnText = (existing.textContent || "").trim();
        if (nextBtnText.length > 0) {
          existing.setAttribute("aria-label", nextBtnText);
        }
      }
      if (isCfSelect && Array.isArray(desired.__cfSelectItems)) {
        existing.items = desired.__cfSelectItems;
        existing.__cfSelectItems = desired.__cfSelectItems;
      }
      if ((isNativeSelect || isCfSelect) && readLiveControlValue(existing) !== desiredSelectVal) {
        existing.value = desiredSelectVal;
      }
    }
  }

  function reconcileChildren(parentEl, desiredNodes) {
    var existingList = Array.prototype.slice.call(parentEl.childNodes);
    var keyedExisting = {};
    for (var i = 0; i < existingList.length; i++) {
      var sig = nodeMatchSignature(existingList[i]);
      if (sig && sig !== "#text" && sig !== "#other") {
        keyedExisting[sig] = existingList[i];
      }
    }

    var cursor = parentEl.firstChild;
    for (var dIdx = 0; dIdx < desiredNodes.length; dIdx++) {
      var desired = desiredNodes[dIdx];
      var desiredSig = nodeMatchSignature(desired);
      var matchedKeyed = (desiredSig && desiredSig !== "#text" && desiredSig !== "#other")
        ? keyedExisting[desiredSig]
        : undefined;

      if (matchedKeyed && matchedKeyed.parentNode === parentEl) {
        delete keyedExisting[desiredSig];
        if (matchedKeyed !== cursor) {
          parentEl.insertBefore(matchedKeyed, cursor);
        } else {
          cursor = cursor.nextSibling;
        }
        reconcileNodeInPlace(matchedKeyed, desired);
      } else if (cursor && canPatchElementInPlace(cursor, desired)) {
        var nextCursor = cursor.nextSibling;
        reconcileNodeInPlace(cursor, desired);
        cursor = nextCursor;
      } else {
        parentEl.insertBefore(desired, cursor);
      }
    }

    while (cursor) {
      var toRemove = cursor;
      cursor = cursor.nextSibling;
      parentEl.removeChild(toRemove);
    }
  }

  function renderFallbackDataInspector(snapshot) {
    var wrap = document.createElement("div");
    wrap.className = "cf-stack";

    var note = document.createElement("div");
    note.className = "cf-banner cf-banner-info";
    note.textContent = "Mounted PlanBundle " + snapshot.patternName +
      " does not declare a declarative uiTree; displaying evaluated views.";
    wrap.appendChild(note);

    var viewNames = Object.keys(snapshot.views || {});
    for (var i = 0; i < viewNames.length; i++) {
      var vName = viewNames[i];
      var vSnap = snapshot.views[vName];
      var card = document.createElement("div");
      card.className = "cf-card cf-stack";
      var header = document.createElement("div");
      header.className = "cf-row-between";
      var title = document.createElement("strong");
      title.textContent = "View: " + vName;
      var meta = document.createElement("span");
      meta.className = "cf-pill " + (vSnap.status === "ok" ? "cf-pill-ok" : "cf-pill-err");
      meta.textContent = vSnap.status + " (" +
        (Array.isArray(vSnap.records) ? vSnap.records.length : 0) + " rows)";
      header.appendChild(title);
      header.appendChild(meta);
      card.appendChild(header);

      var pre = document.createElement("pre");
      pre.textContent = JSON.stringify(vSnap.records || [], null, 2);
      card.appendChild(pre);
      wrap.appendChild(card);
    }
    return [wrap];
  }

  function renderCurrentSnapshot() {
    var snapshot = state.currentSnapshot;
    if (!snapshot || !els.surfaceMount) return;

    var effectiveUiState = buildEffectiveUiState(snapshot, snapshot.spaceId);
    var viewCounts = {};
    var views = snapshot.views || {};
    var viewKeys = Object.keys(views);
    for (var i = 0; i < viewKeys.length; i++) {
      var vn = viewKeys[i];
      var vs = views[vn];
      viewCounts[vn] = (vs && Array.isArray(vs.records)) ? vs.records.length : 0;
    }

    var evalCtx = {
      uiState: effectiveUiState,
      views: views,
      viewCounts: viewCounts,
      items: {},
      defaultItem: undefined,
      repeatScope: ""
    };

    var desiredNodes = snapshot.uiTree
      ? mountUiNode(snapshot.uiTree, evalCtx)
      : renderFallbackDataInspector(snapshot);

    for (var rIdx = 0; rIdx < desiredNodes.length; rIdx++) {
      var rootEl = desiredNodes[rIdx];
      if (rootEl && rootEl.nodeType === 1) {
        setManagedAttr(
          rootEl,
          "data-space-root",
          String(snapshot.spaceId || "") + ":" + rIdx
        );
      }
    }

    reconcileChildren(els.surfaceMount, desiredNodes);
    renderSkipAuditBanner(snapshot);
    renderInspectorSnapshot(snapshot, effectiveUiState);
  }

  function renderSkipAuditBanner(snapshot) {
    if (!els.skipBanner) return;
    var records = (snapshot && Array.isArray(snapshot.skipAuditRecords))
      ? snapshot.skipAuditRecords
      : [];
    if (records.length === 0) {
      els.skipBanner.hidden = true;
      els.skipBanner.textContent = "";
      return;
    }
    var totalSkipped = 0;
    for (var i = 0; i < records.length; i++) {
      totalSkipped += Number(records[i].skippedStrataCount || 0);
    }
    els.skipBanner.className = "cf-banner cf-banner-warn";
    els.skipBanner.textContent = "CFC §8.17.2 Audited Skip: withheld " +
      totalSkipped + " uncleared confidential strata across " +
      records.length + " view query(s) for active viewer.";
    els.skipBanner.hidden = false;
  }

  function renderInspectorSnapshot(snapshot, effectiveUiState) {
    if (!els.snapshotInspector) return;
    var summary = {
      spaceId: snapshot.spaceId,
      patternName: snapshot.patternName,
      planHash: snapshot.planHash,
      surfaceId: snapshot.surfaceId,
      headSeq: snapshot.headSeq,
      userHeadSeq: snapshot.userHeadSeq,
      effectiveUiState: effectiveUiState,
      counters: snapshot.counters,
      skipAuditRecords: snapshot.skipAuditRecords,
      views: snapshot.views,
      uiTree: snapshot.uiTree
    };
    els.snapshotInspector.textContent = JSON.stringify(summary, null, 2);
  }

  function renderIdentityBar() {
    if (!els.identityBar) return;
    var nodes = [];
    for (var i = 0; i < state.identities.length; i++) {
      (function (identity) {
        var btn = document.createElement("button");
        btn.type = "button";
        var active = identity.did === state.activeViewerDid;
        btn.className = "identity-btn" + (active ? " is-active" : "");
        btn.title = identity.role + " — " + identity.did;
        btn.setAttribute("aria-pressed", active ? "true" : "false");

        var nameSpan = document.createElement("span");
        nameSpan.textContent = identity.label;
        btn.appendChild(nameSpan);

        var pill = document.createElement("span");
        var atoms = Array.isArray(identity.clearanceAtoms) ? identity.clearanceAtoms : [];
        pill.className = "cf-pill " + (atoms.length > 0 ? "cf-pill-ok" : "");
        pill.textContent = atoms.length > 0 ? atoms.join(", ") : "public";
        btn.appendChild(pill);

        btn.addEventListener("click", function () {
          if (state.activeViewerDid === identity.did) return;
          state.activeViewerDid = identity.did;
          showToast("", "");
          renderIdentityBar();
          sendWsSubscribe();
          refreshActiveSurface();
        });
        nodes.push(btn);
      })(state.identities[i]);
    }
    reconcileChildren(els.identityBar, nodes);
  }

  function renderSpaceTabs() {
    if (!els.spaceTabs) return;
    var nodes = [];
    for (var i = 0; i < state.spaces.length; i++) {
      (function (space) {
        var btn = document.createElement("button");
        btn.type = "button";
        btn.className = "space-tab-btn";
        var selected = space.spaceId === state.activeSpaceId;
        btn.setAttribute("role", "tab");
        btn.setAttribute("aria-selected", selected ? "true" : "false");

        var titleSpan = document.createElement("span");
        titleSpan.textContent = space.title;
        btn.appendChild(titleSpan);

        var seqBadge = document.createElement("span");
        seqBadge.className = "tab-meta";
        seqBadge.textContent = "seq " + space.headSeq;
        btn.appendChild(seqBadge);

        var hashBadge = document.createElement("span");
        hashBadge.className = "tab-meta";
        var rawHash = String(space.planHash || "");
        var shortHash = rawHash.indexOf("blake3:") === 0
          ? rawHash.slice(7, 15)
          : rawHash.slice(0, 8);
        hashBadge.textContent = shortHash;
        hashBadge.title = rawHash;
        btn.appendChild(hashBadge);

        btn.addEventListener("click", function () {
          if (state.activeSpaceId === space.spaceId) return;
          state.activeSpaceId = space.spaceId;
          showToast("", "");
          renderSpaceTabs();
          sendWsSubscribe();
          refreshActiveSurface();
        });
        nodes.push(btn);
      })(state.spaces[i]);
    }
    reconcileChildren(els.spaceTabs, nodes);
  }

  function renderInspectorSpaceButtons() {
    if (!els.inspectorSpaceButtons) return;
    var nodes = [];
    for (var i = 0; i < state.spaces.length; i++) {
      (function (space) {
        var btn = document.createElement("button");
        btn.type = "button";
        btn.className = "cf-btn cf-btn-secondary cf-btn-sm";
        btn.textContent = "Load " + space.title + " .tsx";
        btn.addEventListener("click", function () {
          loadMountedSpaceBundleIntoCompiler(space.spaceId);
        });
        nodes.push(btn);
      })(state.spaces[i]);
    }
    reconcileChildren(els.inspectorSpaceButtons, nodes);
  }

  function makeTelemetryChip(label, strongVal) {
    var span = document.createElement("span");
    span.className = "telemetry-chip";
    if (label) {
      span.appendChild(document.createTextNode(label + " "));
    }
    var strong = document.createElement("strong");
    strong.textContent = strongVal;
    span.appendChild(strong);
    return span;
  }

  function renderTelemetryStrip() {
    if (!els.telemetryStrip) return;
    var chips = [];

    var wsPill = document.createElement("button");
    wsPill.type = "button";
    var wsLive = state.wsStatus === "open";
    wsPill.className = "cf-pill " + (wsLive ? "cf-pill-ok" : "cf-pill-warn");
    wsPill.textContent = wsLive ? "WS Live" : ("WS " + state.wsStatus);
    wsPill.title = wsLive
      ? "Live WebSocket push channel active"
      : "Click to reconnect WebSocket";
    wsPill.addEventListener("click", function () {
      if (state.wsStatus !== "open") connectWebSocket();
    });
    chips.push(wsPill);

    var snap = state.currentSnapshot;
    if (snap) {
      chips.push(
        makeTelemetryChip("seq", String(snap.headSeq) + " / u:" + String(snap.userHeadSeq))
      );
      var ltPrefix = String(snap.ltHashHex || "").slice(0, 12);
      chips.push(makeTelemetryChip("LtHash", ltPrefix || "0"));
    }

    var op = state.lastOp;
    if (op) {
      chips.push(makeTelemetryChip("op", String(op.opName || "idle")));
      chips.push(
        makeTelemetryChip("wasm", Number(op.wasmExecUs || 0).toFixed(1) + " µs")
      );
      chips.push(
        makeTelemetryChip("WAL", Number(op.walCommitMs || 0).toFixed(2) + " ms")
      );
      var c = op.counters || {};
      chips.push(
        makeTelemetryChip(
          "work",
          "rows:" + (c.rowsVisited || 0) +
          " seeks:" + (c.indexSeeks || 0) +
          " wal:" + (c.walRecordsWritten || 0)
        )
      );
    }

    var m = state.runtimeMetrics;
    if (m) {
      var v8Mb = (Number(m.v8HeapUsedBytes || 0) / (1024 * 1024)).toFixed(1);
      var wasmKib = (Number(m.wasmLinearMemoryBytes || 0) / 1024).toFixed(0);
      var diskKib = (Number(m.sqliteDiskBytes || 0) / 1024).toFixed(1);
      chips.push(makeTelemetryChip("V8", v8Mb + " MB"));
      chips.push(makeTelemetryChip("WASM mem", wasmKib + " KiB"));
      chips.push(makeTelemetryChip("SQLite", diskKib + " KiB"));
    }

    reconcileChildren(els.telemetryStrip, chips);
  }

  function snapshotContextKey(spaceId, viewerDid, tz, rowMode) {
    return String(spaceId || "") + "|" + String(viewerDid || "") + "|" +
      String(tz || "") + "|" + String(rowMode || "");
  }

  function applyIncomingSnapshotPayload(data, sourceContextKey) {
    if (!data || !data.snapshot) return;
    if (data.snapshot.spaceId !== state.activeSpaceId) return;
    var activeKey = snapshotContextKey(
      state.activeSpaceId,
      state.activeViewerDid,
      state.tz,
      state.rowMode
    );
    var effectiveSourceKey = sourceContextKey || (
      data.viewerDid
        ? snapshotContextKey(
          data.snapshot.spaceId,
          data.viewerDid,
          data.tz || state.tz,
          data.rowMode || state.rowMode
        )
        : ""
    );
    if (effectiveSourceKey && effectiveSourceKey !== activeKey) return;
    if (
      state.currentSnapshot &&
      state.currentSnapshotContextKey === activeKey &&
      Number(data.snapshot.headSeq || 0) < Number(state.currentSnapshot.headSeq || 0) &&
      Number(data.snapshot.userHeadSeq || 0) <= Number(state.currentSnapshot.userHeadSeq || 0)
    ) {
      return;
    }
    var incomingSnap = data.snapshot;
    if (
      !incomingSnap.uiTree &&
      state.currentSnapshot &&
      state.currentSnapshot.spaceId === incomingSnap.spaceId &&
      state.currentSnapshot.planHash === incomingSnap.planHash &&
      state.currentSnapshot.uiTree
    ) {
      incomingSnap = Object.assign({}, incomingSnap, {
        uiTree: state.currentSnapshot.uiTree
      });
    }
    state.currentSnapshot = incomingSnap;
    state.currentSnapshotContextKey = activeKey;
    if (data.runtimeMetrics) state.runtimeMetrics = data.runtimeMetrics;
    if (data.lastOp) state.lastOp = data.lastOp;

    for (var i = 0; i < state.spaces.length; i++) {
      if (state.spaces[i].spaceId === data.snapshot.spaceId) {
        state.spaces[i] = Object.assign({}, state.spaces[i], {
          headSeq: data.snapshot.headSeq
        });
      }
    }
    renderSpaceTabs();
    renderCurrentSnapshot();
    renderTelemetryStrip();
  }

  async function refreshActiveSurface() {
    if (!state.activeSpaceId) return;
    if (state.surfaceFetchInFlight) {
      state.surfaceFetchQueued = true;
      return;
    }
    state.surfaceFetchInFlight = true;
    var targetSpaceId = state.activeSpaceId;
    var reqContextKey = snapshotContextKey(
      targetSpaceId,
      state.activeViewerDid,
      state.tz,
      state.rowMode
    );
    try {
      var uiMap = getClientUiState(targetSpaceId);
      var params = new URLSearchParams();
      params.set("viewerDid", state.activeViewerDid);
      params.set("tz", state.tz);
      params.set("rowMode", state.rowMode);
      params.set("rttMs", String(state.rttMs));
      if (Object.keys(uiMap).length > 0) {
        params.set("uiState", JSON.stringify(uiMap));
      }
      var res = await fetch(
        "/api/spaces/" + encodeURIComponent(targetSpaceId) +
          "/surface?" + params.toString()
      );
      var data = await res.json();
      if (!res.ok || !data.ok) {
        showToast(data.error || ("Surface query failed (" + res.status + ")"), "err");
        return;
      }
      if (targetSpaceId === state.activeSpaceId) {
        applyIncomingSnapshotPayload(data, reqContextKey);
      }
    } catch (err) {
      showToast("Network error fetching surface: " + String(err), "err");
    } finally {
      state.surfaceFetchInFlight = false;
      if (state.surfaceFetchQueued) {
        state.surfaceFetchQueued = false;
        refreshActiveSurface();
      }
    }
  }

  async function executeUiAction(actionSpec, evalCtx) {
    if (!actionSpec || typeof actionSpec !== "object") return;
    var spaceId = state.activeSpaceId;
    if (!spaceId) return;

    if (actionSpec.kind === "setUiState") {
      var uiMap = getClientUiState(spaceId);
      var updates = actionSpec.updates || {};
      var uKeys = Object.keys(updates);
      for (var i = 0; i < uKeys.length; i++) {
        var uk = uKeys[i];
        uiMap[uk] = formatUiScalarText(evalUiValueExpr(updates[uk], evalCtx));
      }
      renderCurrentSnapshot();
      sendWsSubscribe();
      await refreshActiveSurface();
      return;
    }

    if (actionSpec.kind === "dispatchHandler") {
      var evaluatedArgs = {};
      var rawArgs = actionSpec.args || {};
      var argKeys = Object.keys(rawArgs);
      for (var a = 0; a < argKeys.length; a++) {
        var ak = argKeys[a];
        evaluatedArgs[ak] = evalUiValueExpr(rawArgs[ak], evalCtx);
      }

      var uiStateChanged = false;
      var previewUiState = Object.assign({}, getClientUiState(spaceId));
      if (Array.isArray(actionSpec.clearUiStateKeys) && actionSpec.clearUiStateKeys.length > 0) {
        uiStateChanged = true;
        for (var c = 0; c < actionSpec.clearUiStateKeys.length; c++) {
          previewUiState[actionSpec.clearUiStateKeys[c]] = "";
        }
      }
      if (actionSpec.setUiStateAfter) {
        var afterKeys = Object.keys(actionSpec.setUiStateAfter);
        if (afterKeys.length > 0) uiStateChanged = true;
        for (var s = 0; s < afterKeys.length; s++) {
          var sk = afterKeys[s];
          previewUiState[sk] = formatUiScalarText(
            evalUiValueExpr(actionSpec.setUiStateAfter[sk], evalCtx)
          );
        }
      }

      var dispatchContextKey = snapshotContextKey(
        spaceId,
        state.activeViewerDid,
        state.tz,
        state.rowMode
      );
      try {
        var activeSurfaceId = (
          state.currentSnapshot &&
          state.currentSnapshot.spaceId === spaceId &&
          state.currentSnapshot.surfaceId
        )
          ? state.currentSnapshot.surfaceId
          : undefined;
        var res = await fetch(
          "/api/spaces/" + encodeURIComponent(spaceId) +
            "/handlers/" + encodeURIComponent(actionSpec.handlerName),
          {
            method: "POST",
            headers: { "content-type": "application/json" },
            body: JSON.stringify({
              callerDid: state.activeViewerDid,
              args: evaluatedArgs,
              uiState: previewUiState,
              surfaceId: activeSurfaceId,
              tz: state.tz,
              rowMode: state.rowMode,
              rttMs: state.rttMs
            })
          }
        );
        var data = await res.json();
        if (!res.ok || !data.ok) {
          showToast(
            "Refused " + actionSpec.handlerName + ": " +
              (data.error || ("HTTP " + res.status)),
            "err"
          );
          return;
        }
        state.spaceUiState[spaceId] = previewUiState;
        showToast("", "");
        applyIncomingSnapshotPayload(data, dispatchContextKey);
        if (uiStateChanged) {
          sendWsSubscribe();
        }
      } catch (err) {
        showToast("Dispatch error: " + String(err), "err");
      }
    }
  }

  function sendWsSubscribe() {
    if (!state.ws || state.ws.readyState !== WebSocket.OPEN) return;
    if (!state.activeSpaceId) return;
    state.ws.send(
      JSON.stringify({
        type: "subscribe",
        spaceId: state.activeSpaceId,
        viewerDid: state.activeViewerDid,
        tz: state.tz,
        rowMode: state.rowMode,
        rttMs: state.rttMs,
        uiState: getClientUiState(state.activeSpaceId)
      })
    );
  }

  function connectWebSocket() {
    try {
      if (state.ws) {
        try {
          state.ws.close();
        } catch (_e) {
          // Ignore closing errors.
        }
      }
      var proto = location.protocol === "https:" ? "wss:" : "ws:";
      var params = new URLSearchParams();
      if (state.activeSpaceId) params.set("spaceId", state.activeSpaceId);
      if (state.activeViewerDid) params.set("viewerDid", state.activeViewerDid);
      params.set("tz", state.tz);
      params.set("rowMode", state.rowMode);
      var ws = new WebSocket(proto + "//" + location.host + "/ws?" + params.toString());
      state.ws = ws;
      state.wsStatus = "connecting";
      renderTelemetryStrip();

      ws.addEventListener("open", function () {
        state.wsStatus = "open";
        sendWsSubscribe();
        renderTelemetryStrip();
      });

      ws.addEventListener("message", function (ev) {
        if (typeof ev.data !== "string") return;
        try {
          var frame = JSON.parse(ev.data);
          if (frame && frame.type === "surface" && frame.payload) {
            applyIncomingSnapshotPayload(frame.payload);
          }
        } catch (_err) {
          // Ignore non-JSON frames.
        }
      });

      ws.addEventListener("close", function () {
        if (state.ws === ws) {
          state.wsStatus = "offline";
          renderTelemetryStrip();
        }
      });

      ws.addEventListener("error", function () {
        if (state.ws === ws) {
          state.wsStatus = "offline";
          renderTelemetryStrip();
        }
      });
    } catch (_err) {
      state.wsStatus = "offline";
      renderTelemetryStrip();
    }
  }

  async function loadMountedSpaceBundleIntoCompiler(spaceId) {
    try {
      var res = await fetch("/api/spaces/" + encodeURIComponent(spaceId) + "/bundle");
      var data = await res.json();
      if (!res.ok || !data.ok) {
        showToast(data.error || "Unable to load space bundle", "err");
        return;
      }
      if (els.compilerInput && data.sourceText) {
        els.compilerInput.value = data.sourceText;
      }
      if (els.compilerOutput) {
        els.compilerOutput.textContent = JSON.stringify(
          {
            spaceId: data.spaceId,
            patternFile: data.patternFile,
            planHash: data.bundle.planHash,
            relations: data.bundle.relations.length,
            operators: data.bundle.operators.length,
            functions: data.bundle.functions.length,
            handlers: (data.bundle.handlers || []).map(function (h) { return h.name; }),
            views: (data.bundle.views || []).map(function (v) { return v.name; }),
            legacyNodes: data.bundle.legacyNodes,
            diagnostics: data.bundle.diagnostics
          },
          null,
          2
        );
      }
    } catch (err) {
      showToast("Bundle fetch error: " + String(err), "err");
    }
  }

  async function runLiveCompile() {
    if (!els.compilerInput || !els.compilerOutput) return;
    var sourceText = els.compilerInput.value;
    els.compilerOutput.textContent = "Compiling and running .wasm PlanVerifier...";
    try {
      var res = await fetch("/api/compile", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ sourceText: sourceText })
      });
      var data = await res.json();
      els.compilerOutput.textContent = JSON.stringify(data, null, 2);
    } catch (err) {
      els.compilerOutput.textContent = "Compiler request failed: " + String(err);
    }
  }

  function wireStaticControls() {
    if (els.toastDismiss) {
      els.toastDismiss.addEventListener("click", function () {
        showToast("", "");
      });
    }
    if (els.ctrlTz) {
      els.ctrlTz.addEventListener("change", function () {
        state.tz = els.ctrlTz.value || "UTC";
        sendWsSubscribe();
        refreshActiveSurface();
      });
    }
    if (els.ctrlRowMode) {
      els.ctrlRowMode.addEventListener("change", function () {
        state.rowMode = els.ctrlRowMode.value === "cleared" ? "cleared" : "fail";
        sendWsSubscribe();
        refreshActiveSurface();
      });
    }
    if (els.ctrlRtt) {
      els.ctrlRtt.addEventListener("change", function () {
        state.rttMs = Number(els.ctrlRtt.value || "0") || 0;
        sendWsSubscribe();
        refreshActiveSurface();
      });
    }
    if (els.btnRefresh) {
      els.btnRefresh.addEventListener("click", function () {
        refreshActiveSurface();
      });
    }
    if (els.compilerInput) {
      els.compilerInput.value = GENERIC_SAMPLE_SOURCE;
    }
    if (els.btnPresetValid) {
      els.btnPresetValid.addEventListener("click", function () {
        if (els.compilerInput) els.compilerInput.value = GENERIC_SAMPLE_SOURCE;
        runLiveCompile();
      });
    }
    if (els.btnPresetForbidden) {
      els.btnPresetForbidden.addEventListener("click", function () {
        if (els.compilerInput) els.compilerInput.value = FORBIDDEN_SKIP_SAMPLE_SOURCE;
        runLiveCompile();
      });
    }
    if (els.btnCompileRun) {
      els.btnCompileRun.addEventListener("click", function () {
        runLiveCompile();
      });
    }
  }

  async function bootstrap() {
    wireStaticControls();
    try {
      var res = await fetch("/api/bootstrap");
      var data = await res.json();
      if (!res.ok || !data.ok) {
        showToast(data.error || "Bootstrap failed", "err");
        return;
      }
      state.identities = Array.isArray(data.identities) ? data.identities : [];
      state.spaces = Array.isArray(data.spaces) ? data.spaces : [];
      state.compilationStats = Array.isArray(data.compilationStats)
        ? data.compilationStats
        : [];
      state.runtimeMetrics = data.runtimeMetrics || null;
      state.lastOp = data.lastOp || null;

      if (state.identities.length > 0) {
        state.activeViewerDid = state.identities[0].did;
      }
      if (state.spaces.length > 0) {
        state.activeSpaceId = state.spaces[0].spaceId;
      }

      renderIdentityBar();
      renderSpaceTabs();
      renderInspectorSpaceButtons();
      renderTelemetryStrip();
      connectWebSocket();
      await refreshActiveSurface();
    } catch (err) {
      showToast("Bootstrap error: " + String(err), "err");
    }
  }

  if (
    typeof customElements !== "undefined" &&
    typeof customElements.whenDefined === "function"
  ) {
    Promise.all([
      customElements.whenDefined("cf-button"),
      customElements.whenDefined("cf-markdown")
    ]).then(function () {
      if (state.currentSnapshot) {
        renderCurrentSnapshot();
      }
    });
  }

  bootstrap();
})();
`;

/** Renders the self-contained, pattern-agnostic HTML application shell. */
export function renderDemoHtml(): string {
  return `<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="utf-8" />
  <meta name="viewport" content="width=device-width, initial-scale=1" />
  <title>Compiled Relational Runtime — SpaceHost</title>
  <style>${DEMO_STYLES}</style>
  <script type="module" src="/assets/cf-ui.js?v=es2022"></script>
</head>
<body>
  <div class="host-shell">
    <header class="host-chrome">
      <div class="chrome-top">
        <div>
          <h1 class="brand-title">Compiled Relational Runtime — SpaceHost</h1>
          <div class="brand-sub">Declarative PlanBundle · Safe-Rust WASM SSA VM · DemandIvmEngine · Split CFC</div>
        </div>
        <div class="chrome-controls">
          <label class="ctrl-label" for="ctrl-tz">
            TZ
            <select id="ctrl-tz">
              <option value="UTC">UTC</option>
              <option value="America/Los_Angeles">America/Los_Angeles</option>
              <option value="America/New_York">America/New_York</option>
              <option value="Europe/Berlin">Europe/Berlin</option>
              <option value="Asia/Tokyo">Asia/Tokyo</option>
            </select>
          </label>
          <label class="ctrl-label" for="ctrl-row-mode">
            CFC §8.17
            <select id="ctrl-row-mode">
              <option value="cleared" selected>cleared (skip audited)</option>
              <option value="fail">fail (strict)</option>
            </select>
          </label>
          <label class="ctrl-label" for="ctrl-rtt">
            WAN RTT
            <select id="ctrl-rtt">
              <option value="0">0 ms</option>
              <option value="50">50 ms</option>
              <option value="150">150 ms</option>
            </select>
          </label>
          <button id="btn-refresh" type="button" class="cf-btn cf-btn-secondary cf-btn-sm">Refresh</button>
          <a href="/explainer" target="_blank" rel="noopener" class="cf-btn cf-btn-ghost cf-btn-sm">Prototype Explainer ↗</a>
          <a href="/docs/specs/compiled-row-runtime/explainer.html" target="_blank" rel="noopener" class="cf-btn cf-btn-ghost cf-btn-sm">New Spec Explainer (#10481) ↗</a>
        </div>
      </div>

      <div id="identity-bar" class="identity-bar" aria-label="Viewer identity switcher"></div>
      <nav id="space-tabs" class="space-tabs" role="tablist" aria-label="Mounted spaces"></nav>
      <div id="telemetry-strip" class="telemetry-strip" aria-live="polite"></div>
    </header>

    <details class="inspector-drawer">
      <summary>Compiler &amp; PlanBundle Inspector</summary>
      <div class="inspector-body">
        <div class="inspector-pane">
          <div class="cf-row-between">
            <strong>Live .tsx Compiler &amp; .wasm PlanVerifier (/api/compile)</strong>
            <div class="cf-row">
              <button id="btn-preset-valid" type="button" class="cf-btn cf-btn-secondary cf-btn-sm">Valid Sample</button>
              <button id="btn-preset-forbidden" type="button" class="cf-btn cf-btn-warn cf-btn-sm">CFC §8.17 Reject Sample</button>
              <button id="btn-compile-run" type="button" class="cf-btn cf-btn-primary cf-btn-sm">Compile &amp; Verify</button>
            </div>
          </div>
          <div id="inspector-space-buttons" class="cf-row"></div>
          <textarea id="compiler-source" class="compiler-textarea" spellcheck="false" aria-label="Pattern TypeScript JSX source"></textarea>
          <pre id="compiler-output" class="inspector-pre">Click "Compile &amp; Verify" or load a mounted space .tsx source above.</pre>
        </div>
        <div class="inspector-pane">
          <strong>Active Surface Snapshot (UiTree · Views · SkipAuditRecords · WorkCounters)</strong>
          <pre id="snapshot-inspector" class="inspector-pre">Waiting for initial surface snapshot...</pre>
        </div>
      </div>
    </details>

    <div id="toast-banner" class="cf-banner cf-banner-err cf-row-between" role="alert" hidden>
      <span id="toast-text"></span>
      <button id="toast-dismiss" type="button" class="cf-btn cf-btn-ghost cf-btn-sm">Dismiss</button>
    </div>

    <div id="skip-banner" class="cf-banner cf-banner-warn" hidden></div>

    <main id="surface-mount" class="surface-stage" aria-live="polite">
      <div class="cf-muted">Loading mounted spaces from SpaceHost...</div>
    </main>
  </div>
  <script>${DEMO_CLIENT_SCRIPT}</script>
</body>
</html>
`;
}
