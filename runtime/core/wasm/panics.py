"""Lets a panic trap at once in the published browser module.

The module has no imports, so nobody can read the text of a panic. A caller
learns only that the module stopped, and in which functions. Here each function
that starts a panic becomes the trap that ends it, and the places in the source
leave the data. The optimizer then removes most of the code that wrote the
texts. The fixed parts of the texts stay in the data.
"""

import re
import struct
import sys
from pathlib import Path

if __package__:
    from . import layout
else:
    import layout

# The functions of the standard library that only a panic calls, by their
# mangled names. A path starts with its crate, as in `_4core9panicking5panic`.
PANIC = re.compile(
    r"^_RNv.*("
    r"_4core9panicking(5panic|9panic_fmt|18panic_bounds_check)"
    r"|_4core9panicking11panic_const\d+panic_const_\w+"
    r"|_4core4cell\d+panic_already_(mutably_)?borrowed"
    r"|_4core6(option|result)13(expect|unwrap)_failed"
    r"|_4core5slice5index16slice_index_fail"
    r"|_4core5slice20copy_from_slice_impl17len_mismatch_fail"
    r"|_4core3str16slice_error_fail"
    r"|_5alloc5alloc18handle_alloc_error"
    r"|_5alloc7raw_vec(12handle_error|17capacity_overflow)"
    r"|_7___rustc17rust_begin_unwind"
    # The tables of these methods stay, but only a panic uses them.
    r"|_3std9panicking13panic_handlerNt.*Payload.*"
    r")$"
)

# The compiler keeps these in every module. If one is missing, the standard
# library has new names, and `PANIC` no longer finds what it should.
REQUIRED = ("9panicking9panic_fmt", "18panic_bounds_check", "17rust_begin_unwind")

TRAP = b"\x00\x00\x0b"  # no locals, unreachable, end


def stop_at_panics(module):
    """Replaces the functions that only a panic calls."""
    names = layout.function_names(module)
    panics = {index for index, name in names.items() if PANIC.search(name)}
    for required in REQUIRED:
        if not any(names[index].endswith(required) for index in panics):
            raise ValueError(f"No function {required} in the browser module")
    result = bytearray(layout.HEADER)
    for section, data in layout.framed_sections(module):
        if section == 10:
            code = layout.Reader(data)
            bodies = [code.frame() for _ in range(code.integer())]
            code.finish()
            data = layout.leb(len(bodies)) + b"".join(
                layout.frame(TRAP if index in panics else body)
                for index, body in enumerate(bodies)
            )
        elif section == 11:
            data = without_locations(data)
        result += bytes([section]) + layout.frame(data)
    return bytes(result)


def without_locations(section):
    """Clears the places in the source that a panic would name.

    The compiler stores each as the address and the length of a file name, a
    line and a column. Only the text of a panic reads them.
    """
    data = bytearray(section)
    reader = layout.Reader(section)
    segments = []
    for _ in range(reader.integer()):
        if reader.integer() != 0 or reader.byte() != 0x41:
            raise ValueError("Expected active data at a constant address")
        address = reader.integer()
        if reader.byte() != 0x0B:
            raise ValueError("Expected end of constant")
        size = len(reader.frame())
        segments.append((address, reader.pos - size, size))
    reader.finish()

    def file_name(address, length):
        for base, start, size in segments:
            if base <= address and address + length <= base + size:
                name = slice(start + address - base, start + address - base + length)
                # Rust ends the file name of a location with a zero byte.
                ended = slice(name.start, name.stop + 1)
                if re.fullmatch(rb"[\w./-]+\.rs\0", section[ended]):
                    return name

    files = set()
    for base, start, size in segments:
        for at in range(start + -base % 4, start + size - 15, 4):
            address, length, line, column = struct.unpack_from("<4I", section, at)
            if not (0 < length < 512 and 0 < line < 1 << 20 and 0 < column < 1 << 12):
                continue
            if name := file_name(address, length):
                files.add((name.start, name.stop))
                data[at : at + 16] = bytes(16)
    if not files:
        raise ValueError("No source location in the browser module")
    for start, stop in files:
        data[start:stop] = bytes(stop - start)
    return bytes(data)


if __name__ == "__main__":
    source = Path(sys.argv[1]).read_bytes()
    module = stop_at_panics(layout.without_library_exports(source))
    Path(sys.argv[2]).write_bytes(module)
