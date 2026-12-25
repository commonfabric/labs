import {pattern, handler, type PatternState, type InstanceRef} from "@commonfabric/pattern-language";
type Entry = {profile: InstanceRef<{name: string}>};
type State = {profile?: InstanceRef<{name: string}>};
const add = handler<Entry,State>(({profile},s)=>{s.profile=profile;});
export const Card = pattern((s: PatternState<State>)=>({
    add: add(s), name: s.profile?.name ?? "nobody"
}));
export default Card;
