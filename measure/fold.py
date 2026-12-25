"""fold.py <perf script text> <output>: folds the stacks and prints a tree of what takes at least 1 %."""
import collections, re, sys
folded = collections.Counter(); stack = []; name = ''
def flush():
    if stack: folded[';'.join([name] + stack[::-1])] += 1
for line in open(sys.argv[1], errors='replace'):
    if not line.strip(): flush(); stack = []; continue
    if line[0] not in ' \t' or re.match(r'\s*\S+\s+\d+\s+[\d.]+:', line): name = line.split()[0]; stack = []; continue
    sym = line.strip().split(' ', 1)[-1]
    sym = re.sub(r'(::h[0-9a-f]{16}|\[[0-9a-f]{12,}\])', '', sym).replace(';', ',')
    stack.append(sym)
flush()
with open(sys.argv[2], 'w') as out:
    for k, v in folded.items(): out.write(f'{k} {v}\n')
total = sum(folded.values()); tree = collections.Counter()
for k, v in folded.items():
    parts = k.split(';')
    for i in range(1, len(parts) + 1): tree[tuple(parts[:i])] += v
print('SAMPLES', total)
for k in sorted(tree):
    if tree[k] >= total * .01: print('TREE', f"{tree[k] * 100 / total:5.1f}", len(k), ' ' * len(k) + k[-1][:150])
