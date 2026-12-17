"""KiCad's S-expressions: read them into lists, write lists back out.

A list stays a Python list; a quoted string becomes Q (so it is quoted again
on the way out); any other atom stays a plain str.
"""

import re


class Q(str):
    """A quoted string."""


TOKEN = re.compile(r'\s*(?:(\()|(\))|"((?:[^"\\]|\\.)*)"|([^\s()"]+))')


def parse(text):
    stack, top = [], []
    pos = 0
    while True:
        m = TOKEN.match(text, pos)
        if not m or m.end() == pos:
            break
        pos = m.end()
        opened, closed, quoted, atom = m.groups()
        if opened:
            stack.append(top)
            top = []
        elif closed:
            done, top = top, stack.pop()
            top.append(done)
        elif quoted is not None:
            top.append(Q(re.sub(r"\\(.)", lambda e: {"n": "\n"}.get(e.group(1), e.group(1)), quoted)))
        else:
            top.append(atom)
    if text[pos:].strip() or stack:
        raise ValueError(f"S-expression ends badly at {pos}")
    return top[0]


def quote(s):
    return '"' + s.replace("\\", "\\\\").replace('"', '\\"').replace("\n", "\\n") + '"'


def dump(node, depth=0):
    if isinstance(node, Q):
        return quote(node)
    if not isinstance(node, list):
        return str(node)
    flat = [dump(x, depth + 1) for x in node]
    if all(not isinstance(x, list) for x in node):
        return "(" + " ".join(flat) + ")"
    pad = "\n" + "\t" * (depth + 1)
    return "(" + flat[0] + "".join(pad + x for x in flat[1:]) + "\n" + "\t" * depth + ")"


def find(node, head):
    """Every direct child list that starts with head."""
    return [x for x in node if isinstance(x, list) and x and x[0] == head]


def first(node, head):
    found = find(node, head)
    return found[0] if found else None
