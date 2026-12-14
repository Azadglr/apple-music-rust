"""Repairs UTF-8 text that was decoded as CP1252 one or more times.

Peels the damage off in passes. Each pass walks the line, collects runs of mojibake
characters, and decodes the longest prefix of a run that is valid CP1252 bytes *and*
valid UTF-8. Anything that does not decode is left exactly as it is, so clean accented
words and symbols survive untouched.
"""

import pathlib
import sys

# Characters a UTF-8 byte stream turns into when it is read as CP1252.
ALPHABET = frozenset(
    chr(code)
    for code in (
        list(range(0x0080, 0x0100))
        + list(range(0x0152, 0x0162))
        + list(range(0x0178, 0x017F))
        + [0x0192, 0x02C6, 0x02DC]
        + list(range(0x2013, 0x2123))
    )
)


def markers(text: str) -> int:
    return text.count("\u00c3") + text.count("\u00c2")


def try_decode(run: str) -> str | None:
    fixed = None
    for codec in ("cp1252", "latin-1"):
        try:
            fixed = run.encode(codec).decode("utf-8")
            break
        except (UnicodeEncodeError, UnicodeDecodeError):
            continue
    if fixed is None:
        return None
    if len(fixed) >= len(run) or markers(fixed) >= markers(run):
        return None
    return fixed


def repair_line(line: str) -> str:
    for _ in range(6):
        out: list[str] = []
        index = 0
        changed = False
        while index < len(line):
            if line[index] not in ALPHABET:
                out.append(line[index])
                index += 1
                continue
            end = index
            while end < len(line) and line[end] in ALPHABET:
                end += 1
            run = line[index:end]
            length = len(run)
            while length >= 2:
                fixed = try_decode(run[:length])
                if fixed is not None:
                    out.append(fixed)
                    index += length
                    changed = True
                    break
                length -= 1
            else:
                out.append(run[0])
                index += 1
        line = "".join(out)
        if not changed:
            break
    return line


def main(roots: list[str]) -> None:
    changed = 0
    for root in roots:
        for path in pathlib.Path(root).rglob("*"):
            if path.suffix not in {".rs", ".md", ".toml"} or not path.is_file():
                continue
            try:
                text = path.read_text(encoding="utf-8")
            except (OSError, UnicodeDecodeError):
                continue
            lines = text.split("\n")
            fixed = [repair_line(line) for line in lines]
            if fixed == lines:
                continue
            path.write_text("\n".join(fixed), encoding="utf-8", newline="\n")
            changed += 1
            print(f"riparato {path}")
    print(f"{changed} file")


if __name__ == "__main__":
    main(sys.argv[1:] or ["crates", "docs"])
