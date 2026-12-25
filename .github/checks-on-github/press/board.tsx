import {pattern,handler,UI,searchText,type Confidential,type CurrentPrincipal,type PatternState,type Default,type PerSession} from '@commonfabric/pattern-language';
type Mine = readonly [{type:"https://commonfabric.org/cfc/atom/User"; subject:CurrentPrincipal}];

interface Item {title:string; room:string; note:string}
interface State {items:Confidential<Default<Item[],[]>,Mine>; needle:PerSession<Default<string,"alpha">>; room:PerSession<Default<string,"red">>}
const add=handler<{title:Confidential<string,Mine>;room:Confidential<string,Mine>;note:Confidential<string,Mine>},State>((e,s)=>{ s.items.push({title:e.title,room:e.room,note:e.note}); });
const look=handler<{needle:string;room:string},State>((e,s)=>{ s.needle=e.needle; s.room=e.room; });
export const Board=pattern((s:PatternState<State>)=>({
    add:add(s), look:look(s),
    all:s.items,
    titles:searchText(s.items,s.needle,{fields:i=>[i.title]}).map(h=>({title:h.row.title,score:h.score})),
    notes:searchText(s.items,s.needle,{fields:i=>[i.title,i.note]}).map(h=>({title:h.row.title,score:h.score})),
    [UI]:<div>{searchText(s.items,s.needle,{fields:i=>[i.title]}).slice(0,20).map(h=><p>{h.row.title}</p>)}</div>
}));
