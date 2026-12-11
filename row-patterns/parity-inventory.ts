/** Lists original test files and the scope of any known compiled counterpart. */

import { walk } from "@std/fs/walk";
import { fromFileUrl, relative } from "@std/path";

const root = fromFileUrl(new URL("../", import.meta.url));
const areas = [
  ["lunch-poll", "patterns/apps/lunch-poll"],
  ["fabrichat", "patterns/system/fabrichat"],
  ["home", "patterns/system/home"],
  ["topics", "patterns/apps/topics"],
] as const;
const counterparts = new Map([
  [
    "patterns/apps/lunch-poll/main.test.tsx",
    "Join, cast, recast, and withdraw",
  ],
  [
    "patterns/apps/lunch-poll/multi-user.test.tsx",
    "Shared tally and each actor's own marks",
  ],
  [
    "patterns/integration/lunch-poll-vote.test.ts",
    "Selection and visible result",
  ],
  [
    "patterns/system/fabrichat/threads.test.tsx",
    "Flat thread replies and shared visibility",
  ],
  [
    "patterns/system/fabrichat/reply-rules.test.tsx",
    "Reject unknown targets and nested roots",
  ],
  [
    "patterns/system/fabrichat/composer-replies.test.tsx",
    "Send a reply through its composer",
  ],
  [
    "patterns/system/fabrichat/multi-user.test.tsx",
    "Shared messages in General",
  ],
  [
    "patterns/integration/fabrichat.test.ts",
    "Send and observe messages in a browser",
  ],
  [
    "patterns/system/home/home.test.tsx",
    "Own profile scalars and entering a personal room",
  ],
  [
    "patterns/integration/home-profile-reload-durability.test.ts",
    "Profile values survive reopening",
  ],
  [
    "patterns/apps/topics/topics.test.tsx",
    "File a numbered topic and update the board",
  ],
  [
    "patterns/apps/topics/topics-rejections.test.tsx",
    "Refuse invalid filing inputs or references",
  ],
  [
    "patterns/apps/topics/multi-user.test.tsx",
    "Concurrent filings receive distinct numbers",
  ],
  [
    "patterns/apps/topics/card-paging.test.tsx",
    "Initial window of fifty cards",
  ],
]);

async function originalTests(directory: string) {
  const files: string[] = [];
  for await (
    const entry of walk(new URL(`../${directory}/`, import.meta.url), {
      includeDirs: false,
      match: [/\.test\.tsx?$/],
    })
  ) {
    files.push(relative(root, entry.path));
  }
  return files;
}

const browser = await originalTests("patterns/integration");
const found = new Set<string>();
for (const [workload, directory] of areas) {
  console.log(`\n${workload}`);
  for (
    const file of [
      ...await originalTests(directory),
      ...browser.filter((path) =>
        path.split("/").at(-1)?.startsWith(`${workload}-`) ||
        path.endsWith(`/${workload}.test.ts`)
      ),
    ].sort()
  ) {
    found.add(file);
    const overlap = counterparts.get(file);
    console.log(
      `${file}\t${overlap ? `Partial: ${overlap}` : "No counterpart recorded"}`,
    );
  }
}
for (const file of counterparts.keys()) {
  if (!found.has(file)) {
    throw new Error(`Parity map references a missing test: ${file}`);
  }
}
