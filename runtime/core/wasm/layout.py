"""Places similar Rust specializations within gzip's 32 KiB history window."""

import re
import shutil
import subprocess
import sys
from collections import Counter, defaultdict
from pathlib import Path

WINDOW = 32 * 1024


def bodies(module):
    """Reads length-prefixed function bodies for scoring, without decoding opcodes."""
    pos = 8

    def length():
        nonlocal pos
        value = 0
        for shift in range(0, 35, 7):
            byte = module[pos]
            pos += 1
            value |= (byte & 127) << shift
            if byte < 128:
                return value
        raise ValueError("Invalid Wasm length")

    while pos < len(module):
        section = module[pos]
        pos += 1
        size = length()
        if section == 10:
            for _ in range(length()):
                size = length()
                yield module[pos : pos + size]
                pos += size
            return
        pos += size
    raise ValueError("Missing Wasm code section")


# Use symbolic references throughout, including exports and indirect calls.
# Binaryen ships both text tools alongside wasm-opt in the budget workflow.
WASM_TOOLS = (
    ["wasm-tools", "print", "--name-unnamed"],
    ["wasm-tools", "strip", "--all"],
)
BINARYEN = (
    ["wasm-dis", "--all-features", "-"],
    ["wasm-as", "--all-features", "-o", "-", "-"],
)


def spans(module, tools):
    """Splits the stripped module at top-level definitions in the printer's WAT."""
    text = subprocess.check_output(tools[0], input=module)
    starts = list(re.finditer(rb"^ {1,2}\(func \$(?:#func)?(\d+) ", text, re.M))
    if not starts or any(int(item[1]) != i for i, item in enumerate(starts)):
        raise ValueError("Expected sequential browser function definitions")
    # wasm-tools puts data after functions. Binaryen puts it before them.
    suffix = re.compile(rb"^(?: {1,2}\(data |\))", re.M).search(text, starts[-1].start())
    if not suffix:
        raise ValueError("Missing end of browser functions")
    offsets = [item.start() for item in starts] + [suffix.start()]
    functions = [text[i:j] for i, j in zip(offsets, offsets[1:])]
    return text[: offsets[0]], functions, text[offsets[-1] :]


def features(body):
    """Returns distinct seven-byte strings, long enough to span several opcodes."""
    return {body[i : i + 7] for i in range(len(body) - 6)}


def neighbors(bodies):
    """Scores pairs by their fraction of shared byte strings."""
    index = defaultdict(list)
    sizes = []
    for i, body in enumerate(bodies):
        keys = features(body)
        sizes.append(len(keys))
        for key in keys:
            index[key].append(i)

    scores = []
    for i, body in enumerate(bodies):
        common = Counter()
        for key in features(body):
            # Ubiquitous instruction sequences would generate quadratic work.
            if len(index[key]) <= 64:
                common.update(index[key])
        for j, matches in common.items():
            if j < i:
                scores.append((matches / (sizes[i] + sizes[j]), i, j))
    return sorted(scores, reverse=True)


def layout(functions, bodies):
    """Greedily joins the closest groups that fit in one compression window."""
    groups = [[i] for i in range(len(bodies))]
    sizes = list(map(len, bodies))
    for _, i, j in neighbors(bodies):
        left, right = groups[i], groups[j]
        size = sizes[i] + sizes[j]
        if left is right or size > WINDOW:
            continue
        if left[0] > right[0]:
            left, right = right, left
        group = left + right
        for member in group:
            groups[member] = group
            sizes[member] = size
    order = [j for i, group in enumerate(groups) if group[0] == i for j in group]

    # The first 128 direct call targets have one-byte indices.
    calls = Counter()
    for function in functions:
        calls.update(map(int, re.findall(rb"\bcall \$(?:#func)?(\d+)", function)))
    frequent = set(sorted(order, key=lambda i: -calls[i])[:128])
    return sorted(order, key=lambda i: i not in frequent)


def reorder(module, choose_order, tools):
    """Checks the permutation by reversing it and comparing the entire module."""

    def assemble(prefix, functions, suffix, order):
        text = prefix + b"".join(functions[i] for i in order) + suffix
        return subprocess.check_output(tools[1], input=text)

    prefix, functions, suffix = spans(module, tools)
    code = list(bodies(module))
    if len(code) != len(functions):
        raise ValueError("Browser function count mismatch")
    order = choose_order(functions, code)
    result = assemble(prefix, functions, suffix, order)
    if tools == BINARYEN:
        # Binaryen normalizes some instructions even without a permutation.
        module = assemble(prefix, functions, suffix, range(len(code)))
    else:
        subprocess.run(["wasm-tools", "validate"], input=result, check=True)
    inverse = sorted(range(len(order)), key=order.__getitem__)
    if assemble(*spans(result, tools), inverse) != module:
        raise ValueError("Reversing the function layout changed the browser module")
    return result


if __name__ == "__main__":
    tools = WASM_TOOLS if shutil.which("wasm-tools") else BINARYEN
    Path(sys.argv[2]).write_bytes(reorder(Path(sys.argv[1]).read_bytes(), layout, tools))
