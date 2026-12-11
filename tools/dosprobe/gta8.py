#!/usr/bin/env python3
"""Read GTA8.EXE's data object and inspect its state in a guest RAM dump.

The owner's own GTADOS/GTA8.EXE is read at run time; nothing of it is kept.
Only the DOS/4GW LE executable's data object (object 2, loaded at 0x130000) is
read; the code object is never loaded. Addresses here are those data-object load
addresses, with the fixups applied.

    gta8.py krishna DUMP...       the Hare Krishna counters in RAM dumps
    gta8.py peds [--raw] DUMP...  every ped in use: AI type, mode, place; the score
    gta8.py cars [--all] DUMP...  every car record in use: model, place, heading; the wanted level
    gta8.py pedscore LABEL EARLY TYPES AFTER  one ped_score_<type> run (ped_score.sh)

At run time DOS/4GW moves the data object up by DATA_DELTA and pages it. A
dump from the probe's `memdump NAME 0 a00000` holds the page tables, so
`krishna` finds the page directory through a data page that never changes
(one of texts) and reads the addresses through it.

Payphone City, MIT.
"""

import argparse
import pathlib
import struct
import sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
from run import resolve_data_dir  # noqa: E402

DATA_DELTA = 0x1006E000
TEXT_PAGE = 0x13F000  # a page of texts, the same in RAM as in the file

# The Krishna line (M6B_PROBES.md, special ped groups).
PEDS, PED_SIZE, PED_COUNT = 0x3971C4, 0xE8, 200
GROUPS = 0x3971C0  # groups alive
SPAWNED = 0x3BA424  # ambient peds spawned; the 100th starts a group
PLAYER = 0x3BA568  # score i32; multiplier u16 at +4
KRISHNA_TYPES = {21: "leader", 22: "follower", 42: "leaderless"}

# The cars (M6B_PROBES.md, police spawning P0): 225 records of 0x295 bytes, in
# the order the mission declares them, the fleet's after. A table at CAR_TABLE
# (12 bytes an entry: pointer, 0, flags) points at each. The fields are not
# aligned. Positions are i32, a block being 1 << 22.
CARS, CAR_SIZE, CAR_COUNT = 0x144168, 0x295, 225
CAR_TABLE = 0x1C9D4C
CAR_MODEL = 0x22  # u16
CAR_X, CAR_Y = 0x23C, 0x240  # the car's centre; +0xc/+0x10 keep where it started
CAR_ANGLE = 0x74  # i16, 0 south, 256 east, 512 north, 768 west
WANTED = 0x1871F4  # the wanted level, 0..4


def find_exe(data: str | None) -> pathlib.Path:
    root = resolve_data_dir(data)
    dos = next((p for p in root.iterdir() if p.name.upper() == "GTADOS"), None)
    exe = dos and next((p for p in dos.iterdir() if p.name.upper() == "GTA8.EXE"), None)
    if exe is None:
        raise SystemExit(f"no GTADOS/GTA8.EXE in {root}")
    return exe


def load_data(path: pathlib.Path) -> tuple[int, bytearray]:
    """The data object's image (object 2), fixed up: (base, bytearray)."""
    with path.open("rb") as f:
        # Locate the LE header after the DOS/4GW stub without reading code pages.
        off = 0x30000
        le = -1
        while le < 0:
            f.seek(off)
            chunk = f.read(0x10000)
            if len(chunk) < 4:
                raise SystemExit(f"no LE header found in {path}")
            idx = chunk.find(b"LE\x00\x00")
            if idx >= 0:
                le = off + idx
            else:
                off += len(chunk) - 3
        f.seek(0)
        stub = f.read(le)
        host = next(
            j for j in range(le - 0x40, -1, -1)
            if stub[j:j + 2] == b"MZ" and struct.unpack_from("<I", stub, j + 0x3C)[0] + j == le
        )
        f.seek(le)
        hdr = f.read(0xC4)
        u = lambda o: struct.unpack_from("<I", hdr, o)[0]  # noqa: E731
        page, npages, last = u(0x28), u(0x14), u(0x2C)
        data_pages = u(0x80) + host
        f.seek(le + u(0x40))
        objs = [struct.unpack("<6I", f.read(24)) for _ in range(u(0x44))]
        vsize, base, _flags, first, count, _ = objs[1]
        img = bytearray(vsize + page)
        for p in range(count):
            pg = first + p
            n = page if pg != npages else last
            f.seek(data_pages + (pg - 1) * page)
            img[p * page:p * page + n] = f.read(n)
        f.seek(le + u(0x68))
        fp = struct.unpack(f"<{npages + 1}I", f.read(4 * (npages + 1)))
        rec_base = le + u(0x6C)
        for p in range(count):
            start, end = fp[first + p - 1], fp[first + p]
            if start == end:
                continue
            f.seek(rec_base + start)
            rec = f.read(end - start)
            o = 0
            while o < len(rec):
                src, flg = rec[o], rec[o + 1]
                o += 2
                if src & 0x20:
                    cnt = rec[o]
                    o += 1
                else:
                    srcoff = struct.unpack_from("<h", rec, o)[0]
                    o += 2
                if flg & 0x40:
                    tobj = struct.unpack_from("<H", rec, o)[0]
                    o += 2
                else:
                    tobj = rec[o]
                    o += 1
                if src & 0xF == 2:
                    toff = 0
                elif flg & 0x10:
                    toff = struct.unpack_from("<I", rec, o)[0]
                    o += 4
                else:
                    toff = struct.unpack_from("<H", rec, o)[0]
                    o += 2
                if src & 0x20:
                    offs = [struct.unpack_from("<h", rec, o + 2 * i)[0] for i in range(cnt)]
                    o += 2 * cnt
                else:
                    offs = [srcoff]
                if src & 0xF != 7:  # only 32-bit offsets matter here
                    continue
                target = objs[tobj - 1][1] + toff
                for so in offs:
                    a = p * page + so
                    if 0 <= a and a + 4 <= len(img):
                        img[a:a + 4] = struct.pack("<I", target)
    return base, img


class Ram:
    """A guest RAM dump, read at data-object addresses."""

    def __init__(self, dump: bytes, data_obj: tuple[int, bytearray]):
        self.ram = dump
        db, data = data_obj
        want = bytes(data[TEXT_PAGE - db:TEXT_PAGE - db + 0x1000])
        phys = dump.find(want)
        if phys < 0 or phys % 0x1000:
            raise SystemExit("the text page is not in this dump (dump from 0, at least 10 MB)")
        lin = TEXT_PAGE + DATA_DELTA
        self.dir = None
        for t in range(0, len(dump), 0x1000):
            pte = struct.unpack_from("<I", dump, t + ((lin >> 12) & 0x3FF) * 4)[0]
            if pte & 1 and pte & 0xFFFFF000 == phys:
                for d in range(0, len(dump), 0x1000):
                    pde = struct.unpack_from("<I", dump, d + (lin >> 22) * 4)[0]
                    if pde & 1 and pde & 0xFFFFF000 == t:
                        self.dir = d
                        break
            if self.dir is not None:
                break
        if self.dir is None:
            raise SystemExit("no page directory found")

    def read(self, addr: int, fmt: str = "<I"):
        size = struct.calcsize(fmt)
        if (addr & 0xFFF) + size > 0x1000:  # across a page: the pages need not be next to each other
            head = 0x1000 - (addr & 0xFFF)
            raw = self.read_bytes(addr, head) + self.read_bytes(addr + head, size - head)
            return struct.unpack(fmt, raw)[0]
        lin = addr + DATA_DELTA
        pde = struct.unpack_from("<I", self.ram, self.dir + (lin >> 22) * 4)[0]
        pte = struct.unpack_from("<I", self.ram, (pde & 0xFFFFF000) + ((lin >> 12) & 0x3FF) * 4)[0]
        return struct.unpack_from(fmt, self.ram, (pte & 0xFFFFF000) | (lin & 0xFFF))[0]

    def read_bytes(self, addr: int, n: int) -> bytes:
        lin = addr + DATA_DELTA
        pde = struct.unpack_from("<I", self.ram, self.dir + (lin >> 22) * 4)[0]
        pte = struct.unpack_from("<I", self.ram, (pde & 0xFFFFF000) + ((lin >> 12) & 0x3FF) * 4)[0]
        at = (pte & 0xFFFFF000) | (lin & 0xFFF)
        return self.ram[at:at + n]


def krishna(data_obj: tuple[int, bytearray], dumps):
    for path in dumps:
        r = Ram(pathlib.Path(path).read_bytes(), data_obj)
        line = []
        for i in range(PED_COUNT):
            p = PEDS + i * PED_SIZE
            if r.read(p + 0x17, "<h") == 0 or r.read(p + 0x62) not in KRISHNA_TYPES:
                continue
            line.append(
                (r.read(p + 0x80, "<b"), r.read(p, "<h"), KRISHNA_TYPES[r.read(p + 0x62)],
                 r.read(p + 0x66), r.read(p + 0x83) / 0x400000, r.read(p + 0x87) / 0x400000)
            )
        print(
            f"{pathlib.Path(path).name}: spawned {r.read(SPAWNED, '<h')}, groups {r.read(GROUPS)}, "
            f"score {r.read(PLAYER)} (x{r.read(PLAYER + 4, '<H')}), krishnas {len(line)}"
        )
        for gi, pid, what, mode, x, y in sorted(line):
            print(f"    #{gi} ped {pid} {what}, mode {mode}, at block ({x:.2f}, {y:.2f})")


def peds(data_obj: tuple[int, bytearray], dumps, raw: bool):
    """Every ped record in use: its AI type (+0x62) and mode (+0x66), its
    remap (+0x58), its weapon (+0x59, PED_WEAPON's number), where it is (+0x83, +0x87, +0x8b: x, y and height, the
    height counted down from the map's top), and the score. With `raw`, each
    record's bytes too, to find fields not yet named (docs/M6B_PROBES.md,
    PED declarations)."""
    for path in dumps:
        r = Ram(pathlib.Path(path).read_bytes(), data_obj)
        print(
            f"{pathlib.Path(path).name}: score {r.read(PLAYER)} (x{r.read(PLAYER + 4, '<H')}), "
            f"spawned {r.read(SPAWNED, '<h')}"
        )
        for i in range(PED_COUNT):
            p = PEDS + i * PED_SIZE
            if r.read(p + 0x17, "<h") == 0:
                continue
            x, y = r.read(p + 0x83) / 0x400000, r.read(p + 0x87) / 0x400000
            z = r.read(p + 0x8b) / 0x400000 * 64
            print(
                f"    slot {i:3} ped {r.read(p, '<h'):5} type {r.read(p + 0x62, '<B'):3} "
                f"mode {r.read(p + 0x66, '<B'):3} remap {r.read(p + 0x58, '<B'):3} "
                f"weapon {r.read(p + 0x59, '<B')} "
                f"at block ({x:7.2f}, {y:7.2f}), z {z:5.1f} px"
            )
            if raw:
                rec = bytes(r.read(p + k, "<B") for k in range(PED_SIZE))
                for k in range(0, PED_SIZE, 16):
                    print(f"        +{k:02x}: {rec[k:k + 16].hex(' ')}")


def cars(data_obj: tuple[int, bytearray], dumps, show_all: bool):
    """Every car record in use: its model (+0x22), where it is (+0x23c, +0x240,
    blocks) and its heading (+0x74). A record not in use keeps a stale model and
    a position of 1.0. With `all`, every slot. The wanted level too."""
    for path in dumps:
        r = Ram(pathlib.Path(path).read_bytes(), data_obj)
        print(f"{pathlib.Path(path).name}: wanted level {r.read(WANTED, '<B')}")
        for i in range(CAR_COUNT):
            c = CARS + i * CAR_SIZE
            x, y = r.read(c + CAR_X, "<i") / (1 << 22), r.read(c + CAR_Y, "<i") / (1 << 22)
            if not show_all and (x, y) == (1.0, 1.0):
                continue
            flags = r.read(CAR_TABLE + 12 * i + 8)
            print(
                f"    slot {i:3} model {r.read(c + CAR_MODEL, '<H'):3} "
                f"at block ({x:8.3f}, {y:8.3f}), angle {r.read(c + CAR_ANGLE, '<h'):4}, "
                f"table flags {flags:#010x}"
            )


def pedscore(data_obj: tuple[int, bytearray], label: str, early: str, types: str, after: str):
    """One line for a `ped_score_<type>` run: the three peds wearing remap
    147 (record +0x58, the remap a declaration or PED_ON gives) near block
    (130.5, 129.5) in `early`, their AI type and mode in `types`, what is
    left of them in `after`, and the score each dump holds."""
    dumps = [Ram(pathlib.Path(p).read_bytes(), data_obj) for p in (early, types, after)]
    r0 = dumps[0]
    group = []
    for i in range(PED_COUNT):
        p = PEDS + i * PED_SIZE
        if r0.read(p + 0x17, "<h") == 0 or r0.read(p + 0x58, "<B") != 147:
            continue
        x, y = r0.read(p + 0x83) / 0x400000, r0.read(p + 0x87) / 0x400000
        if abs(x - 130.5) < 1.5 and abs(y - 129.5) < 1.0:
            group.append((i, r0.read(p, "<h")))

    def state(r: Ram, slot: int, pid: int) -> str:
        p = PEDS + slot * PED_SIZE
        if r.read(p + 0x17, "<h") == 0 or r.read(p, "<h") != pid:
            return "gone"
        x, y = r.read(p + 0x83) / 0x400000, r.read(p + 0x87) / 0x400000
        return f"t{r.read(p + 0x62, '<B')}/m{r.read(p + 0x66, '<B')}/u{r.read(p + 0x17, '<h')}@({x:.1f},{y:.1f})"

    scores = [r.read(PLAYER) for r in dumps]
    dead = sum(state(dumps[2], s, i) == "gone" or "/m23/" in state(dumps[2], s, i) for s, i in group)
    print(
        f"{label:>6}: group {len(group)} | early {' '.join(state(dumps[0], s, i) for s, i in group)}"
        f" | types {' '.join(state(dumps[1], s, i) for s, i in group)}"
        f" | after {' '.join(state(dumps[2], s, i) for s, i in group)}"
        f" | score {scores[0]} {scores[1]} {scores[2]} (x{dumps[2].read(PLAYER + 4, '<H')})"
        f" award {scores[2] - scores[1]}, {dead} of the group dead (mode 23 or gone)"
    )


# The `change_block` overlay's marked blocks: their face bytes (W E N S lid),
# and CHANGE_TYPE's third after its edit (N := 9).
MARKED_FACES = {
    "CHANGE_BLOCK 48": [bytes([11, 13, 17, 19, 1])],
    "CHANGE_BLOCK 0x20030": [bytes([21, 23, 27, 29, 7])],
    "CHANGE_TYPE N := 9": [bytes([31, 33, 37, 39, 7]), bytes([31, 33, 9, 39, 7])],
}


def blocks(dumps) -> None:
    """Every 8-byte block record (u16 type, u8 extra byte, faces W E N S lid)
    in each dump with one of the `change_block` overlay's marked face sets:
    the file's own record, and the copy an edit makes (change_block.probe).
    Searched in the raw dump, so nothing about GTA8's map layout is assumed."""
    for path in dumps:
        dump = pathlib.Path(path).read_bytes()
        print(pathlib.Path(path).name)
        for name, patterns in MARKED_FACES.items():
            hits = []
            for faces in patterns:
                at = dump.find(faces)
                while at >= 3:
                    kind, ext = struct.unpack_from("<HB", dump, at - 3)
                    hits.append(f"@{at - 3:#x} type {kind:#06x} ext {ext:#04x} "
                                f"faces {list(dump[at:at + 5])}")
                    at = dump.find(faces, at + 1)
            print(f"  {name}: " + ("; ".join(hits) or "none"))


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--data", help="Game folder (default: PPC_DATA or ppc.local.toml)")
    sub = ap.add_subparsers(dest="cmd", required=True)
    sub.add_parser("krishna").add_argument("dump", nargs="+")
    p = sub.add_parser("peds")
    p.add_argument("--raw", action="store_true", help="also print each record's bytes")
    p.add_argument("dump", nargs="+")
    sub.add_parser("blocks").add_argument("dump", nargs="+")
    p = sub.add_parser("cars")
    p.add_argument("--all", action="store_true", help="also the slots not in use")
    p.add_argument("dump", nargs="+")
    p = sub.add_parser("pedscore")
    for name in ("label", "early", "types", "after"):
        p.add_argument(name)
    args = ap.parse_args()
    if args.cmd == "blocks":
        blocks(args.dump)
        return 0
    data_obj = load_data(find_exe(args.data))
    if args.cmd == "peds":
        peds(data_obj, args.dump, args.raw)
    elif args.cmd == "cars":
        cars(data_obj, args.dump, args.all)
    elif args.cmd == "pedscore":
        pedscore(data_obj, args.label, args.early, args.types, args.after)
    else:
        krishna(data_obj, args.dump)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
