"""Compiles many exported lists and counts with main's compiler and the branch's,
into S/ab/OLD/pairs and S/ab/NEW/pairs, for `bound`. Usage: pairs-bound.py OLD NEW"""
import subprocess,sys,os,concurrent.futures as cf,shutil
A=os.environ['COMPARE_OUT']+'/'; versions=sys.argv[1:3]; two=len(sys.argv)>3; folder='two' if two else 'pairs'
stages={'':'','f':'.filter(i=>i.at>1)','fw':'.filter(i=>line(i)!=="")','fs':'.filter(i=>{const at=i.at;return at>1;})','fi':'.filter(i=>i.at>s.limit)',
 's':'.toSorted((a,b)=>b.at-a.at)','s2':'.toSorted((a,b)=>b.at-a.at||a.n-b.n)','sh':'.toSorted((a,b)=>newer(a,b))','st':'.toSorted((a,b)=>a.text<b.text?-1:1)',
 'r':'.toReversed()','sl':'.slice(0,3)','sll':'.slice(0,s.limit)','ssl':'.toSorted((a,b)=>b.at-a.at).slice(0,3)','fss':'.filter(i=>i.at>1).toSorted((a,b)=>b.at-a.at).slice(0,s.limit)','fssl':'.filter(i=>i.at>1).slice(0,3)',
 'sd':'.toSorted(({at:a},{at:b})=>b-a)','sd2':'.toSorted(({at:a,n:m},{at:b,n:k})=>b-a||m-k)','sdsl':'.toSorted(({at:a},{at:b})=>b-a).slice(0,3)',
 'stsl':'.toSorted((a,b)=>a.text<b.text?-1:1).slice(0,20)','scl':'.toSorted((a,b)=>b.at-a.at).slice(0,s.limit*2)','stcl':'.toSorted((a,b)=>a.text<b.text?-1:1).slice(1,s.limit*2)',
 'slst':'.slice(0,20).toSorted((a,b)=>a.text<b.text?-1:1)','fd':'.filter(({at})=>at>1)','slk':'.slice(0,most)','sslk':'.toSorted((a,b)=>b.at-a.at).slice(0,most)','late':'.toSorted((a,b)=>(a.at>5?0:1)-(b.at>5?0:1)).slice(0,20)'}
ends={'len':'.length','some':'.some(i=>i.at>2)','every':'.every(i=>line(i)!=="")','text':'.map(i=>i.text)','rec':'.map(i=>({t:i.text,a:i.at}))','who':'.map(i=>({t:i.text,by:principalOf(i,"authored-by")}))','row':'.map(i=>i)','line':'.map(i=>line(i))','taken':'.map(({text,at})=>({t:text,a:at}))','default':'.map(({text,note="none"})=>text+note)','bare':''}
before={'alone':'','tags':'const other=s.tags.length;','num':'const other=20;','limit':'const other=s.limit*2;','used':'const other=s.limit*2;','most':'const most=20;','most2':'const most=s.limit*2;'}
# Outputs in front of the list, which move the numbers of its types and constants.
front={'count':'a:s.items.filter(i=>i.at>41).length,','every':'a:s.items.every(i=>i.n>7),'}
before|={k:'' for k in front}
src='''import {pattern,principalOf,type Default,type PatternState} from '@commonfabric/pattern-language';
type Item={text:string;at:number;n:number;note?:string};
const line=(i:Item)=>i.text;
const newer=(a:Item,b:Item)=>b.at-a.at;
interface State { items:Default<Item[],[]>; tags:Default<{title:string}[],[]>; limit:Default<number,2>; }
export const Main=pattern((s:PatternState<State>)=>{ %s return {%slist:s.items%s}; });
'''
d=A+versions[1]+'/'+folder+'-src'; shutil.rmtree(d,ignore_errors=True); os.makedirs(d)
for v in versions: shutil.rmtree(A+v+'/'+folder,ignore_errors=True)
if two:
    base={k:stages[k] for k in ('f','fw','fs','fi','s','sh','r','sl','sll')}
    stages={a+'+'+b:x+y for a,x in base.items() for b,y in base.items()}
    ends={k:ends[k] for k in ('len','some','every','text','rec','who','line','bare')}|{'idx':'.map((i,n)=>n+i.at)'}
    before={k:before[k] for k in ('alone','tags','limit')}
def one(job):
    b,st,e=job; n=f'{b}-{st or "none"}-{e}'; f=f'{d}/{n}.tsx'
    open(f,'w').write(src%(before[b],'other,' if b=='used' else front.get(b,''),stages[st]+ends[e])); r=[]
    for v in versions:
        o=A+v+'/'+folder+'/'+n; os.makedirs(o,exist_ok=True)
        x=subprocess.run([A+v+'/compiler','--compile',f,'--out-dir',o],capture_output=True,text=True)
        r.append(x.returncode==0)
        if x.returncode: shutil.rmtree(o)
    return n,r
jobs=[(b,s,e) for b in before for s in stages for e in ends if (s or e!='len') and (b in ('most','most2'))==(s in ('slk','sslk'))]
with cf.ThreadPoolExecutor(6) as p: res=list(p.map(one,jobs))
from collections import Counter
print(len(jobs),Counter(tuple(r) for _,r in res)); print('newly refused:',[n for n,r in res if r==[True,False]])

def delivered(v): return sorted(subprocess.run([A+versions[1]+'/delivered',A+v+'/'+folder],capture_output=True,text=True).stdout.splitlines())
both={n for n,r in res if r==[True,True]}
x,y=({l for l in delivered(v) if l.split('\t')[0] in both} for v in versions)
print('programs both accept:',len(both),'outputs compared:',len(x),'delivered differently:',len(y-x)); print('\n'.join(sorted(x^y)[:8]))
for check in ('main','content'):
    env=dict(os.environ); env.pop('CF_MAIN_ORDER',None)
    if check=='main': env['CF_MAIN_ORDER']='1'
    text=subprocess.run([A+versions[1]+'/bound',A+versions[0]+'/'+folder,A+versions[1]+'/'+folder],capture_output=True,text=True,env=env).stdout
    open(A+'../'+folder+'-'+check+'-bound.txt','w').write(text)
    broken=[l.split('/')[0].split('-') for l in text.splitlines() if 'root.plan' in l]
    print('check of',check,':',text.splitlines()[-1])
    for at,what in enumerate(('beside','list','end')): print('  broken by',what,dict(Counter(b[at] for b in broken)))
