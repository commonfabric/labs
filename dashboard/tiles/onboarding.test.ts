import { expect } from "@std/expect";
import { FakeTime } from "@std/testing/time";

import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

import {
  ONBOARDING_APP_STUCK_HOURS,
  ONBOARDING_STUCK_HOURS,
} from "../config.ts";
import { FakeEventStream } from "../test/fake-event-stream.ts";
import type { Ctx, Tile, TileView } from "../types.ts";
import { createOnboarding } from "./onboarding.ts";

const NOW = Date.parse("2026-12-10T12:00:00Z");
const ago = (hours: number) => new Date(NOW - hours * 3_600_000).toISOString();

const STEPS = [
  "tailnet",
  "github",
  "discord",
  "apple",
  "email",
  "host",
  "index",
];
const counts = (some: Record<string, number> = {}) => ({
  waiting: 0,
  working: 0,
  invited: 0,
  done: 0,
  failed: 0,
  ...some,
});

/**
 * A summary of nobody, with `changes` made to it. Whoever waits has waited an
 * hour, unless they change that.
 */
const summary = (changes: Record<string, unknown> = {}) => ({
  testers: { employee: 0, tester: 0, app: 0, done: 0, removed: 0 },
  waitingSince: { employee: ago(1), tester: ago(1), app: ago(1) },
  steps: Object.fromEntries(STEPS.map((id) => [id, counts()])),
  failing: [],
  notSetUp: [],
  unchecked: ["email", "host", "index"],
  live: { github: "up" },
  ...changes,
});

describe("onboarding", () => {
  let time: FakeTime;
  let app: FakeEventStream;
  let tile: Tile;
  let asked: PromiseWithResolvers<void>;
  let logged: string[];
  const error = console.error;

  const ctx: Ctx = {
    runs: () => Promise.reject(new Error("not read")),
    runsFor: () => Promise.reject(new Error("not read")),
    collectAgain: () => asked.resolve(),
    env: (key) =>
      key === "ONBOARDING_URL"
        ? "https://onboarding.example.test:8443"
        : undefined,
  };

  beforeEach(() => {
    time = new FakeTime(NOW);
    app = new FakeEventStream();
    tile = createOnboarding((_url, init) => app.open(init.signal!));
    asked = Promise.withResolvers();
    logged = [];
    console.error = (...args: unknown[]) => logged.push(args.join(" "));
  });

  afterEach(() => {
    time.restore();
    console.error = error;
  });

  /** The tile's view once `act` has made it ask to be collected again. */
  const after = async (act: () => void): Promise<TileView> => {
    asked = Promise.withResolvers();
    const { promise } = asked;
    act();
    await promise;
    return await tile.collect(ctx);
  };

  /** The tile's view of the event `data`, on the connection open. */
  const told = (data: unknown) =>
    after(() => app.latest.send(`data: ${JSON.stringify(data)}\n\n`));

  /** The tile's view of `data` as the first event of its first connection. */
  const first = async (data: unknown) => {
    await tile.collect(ctx);
    app.latest.accept();
    return await told(data);
  };

  describe("without a summary", () => {
    const noData = (sub: string) => ({
      status: "unknown",
      value: "no data",
      sub,
      href: "https://onboarding.example.test:8443/",
      hint: "testers ↗",
    });

    it("says that it has no data while it connects", async () => {
      expect(await tile.collect(ctx)).toEqual(noData("connecting"));
    });

    for (
      const [what, act, sub] of [
        ["has no summary yet", () => app.latest.refuse(404), "not found"],
        ["refuses the dashboard", () => app.latest.refuse(403), "auth failed"],
        [
          "is down",
          () => app.latest.fail("connection refused"),
          "source unreachable",
        ],
      ] as const
    ) {
      it(`says that it has no data when the app ${what}`, async () => {
        await tile.collect(ctx);
        expect(await after(act)).toEqual(noData(sub));
        expect(logged).toHaveLength(1);
      });
    }

    it("drops the counts it had when the app goes away", async () => {
      const testers = { employee: 1, tester: 0, app: 0, done: 4 };
      expect((await first(summary({ testers }))).value).toBe("1 needs staff");
      time.tick(30_000);
      app.latest.end();
      await time.runMicrotasks();
      await tile.collect(ctx);
      expect(await after(() => app.latest.refuse(502))).toEqual(
        noData("temporarily unavailable"),
      );
    });

    for (
      const [what, data] of [
        ["is not an object", []],
        ["lacks a count", summary({ testers: { employee: 1 } })],
        [
          "has a count that is no number",
          summary({ steps: { github: { failed: "1" } } }),
        ],
        [
          "has a time that is no time",
          summary({
            waitingSince: { employee: "yesterday", tester: null, app: null },
          }),
        ],
        [
          "says that someone waits and not since when",
          summary({
            testers: { employee: 1, tester: 0, app: 0, done: 0 },
            waitingSince: { employee: null, tester: null, app: null },
          }),
        ],
        [
          "has a connection neither up nor down",
          summary({
            live: { github: "reconnecting" },
          }),
        ],
        ["lacks the failing providers", summary({ failing: undefined })],
      ] as const
    ) {
      it(`says that it has no data when the summary ${what}`, async () => {
        expect(await first(data)).toEqual(noData("unexpected answer"));
        // Time passing brings no second log line.
        time.tick(1_000);
        await tile.collect(ctx);
        expect(logged).toHaveLength(1);
      });
    }

    it("says that it has no data when the summary is not JSON", async () => {
      await tile.collect(ctx);
      app.latest.accept();
      expect(await after(() => app.latest.send("data: changed\n\n"))).toEqual(
        noData("unexpected answer"),
      );
    });
  });

  describe("with a summary", () => {
    it("is good, and says so in words, when nobody is being onboarded", async () => {
      const waitingSince = { employee: null, tester: null, app: null };
      expect(await first(summary({ waitingSince }))).toMatchObject({
        status: "good",
        value: "no testers yet",
        sub: "",
      });
      expect(
        await told(
          summary({ testers: { employee: 0, tester: 0, app: 0, done: 3 } }),
        ),
      ).toMatchObject({ status: "good", value: "3 onboarded", sub: "" });
    });

    it("is good while testers wait for themselves or the app, and gives the longest wait", async () => {
      expect(
        await first(summary({
          testers: { employee: 0, tester: 2, app: 1, done: 3 },
          waitingSince: {
            employee: null,
            tester: ago(70),
            app: ago(ONBOARDING_APP_STUCK_HOURS - 1),
          },
        })),
      ).toMatchObject({
        status: "good",
        value: "3 onboarding",
        sub: "longest wait 3d · 3 onboarded",
      });
    });

    it("turns orange when someone waits for staff, and red once they have waited too long", async () => {
      const testers = { employee: 2, tester: 1, app: 1, done: 3 };
      const waiting = (hours: number) =>
        summary({
          testers,
          waitingSince: { employee: ago(hours), tester: ago(500), app: ago(1) },
        });
      expect(await first(waiting(ONBOARDING_STUCK_HOURS - 1))).toMatchObject({
        status: "warn",
        value: "2 need staff",
        sub: "for 23h · 2 onboarding",
      });
      expect((await told(waiting(ONBOARDING_STUCK_HOURS))).status).toBe("bad");
      // Time alone turns it red, with nothing new from the app.
      await told(waiting(ONBOARDING_STUCK_HOURS - 1));
      time.tick(3_600_000);
      app.latest.send(": still here\n");
      await time.runMicrotasks();
      expect((await tile.collect(ctx)).status).toBe("bad");
    });

    it("names a provider that is failing, beside what matters more", async () => {
      const testers = { employee: 0, tester: 2, app: 0, done: 0 };
      const waitingSince = { employee: null, tester: ago(3), app: null };
      expect(
        await first(summary({ testers, waitingSince, failing: ["apple"] })),
      )
        .toMatchObject({
          status: "warn",
          value: "Apple failing",
          sub: "2 onboarding · longest wait 3h",
        });
      expect(
        await told(summary({
          testers: { ...testers, employee: 1 },
          waitingSince: { ...waitingSince, employee: ago(1) },
          failing: ["apple"],
          live: { github: "down" },
        })),
      ).toMatchObject({
        status: "warn",
        value: "1 needs staff",
        sub: "for 1h · 2 problems",
      });
    });

    it("says when a provider has only stopped sending news", async () => {
      expect(await first(summary({ live: { github: "down" } }))).toMatchObject({
        status: "warn",
        value: "GitHub silent",
      });
    });

    it("names a failing provider that belongs to no step", async () => {
      expect(await first(summary({ failing: ["tailscale"] }))).toMatchObject({
        status: "warn",
        value: "tailscale failing",
      });
    });

    it("turns orange when the app has been busy with one step for too long", async () => {
      const waitingSince = {
        employee: null,
        tester: ago(5),
        app: ago(ONBOARDING_APP_STUCK_HOURS),
      };
      const testers = { employee: 0, tester: 1, app: 1, done: 0 };
      expect(await first(summary({ testers, waitingSince }))).toMatchObject({
        status: "warn",
        value: "app stuck 3h",
        sub: "2 onboarding · longest wait 5h",
      });
      // A provider that fails may be why, and is named instead.
      expect(
        await told(summary({ testers, waitingSince, failing: ["discord"] })),
      ).toMatchObject({ status: "warn", value: "Discord failing" });
    });

    it("shows how many testers are in each state of each step", async () => {
      const { extra, status } = await first(summary({
        testers: { employee: 0, tester: 3, app: 0, done: 0 },
        steps: {
          ...summary().steps,
          github: counts({ invited: 1, done: 2 }),
          apple: counts({ waiting: 3 }),
          later: counts({ working: 2, paused: 1 }),
        },
        failing: [],
        notSetUp: ["index"],
      }));
      expect(status).toBe("good");
      expect(extra).toContain(`title="GitHub: 1 invited, 2 done"`);
      expect(extra).toContain(`title="Apple: 3 waiting"`);
      expect(extra).toContain(`title="Index: not set up"`);
      expect(extra).toContain(`title="Discord: no testers"`);
      // A step and a state the tile does not know show under their own names.
      expect(extra).toContain(`title="later: 2 working, 1 paused"`);
      expect(extra).not.toContain("provider failing");
      expect(extra).not.toContain("--status-bad");
    });

    it("marks the steps whose provider fails or has stopped sending news", async () => {
      const { extra } = await first(summary({
        steps: {
          github: counts({ failed: 1 }),
          apple: counts(),
          host: counts(),
        },
        failing: ["apple"],
        live: { github: "down" },
      }));
      expect(extra).toContain(`title="GitHub: live updates down, 1 failed"`);
      expect(extra).toContain(`title="Apple: provider failing"`);
      expect(extra).toContain(`title="Host: no testers"`);
      expect(extra?.split("--status-warn-text")).toHaveLength(3);
      expect(extra).toContain("--status-bad");
    });

    it("escapes what the app calls a step", async () => {
      const { extra, value } = await first(summary({
        steps: { "<b>": counts({ done: 1 }) },
        failing: ["<b>"],
      }));
      expect(extra).toContain("&lt;b&gt;: provider failing, 1 done");
      expect(`${extra}${value}`).not.toContain("<b>");
    });
  });

  it("asks for the app's stream of summaries, through the proxy when there is one", async () => {
    const requests: { url: string; client?: Deno.HttpClient }[] = [];
    const client: Deno.HttpClient = { close() {}, [Symbol.dispose]() {} };
    const clients: Deno.CreateHttpClientOptions[] = [];
    const create = () =>
      createOnboarding((url, init) => {
        requests.push({ url: url.href, client: init.client });
        return Promise.resolve(new Response(null, { status: 403 }));
      }, (options) => {
        clients.push(options);
        return client;
      });
    const proxy = "socks5h://127.0.0.1:1055";
    const direct = create();
    const proxied = create();
    await direct.collect({ ...ctx, env: () => undefined });
    await proxied.collect({
      ...ctx,
      env: (key) => key === "PROD_PROXY" ? proxy : ctx.env(key),
    });
    expect(requests).toEqual([
      {
        url: "https://onboarding.saga-castor.ts.net:8443/summary/changes",
        client,
      },
      {
        url: "https://onboarding.example.test:8443/summary/changes",
        client,
      },
    ]);
    expect(clients).toEqual([
      { http2: false },
      { http2: false, proxy: { transport: "socks5", url: proxy } },
    ]);
  });
});
