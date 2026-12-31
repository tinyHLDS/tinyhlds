#!/usr/bin/env python3
"""Turns an old list of file checks into filecheck.toml.

Each line of the old list is: "path" hash "command" [BREAK|IGNORE]
Usage: scripts/filecheck_import.py old.ini > filecheck.toml
"""
import json
import re
import sys


def convert(line):
    """The [[check]] block of a line, None for a line without a check."""
    line = line.strip()
    if not line or line.startswith((";", "#", "//")):
        return None
    words = [a or b for a, b in re.findall(r'"([^"]*)"|([^\s"]+)', line)]
    if len(words) < 2:
        raise ValueError("no hash")
    path, digest = words[:2]
    command = words[2] if len(words) > 2 else ""
    flag = words[3].upper() if len(words) > 3 else ""
    if command.upper() in ("BREAK", "IGNORE") and not flag:
        command, flag = "", command.upper()
    if digest.upper() in ("MISSING", "UNKNOWN"):
        digest = digest.lower()
    block = ["[[check]]", f"file = {quoted(path)}", f"hash = {quoted(digest)}"]
    if flag == "IGNORE":
        block.append("ignore = true")
    elif command:
        # The old list wrote ' for a quote in a command.
        block.append(f"command = {quoted(command.replace(chr(39), chr(34)))}")
    if flag == "BREAK":
        block.append("stop = true")
    return "\n".join(block)


def quoted(text):
    return json.dumps(text, ensure_ascii=False)


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    print("enabled = true")
    with open(sys.argv[1], encoding="utf-8-sig", errors="replace") as lines:
        for number, line in enumerate(lines, 1):
            try:
                block = convert(line)
            except ValueError as error:
                print(f"line {number} left out: {error}", file=sys.stderr)
                continue
            if block:
                print("\n" + block)


if __name__ == "__main__":
    main()
