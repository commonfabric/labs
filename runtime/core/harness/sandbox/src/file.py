"""File operations inside the guest, with one pinned parent directory."""

import json
import os
import stat
import sys


def main():
    tool, root, path = sys.argv[1:]
    request = json.load(sys.stdin.buffer)
    # Walk from the guest root. A link substituted during the walk fails
    # openat, including at the final component. Never follow a device or FIFO.
    components = path.split("/")[1:]
    directory = os.open("/", os.O_DIRECTORY)
    for component in components[:-1]:
        if component in ("", ".", ".."):
            sys.exit(73)
        parent = directory
        directory = os.open(component, os.O_DIRECTORY | os.O_NOFOLLOW, dir_fd=parent)
        os.close(parent)
    if not path.startswith(root.rstrip("/") + "/") or components[-1] in ("", ".", ".."):
        sys.exit(73)
    flags = os.O_NOFOLLOW | os.O_NONBLOCK
    if tool == "write_file":
        flags |= os.O_WRONLY | os.O_CREAT
    elif tool == "edit_file":
        flags |= os.O_RDWR
    fd = os.open(components[-1], flags, 0o644, dir_fd=directory)
    if not stat.S_ISREG(os.fstat(fd).st_mode):
        sys.exit(73)
    if tool == "write_file":
        data = request["content"].encode()
    elif tool == "edit_file":
        data = os.fdopen(fd, "rb", closefd=False).read()
        for edit in request["edits"]:
            old = edit["oldText"].encode()
            count = data.count(old)
            if not old or not count or (count > 1 and not edit.get("replaceAll")):
                sys.exit(74)
            data = data.replace(old, edit["newText"].encode())
    else:
        with os.fdopen(fd, "rb") as stream:
            while chunk := stream.read(65536):
                sys.stdout.buffer.write(chunk)
        return
    os.lseek(fd, 0, os.SEEK_SET)
    with os.fdopen(fd, "wb") as stream:
        stream.write(data)
        stream.truncate()


try:
    main()
except OSError:
    sys.exit(73)
