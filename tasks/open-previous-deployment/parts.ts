/**
 * The content of the deployment that the check makes, in parts that do not
 * depend on each other. Each part writes its content with the previous server
 * and says what a server that starts on it has to do with it.
 */

import { fromFileUrl } from "@std/path/from-file-url";

import { maxOf } from "@commonfabric/collections/math";

import { output, PATIENCE_MS, updates } from "./cf.ts";
import type { App, Folder, Person, Run } from "./run.ts";
import { Service, sinks } from "./service.ts";
import { decide, download, grant, recover, spaceOf, upload } from "./spaces.ts";
import { parked, queued, recordGrant } from "./stores.ts";

/**
 * Records one thing that a server was asked for: what `act` returns, or why
 * it failed.
 */
export type Check = (
  name: string,
  act: () => Promise<unknown>,
  expected: unknown,
) => Promise<void>;

/** An instance whose exports the check compares before and after a start. */
export interface Page {
  readonly name: string;
  readonly person: Person;
  readonly instance: string;
  /** Whether the checked server saves this pattern again. */
  readonly savedAgain?: boolean;
  /** Whether work that waits at the stop changes what this page shows. */
  readonly unfinished?: boolean;
  /** What the previous server showed, once the content was complete. */
  before?: Map<string, string>;
}

/** Content that does not depend on the content of another part. */
export abstract class Part {
  readonly #name: string;
  readonly #pages: Page[] = [];

  /** Constructs a part that the report calls `name`. */
  constructor(name: string) {
    this.#name = name;
  }

  //
  // Subclass contract
  //

  /** Writes the content with the previous server. */
  abstract write(run: Run): Promise<void>;

  /** Uses the content on the checked server. */
  abstract use(run: Run, check: Check): Promise<void>;

  //
  // Instance members
  //

  get name(): string {
    return this.#name;
  }

  /** The pages that the check compares. `write()` adds them. */
  get pages(): Page[] {
    return this.#pages;
  }

  /**
   * Whether the previous commit decides what this part contains. The check
   * can then be newer than the content and not know how to make it.
   */
  get borrowed(): boolean {
    return false;
  }

  /** Whether `use()` has to be the first on a server to open the space. */
  get unopened(): boolean {
    return false;
  }

  /** Changes the files of the deployment after the first stop. */
  stopped(_folder: Folder): Promise<void> {
    return Promise.resolve();
  }

  /** Continues when the previous server has started again. */
  resume(_run: Run): Promise<void> {
    return Promise.resolve();
  }

  /** Changes the files of the deployment after the second stop. */
  finish(_folder: Folder): Promise<void> {
    return Promise.resolve();
  }

  /** Runs on the checked server before anybody opens a space. */
  waiting(_run: Run, _check: Check): Promise<void> {
    return Promise.resolve();
  }
}

/** The path of one of the check's own patterns. */
function own(name: string): string {
  return fromFileUrl(new URL(`./patterns/${name}.tsx`, import.meta.url));
}

/** The texts that an edition of a pattern replaces, and what it has instead. */
export type Changes = Readonly<Record<string, string>>;

/** The changes that make the second edition of the counter. */
export const SECOND_COUNTER: Changes = { [`"first"`]: `"second"` };

/** The changes that give the bakery three views, each with its own index. */
export const INDEXED_ORDERS: Changes = {
  "  TITLE,\n": "  searchText,\n  TITLE,\n",
  "    send,\n": `    wanted: s.orders.filter((row) => row.cake === s.sign)
      .toSorted((a, b) => b.count - a.count).slice(0, 5)
      .map((row) => row.cake),
    drafted: s.drafts.filter((row) => row.cake === s.sign)
      .toSorted((a, b) => (a.cake < b.cake ? -1 : 1)).slice(0, 5)
      .map((row) => row.cake),
    found: searchText(s.orders, s.sign, { fields: (row) => [row.cake] })
      .slice(0, 5).map((hit) => hit.row.cake),
    send,
`,
};

/** Returns the source of one of the check's own patterns with `changes`. */
export async function edited(name: string, changes: Changes): Promise<string> {
  let source = await Deno.readTextFile(own(name));
  for (const [from, to] of Object.entries(changes)) {
    if (!source.includes(from)) throw new Error(`${name} has no ${from}`);
    source = source.replace(from, to);
  }
  return source;
}

/** Writes an edition of a pattern for `person` and returns its path. */
async function edition(
  run: Run,
  person: Person,
  name: string,
  changes: Changes,
): Promise<string> {
  const folder = `${run.folder.of(person)}/${name}-again`;
  await Deno.mkdir(folder, { recursive: true });
  await Deno.writeTextFile(
    `${folder}/${name}.tsx`,
    await edited(name, changes),
  );
  return `${folder}/${name}.tsx`;
}

const TABLES = Array.from({ length: 10 }, (_, i) => `${i + 1}`);

/**
 * A bakery with a second member and private drafts, and a listener in another
 * space. The listener's calls wait in the queue at the stop, and the bakery's
 * space is parked. Nobody opens it until the calls have run.
 */
export class BetweenSpaces extends Part {
  #bakery!: App;
  #listener!: App;

  constructor() {
    super("between spaces");
  }

  async write(run: Run) {
    this.#bakery = await run.install("ada", "orders", own("orders"));
    this.#listener = await run.install("ada", "listener", own("listener"));
    const { space, instance } = this.#bakery;
    const owner = await run.owner("ada");
    await grant(owner, space, "everyone", "reader");
    await grant(owner, space, await run.folder.did("bob"), "writer");
    await fillOrders(run, instance);
    await run.call("bob", `${instance}/draft`, { cake: "Bob's draft" });
    await run.call("ada", `${this.#listener.instance}/lay`, {
      bakery: instance,
      tables: TABLES,
    });
    await this.#follow(run, TABLES.length);
    this.pages.push(
      { name: "bakery", person: "ada", instance, savedAgain: true },
      {
        name: "bakery for a member",
        person: "bob",
        instance,
        savedAgain: true,
      },
      {
        name: "listener",
        person: "ada",
        instance: this.#listener.instance,
        unfinished: true,
      },
    );
  }

  /**
   * Follows the view that makes the calls until it shows `count` tables. The
   * server watches the bakery for the listener from then on.
   */
  #follow(run: Run, count: number) {
    return run.session("ada").until(
      `${this.#listener.instance}/unsent`,
      (rows) => rows.length === count,
      PATIENCE_MS,
    );
  }

  #away(folder: Folder) {
    return `${folder.path}/listener-store`;
  }

  /** Takes the listener's store away, so that its calls stay in the queue. */
  override stopped(folder: Folder) {
    const store = folder.store(spaceOf(this.#listener.space));
    return Deno.rename(store, this.#away(folder));
  }

  override async resume(run: Run) {
    const { instance, space } = this.#bakery;
    await run.call("ada", `${instance}/paint`, { sign: "Closed" });
    for (const page of this.pages) {
      if (page.unfinished) continue;
      page.before = await run.page(page.person, instance);
    }
    await parked(run.folder, spaceOf(space));
    if (!queued(run.folder)) throw new Error("No call waits in the queue");
  }

  override async finish(folder: Folder) {
    const store = folder.store(spaceOf(this.#listener.space));
    await Deno.rename(this.#away(folder), store);
  }

  override async waiting(run: Run, check: Check) {
    const { instance } = this.#listener;
    await check(
      "queued calls from a parked space run",
      async () => {
        await run.reaches("ada", instance, "callCount", TABLES.length)
          .catch(() => {});
        return run.value("ada", instance, "callCount");
      },
      TABLES.length,
    );
  }

  async use(run: Run, check: Check) {
    const { instance, space } = this.#bakery;
    await check("a member writes", async () => {
      await run.call("bob", `${instance}/order`, {
        cakes: ["Plum"],
        customer: "Bea",
        ready: true,
      });
      return (await run.rows("bob", instance, "orders")).length;
    }, 4);
    await check("a call inside a space runs", async () => {
      await run.reaches("ada", instance, "noticeCount", 3);
      return run.value("ada", instance, "noticeCount");
    }, 3);
    await check("a pattern is saved with new indexes", async () => {
      const again = await edition(run, "ada", "orders", INDEXED_ORDERS);
      await run.save("ada", space, "orders", again);
      await run.call("ada", `${instance}/paint`, { sign: "Plum" });
      return run.rows("ada", instance, "wanted");
    }, ["Plum", "Plum"]);
    for (
      const [person, cake] of [["ada", "Ada's"], ["bob", "Bob's"]] as const
    ) {
      await check(
        `an index keeps the drafts of ${person} private`,
        async () => {
          await run.call("ada", `${instance}/paint`, { sign: `${cake} draft` });
          return run.rows(person, instance, "drafted");
        },
        [`${cake} draft`],
      );
    }
    await check("the search finds an earlier order", async () => {
      await run.call("ada", `${instance}/paint`, { sign: "Pear" });
      return run.rows("bob", instance, "found");
    }, ["Pear"]);
    await check("a new call goes between spaces", async () => {
      const { instance: listener } = this.#listener;
      const heard = "Closed, says table new.";
      await run.call("ada", `${listener}/lay`, {
        bakery: instance,
        tables: ["new"],
      });
      await this.#follow(run, TABLES.length + 1);
      await run.call("ada", `${instance}/paint`, { sign: "Closed" });
      await run.reaches("ada", listener, "heard", heard);
      const calls = await run.rows("ada", listener, "heard");
      return calls.filter((text) => text === heard).length;
    }, 1);
  }
}

/** Adds a customer, three orders and a private draft to a bakery. */
async function fillOrders(run: Run, instance: string): Promise<void> {
  await run.call("ada", `${instance}/welcome`, { name: "Bea" });
  await run.call("ada", `${instance}/order`, {
    cakes: ["Plum", "Pear"],
    customer: "Bea",
    ready: true,
  });
  await run.call("ada", `${instance}/order`, {
    cakes: ["Lemon"],
    customer: "Bea",
    ready: false,
  });
  await run.call("ada", `${instance}/draft`, { cake: "Ada's draft" });
  await run.reaches("ada", instance, "noticeCount", 2);
}

/** A space that nobody opens on the checked server until this part does. */
export class Quiet extends Part {
  #app!: App;

  constructor() {
    super("quiet space");
  }

  async write(run: Run) {
    this.#app = await run.install("ada", "quiet", own("orders"));
    await fillOrders(run, this.#app.instance);
    const { instance } = this.#app;
    this.pages.push({ name: "quiet bakery", person: "ada", instance });
  }

  override get unopened() {
    return true;
  }

  async use(run: Run, check: Check) {
    const { instance } = this.#app;
    const [{ before }] = this.pages;
    await check("a space that nobody opened takes a write", async () => {
      await run.call("ada", `${instance}/order`, {
        cakes: ["Quince"],
        customer: "Bea",
        ready: true,
      });
      await run.reaches("ada", instance, "noticeCount", 3);
      const orders = await run.rows("ada", instance, "orders");
      const shown = new Set(orders.map((order) => JSON.stringify(order)));
      const earlier: unknown[] = JSON.parse(before?.get("orders") ?? "[]");
      return {
        orders: orders.length,
        earlier: earlier.filter((o) => shown.has(JSON.stringify(o))).length,
      };
    }, { orders: 4, earlier: 3 });
  }
}

/** The paths of the requests that have an answer at the stop. */
const ANSWERED = ["/answered", "/second", "/third"];

/** Pages that ask a web service. One of them has no answer at the stop. */
export class Requests extends Part {
  readonly #service: Service;
  /** How often the service was asked for each answered path before. */
  #asked: number[] = [];
  #app!: App;
  /** The instances for the paths in `ANSWERED`. */
  #answered!: string[];
  #held!: string;

  constructor(service: Service) {
    super("requests");
    this.#service = service;
  }

  async write(run: Run) {
    this.#app = await run.install("ada", "requests", own("requests"));
    this.#answered = [this.#app.instance];
    for (const path of ANSWERED.slice(1)) {
      const instance = await run.instantiate("ada", this.#app, { path });
      this.#answered.push(instance);
    }
    this.#held = await run.instantiate("ada", this.#app, { path: "/held" });
  }

  override async stopped(folder: Folder) {
    const { space, planHash, lock } = this.#app;
    const installer = await folder.did("ada");
    const { origin } = this.#service;
    recordGrant(`${folder.store(spaceOf(space))}/space.sqlite`, installer);
    const path = `${folder.deployment}/server.json`;
    const config = JSON.parse(await Deno.readTextFile(path));
    config.sinks = sinks(
      { space: space.split("/")[3], planHash, lock, installer },
      origin,
      "service.json",
    );
    // A release that finds services by name reads this and not `sinks`.
    config.services = {
      http: {
        kind: "http",
        address: origin,
        credential_file: "service.json",
        recipient: "deployment",
        idempotent: true,
      },
    };
    await Deno.writeTextFile(path, JSON.stringify(config));
    await Deno.writeTextFile(
      `${folder.deployment}/service.json`,
      JSON.stringify({ origin, bearer: "token" }),
    );
  }

  override async resume(run: Run) {
    const { instance } = this.#app;
    for (const answered of this.#answered) {
      await run.reaches("ada", answered, "result", Service.answer);
    }
    this.#asked = this.#counts();
    await run.reaches("ada", this.#held, "pending", true);
    await this.#service.arrival("/held");
    this.pages.push(
      {
        name: "answered request",
        person: "ada",
        instance,
        before: await run.page("ada", instance),
      },
      {
        name: "request without an answer",
        person: "ada",
        instance: this.#held,
        unfinished: true,
      },
    );
  }

  async use(run: Run, check: Check) {
    const { instance } = this.#app;
    await check("a request without an answer gets one", async () => {
      await run.reaches("ada", this.#held, "result", Service.answer);
      return run.value("ada", this.#held, "pending");
    }, false);
    await check("a page with a request takes a write", async () => {
      await run.call("ada", `${instance}/press`);
      return run.value("ada", instance, "clicks");
    }, 1);
    await check("answered requests are not sent again", async () => {
      for (const answered of this.#answered) {
        await run.reaches("ada", answered, "result", Service.answer);
      }
      const before = this.#asked;
      this.#asked = this.#counts();
      return this.#asked.map((count, i) => count - before[i]!);
    }, ANSWERED.map(() => 0));
  }

  #counts(): number[] {
    return ANSWERED.map((path) => this.#service.asked(path));
  }
}

/**
 * A publisher with two releases, a space on the first of them, an instance
 * that an update changed, and a removed one.
 */
export class Releases extends Part {
  #publisher!: App;
  #removed!: string;
  #follower!: Pick<App, "space" | "instance">;

  constructor() {
    super("releases");
  }

  async write(run: Run) {
    const counter = await run.install("ada", "counter", own("counter"));
    const { space, lineage, instance } = counter;
    this.#publisher = counter;
    this.#removed = await run.instantiate("ada", counter);
    await run.call("ada", `${instance}/raise`);
    const publish = ["publish", space, lineage, "--offer-source"];
    await run.cf("ada", ...publish, "--audience", "members");
    await run.save(
      "ada",
      space,
      "counter",
      await edition(run, "ada", "counter", SECOND_COUNTER),
    );
    await run.cf("ada", ...publish);
    await run.call("ada", `${instance}/raise`);
    await run.cf("ada", "remove", space, this.#removed);

    const follower = await run.create("ada");
    await run.cf(
      "ada",
      ...["follow", follower, lineage, "--source", space],
      ...["--publisher", await run.folder.did("ada")],
      ...["--mode", "review", "--hold-ms", "0"],
    );
    await run.cf("ada", "apply", follower, lineage, "1");
    const app = await run.instantiate("ada", { space: follower, lineage });
    await run.call("ada", `${app}/raise`);
    this.#follower = { space: follower, instance: app };
    this.pages.push(
      { name: "updated counter", person: "ada", instance },
      { name: "follower", person: "ada", instance: app, savedAgain: true },
    );
  }

  async use(run: Run, check: Check) {
    const { instance, lineage } = this.#publisher;
    const { space, instance: app } = this.#follower;
    await check("an updated instance takes a write", async () => {
      await run.call("ada", `${instance}/raise`);
      return run.value("ada", instance, "count");
    }, 3);
    await check("a removed instance stays removed", async () => {
      const address = `${this.#removed}/count`;
      return (await run.session("ada").ask({ op: "read", address })).status;
    }, "not-found");
    await check("a follower applies the next release", async () => {
      await run.cf("ada", "apply", space, lineage, "2");
      await run.call("ada", `${app}/raise`);
      return [
        await run.value("ada", app, "edition"),
        await run.value("ada", app, "count"),
      ];
    }, ["second", 2]);
  }
}

/** A space with an update whose rows are restored to an earlier position. */
export class History extends Part {
  #app!: App;
  #position!: number;

  constructor() {
    super("history");
  }

  async write(run: Run) {
    this.#app = await run.install("ada", "history", own("counter"));
    const { space, instance } = this.#app;
    await run.call("ada", `${instance}/raise`);
    const history = updates(await run.cf("ada", "history", space));
    this.#position = maxOf(history.map((fields) => Number(fields[1])));
    const second = await edition(run, "ada", "counter", SECOND_COUNTER);
    await run.save("ada", space, "history", second);
    await run.call("ada", `${instance}/raise`);
    this.pages.push({ name: "history", person: "ada", instance });
  }

  async use(run: Run, check: Check) {
    const { space, instance } = this.#app;
    await check("an earlier position is restored", async () => {
      await recover(await run.owner("ada"), space, this.#position);
      return [
        await run.value("ada", instance, "edition"),
        await run.value("ada", instance, "count"),
      ];
    }, ["second", 1]);
  }
}

/** The content of the file that the previous server stores. */
const RECIPE = "Two eggs, one cup of flour";

/** A space with an uploaded file. */
export class Files extends Part {
  #app!: App;

  constructor() {
    super("files");
  }

  async #add(run: Run, name: string, text: string) {
    const { space, instance } = this.#app;
    const file = await upload(await run.owner("ada"), space, text);
    await run.call("ada", `${instance}/add`, { name, file });
  }

  async write(run: Run) {
    this.#app = await run.install("ada", "files", own("files"));
    await this.#add(run, "recipe", RECIPE);
    const { instance } = this.#app;
    this.pages.push({ name: "files", person: "ada", instance });
  }

  async use(run: Run, check: Check) {
    const { instance } = this.#app;
    const owner = await run.owner("ada");
    const fetched = () => download(owner, instance, "files");
    await check("a stored file has its content", fetched, [RECIPE]);
    await check("a new file is stored", async () => {
      await this.#add(run, "second", "Bake it");
      return fetched();
    }, [RECIPE, "Bake it"]);
  }
}

/** The Home of `person`, with proposals of an agent. */
export class Home extends Part {
  readonly #person: Person;
  readonly #follows: boolean;
  #root!: string;
  #inbox!: string;

  /** Without `follows`, the inbox stays on the previous server's release. */
  constructor(person: Person, follows: boolean) {
    super(follows ? "Home" : "Home on an earlier release");
    this.#person = person;
    this.#follows = follows;
  }

  get #link() {
    return `${this.#person}.link`;
  }

  /** Proposes a call as the agent, for the person whose Home this is. */
  async #propose(run: Run, proposalId: string) {
    const args = JSON.stringify({
      proposalId,
      target: "bakery",
      verb: "order",
      args: "{}",
      summary: `Order ${proposalId}`,
      delegate: await run.folder.did("bot"),
    });
    const link = `${run.folder.of("bot")}/${this.#link}`;
    const event = ["--event-id", run.event()];
    const verb = `${this.#inbox}/propose`;
    await run.cf("bot", "call", verb, args, "--delegation", link, ...event);
  }

  /**
   * Records the status of an agent run in a list that only the owner reads. A
   * run that is in the list already keeps its row, which the handler finds.
   */
  async #announce(run: Run, requestId: string, status: string, agent = false) {
    const args = { requestId, space: "bakery", queue: "orders", status };
    const verb = `${this.#root}/announceAgent`;
    if (!agent) {
      await run.call(this.#person, verb, args);
      return;
    }
    const link = ["--delegation", `${run.folder.of("bot")}/${this.#link}`];
    const event = ["--event-id", run.event()];
    await run.cf("bot", "call", verb, JSON.stringify(args), ...link, ...event);
  }

  /** The status of every agent run by its identifier. */
  async #runs(run: Run) {
    const rows = await run.rows(this.#person, this.#root, "agentRuns");
    const runs = rows.flat() as { requestId: string; status: string }[];
    return Object.fromEntries(
      runs.map((row) => [row.requestId, row.status]).sort(),
    );
  }

  async #decide(run: Run, verb: "approve" | "reject", proposalId: string) {
    const settlement = run.event();
    const owner = await run.owner(this.#person);
    await decide(owner, this.#inbox, { verb, proposalId, settlement });
  }

  /** The status of every proposal by its identifier. */
  async #statuses(run: Run) {
    const rows = await run.rows(this.#person, this.#inbox, "proposals");
    const proposals = rows.flat() as { proposalId: string; status: string }[];
    return Object.fromEntries(
      proposals.map((row) => [row.proposalId, row.status]).sort(),
    );
  }

  async write(run: Run) {
    const home = await run.cf(this.#person, "home", "setup");
    const address = String(home.address);
    this.#root = `${address}/~root`;
    this.#inbox = String(home.proposals);
    const expires = String(Date.now() + 3_600_000);
    await output(
      run.server.binary,
      [
        ...["delegation", "issue", address, await run.folder.did("bot")],
        ...["--acts-for", "--expires", expires],
        ...["--out", `${run.folder.of("bot")}/${this.#link}`],
      ],
      run.access(this.#person),
    );
    for (const name of ["early", "first", "second", "third"]) {
      await this.#propose(run, name);
    }
    await this.#decide(run, "approve", "early");
    for (const name of ["bread", "cake", "roll"]) {
      await this.#announce(run, name, "pending");
    }
    if (!this.#follows) {
      const lineage = await run.lineage(this.#person, this.#inbox);
      await run.cf(this.#person, "unfollow", address, lineage);
    }
    this.pages.push({
      name: this.name,
      person: this.#person,
      instance: this.#inbox,
      savedAgain: this.#follows,
    });
  }

  async use(run: Run, check: Check) {
    const { name } = this;
    const early = { early: "approved" };
    const waiting = { ...early, first: "pending", second: "pending" };
    await check(`${name}: proposals are there`, () => this.#statuses(run), {
      ...waiting,
      third: "pending",
    });
    await check(`${name}: a proposal is approved`, async () => {
      await this.#decide(run, "approve", "first");
      return this.#statuses(run);
    }, { ...early, first: "approved", second: "pending", third: "pending" });
    await check(`${name}: a proposal is rejected`, async () => {
      await this.#decide(run, "reject", "second");
      return this.#statuses(run);
    }, { ...early, first: "approved", second: "rejected", third: "pending" });
    await check(`${name}: an agent proposes`, async () => {
      await this.#propose(run, "later");
      return (await this.#statuses(run)).later;
    }, "pending");
    const runs = { bread: "pending", cake: "pending", roll: "pending" };
    await check(
      `${name}: a private list is there`,
      () => this.#runs(run),
      runs,
    );
    // The owner and their agent each change a row from before, add one, and
    // change the one that the other of them added.
    const steps: [string, string, boolean][] = [
      ["bread", "claimed", false],
      ["cake", "claimed", true],
      ["tart", "pending", false],
      ["bun", "pending", true],
      ["tart", "claimed", true],
      ["bun", "claimed", false],
      ["roll", "completed", false],
    ];
    const wanted: Record<string, string> = { ...runs };
    for (const [row, status, agent] of steps) {
      wanted[row] = status;
      const who = agent ? "the agent" : "the owner";
      const expected = Object.fromEntries(Object.entries(wanted).sort());
      await check(`${name}: ${who} sets ${row} to ${status}`, async () => {
        await this.#announce(run, row, status, agent);
        return this.#runs(run);
      }, expected);
    }
  }
}

/** A pattern of the repository and the calls that give it content. */
interface Published {
  readonly name: string;
  /** The path of the entry below `patterns/`. */
  readonly entry: string;
  readonly calls: readonly Call[];
  /** A call that the pattern takes after the others. */
  readonly later: Call;
}

type Call = readonly [verb: string, args: unknown];

const PUBLISHED: Published[] = [
  {
    name: "Topics",
    entry: "apps/topics/ui.tsx",
    calls: [["file", {
      rows: [
        { author: "Ada", title: "Lunch", body: "Soup", continuation: ["!"] },
        { author: "Ada", title: "Cake", body: "Plum", continuation: [] },
      ],
    }]],
    later: ["file", {
      rows: [{ author: "Ada", title: "Tea", body: "", continuation: [] }],
    }],
  },
  {
    name: "lunch poll",
    entry: "apps/lunch-poll/main.tsx",
    calls: [
      ["join", { name: "Ada" }],
      ["claimHost", {}],
      ["addOption", { detail: { value: "Soup" } }],
    ],
    later: ["addOption", { detail: { value: "Salad" } }],
  },
];

/** A pattern of the repository, as the previous commit has it. */
export class Repository extends Part {
  readonly #pattern: Published;
  readonly #sources: string;
  #app!: App;

  /** `sources` is the folder of the previous commit's patterns. */
  constructor(pattern: Published, sources: string) {
    super(pattern.name);
    this.#pattern = pattern;
    this.#sources = sources;
  }

  override get borrowed(): boolean {
    return true;
  }

  get #entry() {
    return `${this.#sources}/${this.#pattern.entry}`;
  }

  async write(run: Run) {
    const { name } = this;
    this.#app = await run.install("ada", name, this.#entry, this.#sources);
    const { instance } = this.#app;
    for (const [verb, args] of this.#pattern.calls) {
      await run.call("ada", `${instance}/${verb}`, args);
    }
    this.pages.push({ name, person: "ada", instance, savedAgain: true });
  }

  async use(run: Run, check: Check) {
    const { name } = this;
    const { space, instance } = this.#app;
    const page = async () => {
      const shown = await run.page("ada", instance);
      shown.delete("plan");
      return Object.fromEntries(shown);
    };
    await check(`${name}: the same source is saved again`, async () => {
      const before = await page();
      await run.save("ada", space, name, this.#entry, this.#sources);
      return JSON.stringify(await page()) === JSON.stringify(before);
    }, true);
    const [verb, args] = this.#pattern.later;
    await check(`${name}: a write after the save`, async () => {
      return (await run.call("ada", `${instance}/${verb}`, args)).status;
    }, "committed");
  }

  /** One part for each of the patterns that the check takes. */
  static all(sources: string): Repository[] {
    return PUBLISHED.map((pattern) => new Repository(pattern, sources));
  }
}
