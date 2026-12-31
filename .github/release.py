"""Validate release refs and wheel metadata for GitHub Actions."""

# ruff: noqa: INP001

import argparse
import gzip
import html
import io
import json
import os
import re
import subprocess
import sys
import tarfile
import tomllib
import zipfile
from pathlib import Path

VERSION = r"[0-9]+\.[0-9]+\.[0-9]+"
DICTIONARY_PROJECT = re.compile(r"udlex-dict-[a-z]{3}(?:-nc)?")


def git(*args: str) -> str:
    """Read Git output without invoking a shell."""
    return subprocess.check_output(["git", *args], text=True).strip()  # noqa: S603, S607


def release_commit(tag: str) -> str:
    """Resolve a stable release tag reachable from main and check its version."""
    if not re.fullmatch(f"v{VERSION}", tag):
        sys.exit("expected a stable vX.Y.Z release tag")
    commit = git("rev-parse", "--verify", f"refs/tags/{tag}^{{commit}}")
    git("merge-base", "--is-ancestor", commit, "origin/main")
    crate = tomllib.loads(git("show", f"{commit}:rust/Cargo.toml"))
    version = crate["package"]["version"]
    if tag != f"v{version}":
        sys.exit("release tag must match the crate version")
    return commit


def prepare() -> None:
    """Pass checked source identity and build pins to the build matrix."""
    commit = git("rev-parse", "HEAD")
    if (
        os.environ["GITHUB_EVENT_NAME"] == "push"
        and release_commit(os.environ["GITHUB_REF_NAME"]) != commit
    ):
        sys.exit("release tag does not match the checkout")
    crate = tomllib.loads(Path("rust/Cargo.toml").read_text(encoding="utf-8"))
    toolchain = tomllib.loads(Path("rust-toolchain.toml").read_text(encoding="utf-8"))
    version, rust = crate["package"]["version"], toolchain["toolchain"]["channel"]
    project = tomllib.loads(Path("pyproject.toml").read_text(encoding="utf-8"))
    [maturin] = project["build-system"]["requires"]
    pin = re.fullmatch(f"maturin==({VERSION})", maturin)
    if pin is None or maturin not in project["dependency-groups"]["dev"]:
        sys.exit("the build backend and dev tools must pin the same maturin version")
    if any(not re.fullmatch(VERSION, value) for value in (version, rust)):
        sys.exit("expected stable crate and Rust versions")
    with Path(os.environ["GITHUB_OUTPUT"]).open("a", encoding="utf-8") as output:
        output.write(
            f"commit={commit}\nversion={version}\nrust={rust}\nmaturin=v{pin[1]}\n"
        )


def dictionary_wheel(tag: str, project: str) -> str:
    """Select one dictionary wheel from the verified release manifest."""
    if not DICTIONARY_PROJECT.fullmatch(project):
        sys.exit("use an exact udlex-dict project name")
    manifest = json.loads(Path("DICTIONARIES.json").read_text(encoding="utf-8"))
    if manifest["release"] != tag:
        sys.exit("dictionary manifest does not match the release tag")
    version = tag.removeprefix("v")
    wheel = f"{project.replace('-', '_')}-{version}-py3-none-any.whl"
    approved = [
        entry["wheel"]["name"]
        for entry in manifest["dictionaries"]
        if entry["distribution"] == project
    ]
    if approved != [wheel]:
        sys.exit(f"expected one matching dictionary wheel in the release for {project}")
    return wheel


NOTICES = "Rust crates compiled into the udlex wheels and C libraries"


def standard_library() -> str:
    """Return the licence texts of std and of the crates linked into it."""

    def rustc(item: str) -> Path:
        command = ["rustc", f"--print={item}"]
        return Path(subprocess.check_output(command, encoding="utf-8").strip())  # noqa: S603

    pages = rustc("sysroot") / "share/doc/rust"
    crate = re.compile(r"<h3>\W*([\w-]+)-(?=\d)")
    libraries = rustc("target-libdir").glob("lib*.rlib")
    linked = {path.name[3:].rsplit("-", 1)[0] for path in libraries}
    text = ""
    # The page of std leaves out the crates behind backtraces; that of rustc has them.
    for page in ("COPYRIGHT-library.html", "COPYRIGHT.html"):
        head, *crates = crate.split((pages / page).read_text(encoding="utf-8"))
        text = text or head
        for name, licence in zip(crates[::2], crates[1::2], strict=True):
            if name.replace("-", "_") in linked:
                text += f"{name} {licence}"
        linked -= {name.replace("-", "_") for name in crates[::2]}
    return html.unescape(re.sub("<[^>]*>", "", text)).strip()


def notices(*binary: str) -> str:
    """Return the licence texts of the crates compiled into one binary package."""

    def cargo(*args: str) -> str:
        command = ["cargo", *args, "--locked", "--manifest-path=rust/Cargo.toml"]
        return subprocess.check_output(command, encoding="utf-8")  # noqa: S603

    tree = cargo("tree", *binary, "--edges=normal,no-proc-macro", "--prefix=none")
    linked = {" ".join(line.split()[:2]) for line in tree.splitlines()}
    metadata = json.loads(cargo("metadata", "--format-version=1", "--all-features"))
    users: dict[str, list[str]] = {}
    for crate in metadata["packages"]:
        name = f"{crate['name']} v{crate['version']}"
        if name not in linked or crate["source"] is None:  # our own have no source
            continue
        files = [
            path
            for path in sorted(Path(crate["manifest_path"]).parent.iterdir())
            if re.match("licen[cs]e|copying|copyright", path.name, re.IGNORECASE)
        ]
        # Where a crate offers MIT among others, MIT is taken.
        if any("mit" in path.name.lower() for path in files):
            others = re.compile("apache|zlib|copying", re.IGNORECASE)
            files = [path for path in files if not others.search(path.name)]
        texts = [path.read_text(encoding="utf-8", errors="replace") for path in files]
        for text in texts or [f"{crate['license']}, {crate['repository']}"]:
            users.setdefault(text.strip(), []).append(name)
    rule = "=" * 72
    sections = [f"{', '.join(names)}\n\n{text}" for text, names in users.items()]
    sections = [f"{NOTICES}:", standard_library(), *sections]
    return "".join(f"\n{rule}\n{section}\n" for section in sections)


def check_wheel() -> None:
    """Check the built wheel's authoritative ABI tags and native extension."""
    platform = os.environ["WHEEL_PLATFORM"]
    suffix = ".pyd" if platform.startswith("win") else ".so"
    python = os.environ["BUILD_PYTHON"]
    abis = {
        "3.11": ("cp311", "abi3"),
        "3.14t": ("cp314", "cp314t"),
        "3.15t": ("cp315", "abi3.abi3t"),
    }
    interpreter, abi = abis[python]
    version = os.environ["EXPECTED_VERSION"]
    expected = f"udlex-{version}-{interpreter}-{abi}-{platform}.whl"
    wheels = list(Path("dist").glob("*.whl"))
    if len(wheels) != 1 or wheels[0].name != expected:
        sys.exit(f"expected {expected}, found {wheels}")
    expected_tags = {f"{interpreter}-{item}-{platform}" for item in abi.split(".")}
    with zipfile.ZipFile(wheels[0]) as wheel:
        names = wheel.namelist()
        wheel_metadata = f"udlex-{version}.dist-info/WHEEL"
        if names.count(wheel_metadata) != 1:
            sys.exit("expected one WHEEL metadata file")
        metadata = wheel.read(wheel_metadata).decode("utf-8")
        tags = {line[5:] for line in metadata.splitlines() if line.startswith("Tag: ")}
        extensions = [name for name in names if name.endswith(suffix)]
        if tags != expected_tags or len(extensions) != 1:
            sys.exit(f"incompatible wheel tags or native extension in {expected}")
        licence = wheel.read(f"udlex-{version}.dist-info/licenses/LICENSE")
        if not all(
            text in licence for text in (NOTICES.encode(), b"Rust Standard Library")
        ):
            sys.exit("wheel lacks the licences of the crates compiled into it")
        extension = wheel.read(extensions[0])
        build_paths = (b"/Users/", b"/home/runner/", b"/root/.cargo/", b"runneradmin")
        if any(path in extension for path in build_paths):
            sys.exit("wheel extension exposes build paths")
        if any(
            b"file://" in wheel.read(name)
            for name in names
            if name.startswith(f"udlex-{version}.dist-info/sboms/")
        ):
            sys.exit("wheel SBOM exposes local file paths")
    # Windows has no abi3t in the file name: the extension is _udlex.pyd there.
    if python == "3.15t" and not re.fullmatch(
        r"udlex/_udlex(?:\.abi3t(?:-[A-Za-z0-9_-]+)?\.so|\.pyd)", extensions[0]
    ):
        sys.exit("free-threaded wheel lacks an abi3t extension")


GNU_LIBS = "-lgcc_s -lutil -lrt -lpthread -lm -ldl -lc"
APPLE_LIBS = "-liconv -lSystem -lc -lm"
# Platform: summary, shared suffix, static flags from --print=native-static-libs.
NATIVE = {
    "linux-x86_64": ("Linux x86-64, glibc 2.28 or later", "so", GNU_LIBS),
    "linux-aarch64": ("Linux aarch64, glibc 2.28 or later", "so", GNU_LIBS),
    "macos-arm64": ("macOS arm64 (11.0 or later)", "dylib", APPLE_LIBS),
    "macos-x86_64": ("macOS x86_64 (10.12 or later)", "dylib", APPLE_LIBS),
}


def pack_native(platform: str, built: Path) -> None:
    """Pack the C library of one platform as a byte-reproducible archive."""
    summary, shared, static = NATIVE[platform]
    library = f"libudlex_capi.{shared}"
    version = os.environ["EXPECTED_VERSION"]
    name = f"udlex-native-{version}-{platform}"
    linking = (
        f"{summary}. Include include/udlex.h.\n"
        'Shared link: -L. -ludlex_capi -Wl,-rpath,"$PWD"\n'
        f"At run time the program looks for {library} in the -rpath directory.\n"
        f"Static link: libudlex_capi.a {static}\n"
        "Beside another Rust static library only the shared link works.\n"
    ).encode()
    licence = Path("LICENSE").read_bytes() + notices("-p", "udlex-capi").encode()
    members = [
        ("LICENSE", licence, 0o644),
        ("LINKING.txt", linking, 0o644),
        ("include/udlex.h", Path("rust/capi/include/udlex.h").read_bytes(), 0o644),
        ("libudlex_capi.a", (built / "libudlex_capi.a").read_bytes(), 0o644),
        (library, (built / library).read_bytes(), 0o755),
    ]
    # Never dist/: locally it may hold dictionary builds.
    Path("dist-native").mkdir(exist_ok=True)
    with (
        Path("dist-native", f"{name}.tar.gz").open("wb") as raw,
        gzip.GzipFile(filename="", mode="wb", fileobj=raw, mtime=0) as packed,
        tarfile.open(fileobj=packed, mode="w", format=tarfile.USTAR_FORMAT) as tar,
    ):
        for directory in (name, f"{name}/include"):
            entry = tarfile.TarInfo(directory)
            entry.type, entry.mode = tarfile.DIRTYPE, 0o755
            tar.addfile(entry)
        for path, data, mode in sorted(members):
            entry = tarfile.TarInfo(f"{name}/{path}")
            entry.size, entry.mode = len(data), mode
            tar.addfile(entry, io.BytesIO(data))


def main() -> None:
    """Run one release check."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "step",
        choices=("prepare", "tag", "dictionary-wheel", "notices", "wheel", "native"),
    )
    parser.add_argument("tag", nargs="?")
    parser.add_argument("built", nargs="?", type=Path)
    args = parser.parse_args()
    if args.step == "prepare":
        prepare()
    elif args.step == "tag":
        if args.tag is None:
            parser.error("tag step requires a release tag")
        print(release_commit(args.tag))
    elif args.step == "dictionary-wheel":
        if args.tag is None:
            parser.error("dictionary-wheel step requires a release tag")
        print(dictionary_wheel(args.tag, os.environ["RELEASE_PROJECT"]))
    elif args.step == "notices":
        text = notices("-p", "udlex-rs", "--features", "python")
        sys.stdout.buffer.write(text.encode())
    elif args.step == "native":
        if args.tag not in NATIVE or args.built is None:
            parser.error("native step requires a platform and the build directory")
        pack_native(args.tag, args.built)
    else:
        check_wheel()


if __name__ == "__main__":
    main()
