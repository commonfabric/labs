import { expect } from "@std/expect";

import { CFC_ATOM_TYPE, CFC_CONCEPT_KIND } from "@commonfabric/api/cfc";
import { isObjectNotArray } from "@commonfabric/js-values/types";
import { describe, it } from "@commonfabric/test-support/test";

import { browsingPageCaveat } from "../src/cfc-browsing.ts";
import type { BrowsingReceipt } from "../src/contracts/browsing-receipt.ts";
import { BrowsingJob, type JobHost } from "../src/job.ts";
import { ModelFailure } from "../src/runs.ts";
import { FakeBrowserHost } from "./browsing/fake-browser-host.ts";

const open = {
  person: "did:key:owner",
  browsingScope: "errand-1",
  job: "job-1",
  taskRole: "direct-command",
  task: "Check the hours",
  authorizedBy: "intent-1",
  givenMore: false,
  browserHost: { sessions: true, scopes: true },
};
const start = {
  call: "call-1",
  observedOutput: false,
  labelAssumed: false,
  label: { confidentiality: [] },
  input: { request: true },
};
const site = "https://bakery.example";
const stockNeed = {
  what: "loaves",
  level: "exact",
  schema: { type: "boolean" },
  why: "Check stock",
  to: "task",
};
const research = {
  action: "open",
  kind: "read-only",
  url: site + "/hours#fragment",
};

function fixture(run: JobHost["run"], options: unknown = open) {
  const receipts: BrowsingReceipt[] = [];
  const browser = new FakeBrowserHost();
  const host = {
    browser,
    run,
    receipt: (r: BrowsingReceipt) => {
      receipts.push(r);
      return Promise.resolve();
    },
  };
  return { job: new BrowsingJob(options, host), host, browser, receipts };
}

function session(value: unknown) {
  if (!isObjectNotArray(value) || typeof value.name !== "string") {
    throw new Error("Expected an open session");
  }
  return value.name;
}

describe("Weaver browsing jobs", () => {
  it("gives each of two research agents one page and returns only a typed passage reference", async () => {
    const both = Promise.withResolvers<void>();
    let active = 0;
    const { job, receipts, browser } = fixture(async (spec, call) => {
      if (spec.role === "research") {
        expect(spec.tools.map((t) => t.toolId)).toEqual(["answer", "browse"]);
        if (++active === 2) both.resolve();
        await both.promise;
        const snapshot = await call("browse", { action: "snapshot" });
        expect(snapshot.view.output).toBe("The bakery opens at nine");
        const refused = await call("answer", { value: "invented quote" });
        expect(refused.done).toBe(false);
        expect((await call("answer", { value: "opens at nine" })).done).toBe(
          true,
        );
        return "subagent prose";
      }
      expect(spec.role).toBe("main");
      const names = [];
      for (let i = 0; i < 2; i++) {
        const opened = await call("browser_sessions", research);
        const name = session(opened.view.session);
        browser.setText(name, "The bakery opens at nine");
        names.push(name);
      }
      const answers = await Promise.all(
        names.map((session) =>
          call("ask_agent", {
            role: "research",
            session,
            question: "When?",
            answer: { type: "passage" },
          })
        ),
      );
      expect(JSON.stringify(answers)).not.toContain("opens at nine");
      expect(answers[0].view.status).toBe("answered");
      return "[[" + answers[0].view.value + "]]";
    });
    const result = await job.start(start);
    expect(result.view.status).toBe("answered");
    expect(JSON.stringify(result)).not.toContain("subagent prose");
    expect(JSON.stringify(result)).not.toContain("opens at nine");
    expect(receipts.map((r) => r.type)).toContain("answer");
    expect(
      job.passages(String("answer" in result.view ? result.view.answer : "")),
    ).toMatchObject([{
      text: "opens at nine",
      labelAssumed: false,
      site,
      address: { url: site + "/hours" },
      label: { integrity: [{ view: "passage" }] },
    }]);
  });

  it("requires consent for a locked session, and restores only that scope's labeled history", async () => {
    const { job, host } = fixture(async (spec, call) => {
      if (spec.role === "consent-checker") {
        expect(spec.tools.map((t) => t.toolId)).toEqual(["answer"]);
        await call("answer", { value: "request 1" });
        return;
      }
      if (spec.history) {
        expect(JSON.stringify(spec.history)).toContain("still open");
        return "continued";
      }
      const result = await call("browser_sessions", {
        ...research,
        kind: "locked-down",
        purpose: "Check hours",
      });
      const name = session(result.view.session);
      await call("browser_sessions", { action: "locate", session: name });
      return "still open";
    });
    const { checkpoint } = await job.start(start);
    expect(checkpoint?.sessions).toHaveLength(1);
    expect(() =>
      new BrowsingJob({
        ...open,
        checkpoint: { ...checkpoint, labelAssumed: undefined },
      }, host)
    ).toThrow();
    expect(() =>
      new BrowsingJob({ ...open, person: "another", checkpoint }, host)
    ).toThrow();
    expect(() =>
      new BrowsingJob({ ...open, browsingScope: "other", checkpoint }, host)
    ).toThrow();
    expect(() =>
      new BrowsingJob({
        ...open,
        checkpoint: {
          ...checkpoint,
          history: [{ role: "user", content: "one turn", turnLocal: false }],
        },
      }, host)
    ).toThrow("Invalid turn-local message");
    const second = new BrowsingJob({ ...open, job: "job-2", checkpoint }, host);
    expect(
      (await second.start({
        ...start,
        input: { request: true, continues: true },
      })).view,
    ).toMatchObject({ answer: "continued" });
    second.revoke(true);
    expect(second.checkpoint()).toBeNull();
  });

  it("does not admit missing consent, replay, an assumed label or a revoked grant", async () => {
    const unconsented = { ...open, authorizedBy: undefined };
    const unexpected = () => Promise.reject(new Error("Unexpected model call"));
    expect(() => fixture(unexpected, unconsented)).toThrow();
    expect(() => fixture(unexpected, { ...open, taskRole: "quoted" }))
      .toThrow();
    expect(() =>
      fixture(unexpected, {
        ...unconsented,
        grant: { want: "w", text: "different" },
      })
    ).toThrow();
    const { job, browser } = fixture(unexpected, {
      ...unconsented,
      grant: { want: "w", text: open.task },
    });
    await expect(job.start({ ...start, labelAssumed: true })).rejects.toThrow();
    job.revoke(false);
    expect((await job.start(start)).view).toMatchObject({
      status: "error",
      code: "refused",
    });
    await expect(job.start(start)).rejects.toThrow();
    expect(browser.requests).toHaveLength(0);
  });

  it("keeps card digits out of agent prompts, receipts and history", async () => {
    const card = "4111 1111 1111 1111";
    const { job, receipts } = fixture((spec) => {
      expect(spec.task).toContain("card-");
      expect(spec.task).not.toContain(card);
      return Promise.resolve("done");
    }, { ...open, task: "Use " + card });
    expect(job.opening.task).not.toContain(card);
    expect(job.mask(card)).not.toContain(card);
    expect(job.message("Use " + card, "intent-2")).not.toContain(card);
    const result = await job.start(start);
    expect(JSON.stringify([receipts, result])).not.toContain(card);
  });

  it("retires the running capability when a message interrupts the model", async () => {
    const started = Promise.withResolvers<void>();
    const { job } = fixture((_spec, _call, signal) =>
      new Promise((_, reject) => {
        signal.addEventListener("abort", () => reject(signal.reason), {
          once: true,
        });
        started.resolve();
      })
    );
    const pending = job.start(start);
    await started.promise;
    job.message("Stop", "intent-2");
    expect((await pending).view.status).toBe("interrupted");
  });

  it("accepts a new start after a message interrupts the initial consent check", async () => {
    const checking = Promise.withResolvers<void>();
    let first = true;
    const { job } = fixture(async (spec, call, signal) => {
      if (spec.role === "main") return "continued";
      expect(spec.role).toBe("consent-checker");
      if (first) {
        first = false;
        return await new Promise<never>((_, reject) => {
          signal.addEventListener("abort", () => reject(signal.reason), {
            once: true,
          });
          checking.resolve();
        });
      }
      await call("answer", { value: "request 2" });
    }, { ...open, givenMore: true });
    const pending = job.start(start);
    await checking.promise;
    job.message("Check tomorrow too", "intent-2");
    expect((await pending).view.status).toBe("interrupted");
    expect((await job.start({ ...start, call: "second" })).view).toMatchObject({
      answer: "continued",
    });
  });

  it("withholds checkpoints during a run and after closing it in flight", async () => {
    const started = Promise.withResolvers<void>();
    const { job } = fixture((_spec, _call, signal) =>
      new Promise((_, reject) => {
        signal.addEventListener("abort", () => reject(signal.reason), {
          once: true,
        });
        started.resolve();
      })
    );
    const pending = job.start(start);
    await started.promise;
    expect(job.checkpoint()).toBeNull();
    job.close();
    expect(job.checkpoint()).toBeNull();
    expect((await pending).checkpoint).toBeNull();
    expect(job.checkpoint()).toBeNull();
  });

  it("pairs an interrupted browser action with an unknown outcome in continuation history", async () => {
    const dispatched = Promise.withResolvers<void>();
    const { host } = fixture(async (_spec, call) => {
      await call("browser_sessions", research);
    });
    const job = new BrowsingJob(open, {
      ...host,
      browser: {
        perform: (_request, signal) =>
          new Promise<never>((_, reject) => {
            signal?.addEventListener("abort", () => reject(signal.reason), {
              once: true,
            });
            dispatched.resolve();
          }),
      },
    });
    const pending = job.start(start);
    await dispatched.promise;
    job.interrupt();
    const result = await pending;
    expect(result.view.status).toBe("interrupted");
    const last = result.checkpoint?.history?.at(-1);
    expect(last?.role).toBe("tool");
    expect(last?.content).toContain("Do not repeat");
  });

  it("keeps the previous run's count and pending site values when a fresh reading run is interrupted", async () => {
    const reading = Promise.withResolvers<void>();
    const supplied = { ...stockNeed, value: true };
    const original = { ...supplied, what: "original", to: { site } };
    const { job, receipts } = fixture(async (spec, call, signal) => {
      if (spec.role === "reading") {
        reading.resolve();
        return await new Promise<never>((_, reject) => {
          signal.addEventListener("abort", () => reject(signal.reason), {
            once: true,
          });
        });
      }
      if (spec.role === "consent-checker") {
        await call("answer", { value: "request 1" });
        return;
      }
      expect(spec.role).toBe("main");
      if (!spec.history) return "first";
      const opened = await call("browser_sessions", {
        ...research,
        kind: "locked-down",
        purpose: "Check stock",
      });
      expect(opened.view.released).toMatchObject([{ what: "original" }]);
      return "continued";
    });
    const first = await job.start({
      ...start,
      input: {
        request: true,
        needs: [
          original,
          ...Array.from(
            { length: 8 },
            () => ({ ...stockNeed, value: "invalid" }),
          ),
        ],
      },
    });
    expect(first.checkpoint?.needs).toBe(8);
    const next = job.start({
      ...start,
      call: "fresh",
      input: {
        request: true,
        needs: [{ ...original, what: "abandoned" }, { ...stockNeed, at: site }],
      },
    });
    await reading.promise;
    job.interrupt();
    const interrupted = await next;
    expect(interrupted.view.status).toBe("interrupted");
    expect(interrupted.checkpoint?.history).toEqual(first.checkpoint?.history);
    expect(interrupted.checkpoint?.needs).toBe(8);
    const continued = await job.start({
      ...start,
      call: "continue",
      input: { request: true, continues: true, needs: [supplied] },
    });
    expect(continued.view).toMatchObject({
      answer: "continued",
      needs: ["none"],
    });
    expect(receipts.filter((r) => r.type === "need").at(-1)).toMatchObject({
      outcome: "refused",
      reason: "count",
    });
  });

  it("fails the job without a checkpoint when a research browser callback rejects", async () => {
    const { host, browser } = fixture(async (spec, call) => {
      if (spec.role === "research") {
        await call("browse", { action: "snapshot" });
        return;
      }
      const opened = await call("browser_sessions", research);
      await call("ask_agent", {
        role: "research",
        session: session(opened.view.session),
        question: "Open?",
        answer: { type: "boolean" },
      });
    });
    const job = new BrowsingJob(open, {
      ...host,
      browser: {
        perform: (request, signal) => {
          if (request.operation.action === "snapshot") {
            throw new Error("Invalid browser response");
          }
          return browser.perform(request, signal);
        },
      },
    });
    await expect(job.start(start)).rejects.toThrow("Invalid browser response");
    expect(job.checkpoint()).toBeNull();
  });

  it("returns an ordinary browser refusal to the researcher with its page label", async () => {
    const { job, browser } = fixture(async (spec, call) => {
      if (spec.role === "research") {
        browser.refuseNext("snapshot", {
          status: "failed",
          message: "Could not read",
          page: { url: site + "/", title: "Shop", site, sites: [site] },
        });
        const refused = await call("browse", { action: "snapshot" });
        expect(refused.view.status).toBe("error");
        expect(refused.label.confidentiality).toContainEqual(
          expect.objectContaining({ type: CFC_ATOM_TYPE.Caveat }),
        );
        return;
      }
      const opened = await call("browser_sessions", research);
      const answer = await call("ask_agent", {
        role: "research",
        session: session(opened.view.session),
        question: "Open?",
        answer: { type: "boolean" },
      });
      expect(answer.view.status).toBe("no-answer");
      return "No answer";
    });
    const result = await job.start(start);
    expect(result.view.status).toBe("answered");
    expect(result.checkpoint).not.toBeNull();
  });

  it("records each need refused by the start's consent check", async () => {
    const { job, receipts } = fixture((spec) => {
      expect(spec.role).toBe("consent-checker");
      return Promise.resolve(undefined);
    }, { ...open, givenMore: true });
    const needs = ["bread", "milk"].map((what) => ({
      ...stockNeed,
      what,
      value: true,
    }));
    const result = await job.start({
      ...start,
      input: { request: true, needs },
    });
    expect(result.view).toMatchObject({ code: "refused" });
    const checker = receipts.find((r) => r.type === "subagent");
    expect(checker?.label?.confidentiality).toContainEqual(
      expect.objectContaining({ type: CFC_ATOM_TYPE.Caveat }),
    );
    expect(receipts.filter((r) => r.type === "need")).toMatchObject(
      needs.map(({ what }) => ({
        need: { what },
        outcome: "refused",
        reason: "no-basis",
        label: checker?.label,
      })),
    );
    expect(receipts.filter((r) => r.type === "answer")).toMatchObject([{
      subagent: checker?.id,
      status: "no-answer",
      label: checker?.label,
    }]);
  });

  it("records refused needs once when the starter lacks a valid label or consent", async () => {
    const needs = [{ ...stockNeed, value: true }];
    const unexpected = () => Promise.reject(new Error("Unexpected model call"));
    const { job, receipts } = fixture(unexpected, {
      ...open,
      authorizedBy: undefined,
      grant: { want: "w", text: open.task },
    });
    const input = { request: true, needs };
    const label = {
      confidentiality: [{
        type: CFC_ATOM_TYPE.User,
        subject: "did:key:another",
      }],
    };
    expect((await job.start({ ...start, input, label })).view).toMatchObject({
      code: "not_allowed",
    });
    job.revoke(false);
    expect((await job.start({ ...start, call: "revoked", input })).view)
      .toMatchObject({
        code: "refused",
      });
    expect(receipts.filter((r) => r.type === "need")).toMatchObject([
      { outcome: "refused", reason: "label", label },
      { outcome: "refused", reason: "consent-ended", label },
    ]);
  });

  it("records a failed reading model as a failed need and closes its temporary scope", async () => {
    const { job, browser, receipts } = fixture((spec) => {
      if (spec.role === "reading") throw new ModelFailure();
      return Promise.resolve("done");
    });
    const result = await job.start({
      ...start,
      input: {
        request: true,
        needs: [{ ...stockNeed, at: site }],
      },
    });
    expect(result.view.status).toBe("answered");
    expect(receipts.find((r) => r.type === "need")).toMatchObject({
      outcome: "failed",
      reason: "search-failed",
    });
    expect(browser.requests.at(-1)?.operation.action).toBe("session-close");
  });

  it("closes a reading scope even when the reader fails", async () => {
    const { job, browser } = fixture((spec) => {
      if (spec.role === "reading") throw new Error("Reader failed");
      return Promise.resolve("done");
    });
    await expect(
      job.start({
        ...start,
        input: {
          request: true,
          needs: [{ ...stockNeed, at: site }],
        },
      }),
    ).rejects.toThrow();
    expect(browser.requests.map((r) => r.operation.action)).toEqual([
      "session-open",
      "session-close",
    ]);
    expect(browser.requests[0].scope).toMatch(/^reading-/);
  });

  it("checks a sign-in before exposing the session to a logged-in agent", async () => {
    const checks: string[] = [];
    const { job, browser, receipts } = fixture(async (spec, call) => {
      switch (spec.role) {
        case "consent-checker":
          await call("answer", { value: "request 1" });
          return;
        case "checker":
          checks.push(spec.task);
          await call("answer", {
            value: spec.task.startsWith("Will taking this action"),
          });
          return;
        case "logged-in":
          expect(spec.tools.map((t) => t.toolId)).toEqual(["answer", "page"]);
          await call("answer", { value: true });
          return;
        case "research":
          await call("answer", { value: true });
          return;
        case "main": {
          const opened = await call("browser_sessions", research);
          const question = {
            role: "research",
            session: session(opened.view.session),
            question: "Is the store open?",
            answer: { type: "boolean" },
          };
          const purpose = "Check hours";
          const locked = await call("browser_sessions", {
            ...research,
            kind: "locked-down",
            purpose,
          }, 6);
          const same = await call("ask_agent", question, 6);
          expect(same.view.status).toBe("answered");
          const name = session(locked.view.session);
          const signed = await call("browser_sessions", {
            action: "sign-in",
            session: name,
            from: "weaver-profile",
            purpose,
          }, 7);
          expect(signed.view).toMatchObject({ status: "ok", signIn: {} });
          const answer = await call("ask_agent", {
            role: "logged-in",
            session: name,
            question: "Open today?",
            answer: { type: "boolean" },
          });
          expect(answer.view).toMatchObject({
            status: "answered",
            value: true,
          });
          expect((await call("ask_agent", question, 8)).view).toMatchObject({
            status: "error",
            code: "not_allowed",
          });
          return "Open today";
        }
        default:
          throw new Error("Unexpected role " + spec.role);
      }
    });
    expect((await job.start(start)).view.status).toBe("answered");
    expect(checks.length).toBeGreaterThanOrEqual(3);
    const launches = receipts.filter((r) => r.type === "subagent");
    const answers = receipts.filter((r) => r.type === "answer");
    expect(answers).toHaveLength(launches.length);
    for (const launch of launches) {
      const answer = answers.find((a) => a.subagent === launch.id);
      expect(answer).toMatchObject({ status: "answered", run: launch.run });
      if (launch.role === "checker" || launch.role === "consent-checker") {
        expect(answer).not.toHaveProperty("value");
      } else {
        expect(answer?.value).toBe(true);
      }
    }
    expect(browser.requests.filter((r) => r.operation.action === "sign-in"))
      .toHaveLength(1);
  });

  it("gives the reading run only a typed answer from its own temporary session", async () => {
    const { job, browser, receipts } = fixture(async (spec, call) => {
      if (spec.role === "reader") {
        await call("answer", { value: true });
        return;
      }
      if (spec.role === "reading") {
        const question = await call("ask_agent", {
          role: "logged-in",
          session: browser.requests[0].session,
          question: "Is there stock?",
          answer: { type: "boolean" },
        });
        expect(question.view).toMatchObject({
          status: "answered",
          value: true,
        });
        const result = await call("give_value", {
          found: true,
          answer: question.view.outputId,
        });
        expect(result.view.status).toBe("ok");
        return;
      }
      expect(spec.role).toBe("main");
      return "done";
    });
    const result = await job.start({
      ...start,
      input: {
        request: true,
        needs: [{ ...stockNeed, at: site }],
      },
    });
    expect(result.view.status).toBe("answered");
    expect(receipts.find((r) => r.type === "reading")).toMatchObject({
      outcome: "found",
    });
    expect(browser.requests.at(-1)?.operation.action).toBe("session-close");
  });

  it("shows labeled search hits to the finder and gives the main agent a reference", async () => {
    const { host, receipts } = fixture(async (spec, call) => {
      if (spec.role === "finder") {
        expect(spec.task).toContain("94110 San Francisco");
        expect(spec.tools.map((t) => t.toolId)).toEqual(["answer"]);
        await call("answer", { value: { found: true, value: "94110" } });
        return;
      }
      expect(spec.role).toBe("main");
      const released = await call("state_need", {
        what: "the place where the person works",
        level: "postal code",
        schema: { type: "string", pattern: "^[0-9]{5}$", maxLength: 5 },
        why: "to search nearby",
        to: "task",
      });
      expect(released.view).toMatchObject({ status: "released" });
      expect(JSON.stringify(released.view)).not.toContain("94110");
      return "done";
    });
    const job = new BrowsingJob({
      ...open,
      task: "Find a bakery near my office",
    }, {
      ...host,
      search: (args) => {
        expect(args.peek).toBe(true);
        return Promise.resolve({
          ok: true,
          outputs: {
            source_status: { "apple.contacts": { status: "ok", hits: 1 } },
            hits: [{
              sourceSystem: "apple.contacts",
              title: "Work",
              snippet: "Office: 1 Main St, 94110 San Francisco",
              ifc: {
                confidentiality: [{
                  type: CFC_ATOM_TYPE.User,
                  subject: open.person,
                }],
              },
            }],
          },
        });
      },
    });
    job.message("Use my work postal code only", "intent-2");
    expect((await job.start(start)).view.status).toBe("answered");
    const finder = receipts.find((r) => r.type === "subagent");
    expect(finder?.role).toBe("finder");
    const answers = receipts.filter((r) => r.type === "answer");
    expect(answers).toMatchObject([{
      subagent: finder?.id,
      status: "answered",
      label: finder?.label,
    }]);
    expect(answers[0]).not.toHaveProperty("value");
    expect(receipts.find((r) => r.type === "need")).toMatchObject({
      evidence: expect.arrayContaining([
        expect.objectContaining({ intentId: "intent-2" }),
      ]),
    });
  });

  describe("interruptions and grant withdrawal during receipt storage", () => {
    const granted = { ...open, grant: { want: "w", text: open.task } };

    /** Holds the matching receipt until the runner acknowledges it. */
    function pauseReceipt(matches: (receipt: BrowsingReceipt) => boolean) {
      const writing = Promise.withResolvers<BrowsingReceipt>();
      const stored = Promise.withResolvers<void>();
      return {
        receipt(r: BrowsingReceipt) {
          if (!matches(r)) return Promise.resolve();
          writing.resolve(r);
          return stored.promise;
        },
        writing: writing.promise,
        acknowledge: stored.resolve,
      };
    }

    it("checkpoints an interrupted run when its start receipt is already being stored", async () => {
      const main: string[] = [];
      const { host } = fixture((spec) => {
        main.push(spec.task);
        expect(spec.history).toMatchObject([{
          role: "user",
          content: expect.stringContaining("loaves"),
        }]);
        return Promise.resolve("continued");
      });
      const pause = pauseReceipt((r) =>
        r.type === "start" && r.outcome === "started" && !r.continues
      );
      const job = new BrowsingJob(open, { ...host, receipt: pause.receipt });
      const pending = job.start({
        ...start,
        input: { request: true, needs: [{ ...stockNeed, value: false }] },
      });
      await pause.writing;
      job.message("Check tomorrow too", "intent-2");
      pause.acknowledge();
      const interrupted = await pending;
      expect(interrupted.view.status).toBe("interrupted");
      expect(main).toHaveLength(0);
      expect(interrupted.checkpoint?.needs).toBe(1);
      const continued = await job.start({
        ...start,
        call: "next",
        input: { request: true, continues: true },
      });
      expect(continued.view).toMatchObject({ answer: "continued" });
      expect(main).toEqual(["Check tomorrow too"]);
    });

    it("sends no start receipt when interrupted during preparation", async () => {
      const { host, receipts } = fixture(() =>
        Promise.reject(new Error("Unexpected main call"))
      );
      const pause = pauseReceipt((r) => r.type === "need");
      const job = new BrowsingJob(open, {
        ...host,
        receipt: async (r) => {
          await host.receipt(r);
          await pause.receipt(r);
        },
      });
      const pending = job.start({
        ...start,
        input: { request: true, needs: [{ ...stockNeed, value: false }] },
      });
      await pause.writing;
      job.interrupt();
      pause.acknowledge();
      const interrupted = await pending;
      expect(interrupted.view.status).toBe("interrupted");
      expect(receipts.map((r) => r.type)).toEqual(["need"]);
      expect(interrupted.checkpoint?.needs).toBe(0);
    });

    it("keeps the previous run when the grant ends while storing a start", async () => {
      const main: string[] = [];
      const { host } = fixture((spec) => {
        main.push(spec.task);
        return Promise.resolve("first");
      });
      const pause = pauseReceipt((r) =>
        r.type === "start" && r.outcome === "started" && r.needs.length === 2
      );
      const job = new BrowsingJob(granted, { ...host, receipt: pause.receipt });
      const first = await job.start({
        ...start,
        input: { request: true, needs: [{ ...stockNeed, value: false }] },
      });
      expect(first.checkpoint?.needs).toBe(1);
      const pending = job.start({
        ...start,
        call: "new",
        input: {
          request: true,
          needs: [
            { ...stockNeed, value: true },
            { ...stockNeed, what: "rolls", value: false },
          ],
        },
      });
      const receipt = await pause.writing;
      job.revoke(false);
      pause.acknowledge();
      const stopped = await pending;
      expect(stopped.view).toMatchObject({ status: "error", code: "refused" });
      expect(stopped.label).toEqual(receipt.label);
      expect(stopped.checkpoint).toEqual(first.checkpoint);
      expect(main).toHaveLength(1);
    });

    it("starts under the direct request selected by the checker when the grant ends", async () => {
      const { host } = fixture(async (spec, call) => {
        if (spec.role === "consent-checker") {
          await call("answer", { value: "request 1" });
          return;
        }
        expect(spec.role).toBe("main");
        return "done";
      });
      const pause = pauseReceipt((r) =>
        r.type === "start" && r.outcome === "started"
      );
      const job = new BrowsingJob({ ...granted, givenMore: true }, {
        ...host,
        receipt: pause.receipt,
      });
      const pending = job.start(start);
      await pause.writing;
      job.revoke(false);
      pause.acknowledge();
      expect((await pending).view).toMatchObject({ answer: "done" });
    });

    for (const outcome of ["released", "none", "direct"]) {
      it(`checks the selected consent before delivering a need (${outcome})`, async () => {
        const direct = outcome === "direct";
        const influence = browsingPageCaveat(
          site,
          CFC_CONCEPT_KIND.PromptInfluence,
        );
        const pause = pauseReceipt((r) =>
          r.type === "need" && r.outcome === (direct ? "released" : outcome)
        );
        const { host } = fixture(async (spec, call) => {
          if (spec.role === "consent-checker") {
            await call("answer", { value: "request 1" });
            return;
          }
          if (spec.role === "finder") {
            const value = outcome === "none"
              ? { found: false }
              : { found: true, value: "rye" };
            await call("answer", { value });
            return;
          }
          expect(spec.role).toBe("main");
          const observed = await call("state_need", {
            ...stockNeed,
            schema: { type: "string", maxLength: 10 },
          });
          if (direct) {
            expect(observed.view).toMatchObject({
              status: "released",
              value: expect.any(String),
            });
          } else {
            expect(observed.view).toMatchObject({
              status: "error",
              code: "refused",
            });
            expect(observed.view).not.toHaveProperty("value");
            expect(observed.view).not.toHaveProperty("leftOut");
            expect(observed.label.confidentiality).toContainEqual(influence);
            expect(observed.label.integrity).toHaveLength(1);
          }
          return "done";
        });
        const job = new BrowsingJob({ ...granted, givenMore: direct }, {
          ...host,
          receipt: pause.receipt,
          search: () =>
            Promise.resolve({
              ok: true,
              outputs: {
                source_status: {
                  "apple.contacts": { status: "ok", hits: 1 },
                  "other": { status: "note:operator_disabled" },
                },
                hits: [{
                  sourceSystem: "apple.contacts",
                  title: "Shop",
                  snippet: "Ask for rye",
                  ifc: {
                    confidentiality: [{
                      type: CFC_ATOM_TYPE.User,
                      subject: open.person,
                    }, influence],
                  },
                }],
              },
            }),
        });
        const pending = job.start(start);
        const receipt = await pause.writing;
        if (outcome === "none") {
          expect(receipt).toMatchObject({ leftOut: [{ source: "other" }] });
        }
        job.revoke(false);
        pause.acknowledge();
        const result = await pending;
        expect(result.view.status).toBe("answered");
        expect(result.checkpoint?.needs).toBe(1);
        expect(JSON.stringify(result.checkpoint)).not.toContain("rye");
      });
    }
  });

  it("keeps direct read-only browsing when the want scope ends", async () => {
    const { job } = fixture(async (_spec, call) => {
      const opened = await call("browser_sessions", research);
      expect(opened.view.status).toBe("ok");
      return "done";
    }, { ...open, grant: { want: "w", text: open.task } });
    job.revoke(true);
    const result = await job.start(start);
    expect(result.view.status).toBe("answered");
    expect(result.checkpoint).toBeNull();
  });

  it("fails a withdrawn run when a pending subagent receipt fails", async () => {
    const writing = Promise.withResolvers<void>();
    const stored = Promise.withResolvers<void>();
    const { host } = fixture(async (_spec, call) => {
      const opened = await call("browser_sessions", research);
      await call("ask_agent", {
        role: "research",
        session: session(opened.view.session),
        question: "Open?",
        answer: { type: "boolean" },
      });
    });
    const job = new BrowsingJob(open, {
      ...host,
      receipt(r) {
        if (r.type !== "subagent") return Promise.resolve();
        writing.resolve();
        return stored.promise;
      },
    });
    const pending = job.start(start);
    await writing.promise;
    job.message("Stop", "intent-2");
    stored.reject(new Error("Storage"));
    await expect(pending).rejects.toThrow();
    expect(job.checkpoint()).toBeNull();
    expect(() => job.message("Resume", "intent-3")).toThrow();
  });

  it("fails the job if a receipt cannot be committed", async () => {
    const { host } = fixture(() => Promise.resolve("unused"));
    const job = new BrowsingJob(open, {
      ...host,
      receipt: () => Promise.reject(new Error("Storage")),
    });
    await expect(job.start(start)).rejects.toThrow("Storage");
    expect(job.checkpoint()).toBeNull();
    await expect(job.start({ ...start, call: "retry" })).rejects.toThrow();
  });
});
