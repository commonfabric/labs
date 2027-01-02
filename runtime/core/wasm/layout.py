"""Shares repeated code and places similar Rust bodies within gzip's 32 KiB window."""

import sys
from collections import Counter, defaultdict
from pathlib import Path

# Leave room in the deflate window for changes in call index widths.
CLUSTER_BYTES = 31 * 1024
HEADER = b"\0asm\1\0\0\0"

# What a page uses. The compiler also exports what a library offers to other C code.
EXPORTS = {
    b"memory", b"alloc", b"dealloc", b"deliver", b"guest_can_write", b"install",
    b"reset", b"submit", b"tick", b"unsubscribe",
}


def leb(value):
    """Encodes a nonnegative index or length."""
    data = bytearray()
    while value >= 128:
        data.append((value & 127) | 128)
        value >>= 7
    data.append(value)
    return data


def frame(data):
    return leb(len(data)) + data


class Reader:
    """Reads the import-free module emitted by the browser build."""

    def __init__(self, data):
        self.data = data
        self.pos = 0

    def take(self, size):
        start = self.pos
        self.pos += size
        if self.pos > len(self.data):
            raise ValueError("Truncated Wasm field")
        return self.data[start : self.pos]

    def byte(self):
        return self.take(1)[0]

    def integer(self):
        # Signed immediates are skipped. Only unsigned values are interpreted.
        value = 0
        for shift in range(0, 70, 7):
            byte = self.byte()
            value |= (byte & 127) << shift
            if byte < 128:
                return value
        raise ValueError("Invalid Wasm integer")

    def frame(self):
        return self.take(self.integer())

    def finish(self):
        if self.pos != len(self.data):
            raise ValueError("Trailing Wasm bytes")

    def reference(self):
        start = self.pos
        index = self.integer()
        return start, self.pos, index

    def calls(self):
        """Visits function indices at instruction boundaries in a Rust body."""
        for _, _, reference in self.instructions():
            if reference is not None:
                yield reference

    def instructions(self):
        """Yields the bounds of each instruction and any function reference."""
        for _ in range(self.integer()):
            self.integer()
            if self.byte() not in (0x7F, 0x7E, 0x7D, 0x7C):
                raise ValueError("Unsupported Wasm local type")
        while self.pos < len(self.data):
            start = self.pos
            reference = None
            op = self.byte()
            if op in (0x10, 0x12, 0xD2):  # call, return_call, ref.func
                reference = self.reference()
            elif op in (0x02, 0x03, 0x04):
                # A typed reference would also have a heap type immediate.
                if self.integer() not in (0x40, 0x7F, 0x7E, 0x7D, 0x7C):
                    raise ValueError("Unsupported Wasm block type")
            elif op in (0x0C, 0x0D, 0x3F, 0x40, 0x41, 0x42) or 0x20 <= op <= 0x26:
                self.integer()
            elif op in (0x11, 0x13):
                self.integer()  # type index
                self.integer()  # table index
            elif 0x28 <= op <= 0x3E:
                # Multi-memory operands also carry a memory index.
                if self.integer() > 3:
                    raise ValueError("Unsupported Wasm memory flags")
                self.integer()  # offset
            elif op == 0x0E:
                for _ in range(self.integer() + 1):
                    self.integer()
            elif op in (0x43, 0x44):
                self.take(4 if op == 0x43 else 8)
            elif op == 0xFC:
                sub = self.integer()
                if sub == 10:  # memory.copy
                    self.integer()
                    self.integer()
                elif sub == 11:  # memory.fill
                    self.integer()
                elif sub > 7:
                    raise ValueError(f"Unsupported Wasm opcode 0xfc {sub}")
            elif op not in (0, 1, 5, 0x0B, 0x0F, 0x1A, 0x1B) and not 0x45 <= op <= 0xC4:
                raise ValueError(f"Unsupported Wasm opcode {op:#x}")

            yield start, self.pos, reference

    def offset(self):
        if self.byte() != 0x41:
            raise ValueError("Expected i32.const")
        self.integer()
        if self.byte() != 0x0B:
            raise ValueError("Expected end of constant")

    def references(self, section):
        """Visits all references outside code, rejecting other initializer forms."""
        for _ in range(self.integer()):
            if section == 4:
                if self.byte() != 0x70:
                    raise ValueError("Expected funcref table")
                flags = self.integer()
                if flags > 1:
                    raise ValueError("Unsupported Wasm table limits")
                for _ in range(1 + flags):
                    self.integer()
            elif section == 6:
                if self.byte() != 0x7F:
                    raise ValueError("Expected i32 global")
                self.byte()  # mutability
                self.offset()
            elif section == 7:
                self.frame()
                if self.byte() == 0:
                    yield self.reference()
                else:
                    self.integer()
            elif section == 9:
                if self.integer() != 0:
                    raise ValueError("Expected active function indices in table zero")
                self.offset()
                for _ in range(self.integer()):
                    yield self.reference()
        self.finish()


def rewrite(data, references, indices):
    """Copies every byte except the recorded function indices."""
    result = bytearray()
    pos = 0
    for start, end, index in references:
        result.extend(data[pos:start])
        result.extend(leb(indices[index]))
        pos = end
    result.extend(data[pos:])
    return result


def framed_sections(module):
    """Yields each section's number and its bytes, in their order."""
    reader = Reader(module)
    if reader.take(8) != HEADER:
        raise ValueError("Invalid Wasm header")
    while reader.pos < len(module):
        yield reader.byte(), reader.frame()


def function_names(module):
    """Reads the names that the compiler gave to the functions, by index."""
    names = {}
    for section, data in framed_sections(module):
        reader = Reader(data)
        if section != 0 or reader.frame() != b"name":
            continue
        while reader.pos < len(data):
            kind = reader.byte()
            entries = Reader(reader.frame())
            if kind == 1:
                for _ in range(entries.integer()):
                    index = entries.integer()
                    names[index] = entries.frame().decode()
                entries.finish()
    return names


def without_names(module):
    """Removes the custom sections, which a page does not need."""
    return HEADER + b"".join(
        bytes([section]) + frame(data)
        for section, data in framed_sections(module)
        if section != 0
    )


def without_library_exports(module):
    """Removes the exports of libraries, so that the optimizer can remove their code."""
    result = bytearray(HEADER)
    for section, data in framed_sections(module):
        if section == 7:
            reader = Reader(data)
            kept = []
            for _ in range(reader.integer()):
                start = reader.pos
                name = reader.frame()
                reader.byte()  # kind
                reader.integer()  # index
                if name in EXPORTS:
                    kept.append(data[start : reader.pos])
            reader.finish()
            data = leb(len(kept)) + b"".join(kept)
        result += bytes([section]) + frame(data)
    return bytes(result)


def unpack(module):
    sections = {}
    for section, data in framed_sections(module):
        if section not in (1, 3, 4, 5, 6, 7, 9, 10, 11, 12) or section in sections:
            raise ValueError(f"Unsupported browser section {section}")
        sections[section] = data

    functions = Reader(sections[3])
    types = [functions.integer() for _ in range(functions.integer())]
    functions.finish()
    code = Reader(sections[10])
    bodies = [code.frame() for _ in range(code.integer())]
    code.finish()
    refs = [list(Reader(body).calls()) for body in bodies]
    if len(types) != len(bodies):
        raise ValueError("Invalid browser function count")
    return sections, types, bodies, refs


def assemble(sections, types, bodies, refs, order, inverse, names=None):
    """Copies selected functions, redirecting references to their new indices.

    Moves `names` in the same way. Shared code gets its name here.
    """
    if names is not None:
        names[:] = [names[i] if i < len(names) else "shared code" for i in order]
    count = leb(len(order))
    sections[3] = count + b"".join(leb(types[i]) for i in order)
    sections[10] = count + b"".join(
        frame(rewrite(bodies[i], refs[i], inverse)) for i in order
    )
    for section in (4, 6, 7, 9):
        if section in sections:
            data = sections[section]
            sections[section] = rewrite(data, Reader(data).references(section), inverse)
    return HEADER + b"".join(bytes([k]) + frame(v) for k, v in sections.items())


def stack_sequences(body):
    """Finds whole instructions that adjust the Rust stack or copy a fixed size."""
    ops = [(start, body[start:end]) for start, end, _ in Reader(body).instructions()]
    for i, (start, op) in enumerate(ops):
        if op == b"\x24\x00":  # global.set 0
            # Allocate a frame. Leave the assignment to the caller's local
            # in place. The helper returns the value it stored in global 0.
            if (
                i >= 4
                and ops[i - 4][1] == b"\x23\x00"
                and ops[i - 3][1][0] == 0x41
                and ops[i - 2][1] == b"\x6b"
                and ops[i - 1][1][0] == 0x22
            ):
                code = body[ops[i - 4][0]:ops[i - 1][0]] + op + b"\x23\x00"
                local_set = b"\x21" + ops[i - 1][1][1:]
                yield ops[i - 4][0], start + len(op), (0, 1, code), local_set
            # Release a frame, consuming its base address.
            elif i >= 2 and ops[i - 2][1][0] == 0x41 and ops[i - 1][1] == b"\x6a":
                begin = ops[i - 2][0]
                yield begin, start + len(op), (1, 0, body[begin:start + len(op)]), b""
        elif op == b"\xfc\x0a\x00\x00" and i and ops[i - 1][1][0] == 0x41:
            begin = ops[i - 1][0]
            yield begin, start + len(op), (2, 0, body[begin:start + len(op)]), b""


def outline(module, names=None):
    """Shares repeated straight-line sequences using existing i32 signatures."""
    sections, types, bodies, refs = unpack(module)
    reader = Reader(sections[1])
    signatures = {}
    for i in range(reader.integer()):
        if reader.byte() != 0x60:
            raise ValueError("Expected Wasm function type")
        signatures[reader.frame(), reader.frame()] = i
    reader.finish()
    sites = [list(stack_sequences(body)) for body in bodies]
    counts = Counter(key for group in sites for _, _, key, _ in group)
    targets = {}
    for key, count in counts.items():
        inputs, outputs, code = key
        signature = (b"\x7f" * inputs, b"\x7f" * outputs)
        # Amortize the extra body and type index even for two-byte calls.
        if count < 10 or signature not in signatures:
            continue
        targets[key] = b"\x10" + leb(len(types))
        types.append(signatures[signature])
        params = b"".join(b"\x20" + leb(n) for n in range(inputs))
        bodies.append(b"\x00" + params + code + b"\x0b")
        refs.append([])

    for i, group in enumerate(sites):
        if not group:
            continue
        body = bodies[i]
        out = bytearray()
        pos = 0
        for start, end, key, suffix in group:
            if key in targets:
                out.extend(body[pos:start])
                out.extend(targets[key])
                out.extend(suffix)
                pos = end
        out.extend(body[pos:])
        bodies[i] = bytes(out)
        refs[i] = list(Reader(out).calls())
    indices = range(len(types))
    return assemble(sections, types, bodies, refs, indices, indices, names)


def deduplicate(module, names=None):
    """Shares identical private functions and then their identical callers."""
    sections, types, bodies, refs = unpack(module)
    # Keep every externally visible identity, including references obtained
    # through a table or ref.func. Only direct calls can change targets.
    visible = {
        i
        for section in (7, 9)
        if section in sections
        for _, _, i in Reader(sections[section]).references(section)
    }
    for body, calls in zip(bodies, refs):
        visible.update(i for start, _, i in calls if body[start - 1] == 0xD2)

    # Split each body into immutable instruction bytes and direct references.
    # Only replace targets proved equivalent in an earlier round.
    order = list(range(len(types)))
    identity = order.copy()
    zeros = [0] * len(types)
    keys = [
        (ty, bytes(rewrite(body, calls, zeros)))
        for ty, body, calls in zip(types, bodies, refs)
    ]
    # Bound build time even for deep chains of forwarding functions.
    for _ in range(8):
        seen = {}
        unique = []
        for i in order:
            key = keys[i], tuple(identity[j] for _, _, j in refs[i])
            if i not in visible and key in seen:
                identity[i] = seen[key]
            else:
                unique.append(i)
                seen[key] = i
        if len(unique) == len(order):
            break
        order = unique
        identity = [identity[i] for i in identity]

    if len(order) == len(types):
        return module
    positions = {i: n for n, i in enumerate(order)}
    inverse = [positions[i] for i in identity]
    for i, target in enumerate(identity):
        if i != target and (
            types[i] != types[target]
            or rewrite(bodies[i], refs[i], inverse)
            != rewrite(bodies[target], refs[target], inverse)
        ):
            raise ValueError("Browser function bodies differ after redirection")
    return assemble(sections, types, bodies, refs, order, inverse, names)


def permute(module, choose_order, names=None):
    sections, types, bodies, refs = unpack(module)
    order = choose_order(refs, bodies)
    if sorted(order) != list(range(len(types))):
        raise ValueError("Invalid browser function permutation")
    inverse = [0] * len(order)
    for new, old in enumerate(order):
        inverse[old] = new
    return assemble(sections, types, bodies, refs, order, inverse, names), inverse


def reorder(module, choose_order, names=None):
    """Checks the permutation by reversing it and comparing the entire module."""
    result, inverse = permute(module, choose_order, names)
    original, _ = permute(result, lambda refs, bodies: inverse)
    if original != module:
        raise ValueError("Reversing the function layout changed the browser module")
    return result


def features(body):
    """Include short instruction sequences shared by small wrappers."""
    return {body[i : i + 6] for i in range(len(body) - 5)}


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


def layout(refs, bodies):
    """Greedily joins the closest groups that fit in one compression window."""
    groups = [[i] for i in range(len(bodies))]
    sizes = [len(leb(len(body))) + len(body) for body in bodies]
    for _, i, j in neighbors(bodies):
        left, right = groups[i], groups[j]
        size = sizes[i] + sizes[j]
        if left is right or size > CLUSTER_BYTES:
            continue
        if left[0] > right[0]:
            left, right = right, left
        group = left + right
        for member in group:
            groups[member] = group
            sizes[member] = size
    # Small wrappers share short sequences even across groups. Keep large
    # bodies together so they displace fewer wrappers from the window.
    clusters = [group for i, group in enumerate(groups) if group[0] == i]
    clusters.sort(key=lambda group: sizes[group[0]] / len(group))
    order = [i for group in clusters for i in group]

    # The first 128 direct call targets have one-byte indices.
    calls = Counter(index for body in refs for _, _, index in body)
    frequent = set(sorted(order, key=lambda i: -calls[i])[:128])
    return sorted(order, key=lambda i: i not in frequent)


if __name__ == "__main__":
    source = Path(sys.argv[1]).read_bytes()
    known = function_names(source)
    source = without_library_exports(without_names(source))
    names = [known.get(i, "merged code") for i in range(len(unpack(source)[1]))]
    # The module without names is a candidate too, so it can stay as it is.
    if sys.argv[3:] != ["--strip"]:
        source = reorder(deduplicate(outline(source, names), names), layout, names)
    Path(sys.argv[2]).write_bytes(source)
    if known:
        lines = "".join(f"{i} {name}\n" for i, name in enumerate(names))
        Path(sys.argv[2] + ".names").write_text(lines)
