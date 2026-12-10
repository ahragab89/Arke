"""Report which C runtime each MuPDF library asks the linker for.

A single object built against the static C runtime is enough to pull it into the app's link, and the
linker then reports the app's own imported C runtime symbols as undefined. This prints the
/DEFAULTLIB names each library carries, so a failing link says which one is responsible.
"""

import glob
import re
import sys

PATTERN = re.compile(rb"/DEFAULTLIB:([A-Za-z0-9_.]+)")


def main():
    roots = sys.argv[1:] or ["target"]
    seen = 0
    for root in roots:
        for path in sorted(glob.glob(root + "/**/*.lib", recursive=True)):
            if "mupdf" not in path:
                continue
            with open(path, "rb") as handle:
                names = sorted({name.decode() for name in PATTERN.findall(handle.read())})
            if not names:
                continue
            seen += 1
            print("%s: %s" % (path, ", ".join(names)))
    if not seen:
        print("no MuPDF libraries found under %s" % ", ".join(roots))


main()
