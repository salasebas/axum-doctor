"""The tree of a generated program, whose parts can be removed."""

from collections.abc import Iterator
from dataclasses import dataclass, replace

WRAPPERS = {
    "&& and ||", "async block", "break", "labelled break", "cfg statement", "condition that registers",
    "early return", "if", "labelled block", "let else", "loop", "match",
}


@dataclass(frozen=True)
class Many:
    children: tuple[Node, ...]


@dataclass(frozen=True)
class Node:
    parts: tuple[str | Node | Many, ...]
    shape: str = ""


type Part = str | Node | Many


def node(*parts: Part, shape: str = "") -> Node:
    return Node(parts, shape)


def text(part: Part) -> str:
    match part:
        case str():
            return part
        case Many(children) | Node(children):
            return "".join(map(text, children))


def shapes(part: Part) -> Iterator[str]:
    match part:
        case Many(children):
            for child in children:
                yield from shapes(child)
        case Node(parts, shape):
            if shape:
                yield shape
            for child in parts:
                yield from shapes(child)


def bodies(part: Part) -> Iterator[Many]:
    match part:
        case Many():
            yield part
        case Node(parts):
            for child in parts:
                yield from bodies(child)


def without_one(part: Part) -> Iterator[Part]:
    """The same tree with one child of one `Many` removed, or replaced by its body."""
    match part:
        case Many(children):
            for index, child in enumerate(children):
                before, after = children[:index], children[index + 1 :]
                yield Many(before + after)
                if isinstance(child, Node) and child.shape in WRAPPERS:
                    yield from (Many(before + body.children + after) for body in bodies(child) if body.children)
                for smaller in without_one(child):
                    yield Many((*before, smaller, *after))
        case Node(parts, shape):
            for index, child in enumerate(parts):
                for smaller in without_one(child):
                    yield Node((*parts[:index], smaller, *parts[index + 1 :]), shape)


@dataclass(frozen=True)
class Place:
    """Where a statement stands, which decides what it can do."""

    kind: str
    var: str
    flags: tuple[str, ...] = ()
    leave: str | None = None
    is_app_function: bool = False
    is_async: bool = False
    loops: tuple[str, ...] = ()
    depth: int = 0

    def deeper(self, **changes) -> Place:
        return replace(self, depth=self.depth + 1, **changes)
