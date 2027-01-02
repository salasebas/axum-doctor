"""Shapes that few projects use, for the parts of the analyzer that have no model of the code."""

from collections.abc import Callable
from dataclasses import replace

from tree import Many, Node, Part, Place, node, text

type Options = list[tuple[int, Callable[[], Node]]]

ON, OFF = '#[cfg(feature = "on")] ', '#[cfg(not(feature = "on"))] '
MACROS = {
    "leave_if": "macro_rules! leave_if { ($when:expr) => { if $when { return; } }; "
                "($when:expr, $value:expr) => { if $when { return $value; } }; }\n",
    "add_route": "macro_rules! add_route { ($to:expr, $path:expr, $route:expr) => { $to.route($path, $route) }; }\n",
    "clear": "macro_rules! clear { ($list:ident) => { $list.clear() }; }\n",
    "pick": "fn pick<T>(value: T) -> T { value }\n",
}


def alone(place: Place, **changes) -> Place:
    """The same place inside an expression, where code can leave nothing around it."""
    settings = {"leave": None, "loops": (), "is_app_function": False, "is_async": False, **changes}
    return replace(place.deeper(), **settings)


class UnusualShapes:
    """A part of `Writer`, which has the methods for ordinary code."""

    def unusual(self, place: Place) -> Options:
        options: Options = [
            (1, lambda: self.block_argument(place)),
            (1, lambda: self.assignment_place(place)),
            (1, lambda: self.cfg_arm(place)),
        ]
        if place.leave:
            options.append((1, lambda: self.hidden_return(place)))
        if place.kind != "Resource":
            options += [
                (3, lambda: self.changed_option(place)),
                (2, lambda: self.result(place)),
                (3, lambda: self.carried(place)),
                (2, lambda: self.destructured(place)),
                (2, lambda: self.shadowing_closure(place)),
                (1, lambda: self.holder(place)),
                (1, lambda: self.cfg_field(place)),
                (1, lambda: self.pair(place)),
                (2, lambda: self.iterator(place)),
                (1, lambda: self.borrowed_list(place)),
                (1, lambda: self.shadowed_parameter(place)),
                (1, lambda: self.hidden_change(place)),
            ]
        if place.kind == "Config":
            options += [
                (2, lambda: self.closure_of_option(place)),
                (2, lambda: self.function_pointer(place)),
                (1, lambda: self.cfg_alias(place)),
                (1, lambda: self.call_without_await(place)),
                (1, lambda: self.borrowed_config(place)),
            ]
        if place.kind == "Scope":
            options.append((1, lambda: self.function_pointer_to_scope(place)))
        return options

    def one_less(self, make: Callable[[], Node]) -> Node:
        """Few of these in a program, as one that the analyzer cannot read allows every answer."""
        self.unusual_left -= 1
        return make()

    def use(self, name: str) -> str:
        self.items[name] = node(MACROS[name])
        return name

    def part(self, place: Place, kind: str) -> Node:
        return self.builder(kind, alone(place), 1)

    def either(self, *choices: Part | Callable[[], Part]) -> Part:
        choice = self.random.choice(choices)
        return choice() if callable(choice) else choice

    def when(self, place: Place, statement: Part) -> Node:
        """The statement, which a branch may skip."""
        return node(f"if {self.condition(place)} {{\n", statement, "}\n") if self.chance(40) else node(statement)

    def changed_option(self, place: Place) -> Node:
        var, kind = self.name("slot"), self.random.choice(["Scope", "Resource"])
        part = lambda: self.part(place, kind)
        calls = lambda: self.calls(alone(place, kind=kind), 1, 1)
        change = lambda: self.when(place, self.either(
            lambda: node(f"{var}.insert(", part(), ");\n"),
            lambda: node(f"{var}.replace(", part(), ");\n"),
            lambda: node(f"{var}.get_or_insert(", part(), ");\n"),
            lambda: node(f"{var}.get_or_insert_with(|| ", part(), ");\n"),
            lambda: node(f"{var}.take();\n"),
            lambda: node(f"{var} = {var}.map(|part| part", calls(), ");\n"),
            lambda: node(f"{var} = {var}.and_then(|part| Some(part", calls(), "));\n"),
            lambda: node(f"{var} = {var}.and_then(|part| ({self.condition(place)}).then_some(part));\n"),
            lambda: node(f"{var} = {var}.and_then(|_| Some(", part(), "));\n"),
            lambda: node(f"{var} = {var}.filter(|_| {self.condition(place)});\n"),
            lambda: node(f"{var} = {var}.or(Some(", part(), "));\n"),
            lambda: node(f"{var} = {var}.or_else(|| Some(", part(), "));\n"),
            lambda: node(f"if let Some(item) = {var}.as_mut() {{ *item = ", part(), "; }\n"),
            lambda: node(f"if let Some(ref mut item) = {var} {{ *item = ", part(), "; }\n"),
        ))
        start = self.either("None", lambda: node("Some(", part(), ")"))
        add = self.assign(place, ".service(item)")
        otherwise = f"else {{ {place.leave} }};\n" if place.leave else None
        register = self.either(
            f"if let Some(item) = {var} {{ {add} }}\n",
            f"for item in {var} {{ {add} }}\n",
            f"while let Some(item) = {var}.take() {{ {add} }}\n",
            f"match {var} {{ None => {{}}, Some(item) => {{ {add} }} }}\n",
            lambda: node(f"let item = {var}.unwrap_or_else(|| ", part(), f");\n{add}"),
            lambda: node(f"let item = {var}.unwrap_or(", part(), f");\n{add}"),
            lambda: node(f"let item = {var}.map_or_else(|| ", part(), ", |part| part", calls(), f");\n{add}"),
            f"let Some(item) = {var} {otherwise}{add}" if otherwise else f"if {var}.is_some() {{ let item = {var}.unwrap(); {add} }}\n",
        )
        return node(f"let mut {var}: Option<{kind}> = ", start, ";\n", Many((change(), change())), register,
                    shape="option changed in place")

    def result(self, place: Place) -> Node:
        var, kind = self.name("result"), self.random.choice(["Scope", "Resource"])
        part = lambda: self.part(place, kind)
        add = self.assign(place, ".service(item)")
        make = self.either(
            lambda: node(f"if {self.condition(place)} {{ Ok(", part(), ") } else { Err(()) }"),
            lambda: node(f"({self.condition(place)}).then(|| ", part(), ").ok_or(())"),
            lambda: node("Ok(", part(), f").and_then(|part| if {self.condition(place)} {{ Ok(part) }} else {{ Err(()) }})"),
        )
        register = self.either(
            f"if let Ok(item) = {var} {{ {add} }}\n",
            lambda: node(f"let item = {var}.unwrap_or_else(|_| ", part(), f");\n{add}"),
            lambda: node(f"let item = {var}.or_else(|_| Ok::<{kind}, ()>(", part(), f")).unwrap();\n{add}"),
            lambda: node(f"match {var} {{ Ok(item) => {{ {add} }} Err(_) => {{\n", self.statements(place, 1), "}\n}\n"),
            f"let Ok(item) = {var} else {{ {place.leave} }};\n{add}" if place.leave else f"for item in {var} {{ {add} }}\n",
        )
        return node(f"let {var}: Result<{kind}, ()> = ", make, ";\n", register, shape="result")

    def carried(self, place: Place) -> Node:
        """A loop whose turns read what an earlier turn left."""
        var, kind = self.name("pending"), self.random.choice(["Scope", "Resource"])
        part = lambda: self.part(place, kind)
        add = lambda value: self.assign(place, f".service({value})")
        skip = f"if {self.condition(place)} {{ continue; }}\n" if self.chance(25) else ""
        leave = f"if {self.condition(place)} {{ {place.leave or 'break;'} }}\n" if self.chance(25) else ""
        head = self.either("for _ in 0..3", "for turn in [1, 2]")

        def texts() -> Node:
            first, second = self.random.choice(["/a", "/b", "/{x}"]), self.random.choice(["/a", "/b", "/{x}"])
            use = self.assign(place, f".route({var}, {self.route(place)})")
            return node(f'let mut {var} = "{first}";\n{head} {{\n{use}{skip}{var} = "{second}";\n}}\n')

        def slot() -> Node:
            return node(f"let mut {var}: Option<{kind}> = None;\n{head} {{\n{skip}"
                        f"if let Some(item) = {var}.take() {{ {add('item')} }}\n{leave}{var} = Some(", part(), ");\n}\n")

        def pending() -> Node:
            return node(f"let mut {var}: Vec<{kind}> = vec![];\n{head} {{\n{add(f'std::mem::take(&mut {var})')}{skip}{leave}"
                        f"{var}.push(", part(), ");\n}\n", add(var) if self.chance(50) else "")

        def last() -> Node:
            return node(f"let mut {var}: Vec<{kind}> = vec![", part(), f"];\nwhile let Some(item) = {var}.pop() {{\n{add('item')}"
                        f"if {self.condition(place)} {{ break; }}\n", self.statements(alone(place), 1), "}\n")

        def grown() -> Node:
            return node(f"let mut {var} = ", self.part(place, "Scope"), f";\n{head} {{\n{skip}{leave}{var} = {var}",
                        self.calls(alone(place, kind="Scope"), 1, 1), ";\n}\n", add(var))

        def replaced() -> Node:
            return node(f"let mut {var} = ", part(), f";\n{head} {{\n{add(var)}{var} = ", part(), f";\n{skip}}}\n", add(var))

        return node(self.either(texts, slot, pending, last, grown, replaced), shape="loop that carries a value")

    def destructured(self, place: Place) -> Node:
        first, second, kind = self.name("one"), self.name("two"), self.random.choice(["Scope", "Resource"])
        add = self.assign(place, f".service({first})") + self.assign(place, f".service({second})")
        part = lambda: self.part(place, kind)
        if self.chance(30):
            use = "".join(self.assign(place, f".route({name}, {self.route(place)})") for name in (first, second))
            change = self.either(f"({first}, {second}) = ({second}, {first});\n", f'[{first}, {second}] = ["/b", {first}];\n',
                                 f'({first}, _) = ("/{{x}}", 1);\n')
            return node(f'let (mut {first}, mut {second}) = ("/a", "/{{x}}/b");\n', self.when(place, change), use,
                        shape="destructuring assignment")
        change = self.either(
            f"({first}, {second}) = ({second}, {first});\n",
            f"[{first}, {second}] = [{second}, {first}];\n",
            f"std::mem::swap(&mut {first}, &mut {second});\n",
            lambda: node(f"({first}, _) = (", part(), ", 1);\n"),
            lambda: node(f"(({first}, _), {second}) = ((", part(), ", 1), ", part(), ");\n"),
        )
        return node(f"let (mut {first}, mut {second}) = (", part(), ", ", part(), ");\n", self.when(place, change), add,
                    shape="destructuring assignment")

    def shadowing_closure(self, place: Place) -> Node:
        var, name, kind = self.name("all"), self.name("more"), self.random.choice(["Scope", "Resource"])
        part = lambda: self.part(place, kind)
        inside = alone(place, flags=(*place.flags, "flag"))
        change = self.either(
            lambda: node(f"{var}.push(", part(), ");\n"), f"{var}.clear();\n", f"{var}.pop();\n",
            lambda: node(f"{var} = vec![", part(), "];\n"), lambda: node(f"{var}.insert(0, ", part(), ");\n"),
            lambda: node(f"let mut inner = |{var}: bool| {var};\nif inner(flag) {{ {var}.clear(); }}\n"),
            lambda: node(f"let mut inner = || {{ {var}.reverse(); {var}.push(", part(), "); };\ninner();\n"),
        )
        hidden = f"{{ let {var} = flag; let _ = {var}; }}\n"
        late = f"let {var} = 1;\nlet _ = {var};\n"
        calls = Many(tuple(node(f"{name}({self.argument(place)});\n") for _ in range(self.random.randint(1, 2))))
        return node(f"let mut {var}: Vec<{kind}> = vec![", part(), f"];\nlet mut {name} = |flag: bool| {{\n{hidden}",
                    self.when(inside, change), f"{late}}};\n", calls, self.assign(place, f".service({var})"),
                    shape="closure that shadows a name")

    def block_argument(self, place: Place) -> Node:
        pick, count = self.use("pick"), self.name("count")
        if self.chance(50):
            feature = self.random.choice(['feature = "on"', 'feature = "off"'])
            leave = f"{place.leave}\n" if place.leave and self.chance(40) else ""
            return node(f"let {count} = {pick}(#[cfg({feature})] {{\n", self.statements(place, 1), f"{leave}1 }}, "
                        f"#[cfg(not({feature}))] 2);\n", shape="block as an argument behind cfg")
        return node(f"let {count} = {pick}({{\n", self.statements(place, 1), "1 });\n", shape="block as an argument")

    def assignment_place(self, place: Place) -> Node:
        var = self.name("places")
        leave = f"if {self.condition(place)} {{ {place.leave} }}\n" if place.leave else ""
        sign = self.random.choice(["=", "+="])
        return node(f"let mut {var} = [0, 1];\n{var}[{{\n", self.statements(place, 1), f"{leave}1 }}] {sign} 1;\n",
                    shape="block in the place of an assignment")

    def cfg_arm(self, place: Place) -> Node:
        return node(f"match {self.condition(place)} {{\n{ON}true => {{\n", self.statements(place, 1), f"}}\n{OFF}true => {{\n",
                    self.statements(place, 1), "}\n_ => {\n", self.statements(place, 1), "}\n}\n", shape="match arm behind cfg")

    def hidden_return(self, place: Place) -> Node:
        value = place.leave.removeprefix("return").strip(" ;")
        value = f", {value}" if value else ""
        return node(f"{self.use('leave_if')}!({self.condition(place)}{value});\n", shape="macro that returns")

    def hidden_change(self, place: Place) -> Node:
        if self.chance(60):
            start = "" if place.kind == "Config" else f"{place.var} = "
            return node(f"{start}{self.use('add_route')}!({place.var}, ", self.path(["/a", "/b", "/{x}"]),
                        f", {self.route(place)});\n", shape="macro that registers")
        var = self.name("list")
        return node(f"let mut {var} = vec![", self.part(place, "Resource"), "];\n",
                    self.when(place, f"{self.use('clear')}!({var});\n"), self.assign(place, f".service({var})"),
                    shape="macro that changes a list")

    def holder(self, place: Place) -> Node:
        name, kind, var = self.name("Holder"), self.random.choice(["Scope", "Resource"]), self.name("holder")
        self.items[name] = node(f"pub struct {name} {{ pub part: {kind}, pub size: usize }}\n")
        change = self.either(lambda: node(f"{var}.part = {var}.part", self.calls(alone(place, kind=kind), 1, 1), ";\n"),
                             lambda: node(f"{var}.part = ", self.part(place, kind), ";\n"), f"{var}.size += 1;\n")
        use = self.either(self.assign(place, f".service({var}.part)"),
                          f"let {name} {{ part: item, .. }} = {var};\n" + self.assign(place, ".service(item)"))
        return node(f"let mut {var} = {name} {{ size: 1, part: ", self.part(place, kind), " };\n", self.when(place, change), use,
                    shape="struct that holds a service")

    def cfg_field(self, place: Place) -> Node:
        name, var = self.name("Choice"), self.name("choice")
        on, off = (ON, OFF) if self.chance(50) else (OFF, ON)
        self.items[name] = node(f"pub struct {name} {{ {on}pub part: Scope, {off}pub part: Resource }}\n")
        return node(f"let {var} = {name} {{ {on}part: ", self.part(place, "Scope"), f", {off}part: ", self.part(place, "Resource"),
                    f" }};\n{self.assign(place, f'.service({var}.part)')}", shape="field behind cfg")

    def pair(self, place: Place) -> Node:
        var, kind = self.name("pair"), self.random.choice(["Scope", "Resource"])
        part = lambda: self.part(place, kind)
        change = self.either(lambda: node(f"{var}.0 = {var}.0", self.calls(alone(place, kind=kind), 1, 1), ";\n"),
                             lambda: node(f"{var}.1 = ", part(), ";\n"), f"std::mem::swap(&mut {var}.0, &mut {var}.1);\n",
                             f"{var} = ({var}.1, {var}.0);\n")
        use = self.either(self.assign(place, f".service({var}.1)") + self.assign(place, f".service({var}.0)"),
                          f"let (one, two) = {var};\n" + self.assign(place, ".service(two)") + self.assign(place, ".service(one)"),
                          f"if let Some((one, _)) = Some({var}) {{ {self.assign(place, '.service(one)')} }}\n")
        return node(f"let mut {var} = (", part(), ", ", part(), ");\n", self.when(place, change), use, shape="tuple of services")

    def iterator(self, place: Place) -> Node:
        first, second = self.random.sample(["/a", "/b", "/{x}", "/a/b", "/{x}/b"], 2)
        paths, route = f'["{first}", "{second}"]', self.route(place)
        make = f"web::resource(path).route({route})"
        adapter = self.random.choice(["", ".rev()", ".take(1)", ".skip(1)", f".filter(|_| {self.condition(place)})"])
        collected = f"{paths}.into_iter(){adapter}.map(|path| {make}).collect::<Vec<Resource>>()"
        choices = [self.assign(place, f".service({collected})")]
        if place.kind == "Config":
            choices += [
                f"{paths}.into_iter(){adapter}.for_each(|path| {{ cfg.route(path, {route}); }});\n",
                f"let mut before: Vec<Resource> = vec![];\n{paths}.into_iter(){adapter}.for_each(|path| {{ "
                f"cfg.service(std::mem::take(&mut before)); before.push({make}); }});\n",
                f"{paths}.iter(){adapter}.map(|path| {{ cfg.route(path, {route}); 1 }}).sum::<usize>();\n",
            ] * 2
        return node(self.random.choice(choices), shape="iterator over paths")

    def borrowed_list(self, place: Place) -> Node:
        kind, var = self.random.choice(["Scope", "Resource"]), self.name("list")
        inner, outer = self.name("extend"), self.name("extend")
        inside = Place("Config", "cfg", ("flag",), depth=place.depth + 1)
        change = lambda: self.either(lambda: node("list.push(", self.part(inside, kind), ");\n"), "list.pop();\n", "list.clear();\n")
        self.items[inner] = node(f"fn {inner}(list: &mut Vec<{kind}>, flag: bool) {{\n", self.when(inside, change()), "}\n")
        self.items[outer] = node(f"fn {outer}(list: &mut Vec<{kind}>, flag: bool) {{\n", change(), f"{inner}(list, flag);\n", "}\n")
        call = self.either(f"{outer}(&mut {var}, {self.argument(place)});\n",
                           f"let list = &mut {var};\n{inner}(list, {self.argument(place)});\nlist.reverse();\n",
                           lambda: node(f"let list = &mut {var};\n*list = vec![", self.part(place, kind), f"];\n{inner}(list, true);\n"))
        return node(f"let mut {var}: Vec<{kind}> = vec![", self.part(place, kind), "];\n", call,
                    self.assign(place, f".service({var})"), shape="list behind a mutable reference")

    def shadowed_parameter(self, place: Place) -> Node:
        name, other = self.name("named"), self.random.choice(['"/b"', '"/{x}"'])
        inside = Place("Scope", "part", ("flag",), "return part;", depth=place.depth + 1)
        shadow = self.either(f"let path = if flag {{ {other} }} else {{ path }};\n", f"let path = {other};\n",
                             f"{{ let path = {other}; let _ = path; }}\n",
                             f'let path = &format!("{{path}}{self.random.choice(["/a", "/b"])}");\n')
        self.add(name, lambda _: node(f"pub fn {name}(path: &str, flag: bool) -> Scope {{\n", shadow,
                                      "let mut part = web::scope(path);\n", self.statements(inside, 2), "part\n}\n"))
        return node(self.assign(place, f'.service({name}("/a", {self.argument(place)}))'), shape="shadowed parameter")

    def closure_of_option(self, place: Place) -> Node:
        inside = alone(place, leave="return;")
        body, flag = self.statements(inside, 1), f"({self.condition(place)})"
        return node(self.either(
            lambda: node(f"{flag}.then(|| {{\n", body, "});\n"),
            lambda: node("Some(1).map(|_| {\n", body, "});\n"),
            lambda: node("None::<u8>.map(|_| {\n", body, "});\n"),
            lambda: node("None::<u8>.map_or_else(|| {\n", body, "}, |_| ());\n"),
            lambda: node(f"let _ = {flag}.then_some(1).ok_or(()).map_err(|_| {{\n", body, "});\n"),
            lambda: node(f"let _ = {flag}.then_some(1).is_some_and(|_| {{\n", self.statements(alone(place), 1), "true });\n"),
            lambda: node(f"let _ = {flag}.then_some(1).ok_or_else(|| {{\n", body, "});\n"),
        ), shape="closure for a method of an option")

    def function_pointer(self, place: Place) -> Node:
        function = lambda: self.config_function(place, False)
        first, second, var = function(), function(), self.name("run")
        flag, kind = self.condition(place), "fn(&mut web::ServiceConfig)"
        use = f"{var}(cfg);\n" if self.chance(50) else f"cfg.configure({var});\n"
        return node(self.either(
            f"let {var}: {kind} = if {flag} {{ {first} }} else {{ {second} }};\n{use}",
            f"let mut {var}: {kind} = {first};\nif {flag} {{ {var} = {second}; }}\n{use}",
            f"let mut {var}: {kind} = {first};\nfor _ in 0..2 {{\n{use}{var} = {second};\n}}\n",
            f"let {var}: [{kind}; 2] = [{first}, {second}];\n{var}[usize::from({flag})](cfg);\n",
            f"let {var}: ({kind}, {kind}) = ({first}, {second});\n({var}.1)(cfg);\n",
            f"let {var}: [{kind}; 2] = [{first}, {second}];\nfor run in {var} {{ run(cfg); }}\n",
            f"let {var} = Some({first} as {kind});\nif let Some(run) = {var} {{ cfg.configure(run); }}\n",
        ), shape="function pointer")

    def function_pointer_to_scope(self, place: Place) -> Node:
        first, second, var = self.name("change"), self.name("change"), self.name("run")
        inside = Place("Scope", "part", (), "return part;", depth=place.depth + 1)
        for name in (first, second):
            self.add(name, lambda _, name=name: node(
                f"pub fn {name}(mut part: Scope) -> Scope {{\n", self.statements(inside, 1), "part\n}\n"))
        flag = self.condition(place)
        return node(f"let {var}: fn(Scope) -> Scope = if {flag} {{ {first} }} else {{ {second} }};\n"
                    f"{place.var} = {var}({place.var});\n", shape="function pointer")

    def cfg_alias(self, place: Place) -> Node:
        kind, fill = self.name("Kind"), self.name("fill")
        inside = Place("Config", "cfg", ("flag",), "return;", depth=place.depth + 1)
        body = lambda name: node(f"pub struct {name};\nimpl {name} {{\npub fn new() -> Self {{ {name} }}\n"
                                 f"pub fn {fill}(&self, cfg: &mut web::ServiceConfig, flag: bool) {{\n", self.statements(inside, 1), "}\n}\n")
        on, off = (ON, OFF) if self.chance(50) else (OFF, ON)
        self.items[kind] = node(body(f"First{kind}"), body(f"Second{kind}"),
                                f"{on}pub type {kind} = First{kind};\n{off}pub type {kind} = Second{kind};\n")
        value = self.random.choice([f"let value = {kind}::new();\n", f"let value: {kind} = Default::default();\n"])
        if "Default" in value:
            self.items[kind] = node(self.items[kind], f"impl Default for First{kind} {{ fn default() -> Self {{ Self }} }}\n"
                                    f"impl Default for Second{kind} {{ fn default() -> Self {{ Self }} }}\n")
        return node(f"{{\n{value}value.{fill}(cfg, {self.argument(place)});\n}}\n", shape="type alias behind cfg")

    def call_without_await(self, place: Place) -> Node:
        name = self.name("later")
        inside = Place("Config", "cfg", ("flag",), "return;", depth=place.depth + 1)
        self.add(name, lambda _: node(f"pub async fn {name}(cfg: &mut web::ServiceConfig, flag: bool) {{\n",
                                      self.statements(inside, 1), "}\n"))
        return node(f"drop({name}(cfg, {self.argument(place)}));\n", shape="call that nobody awaits")

    def borrowed_config(self, place: Place) -> Node:
        name = self.name("Target")
        self.items[name] = node(f"pub struct {name}<'a> {{ pub cfg: &'a mut web::ServiceConfig }}\n")
        calls = text(self.calls(place, 1, 1))
        return node(self.either(
            f"{{\nlet target = {name} {{ cfg: &mut *cfg }};\ntarget.cfg{calls};\n}}\n",
            f"{{\nlet pair = (&mut *cfg, 1);\npair.0{calls};\n}}\n",
            f"{{\nlet [target] = [&mut *cfg];\ntarget{calls};\n}}\n",
            f"{{\nlet target = Some(&mut *cfg);\nif let Some(cfg) = target {{ cfg{calls}; }}\n}}\n",
        ), shape="config behind another name")
