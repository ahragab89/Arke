"""Make mupdf-sys hand the app a MuPDF the Windows linker can take.

Two things in the crate break the link and neither is reachable from its public settings:

* The win32 solution's Release configuration asks MSVC for /GL, which leaves LLVM bitcode in
  libmupdf.lib; rust-lld refuses those objects ("is not a native COFF file").
* The win32 solution's configurations build MuPDF against a C runtime of their own choosing: the
  Debug ones against the debug DLL runtime (/MDd) and the Release one against the static one
  (/MT), while the app and the crate's own C wrapper are built against the release DLL runtime
  (/MD). Mixing them leaves the app's link with either missing or doubly defined C runtime
  symbols, so every project is set to the release DLL runtime.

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
RUNTIME_DEBUG = ">MultiThreadedDebugDLL<"
RUNTIME_STATIC = ">MultiThreaded<"
RUNTIME_SHARED = ">MultiThreadedDLL<"
RUNTIME_OVERRIDE = """  <!-- arke: every project uses the release DLL C runtime, the one the app and mupdf-sys's own
       wrapper are built against, whatever its own configuration asks for. -->
  <ItemDefinitionGroup>
    <ClCompile>
      <RuntimeLibrary>MultiThreadedDLL</RuntimeLibrary>
    </ClCompile>
  </ItemDefinitionGroup>
</Project>"""
CC_BUILD = "let mut build = cc::Build::new();"
CC_BUILD_FIXED = "let mut build = cc::Build::new();\n    build.static_crt(false);"
CL_ENV = '.env("CL", self.cl.join(" "))'
CL_ENV_FIXED = '.env("CL", self.cl.join(" "))\n            .env("_CL_", "/MD")'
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
        # Every project, not only the ones carrying /GL: the two that ask for the static runtime
        # (libresources and libluratech) carry no /GL at all, and one of them is built into libmupdf.
        text = text.replace(FLAG, OFF)
        text = text.replace(RUNTIME_DEBUG, RUNTIME_SHARED)
        text = text.replace(RUNTIME_STATIC, RUNTIME_SHARED)
        if text.rstrip().endswith("</Project>"):
            text = text.rstrip()[: -len("</Project>")] + RUNTIME_OVERRIDE + "\n"
        with open(path, "w", encoding="utf-8", errors="surrogateescape") as handle:
            handle.write(text)
        patched += 1
    build_rs = os.path.join(package, "build.rs")
    with open(build_rs, encoding="utf-8") as handle:
        text = handle.read()
    if CC_BUILD not in text:
        sys.exit("%s no longer builds the C wrapper here" % build_rs)
    with open(build_rs, "w", encoding="utf-8") as handle:
        handle.write(text.replace(CC_BUILD, CC_BUILD_FIXED, 1))
    msbuild = os.path.join(package, "msbuild.rs")
    with open(msbuild, encoding="utf-8") as handle:
        text = handle.read()
    if CONFIG not in text:
        sys.exit("%s no longer picks the configuration here" % msbuild)
    if CL_ENV not in text:
        sys.exit("%s no longer sets CL for the build" % msbuild)
    text = text.replace(CL_ENV, CL_ENV_FIXED).replace(CONFIG, CONFIG_OFF)
    with open(msbuild, "w", encoding="utf-8") as handle:
        handle.write(text)
    print("mupdf-sys at %s, %d of %d projects patched, release configuration forced" % (
        package, patched, len(projects)))
    if not patched:
        sys.exit("nothing patched: the projects no longer carry %s" % FLAG)


main()
