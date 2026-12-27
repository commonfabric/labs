"""Generate the UTF-16 emoji trie. See base/pattern-language/UNICODE-LICENSE.txt."""

import hashlib
from pathlib import Path
import struct
from urllib.request import urlopen

FILES = {
    "emoji-sequences": "1823dce71f3dd9cb0ad1976797baee4ffbdc1909756f43af8ce4c57f732843a4",
    "emoji-zwj-sequences": "f61b5213bdf85a57741a9f903cb38d0f39a3d13be6ff4aca3b39857e859a9191",
}
PROPERTIES = [
    "Basic_Emoji",
    "Emoji_Keycap_Sequence",
    "RGI_Emoji_Modifier_Sequence",
    "RGI_Emoji_Flag_Sequence",
    "RGI_Emoji_Tag_Sequence",
    "RGI_Emoji_ZWJ_Sequence",
]


def sequences():
    for name, digest in FILES.items():
        with urlopen(f"https://www.unicode.org/Public/18.0.0/emoji/{name}.txt") as response:
            data = response.read()
        if hashlib.sha256(data).hexdigest() != digest:
            raise ValueError(name)
        for line in data.decode().splitlines():
            row = line.partition("#")[0].strip()
            if not row:
                continue
            codes, prop, _ = map(str.strip, row.split(";"))
            mask = 1 << PROPERTIES.index(prop)
            if ".." in codes:
                start, end = codes.split("..")
                for point in range(int(start, 16), int(end, 16) + 1):
                    yield chr(point), mask
            else:
                yield "".join(chr(int(x, 16)) for x in codes.split()), mask


def main():
    root = {}
    for sequence, mask in sequences():
        node = root
        for (unit,) in struct.iter_unpack("<H", sequence.encode("utf-16le")):
            node = node.setdefault(unit, {})
        node[None] = mask

    # Breadth-first numbering makes each node's children a contiguous range.
    queue = [(0, root)]
    nodes = []
    for unit, node in queue:
        nodes.append(struct.pack("<HHB", unit, len(queue), node.pop(None, 0)))
        queue.extend(sorted(node.items()))
    nodes.append(struct.pack("<HHB", 0, len(queue), 0))
    # One column per byte of a node. Neighboring nodes differ little in each
    # byte, so columns compress to about a third of the size of whole nodes.
    data = bytes(byte for column in zip(*nodes) for byte in column)
    Path(__file__).with_name("emoji.bin").write_bytes(data)


if __name__ == "__main__":
    main()
