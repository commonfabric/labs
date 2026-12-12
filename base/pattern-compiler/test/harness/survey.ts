/** The six unmodified survey modules and one independent source probe for each. */

import fabrichat from "../../../pattern-language/survey/fabrichat/main.tsx" with {
  type: "text",
};
import home from "../../../pattern-language/survey/home/main.tsx" with {
  type: "text",
};
import lunchPoll from "../../../pattern-language/survey/lunch-poll/main.tsx" with {
  type: "text",
};
import mixedBoard from "../../../pattern-language/survey/mixed-board/main.tsx" with {
  type: "text",
};
import mixedList from "../../../pattern-language/survey/mixed-list/main.tsx" with {
  type: "text",
};
import topics from "../../../pattern-language/survey/topics/main.ts" with {
  type: "text",
};
import { admitted, type AdmittedFixture } from "./fixtures.ts";
import { fixtureView } from "./plain-module.ts";

/** Makes a probe for a survey export with explicit readable inputs. */
function workload(
  name: string,
  source: string,
  exportName: string,
  inputs: () => readonly unknown[],
  select: (result: Record<string, unknown>) => unknown,
  expected: unknown,
  view = true,
): AdmittedFixture {
  const extension = view ? "tsx" : "ts";
  return admitted(source, expected, {
    file: `/survey/${name}/main.${extension}`,
    requiredSections: view ? ["handlers", "views", "templates"] : ["handlers"],
    probes: [{
      name,
      inputs: () => ({ args: inputs() }),
      observe: (exports, ...args) => {
        const entry = exports[exportName];
        if (typeof entry !== "function") {
          throw new Error(`Missing ${exportName}`);
        }
        return select(entry(...args));
      },
    }],
  });
}

/** Smoke probes for lowering and plain-JS evaluation of the published survey. */
export const surveyWorkloads = {
  "lunch-poll": workload(
    "lunch-poll",
    lunchPoll,
    "LunchPoll",
    () => [{
      question: "Lunch?",
      people: [],
      options: [],
      votes: [],
      visits: [],
      optionDraft: "",
      confirmReset: false,
    }, { viewer: {}, utcDay: 10 }],
    ({ ranked, joined, isHost, winner }) => ({
      ranked,
      joined,
      isHost,
      winner,
    }),
    { ranked: [], joined: false, isHost: false, winner: undefined },
  ),
  topics: workload(
    "topics",
    topics,
    "Topics",
    () => [{
      topics: [
        { title: "Second", body: "", number: 2, filed: { at: 10 } },
        { title: "First", body: "", number: 1, filed: { at: 4 } },
      ],
      comments: [],
      links: [],
      mentions: [],
      filedCount: 2,
      shown: 1,
      query: "",
      mode: "activity",
    }],
    ({ listing, activity }) => ({
      names: (listing as { title: string }[]).map(({ title }) => title),
      recent: (activity as { title: string }[]).map(({ title }) => title),
    }),
    { names: ["First", "Second"], recent: ["Second"] },
    false,
  ),
  fabrichat: workload(
    "fabrichat",
    fabrichat,
    "FabriChat",
    () => [{
      title: "A room",
      kind: "direct",
      messages: [],
      titles: [],
      windowCount: 30,
      draft: "",
      showComposer: false,
    }],
    ({ kind, ownersMayObliterate, window, thread }) => ({
      kind,
      ownersMayObliterate,
      window,
      thread,
    }),
    { kind: "direct", ownersMayObliterate: false, window: [], thread: [] },
  ),
  home: workload(
    "home",
    home,
    "Home",
    () => [{ owner: {} }, { viewer: {} }],
    (result) => ({ actions: result.actions, view: fixtureView(result) }),
    {
      actions: undefined,
      view: { tag: "p", props: { children: "Home unavailable" } },
    },
  ),
  "mixed-list": workload(
    "mixed-list",
    mixedList,
    "MixedList",
    () => [{
      limit: 1,
      members: [
        { title: "Newer", order: 2, details: { fallback: "new" } },
        { title: "Older", order: 1, details: { fallback: "old" } },
      ],
    }],
    ({ window }) => (window as { title: string }[]).map(({ title }) => title),
    ["Newer"],
  ),
  "mixed-board": workload(
    "mixed-board",
    mixedBoard,
    "MixedBoard",
    () => [{
      owner: {},
      editors: [],
      members: [],
      query: "",
      sort: "manual",
      limit: 30,
      only: "doing",
    }, { viewer: {} }],
    ({ columns }) => columns,
    [{ status: "doing", count: 0, cards: [] }],
  ),
};
