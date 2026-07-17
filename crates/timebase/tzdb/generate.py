#!/usr/bin/env python3
"""Generate deterministic embedded transition packs from pinned IANA tzdata archives."""

from __future__ import annotations

import hashlib
import os
import pathlib
import shutil
import struct
import subprocess
import tarfile
import tempfile

ROOT = pathlib.Path(__file__).resolve().parent
VALID_FROM = -2_208_988_800  # 1900-01-01T00:00:00Z
VALID_UNTIL = 4_133_980_800  # 2101-01-01T00:00:00Z
RELEASES = {
    "2024a": "0d0434459acbd2059a7a8da1f3304a84a86591f6ed69c6248fffa502b6edffe3",
    "2026a": "77b541725937bb53bd92bd484c0b43bec8545e2d3431ee01f04ef8f2203ba2b7",
}
SOURCE_FILES = (
    "africa",
    "antarctica",
    "asia",
    "australasia",
    "europe",
    "northamerica",
    "southamerica",
    "etcetera",
    "backward",
)
MAGIC = b"FSTZDB1\0"


def checked_archive(release: str, expected_digest: str) -> pathlib.Path:
    archive = ROOT / "sources" / f"tzdata{release}.tar.gz"
    digest = hashlib.sha256(archive.read_bytes()).hexdigest()
    if digest != expected_digest:
        raise RuntimeError(f"{archive} has SHA-256 {digest}, expected {expected_digest}")
    return archive


def extract_archive(archive: pathlib.Path, destination: pathlib.Path) -> None:
    with tarfile.open(archive, "r:gz") as source:
        for member in source.getmembers():
            target = (destination / member.name).resolve()
            if destination.resolve() not in target.parents and target != destination.resolve():
                raise RuntimeError(f"archive path escapes destination: {member.name}")
        source.extractall(destination, filter="data")


def compile_release(release: str, source: pathlib.Path, output: pathlib.Path) -> None:
    zic = os.environ.get("ZIC") or shutil.which("zic")
    if zic is None:
        raise RuntimeError("zic is required to regenerate embedded timezone data")
    command = [
        zic,
        "-b",
        "fat",
        "-r",
        f"@{VALID_FROM}/@{VALID_UNTIL}",
        "-d",
        str(output),
        *(str(source / name) for name in SOURCE_FILES),
    ]
    subprocess.run(command, check=True)
    (output / "+VERSION").write_text(f"{release}\n", encoding="ascii")


def tzif_block_size(counts: tuple[int, int, int, int, int, int], width: int) -> int:
    ttisgmtcnt, ttisstdcnt, leapcnt, timecnt, typecnt, charcnt = counts
    return (
        timecnt * width
        + timecnt
        + typecnt * 6
        + charcnt
        + leapcnt * (width + 4)
        + ttisstdcnt
        + ttisgmtcnt
    )


def parse_header(data: bytes, offset: int) -> tuple[bytes, tuple[int, int, int, int, int, int]]:
    if data[offset : offset + 4] != b"TZif" or len(data) < offset + 44:
        raise RuntimeError("invalid TZif header")
    version = data[offset + 4 : offset + 5]
    counts = struct.unpack_from(">6I", data, offset + 20)
    return version, counts


def parse_tzif(path: pathlib.Path) -> tuple[int, list[tuple[int, int]]]:
    data = path.read_bytes()
    version, counts = parse_header(data, 0)
    if version not in (b"2", b"3", b"4"):
        raise RuntimeError(f"{path} is not a 64-bit TZif file")
    second_header = 44 + tzif_block_size(counts, 4)
    _, counts = parse_header(data, second_header)
    _, _, _, timecnt, typecnt, _ = counts
    cursor = second_header + 44
    transition_times = struct.unpack_from(f">{timecnt}q", data, cursor)
    cursor += timecnt * 8
    transition_types = data[cursor : cursor + timecnt]
    cursor += timecnt
    local_types = [struct.unpack_from(">iBB", data, cursor + index * 6) for index in range(typecnt)]
    if not local_types:
        raise RuntimeError(f"{path} has no local time types")
    transitions: list[tuple[int, int]] = []
    for at, type_index in zip(transition_times, transition_types, strict=True):
        if type_index >= len(local_types):
            raise RuntimeError(f"{path} references missing local time type {type_index}")
        if VALID_FROM <= at < VALID_UNTIL:
            transitions.append((at, local_types[type_index][0]))
    return local_types[0][0], transitions


def resolved_alias(root: pathlib.Path, path: pathlib.Path) -> str:
    return path.resolve(strict=True).relative_to(root.resolve()).as_posix()


def build_pack(zoneinfo: pathlib.Path) -> bytes:
    entries = sorted(
        path for path in zoneinfo.rglob("*") if path.name != "+VERSION" and (path.is_file() or path.is_symlink())
    )
    result = bytearray(MAGIC)
    result.extend(struct.pack(">I", len(entries)))
    for path in entries:
        name = path.relative_to(zoneinfo).as_posix().encode("utf-8")
        if len(name) > 0xFFFF:
            raise RuntimeError(f"zone name is too long: {name!r}")
        result.extend(struct.pack(">H", len(name)))
        result.extend(name)
        if path.is_symlink():
            target = resolved_alias(zoneinfo, path).encode("utf-8")
            result.extend(b"\x01")
            result.extend(struct.pack(">H", len(target)))
            result.extend(target)
            continue
        initial_offset, transitions = parse_tzif(path)
        result.extend(b"\x00")
        result.extend(struct.pack(">iqqI", initial_offset, VALID_FROM, VALID_UNTIL, len(transitions)))
        for at, offset_after in transitions:
            result.extend(struct.pack(">qi", at, offset_after))
    return bytes(result)


def main() -> None:
    for release, expected_digest in RELEASES.items():
        archive = checked_archive(release, expected_digest)
        with tempfile.TemporaryDirectory(prefix=f"fare-tzdb-{release}-") as temporary:
            temporary_path = pathlib.Path(temporary)
            source = temporary_path / "source"
            output = temporary_path / "zoneinfo"
            source.mkdir()
            output.mkdir()
            extract_archive(archive, source)
            compile_release(release, source, output)
            pack = build_pack(output)
        destination = ROOT / f"tzdata{release}.bin"
        destination.write_bytes(pack)
        print(f"{destination.name}: {len(pack)} bytes, SHA-256 {hashlib.sha256(pack).hexdigest()}")


if __name__ == "__main__":
    main()
