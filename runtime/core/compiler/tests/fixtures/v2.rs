//! Source programs shared by plan verification and native execution.

pub const CONDITIONAL: &str = r#"
    import {handler,pattern,type PatternState,UI,type Default} from '@commonfabric/pattern-language';
    interface State {allowed:Default<boolean,false>; count:Default<number,0>}
    const act=handler<void,State>((_,s)=>{if(s.allowed){s.count+=1;}});
    export const App=pattern((s:PatternState<State>)=>{
        const allowed=s.allowed;
        const move=act(s);
        return {count:s.count,[UI]:<button onClick={allowed ? move : undefined}>Move</button>};
    });
"#;

pub const TAGS: &str = r#"
    import {pattern,type PatternState} from '@commonfabric/pattern-language';
    type Mail={kind:"thread"|"both";name:string;size:number}|{kind:"direct";name:string};
    type Item=Mail|{kind:"other";name:string};
    function size(x:Item):number {
        switch(x.kind){
          case "thread": return x.size;
          case "both": return x.size*2;
          case "direct": return 3;
          case "other": return 4;
        }
    }
    export const App=pattern((s:PatternState<{item:Item}>)=>({
        name:s.item.name,kind:s.item.kind,size:size(s.item)
    }));
"#;

pub const WRITER: &str = r#"
    import {handler,pattern,type PatternState,type Verb,type WriteAuthorizedBy,type Default,type PerSpace} from '@commonfabric/pattern-language';
    interface Base {count:PerSpace<WriteAuthorizedBy<Default<number,0>,typeof act>>}
    interface State extends Base {count:PerSpace<WriteAuthorizedBy<Default<number,0>,typeof act>>}
    const act:(state:State)=>Verb<void>=handler<void,State>((_,s)=>{s.count+=1;});
    export const App=pattern((s:PatternState<State>)=>({act:act(s),count:s.count}));
"#;
