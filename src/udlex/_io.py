"""Shared filesystem primitives: bounded, strict reads of control files."""

from __future__ import annotations

# From Python 3.15 on, it loads at its first use.
__lazy_modules__ = ["json"]

import json
import math
import os
import re
import stat
from contextlib import contextmanager
from typing import TYPE_CHECKING, TypeGuard

if TYPE_CHECKING:
    from collections.abc import Generator
    from pathlib import Path

_FILE_ATTRIBUTE_REPARSE_POINT = 0x400
_GENERATION_NAME = re.compile(r"^[A-Za-z0-9_-]{1,128}$", re.ASCII)
_SHA256 = re.compile(r"^[0-9a-f]{64}$", re.ASCII)


def is_sha256_hex(value: object) -> TypeGuard[str]:
    """Whether a value is a lowercase hex SHA-256 digest."""
    return isinstance(value, str) and _SHA256.fullmatch(value) is not None


def _unique_object(pairs: list[tuple[str, object]]) -> dict[str, object]:
    """Build a JSON object while rejecting recursively duplicated keys."""
    result: dict[str, object] = {}
    for key, value in pairs:
        if key in result:
            msg = f"duplicate JSON key {key!r}"
            raise ValueError(msg)
        result[key] = value
    return result


def _reject_constant(value: str) -> object:
    """Reject the non-standard NaN/Infinity spellings accepted by json.loads."""
    msg = f"non-finite JSON number {value}"
    raise ValueError(msg)


def _finite_float(value: str) -> float:
    """Reject a well-formed number such as ``1e400`` that decodes to infinity."""
    parsed = float(value)
    if not math.isfinite(parsed):
        msg = f"non-finite JSON number {value}"
        raise ValueError(msg)
    return parsed


def strict_json_loads(payload: str | bytes, source: object) -> object:
    """Decode unambiguous RFC 8259 JSON for control and integrity metadata."""
    try:
        return json.loads(
            payload,
            object_pairs_hook=_unique_object,
            parse_constant=_reject_constant,
            parse_float=_finite_float,
        )
    except (RecursionError, ValueError) as error:
        msg = f"{source}: invalid JSON: {error}"
        raise ValueError(msg) from None


def _is_reparse_point(value: os.stat_result) -> bool:
    """Whether a Windows stat result names a junction/symlink-like object."""
    return bool(getattr(value, "st_file_attributes", 0) & _FILE_ATTRIBUTE_REPARSE_POINT)


def _same_object(left: os.stat_result, right: os.stat_result) -> bool:
    """Compare two stat results without trusting a pathname after opening."""
    return left.st_dev == right.st_dev and left.st_ino == right.st_ino


@contextmanager
def _stable_descriptor(
    path: Path, max_bytes: int, description: str
) -> Generator[int, None, None]:
    """Open the regular file at a path, refusing links and in-place edits.

    Another file may be renamed over the path meanwhile, which is how ``current``
    and manifests are replaced: the opened one is complete either way.
    """
    if max_bytes < 0:
        msg = "max_bytes must be non-negative"
        raise ValueError(msg)
    before = os.lstat(path)
    if (
        not stat.S_ISREG(before.st_mode)
        or _is_reparse_point(before)
        or before.st_size > max_bytes
    ):
        msg = f"refusing unsafe or oversized {description}: {path}"
        raise OSError(msg)
    flags = (
        os.O_RDONLY
        | getattr(os, "O_BINARY", 0)
        | getattr(os, "O_CLOEXEC", 0)
        | getattr(os, "O_NOFOLLOW", 0)
    )
    descriptor = os.open(path, flags)
    try:
        opened = os.fstat(descriptor)
        # Windows has no O_NOFOLLOW, and there a link swapped in after the first
        # look leads to a file that was never at this path itself.
        at_path = _same_object(before, opened) or _same_object(opened, os.lstat(path))
        if (
            not stat.S_ISREG(opened.st_mode)
            or _is_reparse_point(opened)
            or not at_path
            or opened.st_size > max_bytes
        ):
            msg = f"refusing changed or unsafe {description}: {path}"
            raise OSError(msg)
        yield descriptor
        final = os.fstat(descriptor)
        if (opened.st_size, opened.st_mtime_ns) != (final.st_size, final.st_mtime_ns):
            msg = f"refusing changed {description}: {path}"
            raise OSError(msg)
    finally:
        os.close(descriptor)


def read_bounded_regular(
    path: Path,
    max_bytes: int,
    *,
    description: str = "file",
) -> bytes:
    """Read one bounded regular file through a verified no-follow descriptor."""
    payload = bytearray()
    with _stable_descriptor(path, max_bytes, description) as descriptor:
        while chunk := os.read(
            descriptor, min(1024 * 1024, max_bytes - len(payload) + 1)
        ):
            payload.extend(chunk)
            if len(payload) > max_bytes:
                msg = f"refusing oversized {description}: {path}"
                raise OSError(msg)
    return bytes(payload)


def valid_generation_name(value: object) -> TypeGuard[str]:
    """Whether ``value`` is a native immutable-generation identifier."""
    return isinstance(value, str) and _GENERATION_NAME.fullmatch(value) is not None
