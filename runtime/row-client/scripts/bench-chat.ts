/** Creates deterministic room history for FabriChat scale fixtures. */

import type { SeedRow } from "./bench-install.ts";

// The runtime caps materialized arrays at 4,096 elements. Keep the
// timeline and submit handler on the latest 1,000 messages. The room count
// reads all three older partitions as well, including on every cold open.
export const chatLayout = { history: [3000, 3000, 3000], recent: 1000 };

/** Seeds one body per message and links them in chronological order. */
export function messages(size: number) {
  const data: SeedRow[] = [];
  for (let i = 0; i < size; i++) {
    const part = size === 10000 && i < size - chatLayout.recent
      ? Math.floor(i / chatLayout.history[0])
      : undefined;
    data.push({
      relation: part === undefined ? "bodies" : "oldBodies" + part,
      id: "body" + i,
      singleton: false,
      fields: {
        text: "Message " + (i + 1),
        name: "Anna",
        author: { principal: true },
      },
    }, {
      relation: part === undefined ? "messages" : "history" + part,
      singleton: false,
      fields: {
        room: "studio",
        body: { ref: "body" + i },
        stamp: "10:00",
        sent: i,
        replies: 0,
        edited: false,
        status: "live",
      },
    });
  }
  return data;
}
