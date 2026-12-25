import {pattern, handler, isUnavailable, type PatternState, type InstanceRef, type Default, type Wish}
    from "@commonfabric/pattern-language";
type Entry = {profile: InstanceRef<{name: string}>};
type State = {
    profiles: Default<Entry[], []>;
    note: Default<string, "none">;
    own?: Wish<string, "home", "name">;
};
const add = handler<Entry,State>(({profile},s)=>{s.profiles.push({profile});});
const write = handler<{text: string},State>(({text},s)=>{s.note=text;});
const copy = handler<Entry,State>(({profile},s)=>{s.note=profile.name;});
export const Home = pattern((s: PatternState<State>)=>({
    add: add(s), write: write(s), copy: copy(s), note: s.note, own: s.own ?? "no home",
    names: s.profiles.map(row=>isUnavailable(row.profile.name) ? "syncing" : row.profile.name),
    both: s.profiles.map(row=>({
        name: isUnavailable(row.profile.name) ? "syncing" : row.profile.name, own: s.own ?? "no home"
    }))
}));
export default Home;
