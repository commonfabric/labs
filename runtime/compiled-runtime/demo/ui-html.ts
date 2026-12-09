/**
 * Self-contained, zero-CDN HTML playground UI faithfully mirroring Common
 * Fabric's `FabriChat`, `Topics`, `Cozy Lunch Poll`, and `ProfileHome` apps
 * alongside the live TS/JSX compiler, `<TrustedSurface>`, and benchmarks.
 */

import {
  FABRICHAT_MANAGER_PATTERN_SOURCE,
  FABRICHAT_ROOM_PATTERN_SOURCE,
  LUNCH_POLL_PATTERN_SOURCE,
  PROFILE_HOME_PATTERN_SOURCE,
  TOPIC_DETAIL_PATTERN_SOURCE,
  TOPICS_PATTERN_SOURCE,
} from "../src/patterns/mod.ts";

const UNSAFE_SKIP_PRESET = [
  'const Items = defineRelation("items", {',
  '  primaryKey: "id",',
  '  columns: { id: "utf8", owner: "cap" },',
  "});",
  'const SecretTags = defineAspect("secret_tags", {',
  '  skipPolicy: "forbidden",',
  '  columns: { tag: "utf8" },',
  "});",
  "",
  'const badView = scan(Items).withAspect(SecretTags, { rowMode: "cleared" });',
].join("\n");

const REACTIVE_WRITE_PRESET = [
  'const Tasks = defineRelation("tasks", {',
  '  primaryKey: "id",',
  '  columns: { id: "utf8", title: "utf8" },',
  "});",
  "",
  "const badDerived = computed(() => {",
  '  Tasks.set("1", { title: "illegal reactive write" });',
  "  return 1;",
  "});",
].join("\n");

function serializePresetsJson(): string {
  const presets = {
    profileHome: PROFILE_HOME_PATTERN_SOURCE.trim(),
    topicsBoard: TOPICS_PATTERN_SOURCE.trim(),
    topicDetail: TOPIC_DETAIL_PATTERN_SOURCE.trim(),
    lunchPoll: LUNCH_POLL_PATTERN_SOURCE.trim(),
    fabrichatManager: FABRICHAT_MANAGER_PATTERN_SOURCE.trim(),
    fabrichatRoom: FABRICHAT_ROOM_PATTERN_SOURCE.trim(),
    unsafeSkip: UNSAFE_SKIP_PRESET,
    reactiveWrite: REACTIVE_WRITE_PRESET,
  };
  return JSON.stringify(presets)
    .replaceAll("<", "\\u003c")
    .replaceAll("\u2028", "\\u2028")
    .replaceAll("\u2029", "\\u2029");
}

const DEMO_HTML_CSS = `
:root {
  color-scheme: light;
  --bg: #f4f5f7;
  --surface: #ffffff;
  --surface-2: #f8fafc;
  --border: #d1d5db;
  --border-soft: #e5e7eb;
  --fg: #111827;
  --muted: #6b7280;
  --primary: #2563eb;
  --primary-fg: #ffffff;
  --secondary: #e5e7eb;
  --secondary-fg: #111827;
  --success: #15803d;
  --success-bg: #dcfce7;
  --warning: #b45309;
  --warning-bg: #fef3c7;
  --error: #dc2626;
  --error-bg: #fee2e2;
  --info: #0369a1;
  --info-bg: #e0f2fe;
  --mono: ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace;
  --sans: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif;
  font-family: var(--sans);
  font-size: 14px;
}
*, *::before, *::after { box-sizing: border-box; }
body {
  margin: 0;
  padding: 0.75rem;
  background: var(--bg);
  color: var(--fg);
  line-height: 1.45;
  -webkit-font-smoothing: antialiased;
}
.shell {
  max-width: 1360px;
  margin-inline: auto;
  display: flex;
  flex-direction: column;
  gap: 0.75rem;
}
.card {
  background: var(--surface);
  border: 1px solid var(--border-soft);
  border-radius: 10px;
  padding: 0.85rem 1rem;
}
.topbar {
  display: flex;
  flex-direction: column;
  gap: 0.65rem;
  position: sticky;
  top: 0;
  z-index: 20;
  box-shadow: 0 2px 8px rgba(15, 23, 42, 0.06);
}
.topbar-head {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: 0.65rem;
}
.brand h1 {
  margin: 0;
  font-size: 1.12rem;
  letter-spacing: -0.015em;
}
.brand-sub {
  font-size: 0.78rem;
  color: var(--muted);
}
.viewer-switcher {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 0.35rem;
}
.viewer-btn {
  display: inline-flex;
  align-items: center;
  gap: 0.35rem;
  padding: 0.32rem 0.6rem;
  border-radius: 999px;
  border: 1px solid var(--border);
  background: var(--surface-2);
  color: var(--fg);
  cursor: pointer;
  font-size: 0.8rem;
  font-weight: 600;
}
.viewer-btn.active {
  background: #111827;
  color: #ffffff;
  border-color: #111827;
}
.viewer-pill-badge {
  display: inline-flex;
  align-items: center;
  gap: 0.35rem;
  padding: 0.25rem 0.55rem;
  border-radius: 999px;
  background: var(--surface-2);
  border: 1px solid var(--border);
  font-size: 0.78rem;
}
.telemetry-details {
  border-top: 1px solid var(--border-soft);
  padding-top: 0.4rem;
}
.telemetry-summary {
  cursor: pointer;
  font-family: var(--mono);
  font-size: 0.74rem;
  font-weight: 600;
  color: var(--muted);
  user-select: none;
}
.telemetry-strip {
  display: flex;
  flex-wrap: wrap;
  gap: 0.4rem;
  align-items: center;
  font-family: var(--mono);
  font-size: 0.73rem;
  color: var(--muted);
  padding-top: 0.4rem;
}
.telemetry-chip {
  background: var(--surface-2);
  border: 1px solid var(--border-soft);
  border-radius: 6px;
  padding: 0.16rem 0.45rem;
}
.telemetry-chip strong {
  color: var(--fg);
}
.btn, select, input, textarea {
  font: inherit;
  border-radius: 7px;
  border: 1px solid var(--border);
  background: var(--surface);
  color: var(--fg);
  padding: 0.38rem 0.65rem;
}
.btn {
  cursor: pointer;
  font-weight: 600;
  font-size: 0.82rem;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: 0.3rem;
  text-decoration: none;
  white-space: nowrap;
}
.btn-sm {
  padding: 0.24rem 0.5rem;
  font-size: 0.76rem;
}
.btn-primary {
  background: var(--primary);
  color: var(--primary-fg);
  border-color: var(--primary);
}
.btn-secondary {
  background: var(--secondary);
  color: var(--secondary-fg);
}
.btn-ghost {
  background: transparent;
  border-color: transparent;
  color: var(--muted);
}
.btn-ghost:hover {
  background: var(--surface-2);
  color: var(--fg);
}
.btn-warning {
  background: var(--warning-bg);
  color: var(--warning);
  border-color: #fcd34d;
}
.btn-danger {
  background: var(--error-bg);
  color: var(--error);
  border-color: #fca5a5;
}
.btn:disabled {
  opacity: 0.5;
  cursor: not-allowed;
}
.pill {
  display: inline-flex;
  align-items: center;
  gap: 0.25rem;
  padding: 0.12rem 0.45rem;
  border-radius: 999px;
  font-size: 0.73rem;
  font-weight: 600;
  border: 1px solid var(--border);
  background: var(--surface-2);
}
.pill-ok { color: var(--success); background: var(--success-bg); border-color: #86efac; }
.pill-warn { color: var(--warning); background: var(--warning-bg); border-color: #fcd34d; }
.pill-err { color: var(--error); background: var(--error-bg); border-color: #fca5a5; }
.pill-info { color: var(--info); background: var(--info-bg); border-color: #7dd3fc; }
.tabs {
  display: flex;
  flex-wrap: wrap;
  gap: 0.4rem;
}
.tab-btn {
  padding: 0.48rem 0.85rem;
  border-radius: 8px;
  border: 1px solid var(--border-soft);
  background: var(--surface);
  color: var(--muted);
  cursor: pointer;
  font-weight: 600;
  font-size: 0.85rem;
  display: inline-flex;
  align-items: center;
  gap: 0.35rem;
}
.tab-btn[aria-selected="true"] {
  background: #111827;
  color: #ffffff;
  border-color: #111827;
}
.tabpanel[hidden] { display: none; }
.row {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 0.45rem;
}
.muted { color: var(--muted); }
.mono { font-family: var(--mono); }
.grid-2 {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: 0.75rem;
}
.grid-3 {
  display: grid;
  grid-template-columns: repeat(3, minmax(0, 1fr));
  gap: 0.75rem;
}
@media (max-width: 900px) {
  .grid-2, .grid-3 { grid-template-columns: minmax(0, 1fr); }
  body { padding: 0.45rem; }
  .shell { gap: 0.5rem; }
  .topbar { position: static; padding: 0.6rem 0.75rem; gap: 0.45rem; }
  .brand h1 { font-size: 0.98rem; }
  .tabs { gap: 0.3rem; }
  .tab-btn { padding: 0.36rem 0.62rem; font-size: 0.8rem; }
}
@media (max-width: 640px) {
  .brand-sub { display: none; }
}

/* FabriChat */
.chat-layout {
  display: grid;
  grid-template-columns: 290px minmax(0, 1fr);
  gap: 0.9rem;
  align-items: start;
}
@media (max-width: 900px) {
  .chat-layout { grid-template-columns: minmax(0, 1fr); }
}
.chat-sidebar {
  background: var(--surface-2);
  border: 1px solid var(--border-soft);
  border-radius: 10px;
  padding: 0.75rem;
  display: flex;
  flex-direction: column;
  gap: 0.75rem;
}
.chat-room-btn {
  width: 100%;
  text-align: left;
  padding: 0.5rem 0.65rem;
  border-radius: 8px;
  border: 1px solid transparent;
  background: var(--surface);
  cursor: pointer;
  display: flex;
  flex-direction: column;
  gap: 0.15rem;
}
.chat-room-btn.active {
  border-color: #2563eb;
  background: #eff6ff;
}
.chat-main {
  display: flex;
  flex-direction: column;
  gap: 0.7rem;
  min-width: 0;
}
.chat-participant-chip {
  display: inline-flex;
  align-items: center;
  gap: 0.35rem;
  padding: 0.2rem 0.55rem;
  border-radius: 999px;
  background: var(--surface-2);
  border: 1px solid var(--border-soft);
  font-size: 0.78rem;
}
.chat-msg {
  border: 1px solid var(--border-soft);
  border-radius: 9px;
  padding: 0.6rem 0.75rem;
  background: var(--surface);
  display: flex;
  flex-direction: column;
  gap: 0.32rem;
}
.chat-msg-actions {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 0.2rem;
}
@media (hover: hover) and (pointer: fine) {
  .chat-msg-actions {
    opacity: 0;
    pointer-events: none;
    transition: opacity 110ms ease;
  }
  .chat-msg:hover .chat-msg-actions,
  .chat-msg:focus-within .chat-msg-actions,
  .chat-msg-actions.picker-open {
    opacity: 1;
    pointer-events: auto;
  }
}
.chat-quote {
  border-left: 3px solid #93c5fd;
  background: #f8fafc;
  padding: 0.25rem 0.55rem;
  font-size: 0.8rem;
  color: var(--muted);
  border-radius: 0 6px 6px 0;
}
.react-chip-wrap {
  display: inline-flex;
  align-items: center;
  gap: 0.12rem;
}
.react-chip {
  display: inline-flex;
  align-items: center;
  gap: 0.25rem;
  padding: 0.14rem 0.46rem;
  border-radius: 999px;
  border: 1px solid var(--border);
  background: var(--surface-2);
  cursor: pointer;
  font-size: 0.78rem;
}
.react-chip.mine {
  background: #dbeafe;
  border-color: #3b82f6;
  color: #1d4ed8;
  font-weight: 700;
}
.react-unreact-btn {
  border: none;
  background: transparent;
  color: var(--muted);
  cursor: pointer;
  padding: 0.08rem 0.24rem;
  border-radius: 4px;
  font-size: 0.72rem;
  line-height: 1;
}
.react-unreact-btn:hover {
  background: var(--error-bg);
  color: var(--error);
}
.react-picker-popover {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 0.3rem;
  padding: 0.38rem 0.5rem;
  background: var(--surface-2);
  border: 1px solid var(--border);
  border-radius: 8px;
  margin-top: 0.15rem;
}
.react-quick-btn {
  border: 1px solid transparent;
  background: var(--surface);
  border-radius: 6px;
  padding: 0.18rem 0.38rem;
  font-size: 0.95rem;
  cursor: pointer;
  line-height: 1.2;
}
.react-quick-btn:hover {
  border-color: var(--border);
  background: #eff6ff;
}
.chat-thread-link {
  border: none;
  background: transparent;
  color: #2563eb;
  padding: 0;
  font-size: 0.79rem;
  font-weight: 600;
  cursor: pointer;
  text-align: left;
  width: fit-content;
}
.chat-thread-link:hover {
  text-decoration: underline;
}
.demo-bench-drawer {
  background: var(--surface);
  border: 1px solid var(--border-soft);
  border-radius: 8px;
  padding: 0.42rem 0.7rem;
  margin-bottom: 0.6rem;
  font-family: var(--sans);
  font-size: 0.8rem;
}
.demo-bench-drawer > summary {
  cursor: pointer;
  color: var(--muted);
  font-weight: 600;
  user-select: none;
}
.mention-link {
  background: #eaf6ef;
  color: #31572c;
  border: 1px solid #b7e0c8;
  border-radius: 4px;
  padding: 0 0.3rem;
  font-family: var(--mono);
  font-size: 0.82em;
  cursor: pointer;
  font-weight: 600;
}
.thread-drawer {
  border-top: 2px solid var(--border-soft);
  margin-top: 0.5rem;
  padding-top: 0.75rem;
  background: #f8fafc;
  border-radius: 8px;
  padding: 0.75rem;
  display: flex;
  flex-direction: column;
  gap: 0.55rem;
}

/* Topics (TOPICS_THEME) */
.topics-screen {
  background: #fdfcf8;
  color: #26241f;
  font-family: "Iowan Old Style", "Palatino", "Georgia", serif;
  border: 1px solid #e4dfd1;
  border-radius: 12px;
  padding: 1rem;
}
.topics-screen input,
.topics-screen textarea,
.topics-screen select {
  background: #ffffff;
  border-color: #e4dfd1;
  color: #26241f;
  font-family: var(--sans);
}
.topics-board-view {
  max-width: 840px;
  margin-inline: auto;
}
.topics-detail-view {
  max-width: 880px;
  margin-inline: auto;
}
.topics-board-view[hidden],
.topics-detail-view[hidden] {
  display: none;
}
.topics-card {
  background: #f6f3ea;
  border: 1px solid #e4dfd1;
  border-radius: 0.5rem;
  padding: 0.75rem 0.9rem;
}
.topics-card-clickable {
  cursor: pointer;
  transition: border-color 120ms ease, box-shadow 120ms ease;
}
.topics-card-clickable:hover {
  border-color: #31572c;
}
.topics-card.active {
  border-color: #31572c;
  box-shadow: 0 0 0 1px #31572c;
}
.topics-open-btn {
  min-height: 36px;
  padding: 0.35rem 0.85rem;
  touch-action: manipulation;
}
.topics-nav-pill {
  padding: 0.24rem 0.58rem;
  border-radius: 999px;
  border: 1px solid #d5cebd;
  background: #f6f3ea;
  color: #26241f;
  font-family: var(--mono);
  font-size: 0.75rem;
  font-weight: 600;
  cursor: pointer;
  touch-action: manipulation;
}
.topics-nav-pill.active {
  background: #31572c;
  border-color: #31572c;
  color: #fdfcf8;
}
.topics-badge {
  display: inline-flex;
  align-items: center;
  padding: 0.14rem 0.48rem;
  border-radius: 999px;
  background: #31572c;
  color: #fdfcf8;
  font-family: var(--mono);
  font-size: 0.74rem;
  font-weight: 700;
}
.topics-btn-primary {
  background: #31572c;
  color: #fdfcf8;
  border-color: #31572c;
  font-family: var(--sans);
}
.topics-btn-accent {
  background: #a4531f;
  color: #fdfcf8;
  border-color: #a4531f;
  font-family: var(--sans);
}
.topics-snippet {
  margin-top: 0.22rem;
  font-size: 0.86rem;
  color: #5c574c;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
.topics-new-footer {
  display: flex;
  flex-wrap: wrap;
  align-items: flex-end;
  gap: 0.55rem;
  margin-top: 0.75rem;
  padding-top: 0.75rem;
  border-top: 1px solid #e4dfd1;
}
.topic-comment-row {
  border-left: 2px solid #e4dfd1;
  padding-left: 0.75rem;
  margin-bottom: 0.55rem;
}

/* Cozy Lunch Poll (POLL_THEME) */
.poll-screen {
  background: #f1f5ef;
  color: #1d2a1f;
  font-family: "Avenir Next", "Segoe UI", -apple-system, BlinkMacSystemFont, system-ui, sans-serif;
  border: 1px solid #cbd9cf;
  border-radius: 12px;
  padding: 1rem;
  max-width: 820px;
  margin-inline: auto;
}
.poll-winner-banner {
  padding: 14px 16px;
  margin-bottom: 14px;
  border: 2px solid #10b981;
  border-radius: 8px;
  background: #ecfdf5;
}
.poll-join-card {
  padding: 14px 16px;
  margin-bottom: 14px;
  border: 1px solid #fde68a;
  background: #fef3c7;
  border-radius: 8px;
}
.poll-option-card {
  margin-bottom: 10px;
  padding: 10px 12px;
  border: 1px solid #cbd9cf;
  border-radius: 8px;
  background: #ffffff;
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 10px;
}
.poll-rank-circle {
  min-width: 28px;
  height: 28px;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  border-radius: 9999px;
  background: #f3f4f6;
  color: #374151;
  font-size: 12px;
  font-weight: 700;
}
.poll-rank-circle.rank-first {
  background: #d1fae5;
  color: #065f46;
  border: 1px solid #6ee7b7;
}
.poll-art-thumb {
  width: 38px;
  height: 38px;
  border-radius: 8px;
  background: #f6faf4;
  border: 1px solid #e2ebe5;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  font-size: 20px;
  flex-shrink: 0;
}
.poll-vote-group {
  display: flex;
  flex-wrap: nowrap;
  gap: 6px;
  align-items: center;
}
.poll-vote-btn {
  width: 38px;
  height: 38px;
  padding: 0;
  border-radius: 8px;
  border: 1px solid #cbd5e1;
  background: #ffffff;
  color: #1f2937;
  cursor: pointer;
  font-size: 1.05rem;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  touch-action: manipulation;
  user-select: none;
  transition: transform 80ms ease, background-color 100ms ease, opacity 100ms ease;
}
.poll-vote-btn:active {
  transform: scale(0.96);
}
.poll-vote-btn.dimmed {
  opacity: 0.4;
}
.poll-vote-btn.active-green {
  background: #dcfce7;
  border: 2px solid #22c55e;
}
.poll-vote-btn.active-yellow {
  background: #fef9c3;
  border: 2px solid #eab308;
}
.poll-vote-btn.active-red {
  background: #fee2e2;
  border: 2px solid #ef4444;
}
.poll-remove-link {
  border: none;
  background: transparent;
  padding: 0;
  color: #6b7280;
  text-decoration: underline;
  font-size: 12px;
  cursor: pointer;
}
.poll-remove-link:hover {
  color: #dc2626;
}
.poll-went-pill {
  border: 1px solid #b7e0c8;
  background: #eaf6ef;
  color: #2f6f4e;
  border-radius: 999px;
  padding: 1px 8px;
  font-size: 11.5px;
  font-weight: 600;
  cursor: pointer;
}
.poll-remove-confirm {
  margin-top: 6px;
  padding: 6px 10px;
  border-radius: 6px;
  background: #fef2f2;
  border: 1px solid #fecaca;
  color: #991b1b;
  font-size: 12.5px;
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 8px;
}
.poll-swatch {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  min-width: 22px;
  height: 22px;
  padding: 0 6px;
  border-radius: 9999px;
  color: #ffffff;
  font-size: 11px;
  font-weight: 700;
}
.poll-history-card {
  margin-top: 14px;
  padding: 12px 16px;
  background: #fdf6ec;
  border: 1px solid #f0e0c8;
  border-radius: 8px;
}
.poll-stats-card {
  margin-top: 14px;
  padding: 12px 16px;
  background: #f3f0fb;
  border: 1px solid #ddd2f0;
  border-radius: 8px;
}
.poll-host-card {
  margin-top: 14px;
  padding: 12px 16px;
  background: #eff6ff;
  border: 1px solid #bfdbfe;
  border-radius: 8px;
}

/* Compiler & Benchmarks */
textarea.code {
  width: 100%;
  min-height: 240px;
  font-family: var(--mono);
  font-size: 0.79rem;
  line-height: 1.45;
  resize: vertical;
}
pre.dump {
  background: #0f172a;
  color: #e2e8f0;
  border-radius: 8px;
  padding: 0.7rem;
  font-family: var(--mono);
  font-size: 0.76rem;
  overflow-x: auto;
  max-height: 300px;
}
table {
  width: 100%;
  border-collapse: collapse;
  font-size: 0.8rem;
}
th, td {
  text-align: left;
  padding: 0.38rem 0.45rem;
  border-bottom: 1px solid var(--border-soft);
}
th {
  color: var(--muted);
  font-size: 0.72rem;
  text-transform: uppercase;
}
.waterfall-row {
  display: grid;
  grid-template-columns: 185px 1fr 78px;
  gap: 0.5rem;
  align-items: center;
  margin-top: 0.35rem;
  font-size: 0.8rem;
}
.bar-track {
  height: 8px;
  border-radius: 999px;
  background: var(--border-soft);
  overflow: hidden;
}
.wf-bar {
  height: 100%;
  background: #0284c7;
}
dialog#trusted-dialog {
  width: min(640px, 94vw);
  border-radius: 12px;
  border: 1px solid var(--border);
  background: var(--surface);
  color: var(--fg);
  padding: 1.15rem;
}
dialog::backdrop {
  background: rgba(15, 23, 42, 0.58);
}
`;

const DEMO_CLIENT_SCRIPT = `
const state = {
  viewer: "alice",
  roomId: "",
  topicId: "",
  topicsView: "board",
  tz: "UTC",
  s817Mode: "fail",
  rttMs: 50,
  chatFilter: "saved",
  replyToMessageId: "",
  replyToPreview: "",
  threadReplyToId: "",
  threadReplyToPreview: "",
  reactionPickerMsgId: "",
  activeThreadRootId: "",
  editingMessageId: "",
  editingTopicTitle: false,
  editingTopicBody: false,
  editingCommentId: "",
  selectedProfileViewer: "alice",
  editingOwnProfile: false,
  confirmRemoveOptionId: "",
  confirmResetVotes: false,
  confirmClearHistory: false,
  inFlightMutations: 0,
  serverState: null,
  ws: null,
  trustedSession: null,
};

function byId(id) {
  return document.getElementById(id);
}

function esc(val) {
  return String(val ?? "")
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;")
    .replaceAll("'", "&#39;");
}

function fmtBytes(bytes) {
  const n = Number(bytes || 0);
  const abs = Math.abs(n);
  const sign = n < 0 ? "-" : "";
  if (abs < 1024) return sign + Math.round(abs) + " B";
  if (abs < 1024 * 1024) return sign + (abs / 1024).toFixed(1) + " KiB";
  if (abs < 1024 * 1024 * 1024) {
    return sign + (abs / (1024 * 1024)).toFixed(2) + " MiB";
  }
  return sign + (abs / (1024 * 1024 * 1024)).toFixed(2) + " GiB";
}

function fmtNsec(nsecStr) {
  const raw = String(nsecStr || "0").replace(/n$/, "");
  const ms = Number(BigInt(raw) / 1000000n);
  if (!Number.isFinite(ms) || ms <= 0) return "";
  const d = new Date(ms);
  return d.toISOString().slice(11, 16);
}

function fmtIso(iso) {
  if (!iso) return "";
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return String(iso);
  const months = ["Jan","Feb","Mar","Apr","May","Jun","Jul","Aug","Sep","Oct","Nov","Dec"];
  return months[d.getUTCMonth()] + " " + d.getUTCDate() + ", " +
    String(d.getUTCHours()).padStart(2, "0") + ":" +
    String(d.getUTCMinutes()).padStart(2, "0");
}

function shortEntityBadge(id) {
  const s = String(id || "").trim().replace(/^\\//, "");
  if (!s.startsWith("of:fid1:")) return s;
  const body = s.slice(8);
  return body.length <= 8 ? s : "of:fid1:…" + body.slice(-8);
}

function cuisineEmoji(title) {
  const t = String(title || "").toLowerCase();
  if (t.includes("ramen") || t.includes("noodle")) return "🍜";
  if (t.includes("taco") || t.includes("taqueria")) return "🌮";
  if (t.includes("sushi")) return "🍣";
  if (t.includes("tartine") || t.includes("bakery") || t.includes("pizza")) return "🥐";
  if (t.includes("salad")) return "🥗";
  return "🍽️";
}

function highlightTopicMentions(text) {
  const safe = esc(text);
  return safe.replace(/(?:@|\\b)(top\\/[0-9]+)\\b/g, (full, id) =>
    '<button type="button" class="mention-link" data-jump-topic="' + esc(id) + '">' + esc(full) + "</button>"
  );
}

async function apiPost(path, payload) {
  const body = {
    viewer: state.viewer,
    roomId: state.roomId || undefined,
    topicId: state.topicId || undefined,
    tz: state.tz,
    s817Mode: state.s817Mode,
    rttMs: state.rttMs,
    chatFilter: state.chatFilter,
    ...(payload || {}),
  };
  state.inFlightMutations += 1;
  try {
    const res = await fetch(path, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify(body),
    });
    const data = await res.json();
    if (!res.ok && !data.errorCode) {
      showErrorBanner(data.error || "Request failed");
      throw new Error(data.error || "Request failed");
    }
    clearErrorBanner();
    if (data.state) renderApp(data.state);
    return data;
  } finally {
    state.inFlightMutations = Math.max(0, state.inFlightMutations - 1);
  }
}

function showErrorBanner(msg) {
  const el = byId("app-error-banner");
  if (!el) return;
  el.textContent = msg;
  el.hidden = false;
}

function clearErrorBanner() {
  const el = byId("app-error-banner");
  if (!el) return;
  el.textContent = "";
  el.hidden = true;
}

function stateQueryString() {
  const q = new URLSearchParams({
    viewer: state.viewer,
    tz: state.tz,
    s817Mode: state.s817Mode,
    rttMs: String(state.rttMs),
    chatFilter: state.chatFilter,
  });
  if (state.roomId) q.set("roomId", state.roomId);
  if (state.topicId) q.set("topicId", state.topicId);
  return q.toString();
}

async function refreshState() {
  const res = await fetch("/api/state?" + stateQueryString());
  const data = await res.json();
  renderApp(data);
  sendWsSubscribe();
}

function sendWsSubscribe() {
  if (state.ws && state.ws.readyState === WebSocket.OPEN) {
    state.ws.send(JSON.stringify({
      type: "subscribe",
      viewer: state.viewer,
      roomId: state.roomId || undefined,
      topicId: state.topicId || undefined,
      tz: state.tz,
      s817Mode: state.s817Mode,
      rttMs: state.rttMs,
      chatFilter: state.chatFilter,
    }));
  }
}

function switchTab(tabId) {
  const tabBtns = document.querySelectorAll('[role="tab"]');
  for (const b of tabBtns) {
    const selected = b.id === tabId;
    b.setAttribute("aria-selected", selected ? "true" : "false");
    const panel = byId(b.getAttribute("aria-controls"));
    if (panel) panel.hidden = !selected;
  }
}

function openTopicDetail(topicId) {
  if (!topicId) return;
  state.topicId = topicId;
  state.topicsView = "detail";
  state.editingTopicTitle = false;
  state.editingTopicBody = false;
  state.editingCommentId = "";
  switchTab("tab-topics");
  if (state.serverState) {
    renderTopics(state.serverState);
  }
  const panel = byId("panel-topics");
  if (panel && panel.getBoundingClientRect().top < 0) {
    panel.scrollIntoView({ block: "start" });
  }
  refreshState();
}

function closeTopicDetail() {
  state.topicsView = "board";
  state.editingTopicTitle = false;
  state.editingTopicBody = false;
  state.editingCommentId = "";
  if (state.serverState) {
    renderTopics(state.serverState);
  }
}

async function castPollVote(btn) {
  const optionId = btn.getAttribute("data-cast-opt");
  const voteType = btn.getAttribute("data-cast-color");
  if (!optionId || !voteType) return;

  // Apply immediate optimistic active + sibling-dimmed feedback on the vote row.
  const group = btn.closest(".poll-vote-group");
  if (group) {
    const activeCls = "active-" + voteType;
    const wasActive = btn.classList.contains(activeCls);
    const siblings = group.querySelectorAll(".poll-vote-btn");
    for (const sib of siblings) {
      sib.classList.remove("active-green", "active-yellow", "active-red", "dimmed");
    }
    if (!wasActive) {
      btn.classList.add(activeCls);
      for (const sib of siblings) {
        if (sib !== btn) sib.classList.add("dimmed");
      }
    }
  }

  const res = await apiPost("/api/poll/vote", { optionId, voteType });
  const banner = byId("poll-op-banner");
  if (res.errorCode === "JoinNeedsProfile") {
    if (banner) {
      banner.textContent = res.message || "Create a #profile before voting.";
      banner.style.color = "#b45309";
    }
    const nameInput = byId("poll-prof-name");
    if (nameInput) {
      nameInput.scrollIntoView({ block: "center" });
      nameInput.focus();
    }
    return;
  }
  if (banner && res.counters) {
    banner.style.color = "";
    banner.textContent =
      "Keyed vote (" + res.action + ") · key=" + res.voteKey +
      " · rowsVisited=" + res.counters.rowsVisited +
      " · walRecords=" + res.counters.walRecordsWritten;
  }
}

function renderApp(data) {
  if (!data) return;
  state.serverState = data;
  if (data.fabrichat && data.fabrichat.activeRoomId) {
    state.roomId = data.fabrichat.activeRoomId;
  }
  if (!state.topicId && data.topics && data.topics.selectedTopicId) {
    state.topicId = data.topics.selectedTopicId;
  }

  renderTopBar(data);
  renderFabriChat(data);
  renderTopics(data);
  renderLunchPoll(data);
  renderProfiles(data);
  renderTrustedCard(data);
}

function renderTopBar(data) {
  const viewersEl = byId("viewer-switcher");
  viewersEl.innerHTML = data.allViewers.map((v) => {
    const active = v.key === data.viewerKey ? "active" : "";
    const offerDot = v.pendingOffers > 0
      ? '<span class="pill pill-warn">' + v.pendingOffers + "</span>"
      : "";
    return '<button type="button" class="viewer-btn ' + active + '" data-viewer="' +
      esc(v.key) + '">' + esc(v.avatar) + " " + esc(v.name) + offerDot + "</button>";
  }).join("");
  for (const btn of viewersEl.querySelectorAll("[data-viewer]")) {
    btn.addEventListener("click", () => {
      state.viewer = btn.dataset.viewer;
      state.selectedProfileViewer = state.viewer;
      state.replyToMessageId = "";
      state.replyToPreview = "";
      state.threadReplyToId = "";
      state.threadReplyToPreview = "";
      state.reactionPickerMsgId = "";
      state.activeThreadRootId = "";
      state.editingMessageId = "";
      state.editingOwnProfile = false;
      state.confirmRemoveOptionId = "";
      refreshState();
    });
  }

  const badgeEl = byId("active-profile-badge");
  if (data.viewerProfile) {
    const p = data.viewerProfile;
    const face = data.viewerFace;
    const gh = (p.verifiedIdentities || []).find((i) => i.type === "github.login");
    const ghChip = gh
      ? '<span class="pill pill-ok">' + esc(gh.value) + " ✓</span>"
      : "";
    badgeEl.innerHTML = '<span class="viewer-pill-badge">' +
      "<span>" + esc((face && face.avatar) || p.avatar) + "</span>" +
      "<strong>" + esc(p.name) + "</strong>" + ghChip + "</span>";
  } else {
    badgeEl.innerHTML =
      '<button id="btn-top-create-profile" type="button" class="btn btn-sm btn-warning">' +
      "No #profile yet — Create Profile</button>";
    byId("btn-top-create-profile").addEventListener("click", () => {
      state.selectedProfileViewer = state.viewer;
      switchTab("tab-profiles");
    });
  }

  const op = data.lastOp;
  const mem = data.memory;
  const m = data.metrics;
  byId("telemetry-strip").innerHTML =
    '<span class="telemetry-chip">lastOp: <strong>' + esc(op.opName) + "</strong></span>" +
    '<span class="telemetry-chip">WASM: <strong>' + op.wasmExecUs.toFixed(1) + " µs</strong></span>" +
    '<span class="telemetry-chip">WAL: <strong>' + op.walCommitMs.toFixed(2) + " ms</strong></span>" +
    '<span class="telemetry-chip">rowsVisited: <strong>' + op.counters.rowsVisited + "</strong></span>" +
    '<span class="telemetry-chip">walRecords: <strong>' + op.counters.walRecordsWritten + "</strong></span>" +
    '<span class="telemetry-chip">headSeq: <strong>' + m.headSeq + "</strong></span>" +
    '<span class="telemetry-chip">V8 Heap: <strong>' + fmtBytes(mem.v8HeapUsedBytes) + "</strong></span>" +
    '<span class="telemetry-chip">WASM Arena: <strong>' + fmtBytes(mem.wasmLinearMemoryBytes) + "</strong></span>" +
    '<span class="telemetry-chip">SQLite Disk: <strong>' + fmtBytes(mem.sqliteDiskBytes) + "</strong></span>" +
    '<span class="telemetry-chip">RSS: <strong>' + fmtBytes(mem.rssBytes) + "</strong></span>";
}

function renderInlineProfileCreate(containerId, sourceTag) {
  const host = byId(containerId);
  if (!host) return;
  host.innerHTML =
    '<div class="card" style="border-color:#fde68a; background:#fffbeb">' +
    '<div class="row" style="justify-content:space-between; margin-bottom:0.4rem">' +
    "<strong>Create your #profile</strong>" +
    '<span class="pill pill-warn">wish({ query: "#profile" })</span></div>' +
    '<p class="muted" style="margin:0 0 0.55rem; font-size:0.84rem">' +
    "Common Fabric apps share your single #profile cell. Create one once and FabriChat, Topics, and Cozy Lunch Poll resolve it immediately.</p>" +
    '<div class="row">' +
    '<input id="' + sourceTag + '-prof-name" type="text" placeholder="Your name (e.g. Jordan Lee)" style="flex:1; min-width:160px" />' +
    '<input id="' + sourceTag + '-prof-avatar" type="text" value="🦊" style="width:64px; text-align:center" aria-label="Avatar" />' +
    '<input id="' + sourceTag + '-prof-bio" type="text" placeholder="Short bio (optional)" style="flex:1; min-width:160px" />' +
    '<button id="' + sourceTag + '-prof-submit" type="button" class="btn btn-primary">Create #profile</button>' +
    "</div></div>";

  byId(sourceTag + "-prof-submit").addEventListener("click", async () => {
    const name = byId(sourceTag + "-prof-name").value.trim();
    const avatar = byId(sourceTag + "-prof-avatar").value.trim() || "🦊";
    const bio = byId(sourceTag + "-prof-bio").value.trim();
    if (!name) return;
    await apiPost("/api/profile/create", { name, avatar, bio });
  });
}

function renderFabriChat(data) {
  const fc = data.fabrichat;
  const offers = (data.viewerInbox || []).filter((o) => o.status === "pending");
  const inboxEl = byId("chat-inbox-list");
  if (offers.length === 0) {
    inboxEl.innerHTML = '<div class="muted" style="font-size:0.8rem">No pending ShareInbox offers.</div>';
  } else {
    inboxEl.innerHTML = offers.map((o) =>
      '<div class="card" style="padding:0.55rem; margin-bottom:0.4rem; background:#ffffff">' +
      '<div style="font-weight:600; font-size:0.82rem">' + esc(o.title) + "</div>" +
      '<div class="muted" style="font-size:0.74rem; margin-bottom:0.35rem">' + esc(o.kind) + "</div>" +
      '<div class="row">' +
      '<button type="button" class="btn btn-sm btn-primary" data-accept-offer="' + esc(o.id) + '">Accept</button>' +
      '<button type="button" class="btn btn-sm btn-secondary" data-dismiss-offer="' + esc(o.id) + '">Dismiss</button>' +
      "</div></div>"
    ).join("");
    for (const btn of inboxEl.querySelectorAll("[data-accept-offer]")) {
      btn.addEventListener("click", () =>
        apiPost("/api/profile/inbox/accept", { offerId: btn.dataset.acceptOffer })
      );
    }
    for (const btn of inboxEl.querySelectorAll("[data-dismiss-offer]")) {
      btn.addEventListener("click", () =>
        apiPost("/api/profile/inbox/dismiss", { offerId: btn.dataset.dismissOffer })
      );
    }
  }

  // Filter buttons
  byId("chat-filter-saved").className = "btn btn-sm " +
    (fc.filter === "saved" ? "btn-primary" : "btn-secondary");
  byId("chat-filter-archived").className = "btn btn-sm " +
    (fc.filter === "archived" ? "btn-primary" : "btn-secondary");

  // Room list
  const roomsEl = byId("chat-rooms-list");
  if (fc.rooms.length === 0) {
    roomsEl.innerHTML = '<div class="muted" style="font-size:0.8rem">No ' + esc(fc.filter) + " rooms.</div>";
  } else {
    roomsEl.innerHTML = fc.rooms.map((r) => {
      const active = r.id === fc.activeRoomId ? "active" : "";
      const tag = r.requiresTeamEng
        ? '<span class="pill pill-warn">TeamEng</span>'
        : r.kind === "direct"
        ? '<span class="pill pill-info">1:1 DM</span>'
        : '<span class="pill">Group</span>';
      return '<button type="button" class="chat-room-btn ' + active + '" data-room-id="' + esc(r.id) +
        '" title="#' + esc(r.slug) + " · " + esc(r.id) + '">' +
        '<div class="row" style="justify-content:space-between; width:100%">' +
        "<strong>" + esc(r.title) + "</strong>" + tag + "</div>" +
        '<div class="muted" style="font-size:0.75rem">' + r.messageCount +
        (r.messageCount === 1 ? " message" : " messages") + "</div>" +
        "</button>";
    }).join("");
    for (const btn of roomsEl.querySelectorAll("[data-room-id]")) {
      btn.addEventListener("click", () => {
        state.roomId = btn.dataset.roomId;
        state.activeThreadRootId = "";
        state.replyToMessageId = "";
        state.replyToPreview = "";
        state.threadReplyToId = "";
        state.threadReplyToPreview = "";
        state.reactionPickerMsgId = "";
        refreshState();
      });
    }
  }

  // Main Pane
  const mainEl = byId("chat-room-main");
  const rv = fc.roomView;
  if (rv.status === "refused") {
    const firstRoom = fc.allVisibleRooms && fc.allVisibleRooms[0];
    const fallbackBtn = firstRoom
      ? '<button id="btn-chat-fallback-room" type="button" class="btn btn-sm btn-primary" style="margin-top:0.55rem">Open ' +
        esc(firstRoom.title) + "</button>"
      : "";
    mainEl.innerHTML =
      '<div class="card" style="border-color:#fca5a5; background:#fef2f2">' +
      "<strong>Access Refused</strong>" +
      '<p class="muted" style="margin:0.35rem 0 0">' + esc(rv.reason) + "</p>" +
      fallbackBtn +
      "</div>";
    const fb = byId("btn-chat-fallback-room");
    if (fb && firstRoom) {
      fb.addEventListener("click", () => {
        state.roomId = firstRoom.id;
        refreshState();
      });
    }
    return;
  }

  const room = rv.room;
  const isOwner = rv.accessLevel === "OWNER";
  const isArchived = room.catalogState === "archived";
  const participantsHtml = rv.participants.map((p) => {
    const isSelf = p.principalDid === data.viewerDid;
    const mark = p.sameNameMark ? '<span class="mono muted">' + esc(p.sameNameMark) + "</span>" : "";
    const ownerTag = p.isOwner
      ? '<span class="pill">owner</span>'
      : p.accessLevel === "READ"
      ? '<span class="pill pill-warn">read-only</span>'
      : "";
    const dmBtn = !isSelf && fc.canSend
      ? '<button type="button" class="btn btn-sm btn-ghost" title="Open 1:1 DM" data-dm-did="' +
        esc(p.principalDid) + '">💬</button>'
      : "";
    return '<span class="chat-participant-chip">' +
      "<span>" + esc(p.avatar || "🙂") + "</span>" +
      "<strong>" + esc(p.name) + "</strong>" + mark + ownerTag + dmBtn +
      "</span>";
  }).join("");

  const addMemberCandidates = data.allViewers.filter((v) =>
    v.hasProfile && !room.memberDids.includes(v.did)
  );
  const addMemberBar = isOwner && room.kind !== "direct" && addMemberCandidates.length > 0
    ? '<div class="row" style="padding:0.45rem 0.6rem; background:#f8fafc; border:1px solid var(--border-soft); border-radius:8px">' +
      '<span class="pill pill-info">&lt;TrustedSurface&gt; ChatAddMemberSurface</span>' +
      '<select id="chat-add-member-select">' +
      addMemberCandidates.map((c) => '<option value="' + esc(c.did) + '">' + esc(c.name) + "</option>").join("") +
      "</select>" +
      '<button id="btn-chat-add-member" type="button" class="btn btn-sm btn-primary">+ Add Member (Send Offer)</button>' +
      "</div>"
    : "";

  const renderMessageRow = (msg, inThread) => {
    const r = msg.record;
    const rights = msg.messageRights || { canEdit: false, canDelete: false, canObliterate: false };
    const isDeleted = typeof r.body !== "string";
    const pickerOpen = !isDeleted && fc.canSend && state.reactionPickerMsgId === r.id;
    const quoteHtml = msg.quotedMessage
      ? '<div class="chat-quote">Replying to <strong>' +
        esc(msg.quotedMessage.authorName) + "</strong>: " +
        esc(msg.quotedMessage.displayBody) + "</div>"
      : "";
    const bodyHtml = isDeleted
      ? '<div class="muted" style="font-style:italic">' + esc(msg.displayBody) + "</div>"
      : "<div>" + highlightTopicMentions(msg.displayBody) +
        (r.editedAtNsec && !isDeleted
          ? ' <span class="muted" style="font-size:0.75rem">(edited)</span>'
          : "") +
        "</div>";

    const editFormHtml = state.editingMessageId === r.id && rights.canEdit
      ? '<div class="row" style="margin-top:0.25rem">' +
        '<input id="chat-edit-input" type="text" value="' + esc(r.body || "") + '" style="flex:1" />' +
        '<button type="button" class="btn btn-sm btn-primary" data-save-edit="' + esc(r.id) + '">Save</button>' +
        '<button type="button" class="btn btn-sm btn-secondary" data-cancel-edit="1">Cancel</button>' +
        "</div>"
      : "";

    const activeTallies = (msg.reactions || []).filter((t) => t && t.count > 0);
    const reactionsRowHtml = activeTallies.length > 0
      ? '<div class="row" style="margin-top:0.15rem; gap:0.35rem">' +
        activeTallies.map((t) => {
          const mine = t.mine ? "mine" : "";
          const namesTip = t.reactors && t.reactors.length > 0
            ? t.reactors.map((x) => x.name + (x.sameNameMark || "")).join(", ")
            : t.emoji;
          const unreactBtn = t.mine && fc.canSend && !isDeleted
            ? '<button type="button" class="react-unreact-btn" title="Remove my reaction" data-unreact-msg="' +
              esc(r.id) + '" data-unreact-emoji="' + esc(t.emoji) + '">✕</button>'
            : "";
          return '<span class="react-chip-wrap">' +
            '<button type="button" class="react-chip ' + mine + '" title="' + esc(namesTip) +
            '" data-react-msg="' + esc(r.id) + '" data-react-emoji="' + esc(t.emoji) + '"' +
            (fc.canSend && !isDeleted ? "" : " disabled") + ">" + esc(t.emoji) +
            " <span>" + t.count + "</span></button>" + unreactBtn + "</span>";
        }).join("") +
        "</div>"
      : "";

    const pickerHtml = pickerOpen
      ? '<div class="react-picker-popover">' +
        fc.quickReactions.map((emoji) =>
          '<button type="button" class="react-quick-btn" title="React with ' + esc(emoji) +
          '" data-react-msg="' + esc(r.id) + '" data-react-emoji="' + esc(emoji) + '">' +
          esc(emoji) + "</button>"
        ).join("") +
        '<input id="custom-react-input-' + esc(r.id) +
        '" type="text" placeholder="Any emoji" maxlength="16" style="width:94px; padding:0.2rem 0.45rem; font-size:0.8rem" />' +
        '<button type="button" class="btn btn-sm btn-secondary" data-custom-react-msg="' +
        esc(r.id) + '">React</button>' +
        "</div>"
      : "";

    const repliesCount = msg.place ? msg.place.replies : 0;
    const inAThread = Boolean(r.replyTo && r.replyTo.thread);
    const threadLinkHtml = !inThread && repliesCount > 0
      ? '<button type="button" class="chat-thread-link" data-open-thread="' + esc(r.id) + '">' +
        (repliesCount === 1 ? "1 reply" : repliesCount + " replies") + "</button>"
      : !inThread && inAThread
      ? '<button type="button" class="chat-thread-link" data-open-thread="' +
        esc(r.replyTo.thread) + '">In a thread</button>'
      : "";

    const reactToggleBtn = !isDeleted && fc.canSend
      ? '<button type="button" class="btn btn-sm btn-ghost" title="' +
        (pickerOpen ? "Close reactions" : "Add reaction") +
        '" data-toggle-react-picker="' + esc(r.id) + '">' +
        (pickerOpen ? "✕" : "☺+") + "</button>"
      : "";
    const replyBtn = !isDeleted && fc.canSend
      ? '<button type="button" class="btn btn-sm btn-ghost" data-reply-msg="' + esc(r.id) +
        '" data-reply-in-thread="' + (inThread ? "1" : "0") +
        '" data-reply-preview="' + esc(msg.authorName + ": " + msg.displayBody.slice(0, 60)) + '">Reply</button>'
      : "";
    const threadBtn = !isDeleted && !inThread && !inAThread
      ? '<button type="button" class="btn btn-sm btn-ghost" data-open-thread="' + esc(r.id) + '">Thread</button>'
      : "";
    const editBtn = rights.canEdit
      ? '<button type="button" class="btn btn-sm btn-ghost" data-start-edit="' + esc(r.id) + '">Edit</button>'
      : "";
    const delBtn = rights.canDelete
      ? '<button type="button" class="btn btn-sm btn-ghost" data-delete-msg="' + esc(r.id) + '">Delete</button>'
      : "";
    const oblitBtn = rights.canObliterate
      ? '<button type="button" class="btn btn-sm btn-ghost" style="color:#dc2626" data-oblit-msg="' + esc(r.id) + '">Remove entirely</button>'
      : "";

    return '<div class="chat-msg">' +
      '<div class="row" style="justify-content:space-between">' +
      '<div class="row">' +
      "<span>" + esc(msg.authorAvatar || "🙂") + "</span>" +
      "<strong>" + esc(msg.authorName) + "</strong>" +
      (msg.authorSameNameMark ? '<span class="mono muted" style="font-size:0.76rem">' + esc(msg.authorSameNameMark) + "</span>" : "") +
      '<span class="muted mono" style="font-size:0.73rem" title="' + esc(r.id) + '">' + fmtNsec(r.sentAtNsec) + "</span>" +
      "</div>" +
      '<div class="chat-msg-actions' + (pickerOpen ? " picker-open" : "") + '">' +
      reactToggleBtn + replyBtn + threadBtn + editBtn + delBtn + oblitBtn + "</div>" +
      "</div>" +
      quoteHtml +
      bodyHtml +
      editFormHtml +
      pickerHtml +
      reactionsRowHtml +
      threadLinkHtml +
      "</div>";
  };

  const msgsHtml = rv.mainMessages.length === 0
    ? '<div class="muted" style="padding:1rem; text-align:center">No messages yet. Say hello!</div>'
    : rv.mainMessages.map((m) => renderMessageRow(m, false)).join("");

  const replyBarHtml = state.replyToMessageId
    ? '<div class="row" style="padding:0.35rem 0.6rem; background:#eff6ff; border-radius:6px; justify-content:space-between">' +
      '<span style="font-size:0.82rem">Replying to: <strong>' + esc(state.replyToPreview) + "</strong></span>" +
      '<button id="btn-cancel-reply" type="button" class="btn btn-sm btn-ghost">Cancel</button></div>'
    : "";

  let threadDrawerHtml = "";
  if (state.activeThreadRootId) {
    const rootMsg = rv.allMessages.find((m) => m.record.id === state.activeThreadRootId);
    const threadReplies = (rv.threads && rv.threads[state.activeThreadRootId]) || [];
    const threadTitle = (rv.threadTitles && rv.threadTitles[state.activeThreadRootId]) ||
      (rootMsg ? rootMsg.displayBody.slice(0, 50) : "Thread");
    const threadReplyBarHtml = state.threadReplyToId
      ? '<div class="row" style="padding:0.3rem 0.55rem; background:#eff6ff; border-radius:6px; justify-content:space-between">' +
        '<span style="font-size:0.8rem">Replying to: <strong>' + esc(state.threadReplyToPreview) + "</strong></span>" +
        '<button id="btn-cancel-thread-reply" type="button" class="btn btn-sm btn-ghost">Cancel</button></div>'
      : "";
    threadDrawerHtml =
      '<div id="fabrichat-thread" class="thread-drawer">' +
      '<div class="row" style="justify-content:space-between">' +
      "<strong>" + esc(threadTitle) + "</strong>" +
      '<button id="btn-close-thread" type="button" class="btn btn-sm btn-secondary">Close</button>' +
      "</div>" +
      '<div class="row">' +
      '<input id="thread-title-input" type="text" value="' + esc(threadTitle) + '" placeholder="Thread title" style="flex:1" />' +
      '<button id="btn-thread-rename" type="button" class="btn btn-sm btn-secondary">Rename</button>' +
      "</div>" +
      (rootMsg ? '<div style="opacity:0.95">' + renderMessageRow(rootMsg, true) + "</div>" : "") +
      threadReplies.map((m) => renderMessageRow(m, true)).join("") +
      threadReplyBarHtml +
      '<label class="row" style="font-size:0.82rem">' +
      '<input id="thread-also-main" type="checkbox" /> Also send to the conversation' +
      "</label>" +
      '<div class="row">' +
      '<input id="thread-reply-input" type="text" placeholder="Message" style="flex:1" ' + (fc.canSend ? "" : "disabled") + " />" +
      '<button id="btn-thread-send" type="button" class="btn btn-sm btn-primary" ' + (fc.canSend ? "" : "disabled") + ">Send</button>" +
      "</div></div>";
  }

  const roomViewerBadge = data.viewerProfile
    ? '<span class="viewer-pill-badge"><span>' +
      esc((data.viewerFace && data.viewerFace.avatar) || data.viewerProfile.avatar) +
      "</span><strong>" + esc(data.viewerProfile.name) + "</strong></span>"
    : "";

  mainEl.innerHTML =
    '<div class="card">' +
    '<div class="row" style="justify-content:space-between; margin-bottom:0.5rem">' +
    '<div class="row">' +
    '<h3 style="margin:0; font-size:1.08rem" title="#' + esc(room.slug) + " · " + esc(room.id) + '">' + esc(room.title) + "</h3>" +
    (rv.accessLevel === "READ" ? '<span class="pill pill-warn">SpaceAccess: READ</span>' : "") +
    (room.requiresTeamEng ? '<span class="pill pill-warn">TeamEng</span>' : "") +
    "</div>" +
    '<div class="row">' +
    roomViewerBadge +
    '<input id="room-rename-input" type="text" value="' + esc(room.title) + '" placeholder="New title" style="width:155px" aria-label="Room title" />' +
    '<button id="btn-room-rename" type="button" class="btn btn-sm btn-secondary" ' + (fc.canSend ? "" : "disabled") + ">Rename</button>" +
    '<button id="btn-room-archive" type="button" class="btn btn-sm btn-secondary">' + (isArchived ? "Restore" : "Archive") + "</button>" +
    "</div></div>" +
    '<div class="row" style="margin-bottom:0.55rem">' + participantsHtml + "</div>" +
    addMemberBar +
    '<div id="fabrichat-messages" style="display:flex; flex-direction:column; gap:0.55rem; margin:0.65rem 0">' +
    msgsHtml +
    "</div>" +
    replyBarHtml +
    '<div class="row" style="margin-top:0.5rem">' +
    '<input id="chat-send-input" type="text" placeholder="Message" style="flex:1; min-width:190px" ' +
    (fc.canSend ? "" : "disabled") + " />" +
    '<button id="btn-chat-send" type="button" class="btn btn-primary" ' + (fc.canSend ? "" : "disabled") + ">Send</button>" +
    "</div>" +
    '<div id="fabrichat-profile-setup" style="margin-top:0.65rem"></div>' +
    threadDrawerHtml +
    "</div>";

  if (!data.viewerProfile) {
    renderInlineProfileCreate("fabrichat-profile-setup", "chat");
  } else if (!fc.canSend) {
    byId("fabrichat-profile-setup").innerHTML =
      '<div class="pill pill-warn">Read-only access (SpaceAccess: ' + esc(rv.accessLevel) + ").</div>";
  }

  for (const btn of mainEl.querySelectorAll("[data-dm-did]")) {
    btn.addEventListener("click", () =>
      apiPost("/api/chat/room/dm", { counterpartViewer: btn.dataset.dmDid })
    );
  }
  const addBtn = byId("btn-chat-add-member");
  if (addBtn) {
    addBtn.addEventListener("click", () =>
      apiPost("/api/chat/room/add-member", {
        targetViewer: byId("chat-add-member-select").value,
      })
    );
  }
  byId("btn-room-rename").addEventListener("click", () => {
    const title = byId("room-rename-input").value.trim();
    if (title) apiPost("/api/chat/room/retitle", { title });
  });
  byId("btn-room-archive").addEventListener("click", () =>
    apiPost("/api/chat/room/archive", { state: isArchived ? "saved" : "archived" })
  );
  const sendMsg = () => {
    const text = byId("chat-send-input").value.trim();
    if (!text) return;
    const replyToMessageId = state.replyToMessageId || undefined;
    state.replyToMessageId = "";
    state.replyToPreview = "";
    apiPost("/api/chat/send", { body: text, replyToMessageId });
  };
  byId("btn-chat-send").addEventListener("click", sendMsg);
  byId("chat-send-input").addEventListener("keydown", (ev) => {
    if (ev.key === "Enter") sendMsg();
  });
  const cancelReplyBtn = byId("btn-cancel-reply");
  if (cancelReplyBtn) {
    cancelReplyBtn.addEventListener("click", () => {
      state.replyToMessageId = "";
      state.replyToPreview = "";
      renderFabriChat(state.serverState);
    });
  }

  for (const btn of mainEl.querySelectorAll("[data-toggle-react-picker]")) {
    btn.addEventListener("click", () => {
      const targetId = btn.dataset.toggleReactPicker;
      state.reactionPickerMsgId = state.reactionPickerMsgId === targetId
        ? ""
        : targetId;
      renderFabriChat(state.serverState);
      if (state.reactionPickerMsgId) {
        const customInput = byId("custom-react-input-" + state.reactionPickerMsgId);
        if (customInput) customInput.focus();
      }
    });
  }
  for (const btn of mainEl.querySelectorAll("[data-react-msg]")) {
    btn.addEventListener("click", () => {
      state.reactionPickerMsgId = "";
      apiPost("/api/chat/react", {
        messageId: btn.dataset.reactMsg,
        emoji: btn.dataset.reactEmoji,
      });
    });
  }
  for (const btn of mainEl.querySelectorAll("[data-unreact-msg]")) {
    btn.addEventListener("click", () =>
      apiPost("/api/chat/react", {
        messageId: btn.dataset.unreactMsg,
        emoji: btn.dataset.unreactEmoji,
      })
    );
  }
  for (const btn of mainEl.querySelectorAll("[data-custom-react-msg]")) {
    const submitCustom = () => {
      const msgId = btn.dataset.customReactMsg;
      const inputEl = byId("custom-react-input-" + msgId);
      const emoji = inputEl ? inputEl.value.trim() : "";
      if (!emoji) return;
      state.reactionPickerMsgId = "";
      apiPost("/api/chat/react", { messageId: msgId, emoji });
    };
    btn.addEventListener("click", submitCustom);
    const inputEl = byId("custom-react-input-" + btn.dataset.customReactMsg);
    if (inputEl) {
      inputEl.addEventListener("keydown", (ev) => {
        if (ev.key === "Enter") submitCustom();
      });
    }
  }
  for (const btn of mainEl.querySelectorAll("[data-reply-msg]")) {
    btn.addEventListener("click", () => {
      if (btn.dataset.replyInThread === "1") {
        state.threadReplyToId = btn.dataset.replyMsg;
        state.threadReplyToPreview = btn.dataset.replyPreview;
      } else {
        state.replyToMessageId = btn.dataset.replyMsg;
        state.replyToPreview = btn.dataset.replyPreview;
      }
      renderFabriChat(state.serverState);
    });
  }
  for (const btn of mainEl.querySelectorAll("[data-open-thread]")) {
    btn.addEventListener("click", () => {
      state.activeThreadRootId = btn.dataset.openThread;
      state.threadReplyToId = "";
      state.threadReplyToPreview = "";
      renderFabriChat(state.serverState);
    });
  }
  for (const btn of mainEl.querySelectorAll("[data-start-edit]")) {
    btn.addEventListener("click", () => {
      state.editingMessageId = btn.dataset.startEdit;
      renderFabriChat(state.serverState);
    });
  }
  for (const btn of mainEl.querySelectorAll("[data-cancel-edit]")) {
    btn.addEventListener("click", () => {
      state.editingMessageId = "";
      renderFabriChat(state.serverState);
    });
  }
  for (const btn of mainEl.querySelectorAll("[data-save-edit]")) {
    btn.addEventListener("click", () => {
      const nextBody = byId("chat-edit-input").value.trim();
      if (!nextBody) return;
      state.editingMessageId = "";
      apiPost("/api/chat/edit", { messageId: btn.dataset.saveEdit, body: nextBody });
    });
  }
  for (const btn of mainEl.querySelectorAll("[data-delete-msg]")) {
    btn.addEventListener("click", () =>
      apiPost("/api/chat/delete", { messageId: btn.dataset.deleteMsg })
    );
  }
  for (const btn of mainEl.querySelectorAll("[data-oblit-msg]")) {
    btn.addEventListener("click", () =>
      apiPost("/api/chat/obliterate", { messageId: btn.dataset.oblitMsg })
    );
  }

  const closeThreadBtn = byId("btn-close-thread");
  if (closeThreadBtn) {
    closeThreadBtn.addEventListener("click", () => {
      state.activeThreadRootId = "";
      state.threadReplyToId = "";
      state.threadReplyToPreview = "";
      renderFabriChat(state.serverState);
    });
    const cancelThreadReplyBtn = byId("btn-cancel-thread-reply");
    if (cancelThreadReplyBtn) {
      cancelThreadReplyBtn.addEventListener("click", () => {
        state.threadReplyToId = "";
        state.threadReplyToPreview = "";
        renderFabriChat(state.serverState);
      });
    }
    byId("btn-thread-rename").addEventListener("click", () => {
      const title = byId("thread-title-input").value.trim();
      if (title) {
        apiPost("/api/chat/thread/retitle", {
          threadRootId: state.activeThreadRootId,
          title,
        });
      }
    });
    const sendThreadReply = () => {
      const text = byId("thread-reply-input").value.trim();
      if (!text) return;
      const alsoToMain = byId("thread-also-main").checked;
      const replyToMessageId = state.threadReplyToId || undefined;
      state.threadReplyToId = "";
      state.threadReplyToPreview = "";
      apiPost("/api/chat/send", {
        body: text,
        threadRootId: state.activeThreadRootId,
        replyToMessageId,
        alsoToMain,
      });
    };
    byId("btn-thread-send").addEventListener("click", sendThreadReply);
    byId("thread-reply-input").addEventListener("keydown", (ev) => {
      if (ev.key === "Enter") sendThreadReply();
    });
  }
}

function renderTopics(data) {
  const t = data.topics;
  const hasProfile = data.viewerProfile !== null;
  const totalTopics = typeof t.totalTopicCount === "number"
    ? t.totalTopicCount
    : t.topics.length;
  byId("topics-count-sub").textContent =
    (totalTopics > t.topics.length
      ? t.topics.length + " active of " + totalTopics + " topics"
      : t.topics.length + " visible topics") +
    " · durable units of shared attention";

  const actingEl = byId("topics-acting-as");
  if (hasProfile) {
    const face = data.viewerFace;
    actingEl.innerHTML = '<span class="muted">Acting as</span> ' +
      '<span class="viewer-pill-badge">' +
      esc((face && face.avatar) || data.viewerProfile.avatar) + " <strong>" +
      esc(data.viewerProfile.name) + "</strong></span>";
    byId("topics-inline-setup").innerHTML = "";
  } else {
    actingEl.innerHTML = '<span class="pill pill-warn">Acting as: no #profile yet</span>';
    renderInlineProfileCreate("topics-inline-setup", "topics");
  }

  byId("btn-topic-submit").disabled = !hasProfile;

  const selectedId = state.topicId || t.selectedTopicId;
  const boardViewEl = byId("topics-board-view");
  const detailViewEl = byId("topics-detail-view");
  const isDetail = state.topicsView === "detail";
  if (boardViewEl) boardViewEl.hidden = isDetail;
  if (detailViewEl) detailViewEl.hidden = !isDetail;

  // Board cards
  const listEl = byId("topics-board-list");
  listEl.innerHTML = t.topics.map((item) => {
    const active = item.id === selectedId ? "active" : "";
    const confPill = item.confidentiality === "team-eng"
      ? '<span class="pill pill-warn">TeamEng</span>'
      : "";
    const entityId = item.entityId || item.id;
    const badgeLabel = item.shortName || shortEntityBadge(entityId);
    const badgeHtml = '<span class="topics-badge" title="' + esc(entityId) + '">' +
      esc(badgeLabel) + "</span>";
    const snippet = item.body.replace(/\\s+/g, " ").trim().slice(0, 140);
    const commentCount = item.comments.filter((c) => !c.removedAt).length;
    return '<div class="topics-card topics-card-clickable ' + active + '" data-open-topic="' + esc(item.id) + '" style="margin-bottom:0.55rem">' +
      '<div class="row" style="justify-content:space-between; align-items:flex-start">' +
      '<div class="row" style="flex:1; min-width:0">' +
      badgeHtml +
      '<strong style="font-size:0.98rem">' + esc(item.title) + "</strong>" + confPill +
      "</div>" +
      '<button type="button" class="btn btn-sm topics-btn-primary topics-open-btn" data-open-topic="' + esc(item.id) + '">Open</button>' +
      "</div>" +
      (snippet ? '<div class="topics-snippet">' + esc(snippet) + "</div>" : "") +
      '<div class="muted" style="margin-top:0.25rem; font-size:0.78rem">' +
      (commentCount === 1 ? "1 comment" : commentCount + " comments") +
      " · by " + esc(item.author.name) + " · " + fmtIso(item.lastActivityAt) +
      "</div></div>";
  }).join("");

  // Detail navigation bar (back button + quick topic switcher pills)
  const detailNavEl = byId("topics-detail-nav");
  if (detailNavEl) {
    const topicPillsHtml = t.topics.map((item) => {
      const pillLabel = item.shortName || shortEntityBadge(item.entityId || item.id);
      return '<button type="button" class="topics-nav-pill ' +
        (item.id === selectedId ? "active" : "") +
        '" data-open-topic="' + esc(item.id) + '">' + esc(pillLabel) + "</button>";
    }).join("");
    detailNavEl.innerHTML =
      '<div class="row" style="justify-content:space-between; margin-bottom:0.65rem">' +
      '<button id="btn-topics-back" type="button" class="btn btn-secondary" data-back-topics="1" style="min-height:38px; font-family:var(--sans)">' +
      "← All Topics (" + t.topics.length + ")</button>" +
      '<div class="row">' + topicPillsHtml + "</div></div>";
  }

  // Detail pane
  const detailEl = byId("topics-detail-pane");
  const topic = (t.selectedTopic && (t.selectedTopic.id === selectedId || t.selectedTopic.entityId === selectedId))
    ? t.selectedTopic
    : (t.topics.find((item) => item.id === selectedId || item.entityId === selectedId) || null);
  if (!topic) {
    detailEl.innerHTML =
      '<div class="topics-card"><strong>Topic withheld or unavailable</strong>' +
      '<p class="muted">You do not have clearance to read ' + esc(selectedId) + ".</p></div>";
    return;
  }

  const topicEntityId = topic.entityId || topic.id;
  const detailBadgeHtml = '<span class="topics-badge" title="' + esc(topicEntityId) + '">' +
    esc(topic.shortName || shortEntityBadge(topicEntityId)) + "</span>";
  const titleHeaderHtml = state.editingTopicTitle
    ? '<div class="row">' +
      '<input id="topic-title-draft" type="text" value="' + esc(topic.title) + '" style="flex:1; font-size:1.05rem; font-weight:600" />' +
      '<button id="btn-topic-save-title" type="button" class="btn btn-sm topics-btn-primary">Save</button>' +
      '<button id="btn-topic-cancel-title" type="button" class="btn btn-sm btn-secondary">Cancel</button>' +
      "</div>"
    : '<div class="row" style="justify-content:space-between">' +
      '<div class="row">' +
      detailBadgeHtml +
      '<h2 style="margin:0; font-size:1.18rem">' + esc(topic.title) + "</h2>" +
      "</div>" +
      '<button id="btn-topic-edit-title" type="button" class="btn btn-sm btn-ghost">Rename</button>' +
      "</div>";

  const bodySectionHtml = state.editingTopicBody
    ? '<textarea id="topic-body-draft" rows="6" style="width:100%; font-family:var(--mono); font-size:0.84rem">' +
      esc(topic.body) + "</textarea>" +
      '<div class="row" style="margin-top:0.4rem">' +
      '<button id="btn-topic-save-body" type="button" class="btn btn-sm topics-btn-primary">Save</button>' +
      '<button id="btn-topic-cancel-body" type="button" class="btn btn-sm btn-secondary">Cancel</button>' +
      "</div>"
    : (topic.body
      ? '<div style="white-space:pre-wrap; font-size:0.94rem">' + highlightTopicMentions(topic.body) + "</div>"
      : '<div class="muted">No body yet. The body is this topic&#39;s living document — durable conclusions get folded up here while the thread below holds the deliberation.</div>');

  const bodyAttrHtml = topic.bodyUpdatedBy
    ? '<div class="muted" style="font-size:0.78rem; margin-top:0.35rem">Last updated by ' +
      esc(topic.bodyUpdatedBy.name) + " · " + fmtIso(topic.bodyUpdatedAt) + "</div>"
    : "";

  const activeLinks = topic.links.filter((l) => !l.removedAt);
  const linksHtml = activeLinks.length === 0
    ? '<div class="muted" style="font-size:0.86rem">No links yet — PRs, agent sessions, web pages.</div>'
    : activeLinks.map((l) =>
      '<div class="row" style="justify-content:space-between; margin-bottom:0.3rem">' +
      '<div class="row">' +
      '<span class="pill">' + esc(l.kind) + "</span>" +
      '<a href="' + esc(l.url) + '" target="_blank" rel="noopener noreferrer" style="color:#31572c; font-weight:600">' +
      esc(l.label || l.url) + "</a>" +
      '<span class="muted" style="font-size:0.78rem">by ' + esc(l.addedBy.name) + "</span>" +
      "</div>" +
      '<button type="button" class="btn btn-sm btn-ghost" data-retract-link="' + esc(l.id) + '">Retract</button>' +
      "</div>"
    ).join("");

  const activeComments = topic.comments.filter((c) => !c.removedAt);
  const commentsHtml = activeComments.length === 0
    ? '<div class="muted" style="font-size:0.86rem">No comments yet.</div>'
    : activeComments.map((c) => {
      const editBox = state.editingCommentId === c.id
        ? '<div class="row" style="margin-top:0.3rem">' +
          '<input id="comment-edit-draft" type="text" value="' + esc(c.body) + '" style="flex:1" />' +
          '<button type="button" class="btn btn-sm topics-btn-primary" data-save-comment="' + esc(c.id) + '">Save</button>' +
          '<button type="button" class="btn btn-sm btn-secondary" data-cancel-comment="1">Cancel</button>' +
          "</div>"
        : '<div style="white-space:pre-wrap; margin-top:0.15rem">' + highlightTopicMentions(c.body) + "</div>";
      return '<div class="topic-comment-row">' +
        '<div class="row" style="justify-content:space-between">' +
        '<div class="row">' +
        "<span>" + esc(c.author.avatar || "🙂") + "</span>" +
        "<strong>" + esc(c.author.name) + "</strong>" +
        '<span class="muted" style="font-size:0.76rem">' + fmtIso(c.createdAt) + "</span>" +
        (c.editedAt ? '<span class="muted" style="font-size:0.74rem">edited</span>' : "") +
        "</div>" +
        '<div class="row">' +
        '<button type="button" class="btn btn-sm btn-ghost" data-edit-comment="' + esc(c.id) + '">Edit</button>' +
        '<button type="button" class="btn btn-sm btn-ghost" data-retract-comment="' + esc(c.id) + '">Retract</button>' +
        "</div></div>" +
        editBox +
        "</div>";
    }).join("");

  // Referenced by + CFC §8.17 Inspector
  const s817 = t.s817Comparison;
  const modeBtns = ["fail", "shared", "cleared"].map((m) =>
    '<button type="button" class="btn btn-sm ' +
    (t.s817Mode === m ? "topics-btn-primary" : "btn-secondary") +
    '" data-s817-mode="' + m + '">' +
    (m === "fail" ? "fail union" : m === "shared" ? "shared only" : "cleared audited") +
    "</button>"
  ).join("");

  const renderViewerRefCol = (v) => {
    const statusPill = v.status === "ok"
      ? '<span class="pill pill-ok">ok (' + v.items.length + ")</span>"
      : '<span class="pill pill-err">' + esc(v.reason) + "</span>";
    const itemsHtml = v.items.length === 0
      ? '<div class="muted" style="font-size:0.78rem">' +
        (v.status === "refused" ? "Refused fail-closed (§8.17)." : "No inbound refs.") + "</div>"
      : v.items.map((it) =>
        '<div style="background:#ffffff; border:1px solid #e4dfd1; border-radius:6px; padding:0.35rem 0.5rem; margin-top:0.3rem; font-size:0.8rem">' +
        '<div class="row" style="justify-content:space-between">' +
        '<strong class="mono">' + esc(it.sourceTopicId) + "</strong>" +
        '<span class="pill ' + (it.confidentiality === "public" ? "pill-info" : "pill-warn") + '">' +
        esc(it.confidentiality) + "</span></div>" +
        "<div>" + esc(it.sourceTitle) + "</div>" +
        '<div class="muted" style="font-size:0.74rem">' + esc(it.excerpt) + "</div></div>"
      ).join("");
    const skipNote = v.skippedCount > 0
      ? '<div class="pill pill-warn" style="margin-top:0.25rem">skippedStrata=' + v.skippedCount + "</div>"
      : "";
    return '<div style="background:#ffffff; border:1px solid #e4dfd1; border-radius:8px; padding:0.5rem">' +
      '<div class="row" style="justify-content:space-between"><strong>' + esc(v.label) + "</strong>" + statusPill + "</div>" +
      skipNote + itemsHtml + "</div>";
  };

  const auditRowsHtml = (s817.skipAuditLog || []).slice().reverse().slice(0, 6).map((a) =>
    "<tr><td class='mono'>" + esc(a.queryId) + "</td><td class='mono'>" +
    esc(a.viewerPrincipal) + "</td><td class='mono'>" + a.skippedStrataCount + "</td></tr>"
  ).join("");

  const viewerRef = t.referencedBy || { status: "ok", items: [] };
  const viewerBacklinksHtml = viewerRef.status === "refused"
    ? '<div class="pill pill-err">' + esc(viewerRef.reason || "Backlinks refused fail-closed (§8.17)") + "</div>"
    : (viewerRef.items || []).length === 0
    ? '<div class="muted" style="font-size:0.86rem">Nothing references this topic yet.</div>'
    : (viewerRef.items || []).map((it) => {
      const refBadge = String(it.sourceTopicId || "").replace(/^top\\//, "");
      return '<div class="topics-card-clickable" data-open-topic="' + esc(it.sourceTopicId) +
        '" style="background:#fdfcf8; border:1px solid #e4dfd1; border-radius:6px; padding:0.45rem 0.65rem; margin-bottom:0.35rem">' +
        '<div class="row">' +
        '<span class="topics-badge">' + esc(refBadge) + "</span>" +
        "<strong>" + esc(it.sourceTitle) + "</strong></div>" +
        (it.excerpt ? '<div class="muted" style="font-size:0.8rem; margin-top:0.15rem">' + esc(it.excerpt) + "</div>" : "") +
        "</div>";
    }).join("");

  const mentionableById = new Map(t.mentionable.map((m) => [m.id, m]));
  const mentionableOpts = t.mentionable
    .filter((m) => m.id !== topic.id)
    .map((m) => '<option value="' + esc(m.id) + '">' + esc(m.id + " · " + m.title) + "</option>")
    .join("");
  const activeMentionsHtml = topic.activeMentions.length === 0
    ? '<div class="muted" style="font-size:0.84rem">No outbound references yet.</div>'
    : topic.activeMentions.map((mId) => {
      const targetMeta = mentionableById.get(mId);
      const badgeText = String(mId).replace(/^top\\//, "");
      return '<div class="row" style="justify-content:space-between; padding:0.25rem 0">' +
        '<div class="row">' +
        '<span class="topics-badge">' + esc(badgeText) + "</span>" +
        '<button type="button" class="mention-link" data-jump-topic="' + esc(mId) + '">' +
        esc(targetMeta ? targetMeta.title : mId) + "</button></div>" +
        '<button type="button" class="btn btn-sm btn-ghost" data-unmention="' + esc(mId) + '">Remove</button></div>';
    }).join("");

  const detailActingAs = hasProfile
    ? '<span class="row" style="font-size:0.8rem"><span class="muted">Acting as</span> ' +
      '<span class="viewer-pill-badge">' +
      esc((data.viewerFace && data.viewerFace.avatar) || data.viewerProfile.avatar) +
      " <strong>" + esc(data.viewerProfile.name) + "</strong></span></span>"
    : "";

  detailEl.innerHTML =
    '<div class="topics-card" style="display:flex; flex-direction:column; gap:0.85rem">' +
    "<div>" + titleHeaderHtml +
    '<div class="row" style="justify-content:space-between; margin-top:0.3rem">' +
    '<span class="muted" style="font-size:0.8rem">started by ' +
    esc(topic.author.name) + " · " + fmtIso(topic.createdAt) + "</span>" +
    detailActingAs + "</div></div>" +

    '<div style="background:#ffffff; border:1px solid #e4dfd1; border-radius:8px; padding:0.75rem">' +
    '<div class="row" style="justify-content:space-between; margin-bottom:0.4rem">' +
    "<strong>Body</strong>" +
    (state.editingTopicBody ? "" : '<button id="btn-topic-edit-body" type="button" class="btn btn-sm btn-ghost">Edit</button>') +
    "</div>" + bodySectionHtml + bodyAttrHtml + "</div>" +

    '<div style="background:#ffffff; border:1px solid #e4dfd1; border-radius:8px; padding:0.75rem">' +
    '<strong style="display:block; margin-bottom:0.4rem">Links</strong>' + linksHtml +
    '<div class="row" style="margin-top:0.5rem">' +
    '<select id="topic-link-kind"><option value="web">web</option><option value="pr">pr</option><option value="topic">topic</option><option value="session">session</option></select>' +
    '<input id="topic-link-url" type="text" placeholder="https://…" style="flex:1; min-width:150px" />' +
    '<input id="topic-link-label" type="text" placeholder="optional label" style="width:140px" />' +
    '<button id="btn-topic-add-link" type="button" class="btn btn-sm btn-secondary">Add</button>' +
    "</div></div>" +

    '<div style="background:#ffffff; border:1px solid #e4dfd1; border-radius:8px; padding:0.75rem">' +
    '<div class="row" style="justify-content:space-between; margin-bottom:0.45rem">' +
    "<strong>Thread</strong>" +
    '<span class="muted" style="font-size:0.8rem">' + activeComments.length + " comments</span></div>" +
    commentsHtml +
    '<div style="margin-top:0.55rem">' +
    '<label style="display:block; font-size:0.78rem; font-weight:600; margin-bottom:0.2rem; font-family:var(--sans)">Comment</label>' +
    '<div class="row" style="align-items:flex-end">' +
    '<textarea id="topic-comment-draft" rows="3" placeholder="Add to the thread…" style="flex:1"></textarea>' +
    '<button id="btn-topic-add-comment" type="button" class="btn btn-sm topics-btn-primary">Send</button>' +
    "</div></div></div>" +

    '<div style="background:#ffffff; border:1px solid #e4dfd1; border-radius:8px; padding:0.75rem">' +
    '<strong style="display:block; margin-bottom:0.4rem">Referenced by</strong>' +
    viewerBacklinksHtml +
    '<details style="margin-top:0.6rem; font-family:var(--sans)">' +
    '<summary class="muted" style="cursor:pointer; font-size:0.78rem; font-weight:600">CFC §8.17 3-Viewer Clearance Inspector</summary>' +
    '<div style="margin-top:0.5rem">' +
    '<div class="row" style="justify-content:space-between; margin-bottom:0.45rem">' +
    '<span class="muted" style="font-size:0.78rem">Compare backlink evaluation across clearances:</span>' +
    '<div class="row">' + modeBtns + "</div></div>" +
    '<div class="grid-3">' +
    renderViewerRefCol(s817.alice) +
    renderViewerRefCol(s817.bob) +
    renderViewerRefCol(s817.charlie) +
    "</div>" +
    '<div style="margin-top:0.55rem; overflow-x:auto"><strong>§8.17.2 SkipAuditRecord Log</strong>' +
    "<table><thead><tr><th>queryId</th><th>viewer</th><th>skipped</th></tr></thead><tbody>" +
    (auditRowsHtml || '<tr><td colspan="3" class="muted">Switch to "cleared audited" on top/7 to record §8.17.2 SkipAuditRecords.</td></tr>') +
    "</tbody></table></div></div></details></div>" +

    '<div style="background:#ffffff; border:1px solid #e4dfd1; border-radius:8px; padding:0.75rem">' +
    '<strong style="display:block; margin-bottom:0.35rem">References</strong>' +
    '<div style="margin-bottom:0.45rem">' + activeMentionsHtml + "</div>" +
    '<div class="row">' +
    '<select id="topic-mention-select" style="flex:1">' + mentionableOpts + "</select>" +
    '<button id="btn-topic-mention" type="button" class="btn btn-sm btn-secondary">Mention</button>' +
    "</div></div>" +
    "</div>";

  const editTitleBtn = byId("btn-topic-edit-title");
  if (editTitleBtn) {
    editTitleBtn.addEventListener("click", () => {
      state.editingTopicTitle = true;
      renderTopics(state.serverState);
    });
  }
  const saveTitleBtn = byId("btn-topic-save-title");
  if (saveTitleBtn) {
    saveTitleBtn.addEventListener("click", () => {
      const title = byId("topic-title-draft").value.trim();
      state.editingTopicTitle = false;
      if (title) apiPost("/api/topics/set-title", { title });
    });
    byId("btn-topic-cancel-title").addEventListener("click", () => {
      state.editingTopicTitle = false;
      renderTopics(state.serverState);
    });
  }
  const editBodyBtn = byId("btn-topic-edit-body");
  if (editBodyBtn) {
    editBodyBtn.addEventListener("click", () => {
      state.editingTopicBody = true;
      renderTopics(state.serverState);
    });
  }
  const saveBodyBtn = byId("btn-topic-save-body");
  if (saveBodyBtn) {
    saveBodyBtn.addEventListener("click", () => {
      const bodyText = byId("topic-body-draft").value;
      state.editingTopicBody = false;
      apiPost("/api/topics/set-body", { body: bodyText });
    });
    byId("btn-topic-cancel-body").addEventListener("click", () => {
      state.editingTopicBody = false;
      renderTopics(state.serverState);
    });
  }

  byId("btn-topic-add-link").addEventListener("click", () => {
    const kind = byId("topic-link-kind").value;
    const url = byId("topic-link-url").value.trim();
    const label = byId("topic-link-label").value.trim();
    if (!url) return;
    apiPost("/api/topics/link/add", { kind, url, label });
  });
  for (const btn of detailEl.querySelectorAll("[data-retract-link]")) {
    btn.addEventListener("click", () =>
      apiPost("/api/topics/link/remove", { linkId: btn.dataset.retractLink })
    );
  }
  byId("btn-topic-add-comment").addEventListener("click", () => {
    const bodyText = byId("topic-comment-draft").value.trim();
    if (!bodyText) return;
    apiPost("/api/topics/comment/add", { body: bodyText });
  });
  for (const btn of detailEl.querySelectorAll("[data-edit-comment]")) {
    btn.addEventListener("click", () => {
      state.editingCommentId = btn.dataset.editComment;
      renderTopics(state.serverState);
    });
  }
  for (const btn of detailEl.querySelectorAll("[data-cancel-comment]")) {
    btn.addEventListener("click", () => {
      state.editingCommentId = "";
      renderTopics(state.serverState);
    });
  }
  for (const btn of detailEl.querySelectorAll("[data-save-comment]")) {
    btn.addEventListener("click", () => {
      const bodyText = byId("comment-edit-draft").value.trim();
      state.editingCommentId = "";
      if (bodyText) {
        apiPost("/api/topics/comment/edit", {
          commentId: btn.dataset.saveComment,
          body: bodyText,
        });
      }
    });
  }
  for (const btn of detailEl.querySelectorAll("[data-retract-comment]")) {
    btn.addEventListener("click", () =>
      apiPost("/api/topics/comment/remove", { commentId: btn.dataset.retractComment })
    );
  }
  for (const btn of detailEl.querySelectorAll("[data-s817-mode]")) {
    btn.addEventListener("click", () => {
      state.s817Mode = btn.dataset.s817Mode;
      refreshState();
    });
  }
  byId("btn-topic-mention").addEventListener("click", () => {
    const targetTopicId = byId("topic-mention-select").value;
    if (targetTopicId) {
      apiPost("/api/topics/mention", {
        sourceTopicId: topic.id,
        targetTopicId,
      });
    }
  });
  for (const btn of detailEl.querySelectorAll("[data-unmention]")) {
    btn.addEventListener("click", () =>
      apiPost("/api/topics/unmention", {
        sourceTopicId: topic.id,
        targetTopicId: btn.dataset.unmention,
      })
    );
  }
}

function renderLunchPoll(data) {
  const lp = data.lunchPoll;
  const b = lp.board;
  const swatches = lp.voteSwatch;

  byId("poll-day-meta").textContent =
    b.todayDate + " (" + b.timeZone + ") · frontierHit=" + b.frontierHit +
    " · walRecordsWritten=" + b.walRecordsWritten;
  byId("poll-tz-select").value = lp.timeZone;

  // Winner banner
  const winnerEl = byId("poll-winner-banner");
  if (b.winner) {
    const w = b.winner;
    const parts = [];
    if (w.greens > 0) parts.push(w.greens + " love it");
    if (w.yellows > 0) parts.push(w.yellows + " okay with it");
    if (w.reds > 0) parts.push(w.reds + " can't accept");
    winnerEl.innerHTML =
      '<div class="poll-winner-banner">' +
      '<div class="row" style="justify-content:space-between">' +
      '<div class="row"><span style="font-size:20px">🏆</span>' +
      '<span style="font-size:12px; font-weight:700; letter-spacing:0.05em; text-transform:uppercase; color:#065f46">Top choice</span></div>' +
      '<span class="muted" style="font-size:12px">Winner: fewest 🔴 reds, then most 🟢 greens</span></div>' +
      '<div style="font-size:19px; font-weight:700; color:#064e3b; margin:2px 0">' + esc(w.option.title) + "</div>" +
      '<div style="font-size:13px; color:' + (w.reds > 0 ? "#b91c1c" : "#047857") + '">' +
      esc(parts.join(", ") || "No votes cast today yet") + "</div></div>";
  } else {
    winnerEl.innerHTML = "";
  }

  // Participant identity card (shown above options when unjoined, below options when joined)
  const unjoinedSlot = byId("poll-unjoined-card");
  const joinedSlot = byId("poll-identity-card");
  const chipsHtml = b.participants.map((p) => {
    const hostTag = p.isHost ? '<span class="pill pill-ok">HOST</span>' : "";
    return '<span class="chat-participant-chip">' +
      '<span class="poll-swatch" style="background:' + esc(p.color) + '">' + esc(p.initials) + "</span>" +
      "<span>" + esc(p.avatar || "") + " " + esc(p.name) + "</span>" + hostTag + "</span>";
  }).join("");

  if (!lp.isJoined) {
    joinedSlot.innerHTML = "";
    const joinNoticeHtml = b.joinMessage
      ? '<div id="poll-join-message" class="pill pill-err" style="margin-top:0.5rem">' + esc(b.joinMessage) + "</div>"
      : "";
    unjoinedSlot.innerHTML =
      '<div class="poll-join-card">' +
      '<div style="font-size:12px; font-weight:700; letter-spacing:0.05em; text-transform:uppercase; color:#92400e; margin-bottom:6px">Join the poll</div>' +
      '<div class="row" style="margin-bottom:8px">' + chipsHtml + "</div>" +
      '<div class="row">' +
      '<button id="lp-join-button" type="button" class="btn btn-primary" style="background:#2f6f4e; border-color:#2f6f4e">' +
      (data.viewerProfile ? "Join as " + esc(data.viewerProfile.name) : "Join poll") +
      "</button>" +
      '<span class="muted" style="font-size:12px">Identity comes from your #profile cell (or tap any vote button to auto-join).</span>' +
      "</div>" + joinNoticeHtml +
      '<div id="poll-inline-profile" style="margin-top:0.55rem"></div></div>';
    if (!data.viewerProfile) {
      renderInlineProfileCreate("poll-inline-profile", "poll");
    }
    byId("lp-join-button").addEventListener("click", () => apiPost("/api/poll/join", {}));
  } else {
    unjoinedSlot.innerHTML = "";
    joinedSlot.innerHTML =
      '<div class="card" style="margin-top:10px; background:#ffffff; border-color:#cbd9cf">' +
      '<div class="row" style="justify-content:space-between">' +
      '<div class="row">' + chipsHtml + "</div>" +
      (!lp.isAdmin
        ? '<button id="lp-claim-host" type="button" class="btn btn-sm btn-secondary">Claim host</button>'
        : '<span class="pill pill-info">You are host</span>') +
      "</div></div>";
    const claimBtn = byId("lp-claim-host");
    if (claimBtn) {
      claimBtn.addEventListener("click", () => apiPost("/api/poll/claim-host", {}));
    }
  }

  // Stable-order PollOptionCards (ranked in place without row jumping)
  const rankById = new Map(b.options.map((t, idx) => [t.option.id, idx + 1]));
  const stableOptions = b.options.slice().sort((a, c) => a.option.order - c.option.order);
  const optionsEl = byId("poll-options-list");
  optionsEl.innerHTML = stableOptions.map((t) => {
    const opt = t.option;
    const rank = rankById.get(opt.id) || 1;
    const rankCls = rank === 1 ? "poll-rank-circle rank-first" : "poll-rank-circle";
    const votersByColor = ["green", "yellow", "red"].map((color) => {
      const matches = t.voters.filter((v) => v.voteType === color);
      if (matches.length === 0) return "";
      const icon = color === "green" ? "🟢" : color === "yellow" ? "🟡" : "🔴";
      return '<span class="row" style="gap:3px">' + icon +
        matches.map((v) =>
          '<span class="poll-swatch" title="' + esc(v.name) + '" style="background:' +
          esc(swatches[color]) + '">' + esc(v.initials) + "</span>"
        ).join("") + "</span>";
    }).filter(Boolean).join(" ");

    const hasVoted = Boolean(t.viewerVote);
    const voteCls = (color) =>
      t.viewerVote === color
        ? "active-" + color
        : (hasVoted ? "dimmed" : "");

    const voteButtons =
      '<div class="poll-vote-group">' +
      '<button type="button" class="poll-vote-btn ' + voteCls("green") +
      '" aria-label="Love it" title="Love it (' + t.greens + ')" aria-pressed="' +
      (t.viewerVote === "green" ? "true" : "false") +
      '" data-cast-opt="' + esc(opt.id) + '" data-cast-color="green">🟢</button>' +
      '<button type="button" class="poll-vote-btn ' + voteCls("yellow") +
      '" aria-label="Okay with it" title="Okay with it (' + t.yellows + ')" aria-pressed="' +
      (t.viewerVote === "yellow" ? "true" : "false") +
      '" data-cast-opt="' + esc(opt.id) + '" data-cast-color="yellow">🟡</button>' +
      '<button type="button" class="poll-vote-btn ' + voteCls("red") +
      '" aria-label="Can&#39;t accept" title="Can&#39;t accept (' + t.reds + ')" aria-pressed="' +
      (t.viewerVote === "red" ? "true" : "false") +
      '" data-cast-opt="' + esc(opt.id) + '" data-cast-color="red">🔴</button>' +
      "</div>";

    const addedByMeta =
      '<div class="row" style="margin-top:3px; gap:6px; font-size:12px; color:#5d6f63">' +
      "<span>added by " + esc(opt.addedByName || "Host") + "</span>" +
      (lp.isAdmin
        ? '<span>·</span><button type="button" class="poll-remove-link" data-ask-remove-opt="' +
          esc(opt.id) + '">remove</button>' +
          '<button type="button" class="poll-went-pill" data-went-opt="' +
          esc(opt.id) + '">✓ we went here</button>'
        : "") +
      "</div>";

    const confirmRemoveHtml = lp.isAdmin && state.confirmRemoveOptionId === opt.id
      ? '<div class="poll-remove-confirm">' +
        '<span>Remove "' + esc(opt.title) + '" and discard its votes?</span>' +
        '<button type="button" class="btn btn-sm btn-danger" data-confirm-remove-opt="' +
        esc(opt.id) + '">Yes, remove</button>' +
        '<button type="button" class="btn btn-sm btn-ghost" data-cancel-remove-opt="1">Cancel</button>' +
        "</div>"
      : "";

    return '<div id="poll-card-' + esc(opt.id) + '" class="poll-option-card">' +
      '<div class="poll-art-thumb">' + cuisineEmoji(opt.title) + "</div>" +
      '<span class="' + rankCls + '">#' + rank + "</span>" +
      '<div style="flex:1; min-width:155px">' +
      '<div style="font-weight:700; font-size:14.5px">' + esc(opt.title) + "</div>" +
      (votersByColor ? '<div class="row" style="margin-top:4px">' + votersByColor + "</div>" : "") +
      addedByMeta +
      confirmRemoveHtml +
      "</div>" +
      voteButtons +
      "</div>";
  }).join("");

  // "All options" summary card
  const summaryEl = byId("poll-all-summary");
  summaryEl.innerHTML =
    '<div style="margin-top:12px; padding:10px 14px; background:#f9fafb; border:1px solid #e5e7eb; border-radius:8px">' +
    '<div style="font-size:11px; font-weight:700; letter-spacing:0.05em; text-transform:uppercase; color:#6b7280; margin-bottom:8px">All options</div>' +
    b.options.map((t) => {
      const swatchesHtml = t.voters.map((v) => {
        const ring = v.profileDid === data.viewerDid
          ? "box-shadow:0 0 0 2px #fff, 0 0 0 3px #111827;"
          : "";
        return '<span class="poll-swatch" title="' + esc(v.name + ": " + v.voteType) +
          '" style="background:' + esc(swatches[v.voteType]) + ";" + ring + '">' +
          esc(v.initials) + "</span>";
      }).join("");
      return '<div class="row" data-scroll-opt="' + esc(t.option.id) +
        '" style="cursor:pointer; justify-content:space-between; padding:5px 8px; background:#fff; border:1px solid #e5e7eb; border-radius:6px; margin-bottom:4px">' +
        '<span style="font-size:13px; font-weight:500">' + esc(t.option.title) + "</span>" +
        '<div class="row">' + swatchesHtml + "</div></div>";
    }).join("") +
    "</div>";

  for (const btn of optionsEl.querySelectorAll("[data-went-opt]")) {
    btn.addEventListener("click", () => {
      const dateInput = byId("lp-visit-date");
      const wentAt = dateInput ? dateInput.value : "";
      apiPost("/api/poll/log-visit", {
        optionId: btn.dataset.wentOpt,
        wentAt: wentAt || undefined,
      });
    });
  }
  for (const btn of optionsEl.querySelectorAll("[data-ask-remove-opt]")) {
    btn.addEventListener("click", () => {
      const targetOptId = btn.dataset.askRemoveOpt;
      state.confirmRemoveOptionId = state.confirmRemoveOptionId === targetOptId
        ? ""
        : targetOptId;
      renderLunchPoll(state.serverState);
    });
  }
  for (const btn of optionsEl.querySelectorAll("[data-confirm-remove-opt]")) {
    btn.addEventListener("click", () => {
      const optId = btn.dataset.confirmRemoveOpt;
      state.confirmRemoveOptionId = "";
      apiPost("/api/poll/option/remove", { optionId: optId });
    });
  }
  for (const btn of optionsEl.querySelectorAll("[data-cancel-remove-opt]")) {
    btn.addEventListener("click", () => {
      state.confirmRemoveOptionId = "";
      renderLunchPoll(state.serverState);
    });
  }

  // Recently eaten
  const histEl = byId("poll-history-card");
  if (b.history.length === 0) {
    histEl.innerHTML = "";
  } else {
    const clearCtrl = lp.isAdmin
      ? (state.confirmClearHistory
        ? '<span class="row"><button id="lp-confirm-clear-hist" type="button" class="btn btn-sm btn-primary">Clear all</button>' +
          '<button id="lp-cancel-clear-hist" type="button" class="btn btn-sm btn-ghost">Cancel</button></span>'
        : '<button id="lp-ask-clear-hist" type="button" class="btn btn-sm btn-ghost" style="color:#b08642">clear all</button>')
      : "";
    histEl.innerHTML =
      '<div class="poll-history-card">' +
      '<div class="row" style="justify-content:space-between; margin-bottom:8px">' +
      '<div style="font-size:11px; font-weight:700; letter-spacing:0.05em; text-transform:uppercase; color:#92702a">🗓 Recently eaten</div>' +
      clearCtrl + "</div>" +
      b.history.map((h) =>
        '<div class="row" style="justify-content:space-between; padding:3px 0; font-size:13px; color:#5b4a2c">' +
        '<span style="font-weight:500">' + esc(h.title) + "</span>" +
        '<span class="row"><span style="font-size:12px; color:#a08552">' + esc(h.wentAt) + "</span>" +
        (lp.isAdmin ? '<button type="button" class="btn btn-sm btn-ghost" data-del-hist="' + esc(h.id) + '">✕</button>' : "") +
        "</span></div>"
      ).join("") + "</div>";

    for (const btn of histEl.querySelectorAll("[data-del-hist]")) {
      btn.addEventListener("click", () =>
        apiPost("/api/poll/history/remove", { historyId: btn.dataset.delHist })
      );
    }
    const askClear = byId("lp-ask-clear-hist");
    if (askClear) {
      askClear.addEventListener("click", () => {
        state.confirmClearHistory = true;
        renderLunchPoll(state.serverState);
      });
    }
    const confClear = byId("lp-confirm-clear-hist");
    if (confClear) {
      confClear.addEventListener("click", () => {
        state.confirmClearHistory = false;
        apiPost("/api/poll/history/clear", {});
      });
      byId("lp-cancel-clear-hist").addEventListener("click", () => {
        state.confirmClearHistory = false;
        renderLunchPoll(state.serverState);
      });
    }
  }

  // Lunch stats
  const statsEl = byId("poll-stats-card");
  if (b.lunchStats.length === 0) {
    statsEl.innerHTML = "";
  } else {
    statsEl.innerHTML =
      '<div class="poll-stats-card">' +
      '<div style="font-size:11px; font-weight:700; letter-spacing:0.05em; text-transform:uppercase; color:#5b3fa3; margin-bottom:8px">📊 Lunch stats</div>' +
      b.lunchStats.map((s) =>
        '<div class="row" style="justify-content:space-between; padding:3px 0; font-size:13px; color:#473266">' +
        '<span style="font-weight:500">' + esc(s.title) + "</span>" +
        '<span class="row" style="font-size:12px">' +
        '<span style="color:#8a7bb0">' + s.visits + "×</span>" +
        '<span style="color:#2f8a64">🟢 ' + s.greens + "</span>" +
        '<span style="color:#b27722">🟡 ' + s.yellows + "</span>" +
        '<span style="color:#a33b35">🔴 ' + s.reds + "</span>" +
        "</span></div>"
      ).join("") + "</div>";
  }

  // Host controls
  const hostEl = byId("poll-host-card");
  if (!lp.isAdmin) {
    hostEl.innerHTML = "";
  } else {
    const resetCtrl = state.confirmResetVotes
      ? '<button id="lp-confirm-reset" type="button" class="btn btn-sm btn-danger">Yes, reset</button>' +
        '<button id="lp-cancel-reset" type="button" class="btn btn-sm btn-ghost">Cancel</button>'
      : '<button id="lp-ask-reset" type="button" class="btn btn-sm btn-secondary">Reset votes</button>';
    hostEl.innerHTML =
      '<div class="poll-host-card">' +
      '<div style="font-size:11px; font-weight:700; letter-spacing:0.05em; text-transform:uppercase; color:#1e40af; margin-bottom:8px">Host controls</div>' +
      '<div class="row">' +
      '<input id="lp-add-option-input" type="text" placeholder="Add an option (e.g. Sushi place)…" style="flex:1; min-width:170px" />' +
      '<button id="lp-add-option-button" type="button" class="btn btn-sm btn-primary">Add</button>' +
      resetCtrl + "</div>" +
      '<div class="row" style="margin-top:8px; font-size:12px; color:#1e40af">' +
      '<span>Date for "✓ we went here":</span>' +
      '<input id="lp-visit-date" type="date" />' +
      '<span class="muted">(blank = today)</span>' +
      "</div></div>";

    byId("lp-add-option-button").addEventListener("click", () => {
      const title = byId("lp-add-option-input").value.trim();
      if (title) apiPost("/api/poll/option/add", { title });
    });
    const askReset = byId("lp-ask-reset");
    if (askReset) {
      askReset.addEventListener("click", () => {
        state.confirmResetVotes = true;
        renderLunchPoll(state.serverState);
      });
    }
    const confReset = byId("lp-confirm-reset");
    if (confReset) {
      confReset.addEventListener("click", () => {
        state.confirmResetVotes = false;
        apiPost("/api/poll/reset-votes", {});
      });
      byId("lp-cancel-reset").addEventListener("click", () => {
        state.confirmResetVotes = false;
        renderLunchPoll(state.serverState);
      });
    }
  }
}

function renderProfiles(data) {
  const pickerEl = byId("profile-picker-row");
  pickerEl.innerHTML = data.allViewers.map((v) => {
    const active = v.key === state.selectedProfileViewer ? "btn-primary" : "btn-secondary";
    return '<button type="button" class="btn btn-sm ' + active + '" data-prof-pick="' + esc(v.key) + '">' +
      esc(v.avatar) + " " + esc(v.name) + "</button>";
  }).join("");
  for (const btn of pickerEl.querySelectorAll("[data-prof-pick]")) {
    btn.addEventListener("click", () => {
      state.selectedProfileViewer = btn.dataset.profPick;
      state.editingOwnProfile = false;
      renderProfiles(state.serverState);
    });
  }

  const targetMeta = data.allViewers.find((v) => v.key === state.selectedProfileViewer) || data.allViewers[0];
  const targetProfile = (data.allProfiles || []).find((p) => p.principalDid === targetMeta.did);
  const cardEl = byId("profile-detail-card");
  const isSelf = targetMeta.did === data.viewerDid;

  if (!targetProfile) {
    cardEl.innerHTML =
      '<div class="card">' +
      '<h3 style="margin:0 0 0.4rem">' + esc(targetMeta.name) + " — No #profile yet</h3>" +
      '<div id="profile-create-slot"></div></div>';
    renderInlineProfileCreate("profile-create-slot", "profiles");
  } else {
    const writerOk = targetProfile.writerPrincipalDid === targetProfile.principalDid;
    const faceAvatar = writerOk ? targetProfile.avatar : "🚫";
    const verifiedHtml = (targetProfile.verifiedIdentities || []).map((v) =>
      '<span class="pill pill-ok">' + esc(v.type) + ": " + esc(v.value) + " (Loom attested)</span>"
    ).join(" ");
    const linksHtml = (targetProfile.externalLinks || []).map((l) =>
      '<div class="row">' +
      '<a href="' + esc(l.url) + '" target="_blank" rel="noopener noreferrer">' + esc(l.label) + "</a>" +
      '<span class="muted mono" style="font-size:0.75rem">' + esc(l.url) + "</span>" +
      (isSelf && state.editingOwnProfile
        ? '<button type="button" class="btn btn-sm btn-ghost" data-rm-prof-link="' + esc(l.id) + '">Remove</button>'
        : "") +
      "</div>"
    ).join("");

    const editToggleBtn = isSelf
      ? '<button id="profile-edit-toggle" type="button" class="btn btn-sm btn-ghost">' +
        (state.editingOwnProfile ? "Done" : "Edit profile") + "</button>"
      : "";

    const ownerActions = isSelf
      ? (state.editingOwnProfile
        ? '<div style="margin-top:0.75rem; padding-top:0.75rem; border-top:1px solid var(--border-soft)">' +
          '<strong>Edit Profile (&lt;TrustedSurface&gt; ProfileHome)</strong>' +
          '<div class="row" style="margin-top:0.45rem">' +
          '<input id="prof-edit-name" type="text" value="' + esc(targetProfile.name) + '" placeholder="Name" style="flex:1" />' +
          '<input id="prof-edit-avatar" type="text" value="' + esc(targetProfile.avatar) + '" style="width:72px; text-align:center" />' +
          "</div>" +
          '<textarea id="prof-edit-bio" rows="2" style="width:100%; margin-top:0.4rem">' + esc(targetProfile.bio) + "</textarea>" +
          '<div class="row" style="margin-top:0.4rem">' +
          '<button id="btn-prof-save" type="button" class="btn btn-sm btn-primary">Save Profile (Attested)</button>' +
          "</div>" +
          '<div class="row" style="margin-top:0.6rem">' +
          '<input id="prof-link-label" type="text" placeholder="Label (e.g. GitHub)" />' +
          '<input id="prof-link-url" type="text" placeholder="https://…" style="flex:1" />' +
          '<button id="btn-prof-add-link" type="button" class="btn btn-sm btn-secondary">Add External Link</button>' +
          "</div></div>"
        : "")
      : '<div style="margin-top:0.75rem; padding-top:0.75rem; border-top:1px solid var(--border-soft)">' +
        '<div class="row">' +
        '<button id="btn-prof-spoof" type="button" class="btn btn-sm btn-danger">Test Non-Owner Spoof Write</button>' +
        '<span id="prof-spoof-result" class="mono" style="font-size:0.78rem"></span>' +
        "</div></div>";

    cardEl.innerHTML =
      '<div class="card">' +
      '<div class="row" style="gap:0.85rem; align-items:flex-start">' +
      '<div style="font-size:2.4rem; width:64px; height:64px; display:flex; align-items:center; justify-content:center; border-radius:999px; background:var(--surface-2); border:1px solid var(--border)">' +
      esc(faceAvatar) + "</div>" +
      '<div style="flex:1; min-width:0">' +
      '<div class="row" style="justify-content:space-between">' +
      '<div class="row">' +
      '<h2 style="margin:0">' + esc(targetProfile.name) + "</h2>" +
      (writerOk ? '<span class="pill pill-ok">profileFace verified</span>' : '<span class="pill pill-err">tampered face hidden</span>') +
      (targetProfile.hasTeamEngClearance ? '<span class="pill pill-warn">TeamEng</span>' : "") +
      "</div>" +
      editToggleBtn +
      "</div>" +
      '<div class="muted mono" style="font-size:0.76rem; margin-top:0.15rem">' + esc(targetProfile.principalDid) + "</div>" +
      '<p style="margin:0.4rem 0">' + esc(targetProfile.bio || "No bio yet.") + "</p>" +
      '<div class="row" style="margin-bottom:0.35rem">' + verifiedHtml + "</div>" +
      linksHtml +
      "</div></div>" +
      ownerActions +
      "</div>";

    const editToggleEl = byId("profile-edit-toggle");
    if (editToggleEl) {
      editToggleEl.addEventListener("click", () => {
        state.editingOwnProfile = !state.editingOwnProfile;
        renderProfiles(state.serverState);
      });
    }

    for (const btn of cardEl.querySelectorAll("[data-rm-prof-link]")) {
      btn.addEventListener("click", () =>
        apiPost("/api/profile/link/remove", { linkId: btn.dataset.rmProfLink })
      );
    }
    const saveBtn = byId("btn-prof-save");
    if (saveBtn) {
      saveBtn.addEventListener("click", () =>
        apiPost("/api/profile/edit", {
          name: byId("prof-edit-name").value,
          avatar: byId("prof-edit-avatar").value,
          bio: byId("prof-edit-bio").value,
        })
      );
      byId("btn-prof-add-link").addEventListener("click", () => {
        const label = byId("prof-link-label").value.trim();
        const url = byId("prof-link-url").value.trim();
        if (url) apiPost("/api/profile/link/add", { label, url });
      });
    }
    const spoofBtn = byId("btn-prof-spoof");
    if (spoofBtn) {
      spoofBtn.addEventListener("click", async () => {
        const res = await apiPost("/api/profile/spoof", {
          targetDid: targetProfile.principalDid,
          avatar: "🏴‍☠️",
        });
        byId("prof-spoof-result").textContent = res.permitted
          ? "Permitted"
          : "REFUSED: " + res.reason;
      });
    }
  }

  // Viewer private ShareInbox
  const inboxEl = byId("profile-inbox-card");
  const offers = data.viewerInbox || [];
  inboxEl.innerHTML =
    '<div class="card">' +
    '<div class="row" style="justify-content:space-between; margin-bottom:0.5rem">' +
    "<strong>Private ShareInbox (userSeq-isolated)</strong>" +
    '<span class="pill pill-info">' + esc(data.viewerMeta.defaultLabel) + "</span></div>" +
    (offers.length === 0
      ? '<div class="muted">No offers in your ShareInbox yet. Invite someone from FabriChat (+ Add Member) to test!</div>'
      : offers.map((o) =>
        '<div class="row" style="justify-content:space-between; padding:0.45rem 0; border-bottom:1px solid var(--border-soft)">' +
        '<div><strong>' + esc(o.title) + '</strong> <span class="pill">' + esc(o.status) + "</span>" +
        '<div class="muted mono" style="font-size:0.74rem">from ' + esc(o.fromPrincipalDid) + "</div></div>" +
        (o.status === "pending"
          ? '<div class="row"><button type="button" class="btn btn-sm btn-primary" data-prof-accept="' + esc(o.id) + '">Accept &amp; Open Room</button>' +
            '<button type="button" class="btn btn-sm btn-secondary" data-prof-dismiss="' + esc(o.id) + '">Dismiss</button></div>'
          : "") +
        "</div>"
      ).join("")) +
    "</div>";

  for (const btn of inboxEl.querySelectorAll("[data-prof-accept]")) {
    btn.addEventListener("click", async () => {
      const res = await apiPost("/api/profile/inbox/accept", {
        offerId: btn.dataset.profAccept,
      });
      if (res.room && res.room.id) {
        state.roomId = res.room.id;
        switchTab("tab-chat");
      }
    });
  }
  for (const btn of inboxEl.querySelectorAll("[data-prof-dismiss]")) {
    btn.addEventListener("click", () =>
      apiPost("/api/profile/inbox/dismiss", { offerId: btn.dataset.profDismiss })
    );
  }
}

function renderTrustedCard(data) {
  const t = data.trustedSnapshot;
  const sumEl = byId("trusted-live-summary");
  if (sumEl) sumEl.textContent = t.disclosedValue;
  const seqEl = byId("trusted-live-seq");
  if (seqEl) {
    seqEl.textContent =
      "lastSlotWriteSeq=" + t.lastSlotWriteSeq + " | headSeq=" + t.headSeq +
      " | consumedNonces=" + t.consumedNoncesCount;
  }
}

async function openTrustedModal() {
  const res = await apiPost("/api/trusted-prepare", {});
  state.trustedSession = res;
  byId("td-render-seq").textContent = String(res.renderSeq);
  byId("td-head-seq").textContent = String(res.state.trustedSnapshot.headSeq);
  byId("td-digest").textContent = res.disclosureDigest;
  byId("td-nonce").textContent = res.gestureNonce;
  byId("td-value").textContent = res.disclosedValue;
  byId("td-note").value = "";
  byId("td-outcome").innerHTML =
    '<span class="pill pill-info">Snapshot captured at renderSeq=' +
    res.renderSeq + ". Ready for dwell/verify.</span>";
  byId("trusted-dialog").showModal();
}

async function compilePattern() {
  const sourceText = byId("compiler-source").value;
  const res = await apiPost("/api/compile", { sourceText, patternName: "live-demo" });
  const b = res.bundle;
  const diagsHtml = b.diagnostics.length === 0
    ? '<span class="pill pill-ok">0 diagnostics (clean compile)</span>'
    : b.diagnostics.map((d) =>
      '<span class="pill ' + (d.severity === "error" ? "pill-err" : "pill-warn") + '">' +
      esc(d.code) + " (line " + d.line + "): " + esc(d.message) + "</span>"
    ).join(" ");

  const opsHtml = b.operators.map((op) =>
    '<span class="pill pill-info mono">' + esc(op.operatorId) + ": " + esc(op.kind) + "</span>"
  ).join(" → ");

  const fnsHtml = res.verifications.map((v) =>
    '<span class="pill ' + (v.ok ? "pill-ok" : "pill-err") + ' mono">' +
    esc(v.name) + " [" + (v.ok ? "WASM VERIFIED" : esc(v.code)) + "]</span>"
  ).join(" ");

  const surfacesHtml = (b.surfaces || []).map((s) => {
    const edges = (s.firstScreenCompanionEdges || []).map((e) => e.edgeName).join(", ");
    return '<span class="pill mono">' + esc(s.surfaceId) +
      (s.trusted ? " [trusted]" : "") +
      (edges ? " · edges: " + esc(edges) : "") + "</span>";
  }).join(" ");

  const relsHtml = b.relations.map((r) =>
    "<tr><td class='mono'>" + r.relationId + "</td><td class='mono'>" +
    esc(r.name) + "</td><td>" + esc(r.tableKind) + "</td><td>" +
    esc(r.skipPolicy) + "</td><td class='mono'>" +
    r.columns.map((c) => c.name + "#" + c.fieldUid + ":" + c.kind).join(", ") +
    "</td></tr>"
  ).join("");

  byId("compile-summary").innerHTML =
    '<div class="row">' +
    '<span class="pill pill-info mono">' + esc(b.planHash.slice(0, 22)) + "...</span>" +
    '<span class="pill">compile=' + res.compileMs.toFixed(2) + " ms</span>" +
    '<span class="pill">wasmVerify=' + res.wasmVerifyUs.toFixed(1) + " µs</span>" +
    "</div>" +
    '<div class="row" style="margin-top:0.45rem">' + diagsHtml + "</div>" +
    '<div style="margin-top:0.55rem"><strong>UiSurfaceManifests &amp; Companion Edges:</strong><div class="row" style="margin-top:0.25rem">' +
    (surfacesHtml || '<span class="muted">None</span>') + "</div></div>" +
    '<div style="margin-top:0.55rem"><strong>GraphIr Operators:</strong><div class="row" style="margin-top:0.25rem">' +
    (opsHtml || '<span class="muted">None</span>') + "</div></div>" +
    '<div style="margin-top:0.55rem"><strong>TypedSSA Rust .wasm Verifier:</strong><div class="row" style="margin-top:0.25rem">' +
    (fnsHtml || '<span class="muted">None</span>') + "</div></div>" +
    '<table style="margin-top:0.6rem"><thead><tr><th>ID</th><th>Relation</th><th>Kind</th><th>§8.17</th><th>Columns (fieldUid)</th></tr></thead><tbody>' +
    relsHtml + "</tbody></table>" +
    '<pre class="dump" style="margin-top:0.6rem">' + esc(JSON.stringify(b.functions, null, 2)) + "</pre>";
}

async function runColdBench() {
  const btn = byId("btn-bench-cold");
  btn.disabled = true;
  byId("cold-bench-out").innerHTML = '<span class="muted">Running live Mode A / B / C race...</span>';
  try {
    const res = await apiPost("/api/bench-cold-load", {});
    const r = res.report;
    const room10k = r.modeComparisons.filter((x) => x.surface === "FabriChatRoom" && x.messageCountN === 10000);
    const maxMs = Math.max(1, ...room10k.map((x) => x.p95Ms));
    const bars = room10k.map((x) => {
      const w = Math.min(100, Math.round((x.medianMs / maxMs) * 100));
      return '<div class="waterfall-row"><span class="mono">' + esc(x.mode) +
        ' (N=10k)</span><div class="bar-track"><div class="wf-bar" style="width:' + w +
        '%"></div></div><span class="mono">' + x.medianMs.toFixed(1) + " ms</span></div>";
    }).join("");
    byId("cold-bench-out").innerHTML =
      '<div class="row"><span class="pill pill-ok">WASM=' + (r.wasmModuleByteLength / 1024).toFixed(1) +
      ' KiB</span><span class="pill">TrustedSurface verify=' +
      r.trustedDisclosureApproval.verifyGestureMedianUs.toFixed(1) + " µs</span></div>" + bars;
  } finally {
    btn.disabled = false;
  }
}

async function runFedBench() {
  const btn = byId("btn-bench-fed");
  btn.disabled = true;
  byId("fed-bench-out").innerHTML = '<span class="muted">Running 100-space Weaver & 4-server WAN...</span>';
  try {
    const res = await apiPost("/api/bench-federation", {});
    const r = res.report;
    const rows = [
      ["100-space Weaver (warm)", r.weaverFanOut.warm.medianMs],
      ["100-space Weaver (COLD)", r.weaverFanOut.cold.medianMs],
      ["v2 JSON serial baseline", r.weaverFanOut.v2SerialBaseline.medianMs],
      ["0-RTT mirror read", r.maintainedZeroRttRead.medianMs],
      ["1.0-RTT 20-space pull", r.subPlanPullWarm.medianMs],
    ];
    const maxMs = Math.max(1, ...rows.map((x) => x[1]));
    const bars = rows.map(([label, ms]) => {
      const w = Math.max(2, Math.min(100, Math.round((ms / maxMs) * 100)));
      return '<div class="waterfall-row"><span>' + esc(label) +
        '</span><div class="bar-track"><div class="wf-bar" style="width:' + w +
        '%"></div></div><span class="mono">' + ms.toFixed(2) + " ms</span></div>";
    }).join("");
    byId("fed-bench-out").innerHTML =
      '<div class="row"><span class="pill pill-ok">Warm speedup: ' +
      r.weaverFanOut.warmSpeedupOverV2.toFixed(1) + 'x</span><span class="pill">Frontier wire: ' +
      r.subPlanPullWarm.frontierUnchangedWireBytes + " B</span></div>" + bars;
  } finally {
    btn.disabled = false;
  }
}

async function runHeapBench() {
  const btn = byId("btn-bench-heap");
  btn.disabled = true;
  byId("heap-bench-out").innerHTML = '<span class="muted">Running live V8 heap & SQLite disk profiler...</span>';
  try {
    const res = await apiPost("/api/bench-heap", {});
    const r = res.report;
    const w = r.wasmEngine;
    const p = r.multiSpacePoolHeap;
    const scaleRows = r.perSpaceScales.map((s) =>
      "<tr><td class='mono'>N = " + s.rowCount + "</td><td class='mono'>" +
      fmtBytes(s.coldServerRetainedHeapBytes) + "</td><td class='mono'>" +
      fmtBytes(s.checkpointWokenServerRetainedHeapBytes) + "</td><td class='mono'>" +
      fmtBytes(s.clientReplicaRetainedHeapBytes) + "</td><td class='mono'>" +
      fmtBytes(s.sqliteDiskBytes) + "</td></tr>"
    ).join("");
    byId("heap-bench-out").innerHTML =
      '<div class="row" style="margin-bottom:0.5rem">' +
      '<span class="pill pill-ok">.wasm: ' + fmtBytes(w.wasmBinaryBytes) + "</span>" +
      '<span class="pill pill-info">WASM Arena growth: ' + fmtBytes(w.wasmLinearMemoryGrowthBytes) + "</span>" +
      '<span class="pill">Pool COLD: ' + fmtBytes(p.perColdSpaceRetainedHeapBytes) + "/space</span>" +
      "</div><table><thead><tr><th>Scale</th><th>COLD</th><th>Woken O(K)</th><th>Client K=50</th><th>Disk</th></tr></thead><tbody>" +
      scaleRows + "</tbody></table>";
  } finally {
    btn.disabled = false;
  }
}

async function runFaithfulBench() {
  const btn = byId("btn-bench-faithful");
  btn.disabled = true;
  byId("faithful-bench-out").innerHTML =
    '<span class="muted">Running 6-pattern compiler, Topics board snapshot import, +5,000 history invariance, LunchPoll 10k rollover, and FabriChat 10k window benchmark...</span>';
  try {
    const res = await apiPost("/api/bench-faithful-patterns", {});
    const r = res.report;
    const td = r.topics.dataset;
    const th = r.topics.historyInvariance;
    const lp = r.lunchPoll;
    const fc = r.fabriChatAndProfile.fabriChat;
    const ph = r.fabriChatAndProfile.profileHome;
    byId("faithful-bench-out").innerHTML =
      '<div class="row" style="margin-bottom:0.55rem">' +
      '<span class="pill pill-ok">6 TSX Compile: ' + r.compiler.totalCompileMedianMs.toFixed(2) + " ms · Verify: " + r.compiler.totalVerifyMedianUs.toFixed(1) + " µs</span>" +
      '<span class="pill pill-info">Real Topics (' + td.topicCount + " topics, " + td.totalComments + " comments): import " + td.importTotalMs.toFixed(0) + " ms (" + td.importUsPerTopic.toFixed(0) + " µs/topic)</span>" +
      '<span class="pill">SQLite WAL: ' + fmtBytes(td.sqliteWalDiskBytesAfterImport) + "</span>" +
      "</div>" +
      "<table><thead><tr><th>Workload</th><th>Median</th><th>p95</th><th>Invariance / Notes</th></tr></thead><tbody>" +
      "<tr><td>Topics K=50 active board open</td><td class='mono'>" + r.topics.activeBoardOpenK50.warmLatencyMs.medianMs.toFixed(3) + " ms</td><td class='mono'>" + r.topics.activeBoardOpenK50.warmLatencyMs.p95Ms.toFixed(3) + " ms</td><td class='mono'>+5,000 archived ratio=" + th.boardOpenRatio.toFixed(2) + "x (" + th.expandedTopicCount + " topics)</td></tr>" +
      "<tr><td>Heaviest Topic detail (" + esc(r.topics.heaviestTopicOpen.topicId) + ", " + r.topics.heaviestTopicOpen.commentCount + " comments)</td><td class='mono'>" + r.topics.heaviestTopicOpen.latencyUs.medianUs.toFixed(1) + " µs</td><td class='mono'>" + r.topics.heaviestTopicOpen.latencyUs.p95Us.toFixed(1) + " µs</td><td class='mono'>+5,000 archived ratio=" + th.getTopicRatio.toFixed(2) + "x</td></tr>" +
      "<tr><td>Most-referenced hub (" + esc(r.topics.hubBacklinks.hubTopicId) + ", " + r.topics.hubBacklinks.publicInboundBacklinkCount + " backlinks)</td><td class='mono'>" + r.topics.hubBacklinks.failLatencyUs.medianUs.toFixed(1) + " µs</td><td class='mono'>" + r.topics.hubBacklinks.failLatencyUs.p95Us.toFixed(1) + " µs</td><td class='mono'>§8.17 Charlie fail=" + esc(r.topics.hubBacklinks.charlieTeamEngFailStatus) + " · skipAudit=" + r.topics.hubBacklinks.charlieSkipAuditEmitted + "</td></tr>" +
      "<tr><td>Full-board CLI survey (" + r.topics.fullBoardSurvey.returnedTopicCount + " topics)</td><td class='mono'>" + r.topics.fullBoardSurvey.latencyMs.medianMs.toFixed(2) + " ms</td><td class='mono'>" + r.topics.fullBoardSurvey.latencyMs.p95Ms.toFixed(2) + " ms</td><td class='mono'>" + fmtBytes(r.topics.fullBoardSurvey.serializedJsonWireBytes) + " wire JSON</td></tr>" +
      "<tr><td>LunchPoll keyed vote &amp; #now/300 rollover (10k votes)</td><td class='mono'>" + lp.timezoneRolloverInvariance.rolloverAt10kUs.medianUs.toFixed(1) + " µs</td><td class='mono'>" + lp.timezoneRolloverInvariance.rolloverAt10kUs.p95Us.toFixed(1) + " µs</td><td class='mono'>10×10 burst=" + lp.burst10x10.totalMs.toFixed(2) + " ms · WAL writes=" + lp.timezoneRolloverInvariance.walWritesAt10k + "</td></tr>" +
      "<tr><td>FabriChat K=50 room open (N=10,000 msgs) &amp; ProfileHome</td><td class='mono'>" + fc.roomOpenAt10kMs.medianMs.toFixed(3) + " ms</td><td class='mono'>" + fc.roomOpenAt10kMs.p95Ms.toFixed(3) + " ms</td><td class='mono'>10k/100 ratio=" + fc.roomOpenRatio10kOver100.toFixed(2) + "x · TrustedSurface=" + ph.ownerTrustedEditVerifyUs.medianUs.toFixed(1) + " µs</td></tr>" +
      "<tr><td>CFC &amp; Opaque Entity Parity (authored-by / IsAdmin / OwnerPrivate / NamesMap)</td><td class='mono'>" + fc.authoredByKernelCheckUs.medianUs.toFixed(2) + " µs</td><td class='mono'>" + lp.cfcIntegrity.adminFloorRejectUs.medianUs.toFixed(2) + " µs</td><td class='mono'>OwnerPrivate=" + ph.ownerPrivateBoundaryCheckUs.medianUs.toFixed(2) + " µs · NamesMapCap=" + r.topics.liveMutations.namesMapCapResolveUs.medianUs.toFixed(2) + " µs · msg=" + esc(shortEntityBadge(fc.firstMessageEntityId)) + "</td></tr>" +
      "</tbody></table>";
  } finally {
    btn.disabled = false;
  }
}

function connectWs() {
  const proto = location.protocol === "https:" ? "wss:" : "ws:";
  const badge = byId("ws-status");
  try {
    const ws = new WebSocket(proto + "//" + location.host + "/ws?" + stateQueryString());
    state.ws = ws;
    ws.addEventListener("open", () => {
      badge.textContent = "WS Live";
      badge.className = "pill pill-ok";
    });
    ws.addEventListener("message", (ev) => {
      if (state.inFlightMutations > 0) return;
      const msg = JSON.parse(ev.data);
      if (msg.type === "state" && msg.state) {
        renderApp(msg.state);
      }
    });
    ws.addEventListener("close", () => {
      badge.textContent = "WS Closed";
      badge.className = "pill pill-warn";
    });
  } catch {
    badge.textContent = "HTTP Mode";
    badge.className = "pill pill-warn";
  }
}

document.addEventListener("DOMContentLoaded", () => {
  if (window.innerWidth <= 900) {
    const td = byId("telemetry-details");
    if (td) td.open = false;
  }

  for (const btn of document.querySelectorAll('[role="tab"]')) {
    btn.addEventListener("click", () => {
      if (
        btn.id === "tab-topics" &&
        btn.getAttribute("aria-selected") === "true" &&
        state.topicsView === "detail"
      ) {
        closeTopicDetail();
        return;
      }
      switchTab(btn.id);
    });
  }

  // Root click delegation so innerHTML updates never drop button gestures.
  document.addEventListener("click", (ev) => {
    const target = ev.target instanceof Element ? ev.target : null;
    if (!target) return;

    const backBtn = target.closest("[data-back-topics]");
    if (backBtn) {
      ev.preventDefault();
      closeTopicDetail();
      return;
    }

    const openTopicEl = target.closest("[data-open-topic]");
    if (openTopicEl) {
      ev.preventDefault();
      openTopicDetail(openTopicEl.getAttribute("data-open-topic"));
      return;
    }

    const jumpTopicEl = target.closest("[data-jump-topic]");
    if (jumpTopicEl) {
      ev.preventDefault();
      openTopicDetail(jumpTopicEl.getAttribute("data-jump-topic"));
      return;
    }

    const castBtn = target.closest("[data-cast-opt]");
    if (castBtn) {
      ev.preventDefault();
      castPollVote(castBtn);
      return;
    }

    const scrollOpt = target.closest("[data-scroll-opt]");
    if (scrollOpt) {
      const optId = scrollOpt.getAttribute("data-scroll-opt");
      const card = optId ? byId("poll-card-" + optId) : null;
      if (card) {
        card.scrollIntoView({ behavior: "smooth", block: "center" });
      }
    }
  });

  byId("rtt-select").addEventListener("change", (ev) => {
    state.rttMs = Number(ev.target.value);
    refreshState();
  });

  // FabriChat sidebar actions
  byId("chat-filter-saved").addEventListener("click", () => {
    state.chatFilter = "saved";
    refreshState();
  });
  byId("chat-filter-archived").addEventListener("click", () => {
    state.chatFilter = "archived";
    refreshState();
  });
  byId("btn-new-room").addEventListener("click", () => {
    const title = byId("new-room-title").value.trim();
    if (!title) return;
    const joinable = byId("new-room-joinable").checked;
    const requiresTeamEng = byId("new-room-teameng").checked;
    const memberViewers = [];
    for (const cb of document.querySelectorAll(".new-room-invite:checked")) {
      memberViewers.push(cb.value);
    }
    byId("new-room-title").value = "";
    apiPost("/api/chat/room/create", { title, joinable, requiresTeamEng, memberViewers });
  });

      // Topics: submitting or adding a new topic opens its detail document.
      const submitNewTopic = async () => {
        const title = byId("topic-new-title").value.trim();
        const bodyEl = byId("topic-new-body");
        const bodyText = bodyEl ? bodyEl.value : "";
        if (!title) return;
        byId("topic-new-title").value = "";
        if (bodyEl) bodyEl.value = "";
        const res = await apiPost("/api/topics/submit", { title, body: bodyText });
        if (res && res.topic && res.topic.id) {
          openTopicDetail(res.topic.id);
        }
      };
      byId("btn-topic-submit").addEventListener("click", submitNewTopic);
      byId("topic-new-title").addEventListener("keydown", (ev) => {
        if (ev.key === "Enter") submitNewTopic();
      });
      byId("btn-topic-cli-add").addEventListener("click", async () => {
        const title = byId("topic-cli-title").value.trim();
        const bodyText = byId("topic-cli-body").value;
        const agentName = byId("topic-cli-agent").value.trim();
        if (!title || !agentName) return;
        byId("topic-cli-title").value = "";
        const res = await apiPost("/api/topics/add", { title, body: bodyText, agentName });
        if (res && res.topic && res.topic.id) {
          openTopicDetail(res.topic.id);
        }
      });
  byId("btn-topics-load-real").addEventListener("click", async () => {
    const btn = byId("btn-topics-load-real");
    btn.disabled = true;
    byId("topics-bench-banner").textContent =
      "Importing Topics board snapshot into SQLite WAL...";
    try {
      state.topicsView = "board";
      state.topicId = "";
      const res = await apiPost("/api/topics/import-snapshot", {});
      const s = res.stats;
      if (res.state && res.state.topics && res.state.topics.selectedTopicId) {
        state.topicId = res.state.topics.selectedTopicId;
      }
      byId("topics-bench-banner").textContent =
        "Loaded Topics Snapshot (" + (res.source || "snapshot") + "): " +
        s.importedTopics + " topics (top/1..top/" + s.maxNumericId + "), " +
        s.importedComments + " comments, " + s.importedLinks +
        " links, " + s.totalCrossrefs + " crossrefs in " +
        s.elapsedMs.toFixed(1) + " ms.";
    } finally {
      btn.disabled = false;
    }
  });
  byId("btn-topics-seed").addEventListener("click", async () => {
    const res = await apiPost("/api/topics/seed", { count: 2500 });
    byId("topics-bench-banner").textContent =
      "Seeded +" + res.added + " topics in " + res.seedMs.toFixed(1) +
      " ms (top/50 board window stayed O(K)).";
  });
  byId("btn-topics-survey").addEventListener("click", async () => {
    const res = await fetch("/api/topics/survey?viewer=" + encodeURIComponent(state.viewer) + "&limit=217");
    const data = await res.json();
    byId("topics-bench-banner").textContent =
      "217-Topic CLI Survey: " + data.count + " topics in " + data.surveyMs.toFixed(2) +
      " ms (" + fmtBytes(data.wireBytes) + " wire payload).";
  });

  // Lunch Poll actions
  byId("poll-tz-select").addEventListener("change", (ev) => {
    state.tz = ev.target.value;
    refreshState();
  });
  byId("btn-poll-burst").addEventListener("click", async () => {
    const res = await apiPost("/api/poll/burst", { voters: 10, options: 10 });
    byId("poll-op-banner").textContent =
      "10×10 (" + res.waveCount + "-Vote) Keyed Burst: " + res.burstMs.toFixed(2) +
      " ms total (" + res.perEventMs.toFixed(3) + " ms/vote) · walRecords=" +
      res.counters.walRecordsWritten;
  });

  // Compiler, <TrustedSurface> & Benchmarks
  byId("compiler-source").value = PRESETS.fabrichatRoom;
  for (const btn of document.querySelectorAll(".preset-btn")) {
    btn.addEventListener("click", () => {
      byId("compiler-source").value = PRESETS[btn.dataset.preset] || "";
    });
  }
  byId("btn-compile").addEventListener("click", compilePattern);
  byId("btn-open-trusted").addEventListener("click", openTrustedModal);
  byId("td-btn-noise").addEventListener("click", async () => {
    const res = await apiPost("/api/trusted-noise", { count: 500 });
    byId("td-head-seq").textContent = String(res.headSeq);
    byId("td-outcome").innerHTML =
      '<span class="pill pill-ok">Injected +500 unrelated commits (headSeq=' +
      res.headSeq + "). @top/7 slot untouched!</span>";
  });
  byId("td-btn-tamper").addEventListener("click", async () => {
    const res = await apiPost("/api/trusted-tamper", {});
    byId("td-head-seq").textContent = String(res.headSeq);
    byId("td-outcome").innerHTML =
      '<span class="pill pill-warn">Slot mutated at seq=' + res.headSeq +
      ". Verification will fail closed!</span>";
  });
  byId("td-btn-verify").addEventListener("click", async () => {
    if (!state.trustedSession) return;
    const res = await apiPost("/api/trusted-verify", {
      renderSeq: state.trustedSession.renderSeq,
      disclosureDigest: state.trustedSession.disclosureDigest,
      gestureNonce: state.trustedSession.gestureNonce,
      userNote: byId("td-note").value.trim(),
    });
    byId("td-outcome").innerHTML = res.ok
      ? '<span class="pill pill-ok">VERIFIED in ' + res.verifyUs.toFixed(1) +
        " µs · committedGrantSeq=" + res.committedGrantSeq + "</span>"
      : '<span class="pill pill-err">' + esc(res.errorCode) + ": " + esc(res.message) + "</span>";
  });
  byId("td-btn-close").addEventListener("click", () => byId("trusted-dialog").close());
  byId("btn-bench-cold").addEventListener("click", runColdBench);
  byId("btn-bench-fed").addEventListener("click", runFedBench);
  byId("btn-bench-heap").addEventListener("click", runHeapBench);
  byId("btn-bench-faithful").addEventListener("click", runFaithfulBench);

  refreshState();
  connectWs();
});
`;

/**
 * Renders the self-contained, zero-CDN interactive demo HTML page.
 */
export function renderDemoHtml(): string {
  const presetsJson = serializePresetsJson();
  return `<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1.0">
  <title>Common Fabric Compiled Runtime — Live Apps Demo</title>
  <style>${DEMO_HTML_CSS}</style>
</head>
<body>
  <div class="shell">
    <header class="card topbar">
      <div class="topbar-head">
        <div class="brand">
          <h1>Common Fabric · Compiled Relational Runtime</h1>
          <div class="brand-sub">Faithful FabriChat · Topics · Cozy Lunch Poll · ProfileHome over SQLite WAL + Safe-Rust .wasm</div>
        </div>
        <div id="viewer-switcher" class="viewer-switcher" aria-label="Active viewer session"></div>
        <div class="row">
          <span id="active-profile-badge"></span>
          <span id="ws-status" class="pill pill-info">Connecting...</span>
          <select id="rtt-select" aria-label="Simulated RTT">
            <option value="0">0 ms RTT</option>
            <option value="50" selected>50 ms RTT</option>
            <option value="120">120 ms RTT</option>
          </select>
          <a href="/explainer" target="_blank" rel="noopener" class="btn btn-sm btn-secondary">/explainer ↗</a>
        </div>
      </div>
      <details id="telemetry-details" class="telemetry-details" open>
        <summary class="telemetry-summary">⚡ Live Runtime &amp; Heap Telemetry</summary>
        <div id="telemetry-strip" class="telemetry-strip"></div>
      </details>
      <div id="app-error-banner" class="pill pill-err" hidden></div>
    </header>

    <nav class="tabs" role="tablist" aria-label="Common Fabric apps">
      <button id="tab-chat" type="button" class="tab-btn" role="tab" aria-selected="true" aria-controls="panel-chat">
        💬 FabriChat
      </button>
      <button id="tab-topics" type="button" class="tab-btn" role="tab" aria-selected="false" aria-controls="panel-topics">
        📋 Topics
      </button>
      <button id="tab-poll" type="button" class="tab-btn" role="tab" aria-selected="false" aria-controls="panel-poll">
        🍱 Cozy Lunch Poll
      </button>
      <button id="tab-profiles" type="button" class="tab-btn" role="tab" aria-selected="false" aria-controls="panel-profiles">
        👤 Profiles
      </button>
      <button id="tab-compiler" type="button" class="tab-btn" role="tab" aria-selected="false" aria-controls="panel-compiler">
        ⚙️ Compiler, &lt;TrustedSurface&gt; &amp; Benchmarks
      </button>
    </nav>

    <main>
      <section id="panel-chat" class="tabpanel" role="tabpanel" aria-labelledby="tab-chat">
        <div class="chat-layout">
          <aside class="chat-sidebar">
            <div>
              <strong style="font-size:0.85rem">Share Inbox Offers</strong>
              <div id="chat-inbox-list" style="margin-top:0.4rem"></div>
            </div>
            <div>
              <div class="row" style="justify-content:space-between; margin-bottom:0.4rem">
                <strong style="font-size:0.85rem">Conversations</strong>
                <div class="row">
                  <button id="chat-filter-saved" type="button" class="btn btn-sm btn-primary">Saved</button>
                  <button id="chat-filter-archived" type="button" class="btn btn-sm btn-secondary">Archived</button>
                </div>
              </div>
              <div id="chat-rooms-list" style="display:flex; flex-direction:column; gap:0.35rem"></div>
            </div>
            <div style="border-top:1px solid var(--border-soft); padding-top:0.65rem">
              <strong style="font-size:0.84rem">+ New Group Room</strong>
              <input id="new-room-title" type="text" placeholder="Room title…" style="width:100%; margin-top:0.35rem" />
              <div class="row" style="margin-top:0.35rem; font-size:0.78rem">
                <label class="row"><input id="new-room-joinable" type="checkbox" checked /> Joinable</label>
                <label class="row"><input id="new-room-teameng" type="checkbox" /> TeamEng</label>
              </div>
              <div class="row" style="margin-top:0.3rem; font-size:0.78rem">
                <span class="muted">Invite:</span>
                <label class="row"><input class="new-room-invite" type="checkbox" value="alice" /> Alice</label>
                <label class="row"><input class="new-room-invite" type="checkbox" value="bob" /> Bob</label>
                <label class="row"><input class="new-room-invite" type="checkbox" value="charlie" /> Charlie</label>
              </div>
              <button id="btn-new-room" type="button" class="btn btn-sm btn-primary" style="width:100%; margin-top:0.45rem">Create Group Room</button>
            </div>
          </aside>
          <div id="chat-room-main" class="chat-main"></div>
        </div>
      </section>

      <section id="panel-topics" class="tabpanel" role="tabpanel" aria-labelledby="tab-topics" hidden>
        <details class="demo-bench-drawer">
          <summary>⚙️ Demo Snapshot, Scale Seed &amp; CLI Tools</summary>
          <div style="margin-top:0.5rem; display:flex; flex-direction:column; gap:0.45rem">
            <div class="row">
              <button id="btn-topics-load-real" type="button" class="btn btn-sm topics-btn-primary">📥 Load Real Topics Board</button>
              <button id="btn-topics-seed" type="button" class="btn btn-sm btn-warning">+2,500 Seed</button>
              <button id="btn-topics-survey" type="button" class="btn btn-sm btn-secondary">217-Topic CLI Survey</button>
            </div>
            <div id="topics-bench-banner" class="mono muted" style="font-size:0.76rem"></div>
            <details>
              <summary class="muted" style="cursor:pointer; font-size:0.78rem">CLI addTopic({ title, body, agentName })</summary>
              <div style="margin-top:0.4rem; display:flex; flex-direction:column; gap:0.35rem">
                <input id="topic-cli-agent" type="text" value="copilot-agent" placeholder="agentName" />
                <input id="topic-cli-title" type="text" placeholder="Topic title" />
                <textarea id="topic-cli-body" rows="2" placeholder="Topic body"></textarea>
                <button id="btn-topic-cli-add" type="button" class="btn btn-sm topics-btn-accent">Add via CLI</button>
              </div>
            </details>
          </div>
        </details>
        <div class="topics-screen">
          <div id="topics-inline-setup" style="margin-bottom:0.75rem"></div>
          <div id="topics-board-view" class="topics-board-view">
            <div class="row" style="justify-content:space-between; margin-bottom:0.75rem">
              <div>
                <h2 style="margin:0; font-size:1.35rem">Topics</h2>
                <div id="topics-count-sub" class="muted" style="font-size:0.85rem"></div>
              </div>
              <div id="topics-acting-as" class="row"></div>
            </div>
            <div id="topics-board-list"></div>
            <div class="topics-new-footer">
              <div style="flex:1; min-width:200px">
                <label for="topic-new-title" style="display:block; font-size:0.78rem; font-weight:600; margin-bottom:0.2rem; font-family:var(--sans)">New topic</label>
                <input id="topic-new-title" type="text" placeholder="What deserves shared attention?" style="width:100%" />
              </div>
              <button id="btn-topic-submit" type="button" class="btn topics-btn-primary">Start</button>
            </div>
          </div>
          <div id="topics-detail-view" class="topics-detail-view" hidden>
            <div id="topics-detail-nav"></div>
            <div id="topics-detail-pane"></div>
          </div>
        </div>
      </section>

      <section id="panel-poll" class="tabpanel" role="tabpanel" aria-labelledby="tab-poll" hidden>
        <details class="demo-bench-drawer" style="max-width:820px; margin-inline:auto">
          <summary>⚙️ Demo #now/300 Timezone &amp; 10×10 Keyed Burst</summary>
          <div style="margin-top:0.45rem; display:flex; flex-direction:column; gap:0.4rem">
            <div class="row" style="justify-content:space-between">
              <label class="row" style="font-size:0.8rem">
                <span class="muted">Timezone (#now/300):</span>
                <select id="poll-tz-select" aria-label="Viewer Timezone">
                  <option value="America/Los_Angeles">America/Los_Angeles</option>
                  <option value="UTC">UTC</option>
                  <option value="Asia/Tokyo">Asia/Tokyo</option>
                </select>
              </label>
              <button id="btn-poll-burst" type="button" class="btn btn-sm btn-warning">10×10 (100-Vote) Keyed Burst</button>
            </div>
            <div id="poll-day-meta" class="mono muted" style="font-size:0.75rem"></div>
            <div id="poll-op-banner" class="mono muted" style="font-size:0.76rem"></div>
          </div>
        </details>
        <div class="poll-screen">
          <h2 style="margin:0 0 0.75rem; font-size:1.45rem; font-weight:700">Where should we eat?</h2>
          <div id="poll-winner-banner"></div>
          <div id="poll-unjoined-card"></div>
          <div id="poll-options-list"></div>
          <div id="poll-identity-card"></div>
          <div id="poll-all-summary"></div>
          <div id="poll-history-card"></div>
          <div id="poll-stats-card"></div>
          <div id="poll-host-card"></div>
        </div>
      </section>

      <section id="panel-profiles" class="tabpanel" role="tabpanel" aria-labelledby="tab-profiles" hidden>
        <div class="card" style="margin-bottom:0.75rem">
          <div class="row" style="justify-content:space-between">
            <strong>Browse Participant #profiles</strong>
            <div id="profile-picker-row" class="row"></div>
          </div>
        </div>
        <div class="grid-2">
          <div id="profile-detail-card"></div>
          <div id="profile-inbox-card"></div>
        </div>
      </section>

      <section id="panel-compiler" class="tabpanel card" role="tabpanel" aria-labelledby="tab-compiler" hidden>
        <div class="row" style="justify-content:space-between; margin-bottom:0.6rem">
          <div class="row">
            <button type="button" class="btn btn-sm btn-secondary preset-btn" data-preset="profileHome">1. ProfileHome</button>
            <button type="button" class="btn btn-sm btn-secondary preset-btn" data-preset="topicsBoard">2. Topics Board</button>
            <button type="button" class="btn btn-sm btn-secondary preset-btn" data-preset="topicDetail">3. Topic Living Doc</button>
            <button type="button" class="btn btn-sm btn-secondary preset-btn" data-preset="lunchPoll">4. Cozy Lunch Poll</button>
            <button type="button" class="btn btn-sm btn-secondary preset-btn" data-preset="fabrichatManager">5. FabriChatManager</button>
            <button type="button" class="btn btn-sm btn-secondary preset-btn" data-preset="fabrichatRoom">6. FabriChatRoom</button>
            <button type="button" class="btn btn-sm btn-warning preset-btn" data-preset="unsafeSkip">Unsafe skipPolicy</button>
            <button type="button" class="btn btn-sm btn-warning preset-btn" data-preset="reactiveWrite">Reactive Write</button>
          </div>
          <button id="btn-compile" type="button" class="btn btn-primary">Compile &amp; Verify in Rust .wasm</button>
        </div>
        <textarea id="compiler-source" class="code" aria-label="Pattern TypeScript/JSX source"></textarea>
        <div id="compile-summary" style="margin-top:0.75rem"></div>

        <div class="card" style="margin-top:0.9rem; background:var(--surface-2)">
          <div class="row" style="justify-content:space-between">
            <div>
              <strong>&lt;TrustedSurface&gt; Witness-Cone Verification Gate</strong>
              <div id="trusted-live-summary" class="mono" style="font-size:0.8rem; margin-top:0.2rem"></div>
              <div id="trusted-live-seq" class="muted mono" style="font-size:0.76rem"></div>
            </div>
            <button id="btn-open-trusted" type="button" class="btn btn-primary">Open &lt;TrustedSurface&gt; Modal</button>
          </div>
        </div>

        <div class="grid-3" style="margin-top:0.9rem">
          <div class="card" style="background:var(--surface-2)">
            <div class="row" style="justify-content:space-between; margin-bottom:0.4rem">
              <strong>Cold-Load Race (Modes A/B/C)</strong>
              <button id="btn-bench-cold" type="button" class="btn btn-sm btn-primary">Run</button>
            </div>
            <div id="cold-bench-out"></div>
          </div>
          <div class="card" style="background:var(--surface-2)">
            <div class="row" style="justify-content:space-between; margin-bottom:0.4rem">
              <strong>100-Space Weaver &amp; WAN</strong>
              <button id="btn-bench-fed" type="button" class="btn btn-sm btn-primary">Run</button>
            </div>
            <div id="fed-bench-out"></div>
          </div>
          <div class="card" style="background:var(--surface-2)">
            <div class="row" style="justify-content:space-between; margin-bottom:0.4rem">
              <strong>GC-Stabilized Heap &amp; Disk</strong>
              <button id="btn-bench-heap" type="button" class="btn btn-sm btn-primary">Run</button>
            </div>
            <div id="heap-bench-out"></div>
          </div>
        </div>

        <div class="card" style="margin-top:0.9rem; background:var(--surface-2)">
          <div class="row" style="justify-content:space-between; margin-bottom:0.4rem">
            <strong>Faithful Patterns + Real Topics Snapshot</strong>
            <button id="btn-bench-faithful" type="button" class="btn btn-sm btn-primary">Run</button>
          </div>
          <div id="faithful-bench-out"></div>
        </div>
      </section>
    </main>
  </div>

  <dialog id="trusted-dialog" aria-labelledby="td-title">
    <h2 id="td-title" style="margin:0 0 0.4rem">&lt;TrustedSurface&gt; Cross-Space Disclosure</h2>
    <p class="muted">Top-layer modal dialog attested by TrustedSurfaceHostChrome + verified at head in &lt; 50 µs.</p>
    <div style="margin:0.65rem 0; display:flex; flex-direction:column; gap:0.35rem">
      <div class="row"><span class="muted">renderSeq:</span> <span id="td-render-seq" class="mono"></span> <span class="muted">live headSeq:</span> <span id="td-head-seq" class="mono"></span></div>
      <div class="row"><span class="muted">gestureNonce:</span> <span id="td-nonce" class="mono"></span></div>
      <div class="muted">disclosureDigest: <span id="td-digest" class="mono" style="word-break:break-all"></span></div>
      <div class="card mono" id="td-value"></div>
      <label class="row">
        <span class="muted">UserInput&lt;string&gt; note:</span>
        <input id="td-note" type="text" style="flex:1" placeholder="Optional approval note..." />
      </label>
    </div>
    <div id="td-outcome" style="margin:0.55rem 0"></div>
    <div class="row" style="justify-content:space-between; margin-top:0.75rem">
      <div class="row">
        <button id="td-btn-noise" type="button" class="btn btn-secondary">+500 Unrelated Commits</button>
        <button id="td-btn-tamper" type="button" class="btn btn-danger">Tamper Disclosed Slot</button>
      </div>
      <div class="row">
        <button id="td-btn-verify" type="button" class="btn btn-primary">Confirm Attested Disclosure</button>
        <button id="td-btn-close" type="button" class="btn btn-secondary">Close</button>
      </div>
    </div>
  </dialog>

  <script>const PRESETS = ${presetsJson};${DEMO_CLIENT_SCRIPT}</script>
</body>
</html>`;
}
