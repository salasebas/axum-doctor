"""Writes random functions that build an Actix Web `App`.

A program is a tree. Each child of a `Many` can be removed and the rest still compiles, which is
how `smaller` reduces a failing program. It also tries the body of a statement in `WRAPPERS` without the
statement, which may not compile.
"""

import re
from collections.abc import Callable, Iterator
from dataclasses import dataclass, field, replace
from random import Random

PRELUDE = (
    "use crate::Entry;\n"
    "use actix_web::{get, guard, http::Method, post, route, routes, scope, services, web, App, "
    "Resource, Route, Scope};\n"
)
LITERALS = ["", "/", "/a", "/b", "/{x}", "/a/b", "/a/{x}", "/{x}/b", "/{t}*"]
PREFIXES = ["", "/a", "/b", "/{x}", "/a/b"]
HANDLERS = 80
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
class Program:
    """A function, and the items next to it by the name that the code uses for them."""

    main: Node
    items: dict[str, Node]

    def used(self) -> list[Node]:
        found: dict[str, Node] = {}
        waiting = [self.main]
        while waiting:
            for name in re.findall(r"\w+", text(waiting.pop())):
                if name in self.items and name not in found:
                    found[name] = self.items[name]
                    waiting.append(self.items[name])
        return [found[name] for name in sorted(found)]

    def source(self) -> str:
        body = "\n".join(text(item) for item in [*self.used(), self.main])
        handlers = sorted(set(re.findall(r"\bh\d+\b", body)))
        imports = f"use crate::handlers::{{{', '.join(handlers)}}};\n"
        return PRELUDE + imports + body

    def shapes(self) -> set[str]:
        return {shape for item in [*self.used(), self.main] for shape in shapes(item)}

    def smaller(self) -> Iterator[Program]:
        for main in without_one(self.main):
            yield replace(self, main=main)
        used = {id(item) for item in self.used()}
        for name, item in self.items.items():
            if id(item) in used:
                for smaller in without_one(item):
                    yield replace(self, items={**self.items, name: smaller})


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


@dataclass
class Writer:
    random: Random
    fuel: int
    items: dict[str, Node] = field(default_factory=dict)
    numbers: int = 0
    handlers: int = 0

    def name(self, stem: str) -> str:
        self.numbers += 1
        return f"{stem}{self.numbers}"

    def handler(self) -> str:
        self.handlers += 1
        return f"h{self.handlers % HANDLERS}"

    def choose[T](self, *options: tuple[int, Callable[[], T]]) -> T:
        weights, makers = zip(*options)
        return self.random.choices(makers, weights)[0]()

    def chance(self, percent: int) -> bool:
        return self.random.randrange(100) < percent

    # Conditions, paths and routes

    def condition(self, place: Place) -> str:
        flag = self.random.choice([*place.flags, *place.flags, 'cfg!(feature = "on")'])
        other = self.random.choice([*place.flags, 'cfg!(feature = "off")'])
        return self.random.choice([flag, flag, f"!{flag}", f"{flag} && {other}", f"{flag} || {other}"])

    def path(self, options: list[str]) -> Part:
        literal = f'"{self.random.choice(options)}"'
        if self.chance(75):
            return literal
        name = self.name("PATH")

        def constant() -> Part:
            value = self.random.choice(options)
            self.add(name, lambda path: node(f'pub const {name}: &str = "{path or value}";\n'), options)
            return name

        first, second = self.random.choice(["", "/a", "/b"]), self.random.choice(["/a", "/b"])
        return self.choose(
            (4, constant),
            (1, lambda: f'concat!("{first}", "{second}")'),
            (2, lambda: f'&format!("{{}}{second}", "{first}")'),
        )

    def guard(self, place: Place) -> str:
        flag = self.random.choice([*place.flags, "false"])
        return self.random.choice([
            "guard::Get()", "guard::Post()", "guard::Method(Method::GET)",
            "guard::Any(guard::Get()).or(guard::Post())", "guard::All(guard::Get())",
            "guard::Not(guard::Get())", f"guard::fn_guard(move |_| {flag})",
        ])

    def route(self, place: Place) -> str:
        start = self.random.choice(
            ["web::get()"] * 6 + ["web::post()"] * 2 + ["web::route()", "web::method(Method::POST)"]
        )
        guard = f".guard({self.guard(place)})" if self.chance(8) else ""
        return f"{start}{guard}.to({self.handler()})"

    # Items next to the function

    def add(self, name: str, item: Callable[[str | None], Node], values: list[str | None] | None = None) -> None:
        """Declares `name` in one of the ways a module can bring it into scope."""
        values = values or [None]
        other = lambda: item(self.random.choice(values))
        module, second = self.name("part"), self.name("part")
        inside = lambda module, content: node(f"mod {module} {{\nuse super::*;\n", content, "}\n")
        on, off = '#[cfg(feature = "on")] ', '#[cfg(not(feature = "on"))] '
        if self.chance(50):
            on, off = '#[cfg(feature = "off")] ', '#[cfg(not(feature = "off"))] '
        self.items[name] = self.choose(
            (8, lambda: item(None)),
            (3, lambda: node(inside(module, item(None)), f"use {module}::{name};\n", shape="import")),
            (2, lambda: node(inside(module, item(None)), f"use {module}::*;\n", shape="glob import")),
            (2, lambda: node(
                inside(module, item(None)), f"use {module}::*;\n", other(), shape="local item against a glob")),
            (2, lambda: node(
                inside(module, item(None)), inside(second, other()),
                f"{on}use {module}::{name};\n{off}use {second}::{name};\n", shape="cfg import")),
            (1, lambda: node(on, item(None), off, other(), shape="cfg item")),
        )

    def config_function(self, place: Place, takes_flag: bool) -> str:
        name = self.name("config")
        flag = ", flag: bool" if takes_flag else ""
        inner = Place("Config", "cfg", ("flag",) if takes_flag else (), "return;", depth=place.depth + 1)
        self.add(name, lambda _: node(
            f"pub fn {name}(cfg: &mut web::ServiceConfig{flag}) {{\n", self.statements(inner), "}\n"))
        return name

    def macro_handler(self) -> str:
        name = self.name("macro")
        body = f'async fn {name}() -> &\'static str {{ concat!(module_path!(), "::{name}") }}\n'
        path = lambda: self.random.choice(LITERALS[1:])

        def attributes() -> str:
            return self.random.choice([
                f'#[get("{path()}")]', f'#[get("{path()}")]', f'#[post("{path()}")]',
                f'#[route("{path()}", method = "GET", method = "POST")]',
                f'#[routes] #[get("{path()}")] #[post("{path()}")]',
            ])

        if self.chance(20):
            module = self.name("scoped")
            prefix = self.random.choice(["/a", "/b"])
            self.items[name] = node(
                f'#[scope("{prefix}")]\nmod {module} {{\nuse super::*;\n{attributes()}\npub {body}}}\n'
                f"use {module}::{name};\n", shape="scope macro")
        else:
            self.add(name, lambda _: node(f"{attributes()}\npub {body}", shape="method macro"))
        return name

    # Services

    def calls(self, place: Place, least: int = 1, most: int = 3) -> Many:
        return Many(tuple(self.call(place) for _ in range(self.random.randint(least, most))))

    def call(self, place: Place) -> Node:
        self.fuel -= 1
        inside = place.deeper(leave=None, loops=(), is_app_function=False)
        if place.kind == "Resource":
            return self.choose(
                (4, lambda: node(f".route({self.route(place)})")),
                (2, lambda: node(f".{self.random.choice(['get', 'post'])}({self.handler()})")),
                (1, lambda: node(f".guard({self.guard(place)})", shape="guard")),
                (1, lambda: node(f".default_service(web::to({self.handler()}))", shape="default service")),
            )
        is_small = place.depth > 4 or self.fuel < 0
        options = [
            (9, lambda: node(".route(", self.path(LITERALS), f", {self.route(place)})")),
            (1, lambda: node(f".default_service(web::to({self.handler()}))", shape="default service")),
            (2, lambda: node(f".service({self.macro_handler()})")),
        ]
        if not is_small:
            options += [
                (6, lambda: node(".service(", self.service(inside), ")")),
                (4, lambda: node(".configure(", self.config(replace(inside, is_async=False)), ")", shape="configure")),
            ]
        if place.kind == "Scope":
            options.append((1, lambda: node(f".guard({self.guard(place)})", shape="guard")))
        return self.choose(*options)

    def builder(self, kind: str, place: Place, most: int = 3) -> Node:
        inside = replace(place, kind=kind)
        start = "web::scope(" if kind == "Scope" else "web::resource("
        options = PREFIXES if kind == "Scope" else LITERALS
        return node(start, self.path(options), ")", self.calls(inside, 1, most))

    def service(self, place: Place) -> Node:
        kind = self.random.choice(["Scope", "Scope", "Resource"])
        make = lambda: self.builder(kind, place.deeper())
        condition = self.condition(place)
        return self.choose(
            (8, make),
            (3, lambda: self.helper_call(kind, place)),
            (3, lambda: self.block(kind, place)),
            (1, lambda: node(f"if {condition} {{ ", make(), " } else { ", make(), " }", shape="if value")),
            (1, lambda: node(f"match {condition} {{ true => ", make(), ", _ => ", make(), " }", shape="match value")),
            (1, lambda: node("(", make(), ", ", make(), ")", shape="tuple")),
            (4 if place.is_async else 0, lambda: self.async_value(kind, place)),
            (1, lambda: node("services![", make(), ", ", self.macro_handler(), "]", shape="services!")),
        )

    def block(self, kind: str, place: Place) -> Node:
        var = self.name("part")
        inside = place.deeper(kind=kind, var=var)
        return node(f"{{\nlet mut {var} = ", self.builder(kind, inside, 1), ";\n",
                    self.statements(inside, 2), f"{var}\n}}", shape="block value")

    def async_value(self, kind: str, place: Place) -> Node:
        inside = place.deeper(kind=kind, var="part", leave="return part;")
        return node("async move {\nlet mut part = ", self.builder(kind, inside, 1), ";\n",
                    self.statements(inside), self.random.choice(["part", "return part;"]), "\n}.await",
                    shape="async block")

    def helper_call(self, kind: str, place: Place) -> Node:
        """A function that returns a service, which runs once or twice with its own arguments."""
        name = self.name("make")
        inside = Place(kind, "part", ("flag",), "return part;", depth=place.depth + 1)
        start = "scope" if kind == "Scope" else "resource"
        self.add(name, lambda _: node(
            f"pub fn {name}(path: &str, flag: bool) -> {kind} {{\nlet mut part = web::{start}(path)",
            self.calls(inside, 1, 1), ";\n", self.statements(inside), "part\n}\n"))
        if self.chance(25):
            self.items[name] = self.glob_of_actix(name, kind, place)
        paths = PREFIXES if kind == "Scope" else LITERALS
        once = lambda: node(f"{name}(", self.path(paths), f", {self.argument(place)})")
        if self.chance(40):
            return node("(", once(), ", ", once(), ")", shape="function called twice")
        return node(once(), shape="function returns a service")

    def glob_of_actix(self, name: str, kind: str, place: Place) -> Node:
        """A module that imports every function of Actix, and may declare one with the same name."""
        start, module = kind.lower(), self.name("part")
        inside = Place(kind, "", depth=place.depth + 1)
        own = node(f"fn {start}(path: &str) -> {kind} {{\nweb::{start}(", self.path(PREFIXES[1:]), ")",
                   self.calls(inside, 1, 1), "\n}\n", shape="local item against the glob of Actix")
        return node(f"mod {module} {{\nuse super::*;\nuse actix_web::web::*;\n", own if self.chance(70) else "",
                    f"pub fn {name}(path: &str, flag: bool) -> {kind} {{\n{start}(path)", self.calls(inside, 1, 1),
                    f"\n}}\n}}\nuse {module}::{name};\n", shape="glob of Actix")

    def argument(self, place: Place) -> str:
        return self.random.choice([*place.flags, "true", "false"])

    def config(self, place: Place) -> Node:
        def closure() -> Node:
            inside = place.deeper(kind="Config", var="cfg", leave="return;")
            return node("|cfg: &mut web::ServiceConfig| {\n", self.statements(inside), "}", shape="closure config")

        return self.choose(
            (4, lambda: node(self.config_function(place, False))),
            (4, closure),
            (3, lambda: node(f"|cfg| {self.config_function(place, True)}(cfg, {self.argument(place)})")),
            (1, lambda: self.returned_closure(place)),
        )

    def returned_closure(self, place: Place) -> Node:
        name = self.name("make")
        inside = Place("Config", "cfg", ("flag",), "return;", depth=place.depth + 2)
        self.add(name, lambda _: node(
            f"pub fn {name}(flag: bool) -> impl FnOnce(&mut web::ServiceConfig) {{\nmove |cfg| {{\n",
            self.statements(inside), "}\n}\n"))
        return node(f"{name}({self.argument(place)})", shape="function returns a closure")

    # Statements

    def statements(self, place: Place, most: int = 3) -> Many:
        count = 1 if place.depth > 4 or self.fuel < 0 else self.random.randint(1, most)
        return Many(tuple(self.statement(place.deeper()) for _ in range(count)))

    def register(self, place: Place, most: int = 2) -> Node:
        start = f"{place.var} = {place.var}" if place.kind != "Config" else place.var
        return node(start, self.calls(place, 1, most), ";\n")

    def statement(self, place: Place) -> Node:
        plain = lambda: self.register(place)
        if place.depth > 4 or self.fuel < 0:
            return plain()
        options: list[tuple[int, Callable[[], Node]]] = [
            (10, plain),
            (4, lambda: self.if_statement(place)),
            (2, lambda: self.match_statement(place)),
            (2, lambda: self.loop(place)),
            (1, lambda: self.labelled_block(place)),
            (2, lambda: self.short_circuit(place)),
            (1, lambda: self.registering_condition(place)),
            (1, lambda: self.cfg_statement(place)),
            (1, lambda: self.registering_expression(place)),
        ]
        if place.kind != "Resource":
            options += [
                (2, lambda: self.list(place)),
                (2, lambda: self.changed_path(place)),
                (1, lambda: self.optional(place)),
                (1, lambda: self.paths_loop(place)),
                (1, lambda: self.cfg_arguments(place)),
            ]
        if place.kind == "Config":
            options += [
                (2, lambda: self.question_mark(place)),
                (1, lambda: self.closure(place)),
                (1, lambda: self.match_guard(place)),
                (2, lambda: self.method_of_value(place)),
            ]
        else:
            options += [(1, lambda: self.assigned_value(place)), (1, lambda: self.loop_value(place))]
        if place.kind == "Scope":
            options += [
                (1, lambda: self.replaced(place)),
                (1, lambda: self.closure(place)),
                (2, lambda: self.question_mark(place)),
            ]
        if place.leave:
            options += [(3, lambda: self.early_return(place)), (1, lambda: self.let_else(place))]
        if place.is_app_function:
            options.append((2, lambda: self.other_app(place)))
        if place.is_async:
            options.append((2, lambda: self.async_block(place)))
        if place.loops:
            options.append((4, lambda: self.leave_loop(place)))
        return self.choose(*options)

    def if_statement(self, place: Place) -> Node:
        start = node(f"if {self.condition(place)} {{\n", self.statements(place, 2), "}")
        if self.chance(50):
            return node(start, " else {\n", self.statements(place, 2), "}\n", shape="if")
        return node(start, "\n", shape="if")

    def match_statement(self, place: Place) -> Node:
        first, second = self.condition(place), self.condition(place)
        return node(
            f"match ({first}, {second}) {{\n(true, _) => {{\n", self.statements(place, 1),
            f"}}\n(_, other) if other => {{\n", self.statements(place, 1),
            "}\n_ => {\n", self.statements(place, 1), "}\n}\n", shape="match")

    def loop(self, place: Place) -> Node:
        label, count = self.name("'outer"), self.name("count")
        inside = replace(place, loops=(*place.loops, label))
        body = self.statements(inside)
        return self.choose(
            (2, lambda: node(f"{label}: for _ in 0..2 {{\n", body, "}\n", shape="loop")),
            (2, lambda: node(f"{label}: loop {{\n", body, "break;\n}\n", shape="loop")),
            (1, lambda: node(f"let mut {count} = 0;\n{label}: while {count} < 2 {{\n{count} += 1;\n",
                             body, "}\n", shape="loop")),
        )

    def leave_loop(self, place: Place) -> Node:
        label = self.random.choice(place.loops)
        is_plain = label == place.loops[-1] and label.startswith("'outer") and self.chance(50)
        return node(f"if {self.condition(place)} {{\n", self.statements(place, 1),
                    "break;\n}\n" if is_plain else f"break {label};\n}}\n",
                    shape="break" if is_plain else "labelled break")

    def labelled_block(self, place: Place) -> Node:
        label = self.name("'done")
        inside = replace(place, loops=(*place.loops, label))
        return node(f"{label}: {{\n", Many((self.leave_loop(inside),)), self.statements(inside, 2), "}\n",
                    shape="labelled block")

    def early_return(self, place: Place) -> Node:
        return node(f"if {self.condition(place)} {{\n", self.statements(place, 1), f"{place.leave}\n}}\n",
                    shape="early return")

    def let_else(self, place: Place) -> Node:
        return node(f"let Some(_) = ({self.condition(place)}).then_some(()) else {{\n",
                    self.statements(place, 1), f"{place.leave}\n}};\n", shape="let else")

    def other_app(self, place: Place) -> Node:
        inside = replace(place.deeper(), leave=None, loops=(), is_async=False, is_app_function=False)
        return node(f"if {self.condition(place)} {{\nreturn App::new()", self.calls(inside), ";\n}\n",
                    shape="two returns with different apps")

    def short_circuit(self, place: Place) -> Node:
        sign = self.random.choice(["&&", "||"])
        return node(f"let _ = ({self.condition(place)}) {sign} {{\n", self.statements(place, 1), "true\n};\n",
                    shape="&& and ||")

    def registering_condition(self, place: Place) -> Node:
        if self.chance(40):
            return node("if {\n", self.statements(place, 1), 'cfg!(feature = "off")\n} {\nunreachable!();\n}\n',
                        shape="condition that registers")
        return node("if {\n", self.statements(place, 1), f"{self.condition(place)}\n}} {{\n",
                    self.statements(place, 1), "}\n", shape="condition that registers")

    def cfg_statement(self, place: Place) -> Node:
        feature = self.random.choice(["on", "off"])
        return node(f'#[cfg(feature = "{feature}")]\n{{\n', self.statements(place, 1), "}\n", shape="cfg statement")

    def cfg_arguments(self, place: Place) -> Node:
        on, off = '#[cfg(feature = "on")] ', '#[cfg(not(feature = "on"))] '
        inside = replace(place.deeper(), leave=None, loops=(), is_app_function=False, is_async=False)
        start = place.var if place.kind == "Config" else f"{place.var} = {place.var}"
        argument = self.choose(
            (1, lambda: node(f".route({on}", self.path(LITERALS), f", {off}", self.path(LITERALS),
                             f", {self.route(place)})")),
            (1, lambda: node(".route(", self.path(LITERALS), f", {on}{self.route(place)}, {off}{self.route(place)})")),
            (1, lambda: node(f".service({on}", self.builder("Scope", inside, 1), f", {off}",
                             self.builder("Resource", inside, 1), ")")),
        )
        return node(start, argument, ";\n", shape="cfg argument")

    def registering_expression(self, place: Place) -> Node:
        """A registration inside an expression whose value does not matter."""
        before, after = self.random.choice([
            ("!{\n", "true\n}"), ("[0, 1][{\n", "1\n}]"), ("{\n", "0\n}..2"), ("[{\n", "0\n}; 2]"),
            ("-{\n", "1\n}"),
        ])
        return node(f"let _ = {before}", self.statements(place, 1), f"{after};\n", shape="expression that registers")

    def match_guard(self, place: Place) -> Node:
        return node(f"match {self.condition(place)} {{\ntrue if {{\n", self.statements(replace(place, loops=()), 1),
                    f"{self.condition(place)}\n}} => {{\n", self.statements(place, 1),
                    "}\n_ => {\n", self.statements(place, 1), "}\n}\n", shape="match guard that registers")

    def method_of_value(self, place: Place) -> Node:
        """Two types with a method of one name, called on a value or through a trait object."""
        kind, fill = self.name("Kind"), self.name("fill")
        inside = Place("Config", "cfg", ("flag",), "return;", depth=place.depth + 1)
        body = lambda name: node(
            f"pub struct {name};\nimpl {kind} for {name} {{\n"
            f"fn {fill}(&self, cfg: &mut web::ServiceConfig, flag: bool) {{\n", self.statements(inside, 1), "}\n}\n")
        self.items[kind] = node(
            f"pub trait {kind} {{ fn {fill}(&self, cfg: &mut web::ServiceConfig, flag: bool); }}\n",
            body(f"First{kind}"), body(f"Second{kind}"))
        name = self.random.choice([f"First{kind}", f"Second{kind}"])
        value = self.random.choice([
            f"let value = {name};\n", f"let value: &{name} = &{name};\n", f"let value: &dyn {kind} = &{name};\n",
            f"let value: Box<dyn {kind}> = Box::new({name});\n",
        ])
        # Names `kind` on its own, so that the items it declares are found.
        return node(f"{{\nuse {kind} as _;\n{value}value.{fill}({place.var}, {self.argument(place)});\n}}\n",
                    shape="method of a value")

    def loop_value(self, place: Place) -> Node:
        inside = replace(place, loops=())
        return node(f"{place.var} = loop {{\n", self.statements(inside, 1), f"break {place.var}",
                    self.calls(place, 1, 1), ";\n};\n", shape="loop value")

    def assigned_value(self, place: Place) -> Node:
        var = place.var
        return node(f"{var} = if {self.condition(place)} {{ {var}", self.calls(place, 1, 2),
                    f" }} else {{ {var}", self.calls(place, 1, 1), " };\n", shape="if value")

    def list(self, place: Place) -> Node:
        var, kind = self.name("list"), self.random.choice(["Scope", "Resource"])
        inside = replace(place.deeper(), leave=None, loops=(), is_app_function=False, is_async=False)
        make = lambda: self.builder(kind, inside, 1)
        add = lambda: self.choose(
            (4, lambda: node(f"{var}.push(", make(), ");\n")),
            (2, lambda: node(f"if {self.condition(place)} {{ {var}.push(", make(), "); }\n")),
            (1, lambda: node(f"{var}.insert(0, ", make(), ");\n")),
            (1, lambda: node(f"{var}.reverse();\n")),
            (1, lambda: node(f"{var}.pop();\n")),
            (1, lambda: node(f"let mut {var} = std::mem::take(&mut {var});\n")),
            (1, lambda: node(f"let mut {var}: Vec<{kind}> = {var}.into_iter().rev().collect();\n")),
        )
        registered = node(self.assign(place, f".service({var})"))
        return node(f"let mut {var}: Vec<{kind}> = vec![", make(), "];\n", Many((add(), add())), registered,
                    shape="list changed in place")

    def assign(self, place: Place, call: str) -> str:
        return f"{place.var}{call};\n" if place.kind == "Config" else f"{place.var} = {place.var}{call};\n"

    def changed_path(self, place: Place) -> Node:
        var = self.name("path")
        change = lambda: self.random.choice([
            f'{var}.push_str("{self.random.choice(["/a", "/b"])}");\n', f"{var}.clear();\n",
            f'{var} = String::from("{self.random.choice(["/a", "/b"])}");\n', f'{var} += "/b";\n',
        ])
        changes = Many((node(change()), node(f"if {self.condition(place)} {{ {change()} }}\n")))
        start = self.random.choice(['String::from("{}")', '"{}".to_owned()', '"{}".to_string()', 'format!("{}")'])
        start = start.replace("{}", self.random.choice(["", "/a", "/b"]))
        return node(f"let mut {var} = {start};\n", changes,
                    self.assign(place, f".route(&{var}, {self.route(place)})"), shape="path changed in place")

    def paths_loop(self, place: Place) -> Node:
        first, second = self.random.sample(LITERALS, 2)
        paths = f'["{first}", "{second}"]'
        if place.kind != "Config" and self.chance(50):
            return node(f"{place.var} = {paths}.into_iter().fold({place.var}, |part, path| "
                        f"part.route(path, {self.route(place)}));\n", shape="fold")
        return node(f"for path in {paths} {{\n{self.assign(place, f'.route(path, {self.route(place)})')}}}\n",
                    shape="loop over paths")

    def optional(self, place: Place) -> Node:
        var = self.name("extra")
        inside = replace(place.deeper(), leave=None, loops=(), is_app_function=False, is_async=False)
        return node(f"let mut {var} = None;\nif {self.condition(place)} {{ {var} = Some(",
                    self.builder("Scope", inside), f"); }}\nif let Some({var}) = {var} {{\n",
                    self.assign(place, f".service({var})"), "}\n", shape="option")

    def replaced(self, place: Place) -> Node:
        if self.chance(50):
            name = self.name("patch")
            inside = Place("Scope", "part", ("flag",), depth=place.depth + 1)
            self.add(name, lambda _: node(
                f'pub fn {name}(target: &mut Scope, flag: bool) {{\n'
                'let mut part = std::mem::replace(target, web::scope(""));\n',
                self.statements(inside), "*target = part;\n}\n"))
            return node(f"{name}(&mut {place.var}, {self.argument(place)});\n", shape="builder changed in place")
        var = self.name("old")
        inside = replace(place.deeper(), leave=None, loops=(), is_app_function=False, is_async=False)
        return node(f"let {var} = std::mem::replace(&mut {place.var}, ", self.builder("Scope", inside),
                    f");\n{place.var} = {place.var}.service({var});\n", shape="builder changed in place")

    def closure(self, place: Place) -> Node:
        name = self.name("add")
        flags = (*place.flags, "flag")
        if place.kind == "Config":
            inside = replace(place.deeper(), flags=flags, leave="return;", loops=())
            return node(f"let mut {name} = |flag: bool| {{\n", self.statements(inside), "};\n",
                        Many((node(f"{name}({self.argument(place)});\n"), node(f"{name}({self.argument(place)});\n"))),
                        shape="closure")
        inside = replace(place.deeper(), var="part", flags=flags, leave="return part;", loops=(),
                         is_app_function=False, is_async=False)
        return node(f"let {name} = |mut part: Scope, flag: bool| {{\n", self.statements(inside), "part\n};\n",
                    f"{place.var} = {name}({place.var}, {self.argument(place)});\n", shape="closure")

    def question_mark(self, place: Place) -> Node:
        """A helper that `?` can leave before its last registration."""
        name = self.name("try_add")
        self.items["allowed"] = node("fn allowed(flag: bool) -> Option<()> { flag.then_some(()) }\n")
        if place.kind == "Config":
            inside = Place("Config", "cfg", ("flag",), "return None;", depth=place.depth + 1)
            self.add(name, lambda _: node(
                f"pub fn {name}(cfg: &mut web::ServiceConfig, flag: bool) -> Option<()> {{\n",
                self.statements(inside, 1), "allowed(flag)?;\n", self.statements(inside, 1), "Some(())\n}\n"))
            return node(f"let _ = {name}({place.var}, {self.argument(place)});\n", shape="?")
        inside = Place("Scope", "part", ("flag",), "return Some(part);", depth=place.depth + 1)
        self.add(name, lambda _: node(
            f'pub fn {name}(flag: bool) -> Option<Scope> {{\nlet mut part = web::scope("/a");\n',
            self.statements(inside, 1), "allowed(flag)?;\n", self.statements(inside, 1), "Some(part)\n}\n"))
        return node(f"{place.var} = {place.var}.service({name}({self.argument(place)})"
                    f".unwrap_or_else(|| web::scope(\"/b\").route(\"/a\", {self.route(place)})));\n", shape="?")

    def async_block(self, place: Place) -> Node:
        var = place.var
        inside = replace(place.deeper(), loops=(), is_app_function=False, leave=f"return {var};")
        end = self.random.choice([var, f"return {var};"])
        return node(f"{var} = async move {{\nlet mut {var} = {var};\n", self.statements(inside),
                    f"{end}\n}}.await;\n", shape="async block")


SIGNATURE = "a: bool, b: bool, c: bool"


def program(random: Random) -> Program:
    writer = Writer(random, fuel=random.randint(2, 12))
    is_async = random.random() < 0.25
    place = Place("App", "app", ("a", "b", "c"), "return app;", True, is_async)
    body = node("let mut app = App::new()", writer.calls(place, 0, 2), ";\n", writer.statements(place, 4), "app\n}\n")
    if random.random() < 0.15:
        helper = node(f"fn base({SIGNATURE}) -> App<impl Entry> {{\n", body, shape="app from a function")
        place = replace(place, leave=None, is_app_function=False)
        main = node("pub async fn", f" app({SIGNATURE}) -> App<impl Entry> {{\nbase(a, b, c)", writer.calls(place), "\n}\n")
        if is_async:
            return Program(node(f"pub async fn app({SIGNATURE}) -> App<impl Entry> {{\n", body), writer.items)
        return Program(main, {**writer.items, "base": helper})
    return Program(node(f"pub async fn app({SIGNATURE}) -> App<impl Entry> {{\n", body), writer.items)
