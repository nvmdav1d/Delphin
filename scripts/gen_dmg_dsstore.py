#!/usr/bin/env python3
"""Generate a macOS Finder .DS_Store for a DMG with drag-to-Applications layout."""

import os
import plistlib
import struct
import sys


def make_alias_v2(vol_name: str, rel_parts: list[str], target_path: str) -> bytes:
    """Build a minimal macOS Alias v2 record for Finder icvp backgroundImageAlias."""
    st = os.stat(target_path)
    cnid = st.st_ino & 0xFFFFFFFF
    parent_st = os.stat(os.path.dirname(target_path))
    parent_cnid = parent_st.st_ino & 0xFFFFFFFF
    filename = rel_parts[-1]

    def pstr(s: str, max_len: int) -> bytes:
        b = s.encode("mac_roman", errors="replace")[:max_len]
        return bytes([len(b)]) + b.ljust(max_len, b"\x00")

    def tag(t: int, data: bytes) -> bytes:
        pad = b"\x00" if len(data) % 2 else b""
        return struct.pack(">HH", t, len(data)) + data + pad

    tags = bytearray()
    # Tag 0: parent directory name
    parent_name = rel_parts[-2] if len(rel_parts) >= 2 else vol_name
    tags += tag(0, parent_name.encode("utf-8"))
    # Tag 1: parent CNID
    tags += tag(1, struct.pack(">I", parent_cnid))
    # Tag 14: UTF-16BE filename
    u16_name = filename.encode("utf-16-be")
    tags += tag(14, struct.pack(">H", len(filename)) + u16_name)
    # Tag 15: UTF-16BE volume name
    u16_vol = vol_name.encode("utf-16-be")
    tags += tag(15, struct.pack(">H", len(vol_name)) + u16_vol)
    # Tag 18: POSIX path relative to volume root
    tags += tag(18, ("/" + "/".join(rel_parts)).encode("utf-8"))
    # Tag 19: POSIX volume mount path
    tags += tag(19, f"/Volumes/{vol_name}".encode("utf-8"))
    # End marker
    tags += struct.pack(">HH", 0xFFFF, 0)

    body = bytearray()
    body += struct.pack(">I", 0)  # appinfo
    body += struct.pack(">H", 0)  # total_len placeholder
    body += struct.pack(">H", 2)  # version = 2
    body += struct.pack(">H", 0)  # kind = file
    body += pstr(vol_name, 27)
    body += struct.pack(">I", 0)  # volume created
    body += b"H+"                 # filesystem type
    body += struct.pack(">H", 5)  # disk type (other)
    body += struct.pack(">I", parent_cnid)
    body += pstr(filename, 63)
    body += struct.pack(">I", cnid)
    body += struct.pack(">I", 0)  # file created
    body += b"\x00\x00\x00\x00" * 2  # type & creator
    body += struct.pack(">hh", -1, -1)  # nlvl_from, nlvl_to
    body += struct.pack(">I", 0)  # vol_attrs
    body += struct.pack(">H", 0)  # vol_fs_id
    body += b"\x00" * 10          # reserved
    body += tags

    struct.pack_into(">H", body, 4, len(body))
    return bytes(body)


def make_record(name: str, code: bytes, rtype: bytes, data: bytes) -> bytes:
    u16 = name.encode("utf-16-be")
    out = bytearray()
    out += struct.pack(">I", len(name))
    out += u16
    out += code
    out += rtype
    if rtype == b"blob":
        out += struct.pack(">I", len(data)) + data
    else:
        out += data
    return bytes(out)


def build_ds_store(mount_dir: str, vol_name: str = "Delphin") -> bytes:
    bg_path = os.path.join(mount_dir, ".background", "dmg-background.png")
    alias_bytes = make_alias_v2(vol_name, [".background", "dmg-background.png"], bg_path)

    bwsp = plistlib.dumps(
        {
            "ContainerShowSidebar": False,
            "ShowPathbar": False,
            "ShowSidebar": False,
            "ShowStatusBar": False,
            "ShowTabView": False,
            "ShowToolbar": False,
            "WindowBounds": "{{200, 140}, {660, 400}}",
        },
        fmt=plistlib.FMT_BINARY,
    )
    icvp = plistlib.dumps(
        {
            "arrangeBy": "none",
            "backgroundColorBlue": 1.0,
            "backgroundColorGreen": 1.0,
            "backgroundColorRed": 1.0,
            "backgroundImageAlias": alias_bytes,
            "backgroundType": 2,
            "gridOffsetX": 0.0,
            "gridOffsetY": 0.0,
            "gridSpacing": 100.0,
            "iconSize": 108.0,
            "labelOnBottom": True,
            "showIconPreview": True,
            "showItemInfo": False,
            "textSize": 13.0,
            "viewOptionsVersion": 1,
        },
        fmt=plistlib.FMT_BINARY,
    )

    records = [
        (".", b"bwsp", b"blob", bwsp),
        (".", b"icvp", b"blob", icvp),
        (".", b"vSrn", b"long", struct.pack(">i", 1)),
        ("Applications", b"Iloc", b"blob", struct.pack(">II4sI", 485, 195, b"\xff\xff\xff\xff", 0)),
        ("Delphin.app", b"Iloc", b"blob", struct.pack(">II4sI", 175, 195, b"\xff\xff\xff\xff", 0)),
    ]
    records.sort(key=lambda r: (r[0].lower(), r[1]))

    leaf = bytearray()
    leaf += struct.pack(">II", 0, len(records))
    for name, code, rtype, data in records:
        leaf += make_record(name, code, rtype, data)

    # B-tree header (DSDB): root=block 1, levels=0, num_records, num_nodes=1, page_size=4096
    dsdb = struct.pack(">IIIII", 1, 0, len(records), 1, 4096)

    # Buddy allocator layout:
    # Block 0 (offset 0x1000, size 2048 -> log2=11): allocator metadata
    # Block 1 (offset 0x2000, size 4096 -> log2=12): B-tree leaf node
    # Block 2 (offset 0x3000, size 64   -> log2=6):  DSDB header
    def blk_addr(off: int, log2_sz: int) -> int:
        return (off & ~0x1F) | (log2_sz & 0x1F)

    off0, sz0_log = 0x1000, 11
    off1, sz1_log = 0x2000, 12
    off2, sz2_log = 0x3000, 6
    total_size = 0x4000

    # Allocator metadata block (block 0)
    meta = bytearray()
    meta += struct.pack(">II", 3, 0)  # num_blocks=3, unknown=0
    meta += struct.pack(">III", blk_addr(off0, sz0_log), blk_addr(off1, sz1_log), blk_addr(off2, sz2_log))
    meta += b"\x00" * (4 * (256 - 3))  # pad offset table to 256 entries
    # TOC: 1 entry ("DSDB" -> block 2)
    meta += struct.pack(">I", 1)
    meta += struct.pack(">B", 4) + b"DSDB" + struct.pack(">I", 2)
    # Free lists (32 buckets, all empty except unused tail)
    for _ in range(32):
        meta += struct.pack(">I", 0)

    buf = bytearray(total_size + 4)
    # File header: magic \x00\x00\x00\x01 + "Bud1" + root_off + root_size + root_off + 16 zero bytes
    buf[0:4] = b"\x00\x00\x00\x01"
    buf[4:8] = b"Bud1"
    struct.pack_into(">III", buf, 8, off0, 1 << sz0_log, off0)

    # Write blocks (all offsets shifted by +4 in Bud1)
    buf[4 + off0 : 4 + off0 + len(meta)] = meta
    buf[4 + off1 : 4 + off1 + len(leaf)] = leaf
    buf[4 + off2 : 4 + off2 + len(dsdb)] = dsdb
    return bytes(buf)


def main() -> None:
    if len(sys.argv) != 3:
        raise SystemExit(f"usage: {sys.argv[0]} <out-.DS_Store> <mount-dir>")
    out_path, mount_dir = sys.argv[1], sys.argv[2]
    data = build_ds_store(mount_dir)
    with open(out_path, "wb") as f:
        f.write(data)


if __name__ == "__main__":
    main()
