/** Keeps the reader's windows separate from the shared conversation. */

import {
  type Default,
  handler,
  type PerSession,
  type Verb,
  type WriteAuthorizedBy,
} from "@commonfabric/pattern-language";

import { isInMain, isRoot, windowCount, windowSlice } from "./logic.ts";
import type { ChatMessageWindow, VisibleMessage } from "./schemas.tsx";

/** A window captures the rows at one end of the main view or a thread. */
interface RoomWindowEvent {
  op: string;
  requestId: string;
  windowId: string;
  root?: VisibleMessage;
  from?: { before?: string; after?: string };
  count?: number;
}

/** Only the window handler can replace a session's selection. */
export interface RoomRecords {
  messages: Default<VisibleMessage[], []>;
  windows: PerSession<
    WriteAuthorizedBy<Default<ChatMessageWindow[], []>, typeof commitWindow>
  >;
}

/** Opens or replaces a named window, or closes it without disturbing siblings. */
export const commitWindow: (s: RoomRecords) => Verb<RoomWindowEvent> = handler<
  RoomWindowEvent,
  RoomRecords
>((e, s) => {
  const id = e.windowId;
  if (id === "") return;
  const old = s.windows.find((w) => w.windowId === id);
  if (e.op === "close") {
    if (old !== undefined) s.windows.remove(old);
    return;
  }
  if (e.op !== "open" || (old === undefined && s.windows.length >= 50)) return;
  const from = e.from;
  if (from === undefined) return;
  const newest = from.before === "end";
  if (!newest && from.after !== "start") return;
  const root = e.root;
  if (
    root !== undefined && (!s.messages.includes(root) || !isRoot(root.replyTo))
  ) return;
  const view = root === undefined
    ? s.messages.filter((m) => isInMain(m.replyTo))
    : s.messages.filter((m) =>
      m === root || (m.replyTo !== undefined && m.replyTo.thread === root.key)
    ).toSorted((a, b) =>
      a === b ? 0 : isRoot(a.replyTo) ? -1 : isRoot(b.replyTo) ? 1 : 0
    );
  const slice = windowSlice(
    view.length,
    newest,
    windowCount(e.count ?? 0, 100),
  );
  if (old !== undefined) s.windows.remove(old);
  s.windows.push({
    windowId: id,
    requestId: e.requestId,
    root,
    messages: view.slice(slice.start, slice.end),
    hasOlder: slice.hasOlder,
    hasNewer: slice.hasNewer,
  });
});
