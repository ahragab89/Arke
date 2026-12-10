"""Report which C runtime each library the build produced asks the linker for.

A single object built against the static C runtime is enough to pull it into the app's link, and the
linker then reports the app's own imported C runtime symbols as undefined. This walks every library
under the target directory, finds the member objects that name a C runtime, and prints them, so a
failing link says which object is responsible instead of only which symbols went missing.
"""

import glob
import sys

RUNTIMES = (b"LIBCMT", b"libucrt", b"MSVCRT", b"ucrtd", b"MSVCRTD")
MAGIC = b"!<arch>\n"


def members(path):
    with open(path, "rb") as handle:
        data = handle.read()
    if not data.startswith(MAGIC):
        return
    offset = len(MAGIC)
    while offset + 60 <= len(data):
        header = data[offset : offset + 60]
        if header[58:60] != b"`\n":
            return
        name = header[0:16].decode("latin-1").strip()
        try:
            size = int(header[48:58].decode("latin-1").strip())
        except ValueError:
            return
        body = data[offset + 60 : offset + 60 + size]
        offset += 60 + size + (size % 2)
        if name in ("/", "//"):
            continue
        yield name, body


def main():
    roots = sys.argv[1:] or ["target"]
    libraries = 0
    culprits = 0
    for root in roots:
        for path in sorted(glob.glob(root + "/**/*.lib", recursive=True)):
            found = False
            for name, body in members(path):
                named = [runtime.decode() for runtime in RUNTIMES if runtime in body]
                if not named:
                    continue
                if not found:
                    print("== %s" % path)
                    found = True
                culprits += 1
                print("   %-40s %s" % (name.rstrip("/"), ", ".join(sorted(set(named)))))
            if found:
                libraries += 1
    print("%d libraries name a C runtime in %d objects" % (libraries, culprits))


main()
