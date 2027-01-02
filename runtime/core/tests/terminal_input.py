"""Give a CLI fixture test input on a terminal, keeping both outputs separate."""

import os
import subprocess
import sys


def main():
    line = sys.stdin.buffer.read()
    if not line.endswith(b"\n"):
        raise ValueError("Expected a complete line of terminal input")
    master, slave = os.openpty()
    try:
        os.write(master, line)
        return subprocess.run(sys.argv[1:], stdin=slave).returncode
    finally:
        os.close(slave)
        os.close(master)


if __name__ == "__main__":
    sys.exit(main())
