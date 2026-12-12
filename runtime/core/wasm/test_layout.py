"""Checks function references and data across the browser layout pass."""

import shutil
import subprocess
import unittest

if __package__:
    from . import layout
else:
    import layout


class LayoutTest(unittest.TestCase):
    @unittest.skipUnless(shutil.which("wasm-tools"), "needs wasm-tools")
    def test_wasm_tools(self):
        self.check_references(layout.WASM_TOOLS)

    @unittest.skipUnless(shutil.which("wasm-dis") and shutil.which("wasm-as"), "needs Binaryen")
    def test_binaryen(self):
        self.check_references(layout.BINARYEN)

    def check_references(self, tools):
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
            return subprocess.check_output(tools[1], input=wat.encode())

        order = [2, 0, 1]
        result = layout.reorder(module(range(3)), lambda functions, bodies: order, tools)
        self.assertEqual(result, module(order))


if __name__ == "__main__":
    unittest.main()
