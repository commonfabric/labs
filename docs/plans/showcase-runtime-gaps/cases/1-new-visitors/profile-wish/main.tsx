/** @jsxImportSource @commonfabric/pattern-language */
import { type Default, handler, type InstanceRef, isUnavailable, pattern, type PatternState, type PerSession, type PerSpace, type Principal, TITLE, UI, type Wish } from "@commonfabric/pattern-language";
interface ProfileView { profile?: { principal: Principal; displayName: string } }
interface Row { who: Principal; n: number }
interface State { now: PerSpace<Default<number, 0>>; rows: PerSpace<Default<Row[], []>>; profile?: Wish<InstanceRef<ProfileView>, "home", "profile">; }
const prepare = handler<{ n: number }, Pick<State, "now" | "rows">>(({ n }, s, { issuer }) => { s.now = n; s.rows.push({ who: issuer, n }); });
export default pattern((s: PatternState<State>, { viewer }) => {
  const name = s.profile === undefined || isUnavailable(s.profile.profile) ? "" : s.profile.profile?.displayName ?? "";
  return { now: s.now, prepare: prepare(s), [TITLE]: "small", [UI]: (<main><p>The next rehearsal {s.now}</p><p>{name}</p></main>) };
});
