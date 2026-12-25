import glob,sys
r={}
for f in glob.glob(sys.argv[1]+'/cov/*.lcov'):
    cur=''
    for l in open(f):
        if l.startswith('SF:'): cur=l.strip()
        if l.startswith('DA:') and '/compiler/src/' in cur and cur.endswith(('/cli.rs','/main.rs','/compare.rs')):
            n,h=map(int,l[3:].split(',')[:2]); r.setdefault(cur[-24:],{}); r[cur[-24:]][n]=max(h,r[cur[-24:]].get(n,0))
print("COVERED",sys.argv[1],{k:(len(v),sum(h>0 for h in v.values())) for k,v in r.items()})
