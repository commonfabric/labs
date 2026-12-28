"""Checks which functions and which data the panic pass removes."""

import struct
import unittest

if __package__:
    from . import layout, panics
else:
    import layout
    import panics

ADDRESS = 1 << 20
RETURNS = b"\x00\x0f\x0b"  # no locals, return, end
CORE = "_RNvNtCszmZzrkA6DC_4core"
PANICS = [
    CORE + "9panicking9panic_fmt",
    CORE + "9panicking18panic_bounds_check",
    CORE + "6option13unwrap_failed",
    "_RNvNtNtCszmZzrkA6DC_4core9panicking11panic_const23panic_const_div_by_zero",
    "_RNvNtCsjGPLWqvjYkG_5alloc5alloc18handle_alloc_error",
    "_RNvXs1_NvNtCsdbbrUESbhuj_3std9panicking13panic_handlerNtB5_16StaticStrPayload"
    "NtNtCsjGPLWqvjYkG_5alloc9panicking12PanicPayload3get",
    "_RNvCs6dWlJzLIJ2Z_7___rustc17rust_begin_unwind",
]
# Each contains the path of a panic, but does other work.
OTHERS = [
    "_RINvNtCszmZzrkA6DC_4core3ptr9drop_glueNvNtB2_9panicking9panic_fmtECs1_3abi",
    "_RNvMNtCs9_3abi4evalNtB2_8Counters12take_failure",
    "tick",
]


def module(names, data=b"", label=b"name"):
    """Builds a module whose functions all return at once."""
    count = layout.leb(len(names))
    entries = b"".join(
        layout.leb(i) + layout.frame(name.encode()) for i, name in enumerate(names)
    )
    place = b"\x01\x00\x41\x80\x80\xc0\x00\x0b"  # one segment, at ADDRESS
    sections = [
        (1, b"\x01\x60\x00\x00"),
        (3, count + bytes(len(names))),
        (5, b"\x01\x00\x11"),
        (10, count + layout.frame(RETURNS) * len(names)),
        (11, place + layout.frame(data)),
        (0, layout.frame(label) + b"\x01" + layout.frame(count + entries)),
    ]
    return layout.HEADER + b"".join(
        bytes([section]) + layout.frame(body) for section, body in sections
    )


def location(address, name, line=12, column=5):
    return struct.pack("<4I", address, len(name), line, column)


class PanicsTest(unittest.TestCase):
    name = b"exec/src/client/mod.rs"
    data = location(ADDRESS + 16, name) + name + b"\0"

    def test_replaces_only_the_functions_that_start_a_panic(self):
        names = OTHERS + PANICS
        result = panics.stop_at_panics(module(names, self.data))
        self.assertEqual(dict(enumerate(names)), layout.function_names(result))
        _, _, bodies, _ = layout.unpack(layout.without_names(result))
        self.assertEqual(
            bodies, [RETURNS] * len(OTHERS) + [panics.TRAP] * len(PANICS)
        )

    def test_a_missing_panic_function_stops_the_build(self):
        # A new version of the standard library may rename one of them.
        for missing in (PANICS[0], PANICS[1], PANICS[-1]):
            names = [name for name in PANICS if name != missing]
            with self.assertRaisesRegex(ValueError, "No function"):
                panics.stop_at_panics(module(names, self.data))
        with self.assertRaisesRegex(ValueError, "No function"):
            panics.stop_at_panics(module(PANICS, self.data, b"other"))

    def test_clears_only_locations_and_their_file_names(self):
        # No zero byte follows this name, so it belongs to the program.
        text = b"see mod.rs"
        table = text[4:]
        kept = [
            text,
            b"!!",
            # A text alone, and a text that is not the name of a file.
            struct.pack("<2I", ADDRESS, len(text)),
            location(ADDRESS, text),
            location(ADDRESS + 4, table),
            # Two texts beside each other, the first of them a file name.
            struct.pack("<4I", ADDRESS + 4, 6, ADDRESS, len(text)),
        ]
        before = b"".join(kept)
        start = ADDRESS + len(before)
        places = location(start + 32, self.name) + location(start + 32, self.name, 7)
        data = before + places + self.name + b"\0end"
        result = panics.stop_at_panics(module(PANICS, data))
        cleared = bytes(len(places) + len(self.name))
        expected = module(PANICS, before + cleared + b"\0end")
        self.assertEqual(
            dict(layout.framed_sections(result))[11],
            dict(layout.framed_sections(expected))[11],
        )

    def test_data_without_a_location_stops_the_build(self):
        with self.assertRaisesRegex(ValueError, "No source location"):
            panics.stop_at_panics(module(PANICS, b"text"))


if __name__ == "__main__":
    unittest.main()
