#!/usr/bin/env python3
"""tty forensics: replay a `script` capture and reconcile it against the
emission ledger.

The composer-band garble family (2026-01-01) is only decidable with three
witnesses: the bytes the terminal received (scripts/start.sh's capture),
the bytes the app thinks it wrote (Ctrl+L's emission dump), and the
screen (a screenshot). This tool runs the two byte-side knives:

  ledger-diff  the ledger-vs-wire diff. Identical = the books balance and
               any screen damage is terminal-side; a divergence names the
               second pen at its exact byte.

  replay       a standard-VT grid replay of the capture (CUP/SGR/ED/EL/
               IL/DL/SU/SD, CR/LF/BS/TAB, wide = EAW W/F). Print rows and
               compare against the screenshot by eye or text.

Usage:
  python3 scripts/tty_forensics.py ledger-diff <capture.log> <emission.bin>
  python3 scripts/tty_forensics.py replay <capture.log> [rows] [cols] [until]

  rows   comma-separated 1-based rows to print (default: 45-58)
  cols   terminal width (default: 211)
  until  replay only the first N bytes (pin the moment by a status-line
         string's offset, e.g. `grep -abo '42s - 37.7k' capture.log`)

Replay parser notes (each cost a false verdict once):
  - private-prefix CSI (`ESC[>5u`) must be swallowed whole;
  - a stream truncated mid-CSI must not paint the tail as text.
"""

import re
import sys
import unicodedata


def ledger_diff(cap_path: str, em_path: str) -> int:
    em = open(em_path, "rb").read()
    cap = open(cap_path, "rb").read()
    print(f"ledger {len(em)} bytes; wire {len(cap)} bytes")

    # Align: the ring starts at the renderer's first write (the prologue's
    # mode sets precede it on the wire and are outside the ledger's scope).
    off = cap.find(em[:60])
    if off < 0:
        print("ALIGN FAIL: the ledger's head is not on the wire at all")
        return 2
    print(f"aligned: ledger byte 0 = wire byte {off}")

    n = len(em)
    seg = cap[off : off + n]
    i = 0
    while i < n and i < len(seg) and em[i] == seg[i]:
        i += 1
    if i >= n or i >= len(seg):
        print(f"VERDICT: books balance — identical through all {n} ledger bytes")
        extra = len(cap) - off - n
        if extra > 0:
            print(f"({extra} wire bytes after the ledger was cut — the dump's own tail, expected)")
        return 0
    print(f"VERDICT: DIVERGENT at ledger byte {i}")
    print(f"  ledger: {em[max(0, i - 40):i + 30]!r}")
    print(f"  wire  : {seg[max(0, i - 40):i + 30]!r}")
    print("  (bytes on the wire outside the ledger = a second pen; bytes in")
    print("   the ledger but not the wire = a lost write)")
    return 1


CSI = re.compile(rb"\x1b\[([0-9;?<>=]*)([ -/]*)([@-~])")
OSC = re.compile(rb"\x1b\][^\x07\x1b]*(\x07|\x1b\\)")
ESC_OTHER = re.compile(rb"\x1b([()#][0-9A-Za-z]|[0-9A-Za-z=><])")


def replay(path: str, rows_sel, cols: int, until) -> int:
    data = open(path, "rb").read()
    if until:
        data = data[:until]
    rows_n = 70
    grid = [[" "] * cols for _ in range(rows_n)]
    cur = [0, 0]

    def cw(ch):
        return 2 if unicodedata.east_asian_width(ch) in ("W", "F") else 1

    def clear(r, c):
        if 0 <= r < rows_n and 0 <= c < cols:
            grid[r][c] = " "

    def handle(params, final):
        p = [int(x) for x in params.split(";") if x.isdigit()] if params and not params.startswith(("?", ">", "=")) else []

        def g(i, d=1):
            return p[i] if len(p) > i and p[i] != 0 else d

        if final in "Hf":
            cur[0], cur[1] = g(0, 1) - 1, g(1, 1) - 1
        elif final == "A":
            cur[0] = max(0, cur[0] - g(0))
        elif final == "B":
            cur[0] += g(0)
        elif final == "C":
            cur[1] += g(0)
        elif final == "D":
            cur[1] = max(0, cur[1] - g(0))
        elif final == "G":
            cur[1] = g(0) - 1
        elif final == "d":
            cur[0] = g(0) - 1
        elif final == "J":
            mode = p[0] if p else 0
            if mode in (2, 3):
                for r in range(rows_n):
                    for c in range(cols):
                        grid[r][c] = " "
            elif mode == 0:
                for c in range(cur[1], cols):
                    clear(cur[0], c)
                for r in range(cur[0] + 1, rows_n):
                    for c in range(cols):
                        grid[r][c] = " "
            else:
                for r in range(0, cur[0]):
                    for c in range(cols):
                        grid[r][c] = " "
                for c in range(0, cur[1] + 1):
                    clear(cur[0], c)
        elif final == "K":
            mode = p[0] if p else 0
            rng = range(cur[1], cols) if mode == 0 else range(0, cur[1] + 1) if mode == 1 else range(cols)
            for c in rng:
                clear(cur[0], c)
        elif final == "L":
            for _ in range(g(0)):
                grid.insert(cur[0], [" "] * cols)
                grid.pop()
        elif final == "M":
            for _ in range(g(0)):
                grid.pop(cur[0])
                grid.append([" "] * cols)
        elif final == "S":
            for _ in range(g(0)):
                grid.pop(0)
                grid.append([" "] * cols)
        elif final == "T":
            for _ in range(g(0)):
                grid.pop()
                grid.insert(0, [" "] * cols)
        elif final == "X":
            for i in range(g(0)):
                clear(cur[0], cur[1] + i)
        elif final == "P":
            row = grid[cur[0]]
            del row[cur[1] : cur[1] + g(0)]
            row.extend([" "] * g(0))
        elif final == "@":
            row = grid[cur[0]]
            for _ in range(g(0)):
                row.insert(cur[1], " ")
                del row[-1]

    k, n = 0, len(data)
    while k < n:
        b = data[k]
        if b == 0x1B:
            m = CSI.match(data, k)
            if m:
                handle(m.group(1).decode(), m.group(3).decode())
                k = m.end()
                continue
            m = OSC.match(data, k)
            if m:
                k = m.end()
                continue
            m = ESC_OTHER.match(data, k)
            if m:
                k = m.end()
                continue
            if data[k + 1 : k + 2] == b"[":
                # Broken or truncated CSI (a capture cut mid-sequence, or a
                # torn write): swallow the param tail and its final byte so
                # it never paints as text — the `[3` false-garble.
                j = k + 2
                while j < n and data[j] in b"0123456789;?<>=":
                    j += 1
                k = j + 1 if j < n else n
                continue
            k += 1  # lone ESC
            continue
        if b == 0x0D:
            cur[1] = 0
        elif b == 0x0A:
            cur[0] += 1
            if cur[0] >= rows_n:
                cur[0] = rows_n - 1
                grid.pop(0)
                grid.append([" "] * cols)
        elif b == 0x08:
            cur[1] = max(0, cur[1] - 1)
        elif b == 0x09:
            cur[1] = min(cols - 1, (cur[1] // 8 + 1) * 8)
        elif b >= 0x20 and b != 0x7F:
            ln = 4 if b >= 0xF0 else 3 if b >= 0xE0 else 2 if b >= 0xC0 else 1
            ch = data[k : k + ln].decode("utf-8", errors="replace")
            k += ln - 1
            w = cw(ch)
            if 0 <= cur[0] < rows_n and 0 <= cur[1] < cols:
                grid[cur[0]][cur[1]] = ch
            if w == 2 and 0 <= cur[1] + 1 < cols:
                grid[cur[0]][cur[1] + 1] = ""
            cur[1] += w
            if cur[1] >= cols:
                cur[1] = 0
                cur[0] += 1
                if cur[0] >= rows_n:
                    cur[0] = rows_n - 1
                    grid.pop(0)
                    grid.append([" "] * cols)
        k += 1

    for r in rows_sel:
        if 0 <= r - 1 < rows_n:
            print(f"{r:3d}|" + "".join(grid[r - 1]).rstrip())
    return 0


def main() -> int:
    if len(sys.argv) < 2:
        print(__doc__)
        return 2
    cmd = sys.argv[1]
    if cmd == "ledger-diff" and len(sys.argv) == 4:
        return ledger_diff(sys.argv[2], sys.argv[3])
    if cmd == "replay" and len(sys.argv) >= 3:
        rows = [int(x) for x in sys.argv[3].split(",")] if len(sys.argv) > 3 else list(range(45, 59))
        cols = int(sys.argv[4]) if len(sys.argv) > 4 else 211
        until = int(sys.argv[5]) if len(sys.argv) > 5 else None
        return replay(sys.argv[2], rows, cols, until)
    print(__doc__)
    return 2


if __name__ == "__main__":
    sys.exit(main())
