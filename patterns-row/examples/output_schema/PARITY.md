# Output schema test map

[The original](../../../patterns/examples/output_schema/output_schema.test.tsx)
checks four before a click and five after it. In
[the native test](output_schema.test.tsx), `clicks` reads both counts, presses
the button named 4, checks that 4 disappears and presses the button named 5. A
reader sees six and cannot increment it. The `defaults` case checks a direct
increment followed by a click from an initial zero.
