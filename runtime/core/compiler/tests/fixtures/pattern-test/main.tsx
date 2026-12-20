import {
  type AdmitsSender,
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSession,
  type Principal,
  UI,
  type Verb,
  type WriteAuthorizedBy,
} from "@commonfabric/pattern-language";

export type Vote = { flavor: string };
type Flavor = { name: string; votes: number; by: Principal };
type State = {
  title: string;
  expires: WriteAuthorizedBy<Default<number, 0>, typeof add>;
  draft: PerSession<Default<string, "">>;
  items: Default<Flavor[], []>;
};
const typeName = handler<{ value: string }, State>(({ value }, s) => {
  s.draft = value;
});
const add: (s: State) => Verb<{ name: string }> = handler<
  { name: string },
  State
>(({ name }, s, ctx) => {
  s.expires = ctx.time + 86400;
  s.items.push({ name, votes: 0, by: ctx.issuer });
});
const vote = handler<Vote, State>(({ flavor }, s) => {
  const found = s.items.find((x) => x.name === flavor);
  if (found === undefined) throw new Error("unknown flavor");
  found.votes += 1;
});
const suggest = handler<AdmitsSender<Vote>, State>(({ flavor }, s, ctx) => {
  s.items.push({ name: flavor, votes: 0, by: ctx.issuer });
});
// deno-lint-ignore ban-types -- The compiler uses an empty record for this event.
const close = handler<{}, State>((_, s, ctx) => {
  if (ctx.time >= s.expires) s.expires = ctx.time + 86400;
  s.title = "closed";
});

export default pattern((s: PatternState<State>, ctx) => {
  const addHere = add(s);
  return {
    vote: vote(s),
    close: close(s),
    suggest: suggest(s),
    flavors: s.items.map((x) => x.name),
    tally: s.items.map((x) => ({ name: x.name, votes: x.votes })),
    title: s.title,
    [UI]: (
      <section>
        <input aria-label="New flavor" onChange={typeName(s)} />
        {s.items.length === 0 || s.items.some((x) => x.by === ctx.viewer)
          ? (
            <button type="button" onClick={() => addHere({ name: s.draft })}>
              Add flavor
            </button>
          )
          : <span>Voting</span>}
      </section>
    ),
  };
});
