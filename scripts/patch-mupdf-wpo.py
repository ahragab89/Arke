"""Make mupdf-sys hand the app a MuPDF the Windows linker can take.

Two things in the crate break the link and neither is reachable from its public settings:

* The win32 solution's Release configuration asks MSVC for /GL, which leaves LLVM bitcode in
  libmupdf.lib; rust-lld refuses those objects ("is not a native COFF file").
* A debug cargo profile sends the crate to the solution's Debug configuration, which is built
  against the debug C runtime (/MDd), while the app is built against the release one (/MD), so
  every C runtime symbol MuPDF imports comes up undefined.

Dropping the flag keeps the objects native, and building the release configuration whatever the
cargo profile makes both sides use the same C runtime. mupdf-sys copies the mupdf tree into its
output directory on every build, so patching the source before the build is enough.
"""

import glob
import os
import sys
import tarfile

NAME = "mupdf-sys-0.8"
FLAG = "WholeProgramOptimization>true"
OFF = "WholeProgramOptimization>false"
CONFIG = "let configuration = if target.debug_profile() {"
CONFIG_OFF = "let configuration = if false && target.debug_profile() {"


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
    msbuild = os.path.join(package, "msbuild.rs")
    with open(msbuild, encoding="utf-8") as handle:
        text = handle.read()
    if CONFIG not in text:
        sys.exit("%s no longer picks the configuration here" % msbuild)
    with open(msbuild, "w", encoding="utf-8") as handle:
        handle.write(text.replace(CONFIG, CONFIG_OFF))
    print("mupdf-sys at %s, %d of %d projects patched, release configuration forced" % (
        package, patched, len(projects)))
    if not patched:
        sys.exit("nothing patched: the projects no longer carry %s" % FLAG)


main()
