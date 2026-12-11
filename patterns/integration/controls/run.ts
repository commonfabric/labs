/**
 * Reports target conditions and the observations made on an isolated Toolshed.
 */

import { join, toFileUrl } from "@std/path";

import { Identity } from "@commonfabric/identity";
import { createTestSpace } from "@commonfabric/integration";
import type { AppView } from "@commonfabric/navigation";

import {
  type ControlRow,
  report,
  sampleCount,
  unavailable,
} from "../../../runtime/runner/bench/server-controls/report.ts";
import {
  clickCfButton,
  clickTrustedAction,
  fillCfInput,
} from "../cfc-browser-helpers.ts";
import { MultiRuntimeHarness } from "../multi-runtime-harness.ts";
import { initializePiecesController } from "../pieces-controller.ts";
import { seedTopicBoard } from "../topic-board-fixture.ts";
import { navigate, rendered, withViewers } from "./browser.ts";
import {
  allOptions,
  allVoters,
  createProfile,
  seedPoll,
  vote,
  voters,
} from "./lunch-poll.ts";
import {
  createHome,
  createTopics,
  type Deployment,
  loadTopics,
  openChat,
  openHome,
  seedChat,
  sendChat,
} from "./workloads.ts";

const ROOT = join(import.meta.dirname!, "../..");
const NO_SYNC =
  "Ordinary Memory v2 commits use SQLite WAL synchronous=NORMAL and have no per-commit stable-media sync.";
const NO_COLD =
  " Today's session admission opens the store and the memory server retains the engine after serving-loop parking.";
const shared = [
  [
    "shared-edit-local-feedback",
    "Author's vote gesture to the author's rendered tally",
  ],
  [
    "shared-edit-second-viewer",
    "Vote gesture to the second browser's committed tally",
  ],
  [
    "shared-edit-durable-confirmation",
    "Vote gesture to the author's durable outcome",
  ],
  [
    "shared-edit-convergence",
    "Vote gesture to the last of three browsers displaying the tally",
  ],
  [
    "lunch-poll-burst",
    "Ten voters and ten options to the last browser's rendered winner and all swatches",
  ],
] as const;
const cold = [
  [
    "home-cold-open",
    "Cold navigation to the stored profile and selectable room",
  ],
  [
    "fabrichat-cold-open-30",
    "Cold navigation to ordered, verified messages and the composer",
  ],
  [
    "fabrichat-cold-open-120",
    "Cold navigation to ordered, verified messages and the composer",
  ],
  [
    "topics-cold-open-100",
    "Cold navigation to the authorized cards on the board",
  ],
  [
    "topics-cold-open-1000",
    "Cold navigation to the authorized cards on the board",
  ],
  [
    "topics-cold-open-10000",
    "Cold navigation to the authorized cards on the board",
  ],
] as const;
const actions = [
  [
    "home-first-creation",
    "Navigation through durable Home creation to a working onboarding action",
  ],
  [
    "fabrichat-send-30",
    "Gesture to the verified message in all three browsers",
  ],
  [
    "fabrichat-send-120",
    "Gesture to the verified message in all three browsers",
  ],
  [
    "topics-create-100",
    "Concurrent gestures to both authorized new cards in all browsers",
  ],
  [
    "topics-create-1000",
    "Concurrent gestures to both authorized new cards in all browsers",
  ],
  [
    "topics-create-10000",
    "Concurrent gestures to both authorized new cards in all browsers",
  ],
] as const;

function failed(target: string, endpoint: string, reason: string): ControlRow {
  const leavesOut = [endpoint];
  if (target.startsWith("topics-")) {
    leavesOut.push(
      "Private cross-board backlink. Today's Topics lookup is board-local.",
    );
  }
  if (target.startsWith("fabrichat-")) {
    leavesOut.push(
      "Message instance of an unknown plan. Today's room uses a fixed row pattern.",
    );
  }
  return unavailable(target, "failed", reason, [], leavesOut);
}

function identities(count: number): Promise<Identity[]> {
  return Promise.all(Array.from(
    { length: count },
    () => Identity.generate({ implementation: "noble" }),
  ));
}

function grants(people: Identity[]) {
  return Object.fromEntries(
    people.slice(1).map((person) => [person.did(), "WRITE" as const]),
  );
}

async function seedPiece(apiUrl: URL, people: Identity[], path: string) {
  // The same authoring and verified-load path used by the worker harness.
  const harness = await MultiRuntimeHarness.create({
    rootPath: ROOT,
    programPath: join(ROOT, path),
    apiUrl,
    sessions: people.map((identity, i) => ({
      identity,
      label: `control-${i}`,
      cfc: { experimental: { serverExecution: true } },
    })),
    watchPaths: [],
  });
  try {
    return { spaceDid: harness.spaceDid, pieceId: harness.pieceId };
  } finally {
    await harness.dispose();
  }
}

/** Runs the poll workload and counts single-append transport samples. */
async function poll(apiUrl: URL, samples: number, burst: boolean) {
  const people = await voters();
  const view = await seedPiece(apiUrl, people, "apps/lunch-poll/main.tsx");
  return await withViewers(apiUrl, people, view, async (viewers) => {
    await seedPoll(viewers);
    const colors: string[] = Array(100).fill("");
    let samplesWithOneAcknowledgedAppend = 0;
    if (burst) {
      for (let sample = 0; sample < samples; sample++) {
        const winner = sample % 10;
        colors.forEach((_, i) => {
          colors[i] = i % 10 === winner
            ? "green"
            : (sample % 2 ? "yellow" : "red");
        });
        await vote(viewers, colors, allVoters, allOptions, true);
      }
    } else {
      // The ten-voter roster remains in place. Three independent browsers
      // observe one author's cast and alternating recasts.
      for (let sample = 0; sample < samples; sample++) {
        colors[0] = sample % 2 ? "red" : "green";
        const result = await vote(viewers.slice(0, 3), colors, [0], [0]);
        if (result.acknowledgedEventAppends === 1) {
          samplesWithOneAcknowledgedAppend++;
        }
      }
    }
    return samplesWithOneAcknowledgedAppend;
  });
}

async function chat(
  apiUrl: URL,
  host: Deployment,
  samples: number,
  count: number,
  cold: boolean,
) {
  const people = await identities(3);
  const room = await seedPiece(apiUrl, people, "system/fabrichat/room.tsx");
  const author = "Control Author";
  const initial = cold
    ? await withViewers(
      apiUrl,
      people.slice(0, 1),
      room,
      ([viewer]) => seedChat(viewer, count, "Seed", author),
    )
    : [];
  const unrelated = cold
    ? {
      spaceDid: await createTestSpace(people[0], {
        apiUrl,
        grants: grants(people),
      }),
    }
    : room;
  await withViewers(apiUrl, people, unrelated, async (viewers) => {
    if (cold) {
      await openChat(viewers[0], room, host, initial.slice(-20), author);
    } else {
      await seedChat(viewers[0], count, "Seed", author);
      for (let i = 0; i < samples; i++) {
        await sendChat(
          viewers,
          `Control send ${i.toString().padStart(4, "0")}`,
          author,
        );
      }
    }
  });
}

async function topics(
  apiUrl: URL,
  host: Deployment,
  samples: number,
  count: number,
  cold: boolean,
) {
  const people = await identities(3);
  const board = await seedTopicBoard({
    apiUrl,
    identity: people[0],
    grants: grants(people),
    topicCount: count,
  });
  const view = { spaceDid: board.spaceDid, pieceId: board.boardId };
  const initial = cold
    ? {
      spaceDid: await createTestSpace(people[0], {
        apiUrl,
        grants: grants(people),
      }),
    }
    : view;
  await withViewers(apiUrl, people, initial, async (viewers) => {
    if (cold) {
      await loadTopics(
        viewers[0],
        view,
        host,
        board.topics.slice(-3).map((t) => t.title),
      );
    } else {
      await Promise.all(
        viewers.map(({ page }, i) => createProfile(page, `Author ${i + 1}`)),
      );
      for (let i = 0; i < samples; i++) {
        await createTopics(
          viewers,
          [`New topic A ${i}`, `New topic B ${i}`],
        );
      }
    }
  });
}

async function home(apiUrl: URL, host: Deployment, cold: boolean) {
  const [person] = await identities(1);
  const room = await createTestSpace(person, { apiUrl });
  const initial: AppView = { spaceDid: room };
  if (cold) {
    await withViewers(apiUrl, [person], initial, async ([viewer]) => {
      await navigate(viewer, { builtin: "home" });
      await clickCfButton(viewer.page, 'cf-tab[value="profile"]');
      await fillCfInput(
        viewer.page,
        "#wish-profile-picker-name-input",
        "Control Home",
      );
      await clickTrustedAction(viewer.page, "CreateProfile");
      await rendered(
        viewer.page,
        (probe) =>
          probe.collect("#home-profile-summary").some((element) =>
            probe.isRendered(element) &&
            probe.deepText(element).includes("Control Home")
          ),
      );
    });
    const controller = await initializePiecesController({
      apiUrl,
      identity: person,
      space: person.did(),
    });
    try {
      await controller.createSpace("Control Room");
      await controller.runtime.idle();
      await controller.synced();
    } finally {
      await controller.dispose();
    }
  }
  return await withViewers(apiUrl, [person], initial, async ([viewer]) => {
    if (cold) {
      await openHome(
        viewer,
        person.did(),
        host,
        "Control Home",
        "Control Room",
      );
      return;
    }
    return await createHome(viewer, person, host);
  });
}

async function diagnostics(
  target: string,
  samples: number,
): Promise<{ exercises: string[]; limitation?: string }> {
  const apiUrl = new URL(Deno.env.get("CF_CONTROL_DIAGNOSTIC_API") ?? "");
  if (
    apiUrl.protocol !== "http:" ||
    !["127.0.0.1", "localhost"].includes(apiUrl.hostname)
  ) {
    throw new Error(
      "Diagnostics need an isolated loopback Toolshed serving the shell",
    );
  }
  const pid = Number(Deno.env.get("CF_CONTROL_SERVER_PID"));
  if (!Number.isInteger(pid) || pid < 1 || pid === Deno.pid) {
    throw new Error(
      "Provide the separate Toolshed process in CF_CONTROL_SERVER_PID",
    );
  }
  const listening = await new Deno.Command("lsof", {
    args: [
      "-nP",
      "-a",
      "-p",
      String(pid),
      `-iTCP:${apiUrl.port || 80}`,
      "-sTCP:LISTEN",
    ],
    stdout: "null",
    stderr: "piped",
  }).output();
  if (!listening.success) {
    throw new Error("The supplied Toolshed process does not own the listener");
  }
  const directory = await Deno.realPath(
    Deno.env.get("CF_CONTROL_MEMORY_DIR") ?? "",
  );
  const host = { pid, memoryRoot: toFileUrl(directory + "/") };

  const isCold = target.includes("-cold-open");
  if (target === "lunch-poll-burst" || target.startsWith("shared-edit-")) {
    const burst = target === "lunch-poll-burst";
    const samplesWithOneAcknowledgedAppend = await poll(apiUrl, samples, burst);
    if (burst) {
      return {
        exercises: [
          "Ten browsers rendered the expected winner and all vote swatches",
          "All 100 observed event appends overlapped in flight",
        ],
      };
    }
    return {
      exercises: [
        "The author and two other browsers rendered the expected winner and vote swatches",
        `The author's transport observed exactly one acknowledged event append sent after the gesture in ${samplesWithOneAcknowledgedAppend} of ${samples} samples`,
      ],
      limitation: "Vote event IDs and pending event appends remain unverified.",
    };
  } else if (target.startsWith("fabrichat-")) {
    await chat(apiUrl, host, samples, Number(target.split("-").at(-1)), isCold);
    const exercises = isCold
      ? [
        "Rendered the last 20 verified messages in order and an enabled composer",
      ]
      : [
        "Three browsers rendered the verified message with an enabled composer",
      ];
    return { exercises };
  } else if (target.startsWith("topics-")) {
    await topics(
      apiUrl,
      host,
      samples,
      Number(target.split("-").at(-1)),
      isCold,
    );
    const exercises = isCold
      ? ["Rendered cards with links for the last three seeded topics"]
      : [
        "Three browsers rendered both new topic cards with links",
        "The two observed event appends overlapped in flight",
      ];
    return { exercises };
  } else {
    let existedBefore = 0;
    for (let i = 0; i < samples; i++) {
      const observation = await home(apiUrl, host, isCold);
      if (observation?.databaseExistedBeforeNavigation) existedBefore++;
    }
    if (isCold) {
      return {
        exercises: ["Rendered the stored profile and a selectable room"],
      };
    }
    const exercises = [
      "Verified the Home SQLite file exists after navigation",
      "Opened the profile picker from the enabled Profile tab and rendered its name input",
    ];
    return {
      exercises,
      ...(existedBefore > 0
        ? {
          limitation:
            `The Home SQLite file already existed before navigation in ${existedBefore} of ${samples} observations.`,
        }
        : {}),
    };
  }
}

if (import.meta.main) {
  const samples = sampleCount(Deno.args);
  const controls = [
    ...shared.map(([target, endpoint]) => failed(target, endpoint, NO_SYNC)),
    ...cold.map(([target, endpoint]) =>
      failed(target, endpoint, NO_SYNC + NO_COLD)
    ),
    ...actions.map(([target, endpoint]) => failed(target, endpoint, NO_SYNC)),
  ];
  const diagnostic = Deno.env.get("CF_CONTROL_DIAGNOSTIC_TARGET");
  if (diagnostic) {
    const selected = controls.find((row) => row.target === diagnostic);
    if (!selected) throw new Error("Unknown diagnostic target");
    try {
      const { exercises, limitation } = await diagnostics(diagnostic, samples);
      selected.exercises = exercises;
      if (limitation) selected.reason += ` ${limitation}`;
    } catch (error) {
      selected.reason += ` Browser diagnostic failed: ${String(error)}`;
    }
  }
  console.log(JSON.stringify(await report(controls)));
}
