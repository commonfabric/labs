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
        edits: Default::default(),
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

pub fn mixed_list() -> CompileRequest {
    bundle(
        r#"
import {handler, pattern, type PatternState, type Default, UI} from '@commonfabric/pattern-language';
import {type Item, NoteRow, TaskRow} from './index';
interface List { items: Default<Item[], []> }
const mark = handler<{item:Item; seen:boolean},List>(({item,seen},s) => {
    const target = s.items.find(row => row === item);
    if (target === undefined) throw new Error("Item unavailable");
    target.seen.set(seen);
});
export const MixedList = pattern((s:PatternState<List>) => ({
    mark:mark(s),
    unread:s.items.filter(row => !row.seen.get()).toSorted((a,b) => a.order-b.order).map(row => row.title),
    [UI]:<ul>{s.items.filter(row => !row.seen.get()).toSorted((a,b) => a.order-b.order).map(item =>
        <li>{item.body.kind === "note" ? <NoteRow item={item}/> : <TaskRow item={item}/>}</li>
    )}</ul>
}));
"#,
        r#"
import {pattern, type PatternState, type RequiresIntegrity, type Writable, UI} from '@commonfabric/pattern-language';
type Reviewed = readonly [{type:"https://commonfabric.org/cfc/atom/PolicyCertified";policy:"title-review"}];
type Body = {kind:"note"; text:string} | {kind:"task"; points:number};
export interface Item {
    title: RequiresIntegrity<string,Reviewed>;
    body: Body;
    order: number;
    seen: Writable<boolean>;
}
export const NoteRow = pattern((s:PatternState<{item:Item}>) => ({
    [UI]:<p>{s.item.title} {s.item.body.kind === "note" ? s.item.body.text : ""}</p>
}));
export const TaskRow = pattern((s:PatternState<{item:Item}>) => ({
    [UI]:<strong>{s.item.title} {s.item.body.kind === "task" ? s.item.body.points : 0}</strong>
}));
"#,
    )
}

pub fn mixed_board() -> CompileRequest {
    bundle(
        r#"
import {handler, pattern, type PatternState, type Default, UI} from '@commonfabric/pattern-language';
import {type Card, type Provider, type Status, CardRow} from './index';
interface Board {
    providers: Default<Provider[], []>;
    cards: Default<Card[], []>;
}
const create = handler<{provider:Provider; title:string; order:number},Board>(({provider,title,order},s) => {
    const source = s.providers.find(row => row === provider);
    if (source === undefined) throw new Error("Provider unavailable");
    if (s.cards.some(row => row.provider === source)) return;
    s.cards.push({provider:source,title,order});
});
const move = handler<{card:Card; status:Status; order:number},Board>(({card,status,order},s) => {
    const target = s.cards.find(row => row === card);
    if (target === undefined) throw new Error("Card unavailable");
    target.provider.status.set(status);
    target.order = order;
});
export const MixedBoard = pattern((s:PatternState<Board>) => {
    const open = s.cards.filter(c => c.provider.status.get() === "open").toSorted((a,b) => a.order-b.order);
    const doing = s.cards.filter(c => c.provider.status.get() === "doing").toSorted((a,b) => a.order-b.order);
    const done = s.cards.filter(c => c.provider.status.get() === "done").toSorted((a,b) => a.order-b.order);
    return {
        create:create(s), move:move(s),
        openCount:open.length, doingCount:doing.length, doneCount:done.length,
        [UI]:<section>
            <section><h2>Open {open.length}</h2>{open.map(card => <CardRow card={card}/>)}</section>
            <section><h2>Doing {doing.length}</h2>{doing.map(card => <CardRow card={card}/>)}</section>
            <section><h2>Done {done.length}</h2>{done.map(card => <CardRow card={card}/>)}</section>
        </section>
    };
});
"#,
        r#"
import {pattern, type PatternState, type Writable, UI} from '@commonfabric/pattern-language';
export type Status = "open" | "doing" | "done";
export interface Provider { status:Writable<Status> }
export interface Card { title:string; provider:Provider; order:number }
export const CardRow = pattern((s:PatternState<{card:Card}>) => ({
    [UI]:<article>{s.card.title}
        <span>{s.card.provider.status.get() === "done" ? "Completed" : "Active"}</span>
    </article>
}));
"#,
    )
}
