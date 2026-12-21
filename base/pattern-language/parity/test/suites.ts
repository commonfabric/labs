/** The parity maps shared by the Deno checks and installed traces. */
import * as chat from "../fabrichat.ts";
import * as home from "../home.ts";
import * as poll from "../lunch-poll.ts";
import * as topics from "../topics.ts";

export const suites = Object.entries({
  "system/fabrichat": chat,
  "apps/topics": topics,
  "system/home": home,
  "apps/lunch-poll": poll,
});
