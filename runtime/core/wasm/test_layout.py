"""Checks function references and data across the browser layout pass."""

import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

if __package__:
    from . import layout
else:
    import layout


class LayoutTest(unittest.TestCase):
    def test_group_limit_includes_body_length_prefixes(self):
        # The matching bodies fit together by one byte before framing.
        # With both length prefixes they must stay in separate groups,
        # so the unrelated body of intermediate size stays between them.
        half = layout.CLUSTER_BYTES // 2
        bodies = [b"a" * (half - 2), b"a" * (half + 1), b"b" * half]
        self.assertEqual(layout.layout([[], [], []], bodies), [0, 2, 1])


    @unittest.skipUnless(shutil.which("wasm-tools"), "needs wasm-tools")
    def test_wasm_tools(self):
        self.check_references(["wasm-tools", "strip", "--all"])

    @unittest.skipUnless(shutil.which("wasm-as"), "needs Binaryen")
    def test_binaryen(self):
        self.check_references(["wasm-as", "--all-features", "-o", "-", "-"])

    @unittest.skipUnless(shutil.which("wasm-tools") and shutil.which("node"),
                         "needs wasm-tools and Node")
    def test_outlining_preserves_stack_pointer_and_overlapping_copy(self):
        # Include a multi-byte frame size, a nonzero local, and a live
        # value below the operands of each copied instruction sequence.
        step = """
            global.get 0 i32.const 128 i32.sub local.tee 1 global.set 0
            local.get 0 i32.const 0 i32.const 4 memory.copy
            local.get 1 global.get 0 i32.add i32.add
            local.get 1 i32.const 128 i32.add global.set 0
        """
        wat = f"""(module
            (type (func (result i32)))
            (type (func (param i32)))
            (type (func (param i32 i32)))
            (global (export "sp") (mut i32) (i32.const 1024))
            (memory (export "memory") 1)
            (data (i32.const 0) "abcdefgh")
            (func (export "run") (param i32) (result i32) (local i32)
                i32.const 7 {step * 12})
        )"""
        source = subprocess.check_output(["wasm-tools", "parse", "-"], input=wat.encode())
        result = layout.outline(source)
        self.assertLess(len(result), len(source))
        self.assertEqual(len(layout.unpack(result)[1]), 4)
        check = """
            const bytes = require("fs").readFileSync(0);
            const {run, sp, memory} =
                new WebAssembly.Instance(new WebAssembly.Module(bytes)).exports;
            const value = run(1);
            const copied = Buffer.from(memory.buffer, 0, 8).toString("hex");
            console.log(value, sp.value, copied);
            require("assert").throws(() => run(65535), WebAssembly.RuntimeError);
            console.log(sp.value);
        """

        def run(module):
            return subprocess.check_output(["node", "-e", check], input=module)

        self.assertEqual(run(result), run(source))

    def test_outlining_ignores_instruction_bytes_inside_a_float(self):
        body = b"\x00\x44\x41\x10\xfc\x0a\x00\x00\x24\x00\x1a\x0b"
        self.assertEqual(list(layout.stack_sequences(body)), [])

    def test_redirects_private_copies_and_their_callers(self):
        # The two exported functions and the table entry have identical code.
        # Each must retain its own identity. The last body has a different type.
        types = b"\x01\x08\x02\x60\x00\x00\x60\x01\x7f\x00"
        exports = b"\x07\x09\x02\x01a\x00\x00\x01b\x00\x01"
        table = b"\x04\x04\x01\x70\x00\x01"
        elem = b"\x09\x07\x01\x00\x41\x00\x0b\x01\x02"
        empty = b"\x00\x0b"

        def call(index):
            return b"\x00\x10" + layout.leb(index) + b"\x0b"

        def module(bodies):
            count = layout.leb(len(bodies))
            signatures = bytes(len(bodies) - 1) + b"\x01"
            code = b"".join(layout.frame(body) for body in bodies)
            return (
                layout.HEADER + types + b"\x03" + layout.frame(count + signatures)
                + table + exports + elem + b"\x0a" + layout.frame(count + code)
            )

        visible = [empty] * 3
        source = module(visible + [call(0), call(0), call(3), call(4), call(6), empty])
        expected = module(visible + [call(0), call(3), call(4), empty])
        self.assertEqual(layout.deduplicate(source), expected)
        self.assertEqual(layout.deduplicate(expected), expected)

    def test_keeps_the_exports_that_a_page_uses(self):
        export = lambda name, kind: layout.frame(name) + bytes([kind, 0])
        module = lambda *exports: layout.HEADER + b"\x07" + layout.frame(
            layout.leb(len(exports)) + b"".join(exports)
        )
        page = [export(b"memory", 2), export(b"submit", 0)]
        source = module(export(b"sqlite3_os_init", 0), *page)
        self.assertEqual(layout.without_library_exports(source), module(*page))

    def test_names_follow_their_functions(self):
        # The functions differ in their constants. Two of them are equal.
        constants = [5, 6, 5, 7]
        count = layout.leb(len(constants))
        bodies = [b"\x00\x41" + bytes([n]) + b"\x1a\x0b" for n in constants]
        source = (
            layout.HEADER + b"\x01\x04\x01\x60\x00\x00"
            + b"\x03" + layout.frame(count + bytes(len(bodies)))
            + b"\x0a" + layout.frame(count + b"".join(map(layout.frame, bodies)))
        )
        names = ["a", "b", "c", "d"]
        result = layout.deduplicate(source, names)
        self.assertEqual(names, ["a", "b", "d"])
        layout.reorder(result, lambda refs, bodies: [2, 0, 1], names)
        self.assertEqual(names, ["d", "a", "b"])

    def test_the_program_writes_a_name_for_each_function(self):
        # A copy of memory that occurs this often becomes a function.
        copy = b"\x41\x00\x41\x08\x41\x04\xfc\x0a\x00\x00"
        bodies = [b"\x00" + copy * 12 + b"\x0b", b"\x00\x01\x0b", b"\x00\x0b"]
        names = b"\x02" + b"\x00\x01a" + b"\x02\x01c"
        count = layout.leb(len(bodies))
        source = (
            layout.HEADER
            + b"\x01" + layout.frame(b"\x02\x60\x00\x00\x60\x02\x7f\x7f\x00")
            + b"\x03" + layout.frame(count + bytes(len(bodies)))
            + b"\x0a" + layout.frame(count + b"".join(map(layout.frame, bodies)))
            + b"\x00" + layout.frame(b"\x04name\x01" + layout.frame(names))
        )
        with tempfile.TemporaryDirectory() as folder:
            given, result = Path(folder, "given"), Path(folder, "result")
            for flags in ([], ["--strip"]):
                given.write_bytes(source)
                subprocess.run(
                    [sys.executable, "-B", layout.__file__, given, result, *flags],
                    check=True,
                )
                module = result.read_bytes()
                self.assertEqual(layout.function_names(module), {})
                _, _, code, _ = layout.unpack(module)
                lines = Path(folder, "result.names").read_text().splitlines()
                found = dict(line.split(" ", 1) for line in lines)
                self.assertEqual(list(found), [str(i) for i in range(len(code))])
                known = {name: code[int(i)] for i, name in found.items()}
                self.assertEqual(known["c"], bodies[2])
                self.assertEqual(known["merged code"], bodies[1])
                self.assertEqual("shared code" in known, not flags)
                self.assertEqual(known["a"] == bodies[0], bool(flags))

    def test_indices_crossing_one_byte_boundary(self):
        # Both the call index and the size of the caller change LEB widths.
        types = b"\x01\x04\x01\x60\x00\x00"
        functions = b"\x03\x83\x01\x81\x01" + bytes(129)
        others = b"\x02\x00\x0b" * 127
        first = b"\x03\x00\x01\x0b"
        before = b"\x00" + b"\x01" * 123 + b"\x10\x80\x01\x0b"
        after = before[:-3] + b"\x00\x0b"

        def module(code):
            return layout.HEADER + types + functions + b"\x0a" + layout.frame(
                b"\x81\x01" + code
            )

        source = module(first + others + b"\x80\x01" + before)
        expected = module(b"\x7f" + after + others + first)
        result = layout.reorder(source, lambda refs, bodies: list(reversed(range(129))))
        self.assertEqual(result, expected)

    def test_only_function_immediates_are_rewritten(self):
        # Several immediate bytes are also the opcode for a direct call.
        prefix = (
            b"\x01\x10\x7f"  # locals
            b"\x41\x10\x42\x90\x10\x43\x10\x00\x10\x01"
            b"\x44\x10\x00\x10\x00\x10\x00\x10\x00"
            b"\x0e\x02\x10\x00\x10\x11\x10\x00"
            b"\x28\x02\x10\xfc\x0a\x00\x00\xfc\x0b\x00"
        )
        body = prefix + b"\x10\x01\xd2\x00\x0b"
        result = layout.rewrite(body, layout.Reader(body).calls(), [1, 0])
        self.assertEqual(result, prefix + b"\x10\x00\xd2\x01\x0b")

    def test_unsupported_forms_stop_before_rewriting(self):
        with self.assertRaises(ValueError):
            layout.reorder(layout.HEADER + b"\x02\x01\x00", layout.layout)
        for body in (
            b"\x00\xfd\x10\x0b",  # SIMD
            b"\x00\x41\x00\x28\x42\x01\x10\x01\x1a\x0b",  # memory index
            b"\x00\x02\x63\x10\x01\x00\x0b\x1a\x0b",  # typed reference
        ):
            with self.assertRaises(ValueError):
                list(layout.Reader(body).calls())
        with self.assertRaises(ValueError):
            list(layout.Reader(b"\x01\x04").references(9))
        with self.assertRaises(ValueError):
            list(layout.Reader(b"\x00\x10\x80").calls())

    def check_references(self, assemble):
        # All signatures match, so validation alone cannot detect a wrong target.
        functions = [
            "(func $first (result i32) i32.const 1)",
            "(func $second (result i32) i32.const 2)",
            "(func $entry (result i32) call $second)",
        ]

        def module(order):
            definitions = "\n".join(functions[i] for i in order)
            wat = f"""(module
                (table 2 funcref)
                (memory 1)
                (export "entry" (func $entry))
                (elem (i32.const 0) $second $first)
                {definitions}
                (data (i32.const 0) "first")
                (data (i32.const 16) "second"))"""
            return subprocess.check_output(assemble, input=wat.encode())

        order = [2, 0, 1]
        result = layout.reorder(module(range(3)), lambda refs, bodies: order)
        self.assertEqual(result, module(order))


if __name__ == "__main__":
    unittest.main()
