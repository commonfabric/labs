/** A two-principal trace bound by permanent declaration IDs. */
import type { ExecutablePlan } from "../../src/plan/schema.ts";
import type { PlanLock } from "../../src/plan/lock.ts";

export const colors = ["green", "red", "yellow"];
export type Ref = { relation: number; id: string | number };
export type Fields = Record<number, unknown>;
export type Row = Ref & { fields: Fields; integrity?: Fields };
export const scenario = [
  ["join", "alice"],
  ["join", "bob"],
  ["join", "bob"],
  ["addOption", "alice", " Pizza "],
  ["addOption", "alice", "Soup"],
  ["addOption", "bob", "Unauthorized"],
  ["cast", "alice", "Pizza", "green"],
  ["cast", "bob", "Pizza", "red"],
  ["cast", "bob", "Soup", "green"],
  ["cast", "bob", "Pizza", "yellow"],
  ["cast", "alice", "Pizza", "green"],
  ["clear", "bob", "Pizza"],
  ["cast", "alice", "Soup", "yellow"],
  ["logVisit", "alice", "Soup"],
  ["reset", "bob"],
  ["reset", "alice"],
  ["claimHost", "bob"],
  ["saveImage", "bob", "Pizza", "invalid"],
  ["saveImage", "bob", "Pizza", " https://food.test/a.png "],
  ["cast", "alice", "Soup", "red"],
  ["removeOption", "bob", "Soup"],
  ["removeVisit", "bob", "Soup"],
  ["logVisit", "bob", "Pizza"],
  ["clearVisits", "bob"],
] as const;

/** Constructs typed arguments and initial rows from the compiler's own lock. */
export function ballot(
  result: { plan: ExecutablePlan; lock: PlanLock; planBytes: Uint8Array },
) {
  const { plan, lock } = result;
  const prefix =
    Object.keys(lock.handlers.active).find((name) => name.endsWith("#join"))!
      .split("#")[0] + "#";
  const relation = (suffix: string) =>
    Object.entries(lock.relations.active).find(([name]) =>
      name.endsWith(suffix)
    )![1];
  const fields = (id: number) => lock.fields[id].active;
  const profile = relation(".profile/row"),
    user = relation("/PerUser"),
    session = relation("/PerSession"),
    space = relation("/PerSpace");
  const people = relation(".people"),
    options = relation(".options"),
    votes = relation(".votes"),
    visits = relation(".visits");
  const users = ["alice", "bob"];
  const rows: Row[] = [{
    relation: space,
    id: 1,
    fields: { [fields(space).question]: "Where should we eat?" },
  }];
  for (const [i, principal] of users.entries()) {
    const id = i + 1;
    rows.push({
      relation: profile,
      id,
      fields: {
        [fields(profile).name]: principal,
        [fields(profile).principal]: principal,
      },
    }, {
      relation: session,
      id,
      fields: {
        [fields(session).optionDraft]: "",
        [fields(session).confirmReset]: false,
      },
    });
    const selected = fields(user).profile;
    const binding = {
      relation: user,
      id,
      fields: { [selected]: { relation: profile, id } },
      integrity: {
        [selected]: [{ represents_principal: { subject: principal } }],
      },
    };
    rows.push(binding);
  }
  function step(
    name: string,
    issuer: string,
    index: number,
    event: unknown = {},
    save?: string,
  ) {
    const handler = lock.handlers.active[prefix + name];
    const def = plan.handlers.get(handler)!;
    const bindings: Record<number, Ref & { field: number }> = {};
    for (const relation of [user, session, space]) {
      for (const [name, field] of Object.entries(fields(relation))) {
        const target = {
          relation,
          field,
          id: relation === space ? 1 : users.indexOf(issuer) + 1,
        };
        for (const kind of ["input", "state"]) {
          bindings[
            lock.exports.active[kind + ":" + prefix + "LunchPoll." + name]
          ] = target;
        }
      }
    }
    const args = [
      event,
      ...[...def.state].sort(([a], [b]) => a - b).map(([, input]) =>
        bindings[input]
      ),
    ];
    return {
      handler,
      args,
      issuer,
      ingress: index + 1,
      time: 86400 + index,
      bindings,
      save,
    };
  }
  const handlerRuns = scenario.map(([name, issuer, title, color], index) => {
    const item = { created: title };
    const event = name === "addOption"
      ? { 0: { 0: title } }
      : name === "cast"
      ? { 0: colors.indexOf(color), 1: item }
      : name === "saveImage"
      ? { 0: item, 1: color }
      : name === "removeVisit"
      ? { 0: { created: "visit" } }
      : title
      ? { 0: item }
      : {};
    return step(
      name,
      issuer,
      index,
      event,
      name === "addOption" && issuer === "alice"
        ? title.trim()
        : name === "logVisit"
        ? "visit"
        : undefined,
    );
  });
  return {
    handlerRuns,
    plan,
    lock,
    planBytes: result.planBytes,
    rows,
    step,
    fields,
    people,
    options,
    votes,
    visits,
    profile,
    user,
    session,
    space,
  };
}
