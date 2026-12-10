"""Turn off whole-program optimization in the vendored MuPDF projects.

mupdf-sys builds MuPDF through its win32 solution, and the Release configuration there asks MSVC
for /GL, which leaves LLVM bitcode in libmupdf.lib. rust-lld refuses those objects ("is not a
native COFF file"), so the Windows link fails before the app exists. Dropping the flag keeps the
library native and links with the rest of the build.
"""

import glob
import os
import sys
import tarfile

NAME = "mupdf-sys-0.8"
FLAG = "WholeProgramOptimization>true"
OFF = "WholeProgramOptimization>false"


def cargo_home():
    return os.environ.get("CARGO_HOME") or os.path.join(os.path.expanduser("~"), ".cargo")


def unpacked(root):
    """Path of the extracted mupdf-sys source, unpacking the cached crate when cargo has not."""
    found = sorted(glob.glob(os.path.join(root, "registry", "src", "*", NAME + "*")))
    if found:
        return found[0]
    crates = sorted(glob.glob(os.path.join(root, "registry", "cache", "*", NAME + "*.crate")))
    if not crates:
        sys.exit("no mupdf-sys crate in %s/registry" % root)
    crate = crates[0]
    index = os.path.basename(os.path.dirname(crate))
    src = os.path.join(root, "registry", "src", index)
    os.makedirs(src, exist_ok=True)
    with tarfile.open(crate) as tar:
        tar.extractall(src)
    name = os.path.basename(crate)[: -len(".crate")]
    with open(os.path.join(src, name, ".cargo-ok"), "w") as ok:
        ok.write('{"v":1}')
    return os.path.join(src, name)


def main():
    root = cargo_home()
    package = unpacked(root)
    projects = sorted(glob.glob(os.path.join(package, "mupdf", "platform", "win32", "*.vcxproj")))
    patched = 0
    for path in projects:
        with open(path, encoding="utf-8", errors="surrogateescape") as handle:
            text = handle.read()
        if FLAG not in text:
            continue
        with open(path, "w", encoding="utf-8", errors="surrogateescape") as handle:
            handle.write(text.replace(FLAG, OFF))
        patched += 1
    print("mupdf-sys at %s, %d of %d projects patched" % (package, patched, len(projects)))
    if not patched:
        sys.exit("nothing patched: the projects no longer carry %s" % FLAG)


main()
