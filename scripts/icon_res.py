"""Make the resource file that gives doppel.exe its icon, from an .ico file.

    python scripts/icon_res.py crates/doppel/assets/pel.ico crates/doppel/assets/pel.res

The .res is kept in the repository and handed to the linker by crates/doppel/build.rs, so a build needs no
resource compiler. Run this again only when the .ico changes.
"""
import struct
import sys

RT_ICON, RT_GROUP_ICON = 3, 14


def resource(kind, name, flags, data):
    # RESOURCEHEADER with numbered type and name, then the data; each resource starts on a 4-byte boundary.
    head = struct.pack("<HHHH", 0xFFFF, kind, 0xFFFF, name) + struct.pack("<IHHII", 0, flags, 0x0409, 0, 0)
    out = struct.pack("<II", len(data), 8 + len(head)) + head + data
    return out + b"\0" * (-len(out) % 4)


def main(ico, res):
    raw = open(ico, "rb").read()
    reserved, kind, count = struct.unpack_from("<HHH", raw, 0)
    assert (reserved, kind) == (0, 1) and count > 0, "not an .ico file"
    out = resource(0, 0, 0, b"")  # the empty resource every 32-bit .res begins with
    group = struct.pack("<HHH", 0, 1, count)
    for i in range(count):
        w, h, colours, _, planes, bits, size, at = struct.unpack_from("<BBBBHHII", raw, 6 + 16 * i)
        assert at + size <= len(raw), "an image lies outside the file"
        out += resource(RT_ICON, i + 1, 0x1010, raw[at:at + size])
        group += struct.pack("<BBBBHHIH", w, h, colours, 0, planes, bits, size, i + 1)
    out += resource(RT_GROUP_ICON, 1, 0x1030, group)
    open(res, "wb").write(out)
    print(f"{res}: {count} images, {len(out)} bytes")


if __name__ == "__main__":
    main(sys.argv[1], sys.argv[2])
