/** Checks the age boundaries and all possible terminal states. */

import { test } from "@commonfabric/pattern-language/test";

import Status from "./status.ts";

/** Covers the same submission at each display boundary. */
export const age = test("formats elapsed minutes, hours, and days", (t) => {
  const owner = t.owner("Owner");
  const future = Status({ submittedAt: "2026-09-18T00:00:00.000Z", nowMs: 0 });
  const early = Status({
    submittedAt: "2026-09-18T00:00:00.000Z",
    nowMs: 1789689630000,
  });
  const minute = Status({
    submittedAt: "2026-09-18T00:00:00.000Z",
    nowMs: 1789689720000,
  });
  const later = Status({
    submittedAt: "2026-09-18T00:00:00.000Z",
    nowMs: 1789689780000,
  });
  const hour = Status({
    submittedAt: "2026-09-18T00:00:00.000Z",
    nowMs: 1789693200000,
  });
  const days = Status({
    submittedAt: "2026-09-18T00:00:00.000Z",
    nowMs: 1789862400000,
  });
  return [
    owner.sees(future.age, "just now"),
    owner.sees(early.age, "just now"),
    owner.sees(minute.age, "2m ago"),
    owner.sees(later.age, "3m ago"),
    owner.sees(hour.age, "1h ago"),
    owner.sees(days.age, "2d ago"),
  ];
});

/** An absent clock and a malformed timestamp both leave the age unknown. */
export const unavailable =
  test("keeps missing times distinct from just now", (t) => {
    const owner = t.owner("Owner");
    const invalid = Status({ submittedAt: "invalid", nowMs: 1789689720000 });
    const missing = Status({ submittedAt: "2026-09-18T00:00:00.000Z" });
    return [
      owner.sees(invalid.age, "unknown"),
      owner.sees(missing.age, "unknown"),
    ];
  });

/** Cancellation is final even if the model never started. */
export const states =
  test("distinguishes every terminal state from work in progress", (t) => {
    const owner = t.owner("Owner");
    const missing = Status({ submittedAt: "2026-09-18T00:00:00.000Z" });
    const queued = Status({
      run: { state: "queued" },
      submittedAt: "2026-09-18T00:00:00.000Z",
    });
    const claimed = Status({
      run: { state: "claimed" },
      submittedAt: "2026-09-18T00:00:00.000Z",
    });
    const running = Status({
      run: { state: "running" },
      submittedAt: "2026-09-18T00:00:00.000Z",
    });
    const completed = Status({
      run: { state: "completed" },
      submittedAt: "2026-09-18T00:00:00.000Z",
    });
    const failed = Status({
      run: { state: "failed" },
      submittedAt: "2026-09-18T00:00:00.000Z",
    });
    const cancelled = Status({
      run: { state: "cancelled" },
      submittedAt: "2026-09-18T00:00:00.000Z",
    });
    const refused = Status({
      run: { state: "refused" },
      submittedAt: "2026-09-18T00:00:00.000Z",
    });
    return [
      owner.sees(missing.terminal, false),
      owner.sees(queued.terminal, false),
      owner.sees(claimed.terminal, false),
      owner.sees(running.terminal, false),
      owner.sees(completed.terminal, true),
      owner.sees(failed.terminal, true),
      owner.sees(cancelled.terminal, true),
      owner.sees(refused.terminal, true),
    ];
  });
