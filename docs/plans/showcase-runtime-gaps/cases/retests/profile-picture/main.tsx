/** @jsxImportSource @commonfabric/pattern-language */
import { type BlobRef, type Default, handler, type InstanceRef, pattern, type PatternState, type Principal, UI, type Wish } from "@commonfabric/pattern-language";
interface Rec { principal: Principal; displayName: string; picture?: BlobRef }
type Who = InstanceRef<{ profile?: Rec }>;
interface State { who?: Wish<Who, "home", "profile">; people: Default<{ who: Who }[], []> }
const join = handler<void, State>((_, s) => { const who = s.who; if (who !== undefined) s.people.push({ who }); });
export default pattern((s: PatternState<State>) => ({
  [UI]: (<main>
    <button type="button" onClick={join(s)}>Join</button>
    {s.people.map((p) => <p>{p.who.profile?.displayName ?? "nobody"} {p.who.profile?.picture !== undefined && <img src={p.who.profile.picture} alt="face" style="width:32px;height:32px" />}</p>)}
  </main>),
}));
