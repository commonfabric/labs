import {pattern,handler,type Default,type PatternState} from "@commonfabric/pattern-language";
type State = {name:Default<string,"Ada">};
const rename = handler<{},State>((_,s)=>{s.name="Grace";});
export const Page = pattern((s:PatternState<State>)=>({name:s.name,rename:rename(s)}));
export default Page;
