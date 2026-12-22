/** The survey modules, whose types the native checker has to agree on. */

import fabrichat from "../../survey/fabrichat/main.tsx" with {
  type: "text",
};
import home from "../../survey/home/main.tsx" with {
  type: "text",
};
import lunchPoll from "../../survey/lunch-poll/main.tsx" with {
  type: "text",
};
import mixedBoard from "../../survey/mixed-board/main.tsx" with {
  type: "text",
};
import mixedList from "../../survey/mixed-list/main.tsx" with {
  type: "text",
};
import topics from "../../survey/topics/main.ts" with {
  type: "text",
};
import type { HarnessFixture } from "./fixtures.ts";

/** Each survey entry under the path its imports resolve from. */
export const surveyFixtures: Readonly<Record<string, HarnessFixture>> = {
  "lunch-poll": { source: lunchPoll, file: "/survey/lunch-poll/main.tsx" },
  topics: { source: topics, file: "/survey/topics/main.ts" },
  fabrichat: { source: fabrichat, file: "/survey/fabrichat/main.tsx" },
  home: { source: home, file: "/survey/home/main.tsx" },
  "mixed-list": { source: mixedList, file: "/survey/mixed-list/main.tsx" },
  "mixed-board": { source: mixedBoard, file: "/survey/mixed-board/main.tsx" },
};
