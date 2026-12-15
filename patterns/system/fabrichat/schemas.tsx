/** Shapes read by the FabriChat conversation and its session windows. */

import type { ViewItem } from "./logic.ts";

/** A message already visible to this reader, with its permanent view key. */
export interface VisibleMessage extends ViewItem {
  body: string;
  tombstone?: { removed: boolean };
  threadTitle?: string;
}

/** A consecutive run of messages captured when a client opened a window. */
export interface ChatMessageWindow {
  windowId: string;
  requestId: string;
  root?: VisibleMessage;
  messages: VisibleMessage[];
  hasOlder: boolean;
  hasNewer: boolean;
}
