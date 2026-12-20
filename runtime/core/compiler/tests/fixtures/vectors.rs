//! Exercises direct vector windows as values, mapped outputs, counts and JSX.
pub const SOURCE: &str = r#"
import {pattern, type PatternState, type Vector, nearest, toVector, UI} from '@commonfabric/pattern-language';
const k = 3;
interface Item { x:Vector<"numbers">; rank:number }
interface State { items:Item[]; target:Vector<"numbers">; limit:number }
export const Results = pattern((s:PatternState<State>) => ({
    built:toVector([1,2.1]),
    hits:nearest(s.items,r=>r.x,s.target,{metric:"euclidean"}).slice(0,s.limit),
    count:nearest(s.items,r=>r.x,s.target).slice(0,k).length,
    ranks:nearest(s.items,r=>r.x,s.target,{metric:"euclidean"}).slice(0,s.limit).map(hit=>hit.row.rank),
    [UI]:<div>{nearest(s.items,r=>r.x,s.target).slice(0,2).map(hit=><p>{hit.row.rank}:{hit.distance}</p>)}</div>
}));
"#;
