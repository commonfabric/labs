//! Authored source bundles shared by the compiler and native evaluator tests.

use commonfabric_core_compiler::{CompileRequest, LockMode};

fn bundle(main: &str, children: &str) -> CompileRequest {
    CompileRequest {
        entry: "main.tsx".into(),
        modules: [
            ("main.tsx".into(), main.into()),
            ("library.tsx".into(), children.into()),
            ("index.ts".into(), "export * from './library';".into()),
        ]
        .into(),
        lock: None,
        lock_mode: LockMode::Init,
        limits: Default::default(),
    }
}

pub fn home() -> CompileRequest {
    bundle(
        r#"
import {handler, pattern, type PatternState, type Default, UI} from '@commonfabric/pattern-language';
import {type Favorite, Item as Card, Summary} from './index';
interface HomeInput { favorites: Default<Favorite[], []> }
const add = handler<{title:string}, HomeInput>(({title}, s) => {
    if (s.favorites.some(row => row.title === title)) return;
    s.favorites.push({title});
});
const remove = handler<{item:Favorite}, HomeInput>(({item}, s) => {
    const row = s.favorites.find(r => r === item);
    if (row !== undefined) s.favorites.remove(row);
});
export const Home = pattern((s:PatternState<HomeInput>) => {
    const summary = Summary({items:s.favorites});
    const drop = remove(s);
    return {
        add:add(s), remove:drop, count:s.favorites.length,
        [UI]: <section>{summary[UI]}
            {s.favorites.length === 0 ? <p>Empty</p> : <ul>
                {s.favorites.map(item => <li><Card item={item}/>
                    <button onClick={() => drop({item})}>Remove</button></li>)}
            </ul>}
        </section>
    };
});
"#,
        r#"
import {pattern, type PatternState, UI} from '@commonfabric/pattern-language';
export interface Favorite { title:string }
export const Summary = pattern((s:PatternState<{items:Favorite[]}>) => ({
    [UI]:<h2>Favorites {s.items.length}</h2>
}));
export const Item = pattern((s:PatternState<{item:Favorite}>) => ({
    [UI]:<span>{s.item.title}</span>
}));
"#,
    )
}

pub fn fabrichat() -> CompileRequest {
    bundle(
        r#"
import {handler, pattern, type PatternState, type Default, UI} from '@commonfabric/pattern-language';
import {type Message, type Draft, Thread, Bubble} from './index';
interface Reply { root:Message; text:string }
interface Room {
    messages:Default<Message[],[]>;
    replies:Default<Reply[],[]>;
    draft:Draft;
}
const post = handler<{text:string},Pick<Room,"messages">>(({text},s)=>{
    s.messages.push({text});
});
const reply = handler<{root:Message;text:string},Pick<Room,"messages"|"replies">>(({root,text},s)=>{
    const message=s.messages.find(row=>row===root);
    if (message!==undefined) s.replies.push({root:message,text});
});
const edit = handler<{detail:{value:string}},Pick<Room,"draft">>(({detail},s)=>{s.draft=detail.value;});
export const FabriChat = pattern((s:PatternState<Room>) => ({
    post:post(s), reply:reply(s), edit:edit(s),
    count:s.messages.length, replyCount:s.replies.length,
    [UI]:<section>
        <cf-textarea value={s.draft} oncf-input={edit(s)}/>
        {s.messages.map(message=><article>
            <Bubble message={message}/>
            <Thread root={message} count={s.replies.filter(row=>row.root===message).length}/>
        </article>)}
        {s.replies.map(row=><p>{row.root.text} {row.text}</p>)}
    </section>
}));
"#,
        r#"
import {handler, pattern, type PatternState, type Default, type PerUser, type Confidential, type CurrentPrincipal, UI} from '@commonfabric/pattern-language';
export interface Message {text:string}
export type Draft = PerUser<Confidential<Default<string,"">,readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal}]>>;
interface Composer {root:Message; count:number; draft:Draft}
const edit=handler<{detail:{value:string}},Pick<Composer,"draft">>(({detail},s)=>{s.draft=detail.value;});
export const Thread=pattern((s:PatternState<Composer>)=>({
    edit:edit(s),
    [UI]:<section><h2>{s.root.text}</h2><span>{s.count}</span>
        <cf-textarea value={s.draft} oncf-input={edit(s)}/>
    </section>
}));
export const Bubble=pattern((s:PatternState<{message:Message}>)=>({
    [UI]:<p>{s.message.text}</p>
}));
"#,
    )
}
