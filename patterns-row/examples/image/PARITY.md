# Image test map

[The original](../../../patterns/examples/image/image.test.tsx) has two
assertions. [The native test](image.test.tsx) checks the URL, caption, name,
alternative text and branch selection for the harbor image in `captions`.
`defaults` checks omitted inputs and preserves a space as a nonempty caption.

For both assertions the
[executable JSX checks](../PART2-REPORT-examples-b.md#rendered-properties) also
read the image element's actual source and alternative text. The first case
checks the visible caption div and text. The second requires the empty fragment.
The image has no actions.
