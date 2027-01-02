use super::*;

fn assert_configured<const LINES: usize>(
    body: &str,
    expected: [&'static str; LINES],
) -> TestResult {
    assert_routes(
        &format!(
            "fn stop() -> bool {{ true }}
            fn pick<T>(value: T) -> T {{ value }}
            fn main() {{ HttpServer::new(|| App::new().configure(|cfg| {{ {body} }})); }}"
        ),
        expected,
    )
}

const RESOURCE: &str = "let resource = web::resource(\"/r\").get(ok);";

#[test]
fn an_option_that_a_method_fills_is_unknown() -> TestResult {
    for fill in [
        "slot.insert(resource);",
        "slot.get_or_insert(resource);",
        "slot.replace(resource);",
        "slot.as_mut().insert(resource);",
    ] {
        assert_configured(
            &format!(
                "{RESOURCE} let mut slot = None; {fill}
                cfg.service(slot.unwrap());
                cfg.route(\"/after\", web::get().to(ok));"
            ),
            ["UNRESOLVED UnknownMethod slot.unwrap()", "GET /after ok"],
        )?;
    }
    Ok(())
}

#[test]
fn a_method_without_a_model_makes_a_builder_uncertain() -> TestResult {
    assert_configured(
        "let scope = Some(web::scope(\"/a\").route(\"/x\", web::get().to(ok)));
        cfg.service(scope.filter(|_| stop()).unwrap());
        let scope = Some(web::scope(\"/b\").route(\"/x\", web::get().to(ok)));
        cfg.service(scope.and_then(|_| Some(web::scope(\"/c\"))).unwrap());",
        [
            "? GET /a/x ok",
            "UNRESOLVED UnknownMethod scope.filter(|_| stop()).unwrap()",
        ],
    )
}

#[test]
fn a_closure_that_a_method_of_a_wrapper_may_call_registers() -> TestResult {
    assert_configured(
        "let result: Result<(), ()> = Err(());
        result.map_err(|_| { cfg.route(\"/error\", web::get().to(ok)); });
        let none: Option<u8> = None;
        none.map_or_else(|| { cfg.route(\"/none\", web::get().to(ok)); }, |_| {});
        cfg.route(\"/error\", web::post().to(ok));",
        ["? GET /error ok", "? GET /none ok", "POST /error ok"],
    )
}

#[test]
fn an_argument_behind_cfg_may_not_run() -> TestResult {
    assert_configured(
        "pick(#[cfg(unix)] { cfg.route(\"/x\", web::get().to(ok)); }, #[cfg(not(unix))] ());
        cfg.route(\"/x\", web::post().to(ok));
        pick(#[cfg(unix)] return, #[cfg(not(unix))] ());
        cfg.route(\"/y\", web::get().to(ok));",
        ["? GET /x ok", "POST /x ok", "? GET /y ok"],
    )
}

#[test]
fn a_field_behind_cfg_may_not_run() -> TestResult {
    assert_configured(
        "let _ = Limits { #[cfg(unix)] low: { cfg.route(\"/x\", web::get().to(ok)); 1 }, high: { cfg.route(\"/y\", web::get().to(ok)); 1 } };",
        ["? GET /x ok", "GET /y ok"],
    )
}

#[test]
fn an_app_that_two_branches_serve_keeps_both_versions() -> TestResult {
    assert_routes(
        "async fn main() {
            let app = App::new().route(\"/all\", web::get().to(ok));
            if std::env::args().len() > 1 {
                actix_web::test::init_service(app.route(\"/x\", web::get().to(ok))).await
            } else {
                actix_web::test::init_service(app).await
            };
        }",
        ["GET /all ok", "? GET /x ok"],
    )
}

#[test]
fn a_loop_turn_sees_what_the_turn_before_left() -> TestResult {
    for turn in [
        "cfg.service(std::mem::take(&mut pending)); pending.push(resource());",
        "if stop() { cfg.service(pending); return; } pending.push(resource());",
        "if stop() { continue; } cfg.service(pending); pending = vec![resource()];",
    ] {
        assert_configured_in_loop(turn)?;
    }
    Ok(())
}

fn assert_configured_in_loop(turn: &str) -> TestResult {
    let source = format!(
        "fn resource() -> Resource {{ web::resource(\"/r\").get(ok) }}
        fn stop() -> bool {{ true }}
        fn main() {{ HttpServer::new(|| App::new().configure(|cfg| {{
            let mut pending = vec![];
            for _ in 0..3 {{ {turn} }}
        }})); }}"
    );
    let turn = turn.to_owned();
    with_routes(&source, move |index, _| {
        assert!(!causes(&index.apps[0].services).is_empty(), "{turn}");
    })
}

#[test]
fn a_loop_keeps_what_it_only_adds() -> TestResult {
    assert_routes(
        "fn main() { HttpServer::new(|| {
            let mut app = App::new().route(\"/first\", web::get().to(ok));
            let mut all = vec![];
            for path in paths() {
                app = if path.is_empty() { app.route(\"/a\", web::get().to(ok)) } else { app };
                all.push(web::resource(\"/b\").get(ok));
            }
            app.service(all)
        }); }",
        ["GET /first ok", "? GET /a ok", "? GET /b ok"],
    )
}

#[test]
fn an_app_from_an_earlier_turn_leaves_the_loop_with_its_routes() -> TestResult {
    with_routes(
        "fn stop() -> bool { true }
        fn main() { HttpServer::new(|| {
            let mut app = App::new();
            loop {
                if stop() { break app; }
                app = app.route(\"/a\", web::get().to(ok));
            }
        }); }",
        |index, _| {
            assert_eq!(index.apps.len(), 1);
            assert!(causes(&index.apps[0].services).contains(&Cause::Value));
        },
    )
}

#[test]
fn the_place_of_an_assignment_can_leave_the_function() -> TestResult {
    assert_configured(
        "let mut xs = [0];
        xs[{ cfg.route(\"/place\", web::get().to(ok)); if stop() { return; } 0 }] = 1;
        cfg.route(\"/after\", web::get().to(ok));",
        ["GET /place ok", "? GET /after ok"],
    )
}

#[test]
fn a_destructuring_assignment_replaces_every_variable() -> TestResult {
    assert_configured(
        "fn a(cfg: &mut web::ServiceConfig) { cfg.route(\"/a\", web::get().to(ok)); }
        fn b(cfg: &mut web::ServiceConfig) { cfg.route(\"/b\", web::get().to(ok)); }
        let (mut one, mut two): (fn(&mut web::ServiceConfig), fn(&mut web::ServiceConfig)) = (a, a);
        (one, two) = (b, b);
        cfg.configure(one);
        [one, two] = pair();
        cfg.configure(two);",
        ["GET /b ok", "UNRESOLVED Value two", "GET /a ok"],
    )
}

#[test]
fn aliases_and_fields_behind_cfg_have_no_certain_type() -> TestResult {
    let kinds = "struct Users; struct Orders;
        impl Users { fn new() -> Self { Self } fn add(&self, cfg: &mut web::ServiceConfig) { cfg.route(\"/users\", web::get().to(ok)); } }
        impl Orders { fn new() -> Self { Self } fn add(&self, cfg: &mut web::ServiceConfig) { cfg.route(\"/orders\", web::get().to(ok)); } }
        #[cfg(unix)] type Kind = Users;
        #[cfg(not(unix))] type Kind = Orders;
        struct Kinds { #[cfg(unix)] kind: Users, #[cfg(not(unix))] kind: Orders }";
    assert_routes(
        &format!(
            "{kinds}
            fn register(cfg: &mut web::ServiceConfig, kind: Kind, kinds: &Kinds) {{ kind.add(cfg); kinds.kind.add(cfg); }}
            fn main() {{ HttpServer::new(|| App::new().configure(|cfg| register(cfg, kind(), kinds()))); }}"
        ),
        ["UNRESOLVED UnknownMethod kind.add(cfg)", "UNRESOLVED UnknownMethod kinds.kind.add(cfg)", "GET /users ok", "GET /orders ok"],
    )
}

#[test]
fn a_variable_declared_later_in_a_closure_does_not_hide_a_change() -> TestResult {
    assert_configured(
        "let mut all = vec![web::resource(\"/a\").get(ok)];
        let mut more = || {
            { let all = 1; }
            all.clear();
            let all = 2;
        };
        more();
        cfg.service(all);",
        ["? GET /a ok", "UNRESOLVED Value all"],
    )
}

#[test]
fn a_call_over_the_limit_keeps_what_its_closure_captured() -> TestResult {
    for count in 40..48 {
        let levels = (0..count)
            .map(|level| {
                format!(
                    "fn level{level}(run: impl FnMut()) -> Scope {{ level{}(run) }}\n",
                    level + 1
                )
            })
            .collect::<String>();
        with_routes(
            &format!(
                "{levels}fn level{count}(mut run: impl FnMut()) -> Scope {{ run(); web::scope(\"/s\") }}
                fn main() {{ HttpServer::new(|| App::new().configure(|cfg| {{
                    let mut add = || {{ cfg.route(\"/x\", web::get().to(ok)); }};
                    level0(|| add());
                }})); }}"
            ),
            move |index, _| {
                let lines = certainty(&index.apps[0]);
                let is_marked = causes(&index.apps[0].services) == [Cause::TooLarge];
                assert!(is_marked || lines == ["GET /x ok"], "{count}: {lines:?}");
                assert_eq!(is_marked, count >= 43, "{count}: {lines:?}");
            },
        )?;
    }
    Ok(())
}

#[test]
fn a_call_that_nobody_awaits_may_not_run() -> TestResult {
    assert_routes(
        "async fn add(cfg: &mut web::ServiceConfig, path: &str) { cfg.route(path, web::get().to(ok)); }
        async fn all(cfg: &mut web::ServiceConfig) { let _ = add(cfg, \"/dropped\"); add(cfg, \"/awaited\").await; }
        async fn main() {
            HttpServer::new(move || App::new().configure(|cfg| { add(cfg, \"/lost\"); }));
        }",
        ["? GET /lost ok", "? GET /dropped ok", "GET /awaited ok"],
    )
}

#[test]
fn a_macro_without_a_model_may_leave_the_function() -> TestResult {
    assert_configured(
        "cfg.route(\"/first\", web::get().to(ok));
        return_if!(stop());
        cfg.route(\"/x\", web::get().to(ok));",
        ["GET /first ok", "? GET /x ok"],
    )
}

#[test]
fn a_log_message_changes_nothing_that_it_reads() -> TestResult {
    assert_configured(
        "let mut all = vec![web::resource(\"/a\").get(ok)];
        let prefix = \"/p\";
        tracing::info!(%prefix, ?all, count = all.len(), \"registering\");
        println!(\"{} {}\", all.len(), prefix);
        cfg.route(prefix, web::get().to(ok)).service(all);",
        ["GET /p ok", "GET /a ok"],
    )
}

#[test]
fn a_reading_macro_can_still_change_a_variable() -> TestResult {
    assert_configured(
        "let mut all = vec![web::resource(\"/a\").get(ok)];
        assert!(all.pop().is_some());
        cfg.service(all);
        assert!(check()? > 1);
        cfg.route(\"/x\", web::get().to(ok));",
        ["? GET /a ok", "UNRESOLVED Value all", "? GET /x ok"],
    )
}

#[test]
fn a_pattern_named_like_a_constant_binds_nothing() -> TestResult {
    assert_configured(
        "let mut slot = Some(web::resource(\"/a\").get(ok));
        match slot {
            Some(resource) => { cfg.service(resource); }
            None => { let other = None; cfg.service(other.unwrap_or(web::resource(\"/b\").get(ok))); }
        }",
        ["? GET /a ok", "? GET /b ok"],
    )
}

#[test]
fn a_mutable_binding_in_a_pattern_changes_the_matched_variable() -> TestResult {
    assert_configured(
        "let mut slot = Some(vec![web::resource(\"/a\").get(ok)]);
        if let Some(ref mut all) = slot { all.clear(); }
        cfg.service(slot.unwrap());",
        ["? GET /a ok", "UNRESOLVED Value slot.unwrap()"],
    )
}

#[test]
fn an_app_that_unknown_code_returns_may_be_another() -> TestResult {
    assert_routes(
        "fn main() {
            outside(App::new().route(\"/given\", web::get().to(ok)));
            HttpServer::new(|| outside(App::new().route(\"/a\", web::get().to(ok))).route(\"/b\", web::get().to(ok)));
        }",
        [
            "GET /given ok",
            "UNRESOLVED CustomService outside(App::new().route(\"/given\", web::get().to(ok)))",
            "? GET /a ok",
            "UNRESOLVED CustomService outside(App::new().route(\"/a\", web::get().to(ok)))",
            "GET /b ok",
        ],
    )
}

#[test]
fn an_app_with_two_cfg_versions_has_one_owner() -> TestResult {
    assert_routes(
        "fn main() { HttpServer::new(|| {
            let app = App::new().route(\"/a\", web::get().to(ok));
            #[cfg(unix)] let app = app.route(\"/b\", web::get().to(ok));
            let limit = Some(1).unwrap_or_else(|| 2);
            app.route(\"/c\", web::get().to(ok))
        }); }",
        ["GET /a ok", "? GET /b ok", "GET /c ok"],
    )
}

const MODULES: &str = "trait Module { fn add(&self, cfg: &mut web::ServiceConfig) { cfg.route(\"/default\", web::get().to(ok)); } }
    struct Users; struct Orders;
    impl Module for Users { fn add(&self, cfg: &mut web::ServiceConfig) { cfg.route(\"/users\", web::get().to(ok)); } }
    impl Module for Orders { #[cfg(unix)] fn add(&self, cfg: &mut web::ServiceConfig) { cfg.route(\"/orders\", web::get().to(ok)); } }\n";

#[test]
fn a_method_behind_cfg_may_fall_back_to_the_trait() -> TestResult {
    with_routes(
        &format!("{MODULES}fn main() {{ HttpServer::new(|| App::new().configure(|cfg| {{ let orders = Orders; orders.add(cfg); }})); }}"),
        |index, _| {
            assert_eq!(certainty(&index.apps[0]), ["UNRESOLVED UnknownMethod orders.add(cfg)"]);
        },
    )
}

#[test]
fn a_trait_object_that_a_loop_replaces_has_no_certain_type() -> TestResult {
    for start in [
        "let mut module: Box<dyn Module> = Box::new(Users);",
        "let mut module = Box::new(Users) as Box<dyn Module>;",
    ] {
        with_routes(
            &format!(
                "{MODULES}fn main() {{ HttpServer::new(|| App::new().configure(|cfg| {{
                {start}
                for _ in 0..2 {{ module.add(cfg); module = Box::new(Orders); }}
            }})); }}"
            ),
            |index, _| {
                assert_eq!(
                    certainty(&index.apps[0]),
                    ["UNRESOLVED UnknownMethod module.add(cfg)"]
                );
            },
        )?;
    }
    Ok(())
}

#[test]
fn a_variable_behind_cfg_does_not_replace_a_function() -> TestResult {
    assert_routes(
        "fn add(cfg: &mut web::ServiceConfig) { cfg.route(\"/function\", web::get().to(ok)); }
        fn main() { HttpServer::new(|| {
            #[cfg(unix)] let add = |cfg: &mut web::ServiceConfig| { cfg.route(\"/closure\", web::get().to(ok)); };
            App::new().configure(add)
        }); }",
        ["? GET /function ok", "? GET /closure ok"],
    )
}

#[test]
fn an_async_block_may_not_run() -> TestResult {
    assert_configured(
        "drop(async { cfg.route(\"/x\", web::get().to(ok)); });
        cfg.route(\"/x\", web::post().to(ok));",
        ["? GET /x ok", "POST /x ok"],
    )
}

#[test]
fn a_closure_that_lends_a_list_makes_it_unknown() -> TestResult {
    assert_configured(
        "let mut all = vec![web::resource(\"/a\").get(ok)];
        let mut more = || outside(&mut all);
        more();
        cfg.service(all);",
        ["? GET /a ok", "UNRESOLVED Value all"],
    )
}

#[test]
fn a_factory_that_unknown_code_receives_gives_one_app() -> TestResult {
    for uses in [
        "outside(factory); HttpServer::new(factory);",
        "HttpServer::new(factory); outside(factory);",
    ] {
        assert_routes(
            &format!("fn main() {{ let factory = || App::new().route(\"/a\", web::get().to(ok)); {uses} }}"),
            ["GET /a ok", "UNRESOLVED CustomService outside(factory)"],
        )?;
    }
    Ok(())
}

#[test]
fn a_loop_that_ends_in_a_later_turn_keeps_the_turns_before() -> TestResult {
    assert_configured(
        "'done: {
            for _ in 0..2 {
                if stop() { break 'done; }
                cfg.route(\"/a\", web::get().to(ok));
            }
            panic!();
        }",
        ["? GET /a ok"],
    )
}

#[test]
fn an_app_that_the_next_turn_takes_may_have_more() -> TestResult {
    with_routes(
        "fn main() {
            let mut held = None;
            for _ in 0..2 {
                if let Some(app) = held.take() { HttpServer::new(move || app.route(\"/x\", web::get().to(ok))); }
                held = Some(App::new().route(\"/a\", web::get().to(ok)));
            }
        }",
        |index, _| {
            let created = index.apps.iter().find(|app| app.span.line == 7);
            assert!(created.is_some_and(|app| !causes(&app.services).is_empty()), "{:?}", index.apps);
        },
    )
}

#[test]
fn a_constant_behind_cfg_may_be_an_outer_one() -> TestResult {
    assert_routes(
        "const PATHS: [&str; 1] = [\"/outer\"];
        fn main() {
            #[cfg(unix)] const PATHS: [&str; 1] = [\"/inner\"];
            HttpServer::new(|| App::new().service(web::resource(PATHS).to(ok)));
        }",
        ["ANY <unknown> ok"],
    )
}

#[test]
fn two_targets_with_one_module_give_one_app() -> TestResult {
    let shared = "pub fn serve() { HttpServer::new(|| App::new().route(\"/a\", web::get().to(ok)).app_data(1)); }";
    let uses = "#[path = \"shared.rs\"] mod shared; fn main() { shared::serve(); }";
    let library = "#[path = \"shared.rs\"] pub mod shared;";
    with_files(
        &[
            ("shared.rs", shared),
            ("main.rs", uses),
            ("lib.rs", library),
        ],
        |index, _| assert_eq!(index.apps.len(), 1, "{:?}", index.apps),
    )
}

const REGISTRARS: &str =
    "fn a(cfg: &mut web::ServiceConfig) { cfg.route(\"/a\", web::get().to(ok)); }
    fn b(cfg: &mut web::ServiceConfig) { cfg.route(\"/b\", web::get().to(ok)); }\n";

#[test]
fn a_function_pointer_that_a_reference_may_replace_is_unknown() -> TestResult {
    assert_configured(
        &format!(
            "{REGISTRARS}
            let mut register: fn(&mut web::ServiceConfig) = a;
            let slot = &mut register;
            *slot = b;
            cfg.configure(register);
            let mut pair: (fn(&mut web::ServiceConfig), u8) = (a, 1);
            let slot = &mut pair.0;
            *slot = b;
            cfg.configure(pair.0);"
        ),
        [
            "UNRESOLVED Value register",
            "UNRESOLVED Value pair.0",
            "GET /a ok",
            "GET /b ok",
        ],
    )
}

#[test]
fn a_macro_without_a_model_may_return_an_app_that_exists() -> TestResult {
    assert_routes(
        "fn main() { HttpServer::new(|| {
            let app = App::new().route(\"/a\", web::get().to(ok));
            leave_if!(stop(), app);
            app.route(\"/b\", web::get().to(ok))
        }); }",
        [
            "? GET /a ok",
            "UNRESOLVED Macro leave_if!(stop(), app)",
            "? GET /b ok",
        ],
    )?;
    assert_routes(
        "fn main() { HttpServer::new(|| {
            let app = App::new().route(\"/a\", web::get().to(ok));
            macro_rules! leave { () => { if stop() { return app; } } }
            leave!();
            app.route(\"/b\", web::get().to(ok))
        }); }",
        ["GET /a ok", "? GET /b ok"],
    )
}

#[test]
fn nothing_inside_a_wrapper_is_not_a_failure_of_the_wrapper() -> TestResult {
    for maybe in [
        "Ok::<Option<Resource>, ()>(None).unwrap_or(Some(resource))",
        "Ok::<Option<Resource>, ()>(if stop() { Some(resource) } else { None }).unwrap()",
        "Some(web::resource(\"/other\")).map(|_| None).unwrap_or(Some(resource))",
    ] {
        let source = format!(
            "fn stop() -> bool {{ true }}
            fn main() {{ HttpServer::new(|| App::new().configure(|cfg| {{
                {RESOURCE} {maybe}.map(|resource| {{ cfg.service(resource); }});
            }})); }}"
        );
        with_routes(&source, move |index, _| {
            let lines = certainty(&index.apps[0]);
            let is_certain = lines.iter().any(|line| line.starts_with("GET /r"));
            assert!(!is_certain, "{maybe}: {lines:?}");
        })?;
    }
    Ok(())
}

#[test]
fn an_argument_of_a_reading_macro_can_replace_a_variable() -> TestResult {
    const ALL: &str = "let mut all = vec![web::resource(\"/a\").get(ok)];";
    for change in [
        "dbg!({ all = vec![]; all.len() });",
        "tracing::info!(count = ?{ all = vec![]; 1 }, \"registering\");",
        "tracing::info!(target: \"app\", user.id=%{ all = vec![]; 1 });",
        "assert!(matches!({ all = vec![]; 1 }, 1 | 2));",
        "let mut clear = || { let _ = vec![{ all = vec![]; 1 }]; }; clear();",
        "for _ in 0..2 { println!(\"{count}\", count = { all = vec![]; 1 }); }",
        "let mut clear = || { dbg!({ all = vec![]; 1 }); }; clear();",
    ] {
        let source = format!(
            "fn main() {{ HttpServer::new(|| App::new().configure(|cfg| {{ {ALL} {change} cfg.service(all); }})); }}"
        );
        with_routes(&source, move |index, _| {
            let lines = certainty(&index.apps[0]);
            assert_eq!(
                lines.first().map(String::as_str),
                Some("? GET /a ok"),
                "{change}"
            );
        })?;
    }
    assert_configured(
        &format!("{ALL} json!({{ \"count\": {{ all = vec![]; 1 }} }}); cfg.service(all);"),
        ["? GET /a ok", "UNRESOLVED Macro all"],
    )
}

#[test]
fn an_argument_of_a_reading_macro_registers() -> TestResult {
    assert_configured(
        "println!(\"{}\", { cfg.route(\"/x\", web::get().to(ok)); 1 });
        stringify!({ cfg.route(\"/never\", web::get().to(ok)); });",
        ["? GET /x ok"],
    )
}

#[test]
fn every_name_in_a_pattern_behind_cfg_keeps_its_outer_meaning() -> TestResult {
    for binding in [
        "let a: fn(&mut web::ServiceConfig) = b;",
        "let (a, _) = (b, 1);",
        "let (a, _): (fn(&mut web::ServiceConfig), u8) = (b, 1);",
    ] {
        assert_routes(
            &format!(
                "{REGISTRARS} fn main() {{ HttpServer::new(|| {{
                    #[cfg(unix)] {binding}
                    App::new().configure(a)
                }}); }}"
            ),
            ["? GET /a ok", "? GET /b ok"],
        )?;
    }
    Ok(())
}

#[test]
fn a_method_of_an_impl_behind_cfg_may_fall_back_to_the_trait() -> TestResult {
    assert_routes(
        "trait Module { fn add(&self, cfg: &mut web::ServiceConfig) { cfg.route(\"/default\", web::get().to(ok)); } }
        struct Users;
        #[cfg(unix)] impl Module for Users { fn add(&self, cfg: &mut web::ServiceConfig) { cfg.route(\"/users\", web::get().to(ok)); } }
        #[cfg(not(unix))] impl Module for Users {}
        fn main() { HttpServer::new(|| App::new().configure(|cfg| { let users = Users; users.add(cfg); })); }",
        [
            "UNRESOLVED UnknownMethod users.add(cfg)",
            "GET /default ok",
            "GET /users ok",
        ],
    )
}

#[test]
fn an_extension_of_a_builder_behind_cfg_may_fall_back_to_the_trait() -> TestResult {
    with_routes(
        "trait Extra: Sized { fn extra(self) -> Self { self } }
        #[cfg(unix)] impl Extra for Scope { fn extra(self) -> Self { self.route(\"/x\", web::get().to(ok)) } }
        #[cfg(not(unix))] impl Extra for Scope {}
        fn main() { HttpServer::new(|| App::new().service(web::scope(\"/s\").extra())); }",
        |index, _| {
            let lines = certainty(&index.apps[0]);
            assert!(!lines.contains(&"GET /s/x ok".to_owned()), "{lines:?}");
        },
    )
}

#[test]
fn a_list_in_a_tuple_keeps_what_it_receives() -> TestResult {
    assert_configured(
        "let mut queues: (Vec<Box<dyn FnMut()>>, u8) = (vec![], 1);
        queues.0.push(Box::new(|| { cfg.route(\"/x\", web::get().to(ok)); }));
        for run in &mut queues.0 { run(); }",
        ["? GET /x ok"],
    )?;
    assert_routes(
        "fn main() {
            let mut apps = (vec![], 1);
            apps.0.push(App::new().route(\"/x\", web::get().to(ok)));
        }",
        [
            "GET /x ok",
            "UNRESOLVED Value apps.0.push(App::new().route(\"/x\", web::get().to(ok)))",
        ],
    )
}

#[test]
fn a_pattern_without_names_does_not_move_an_app() -> TestResult {
    for look in [
        "let _ = app;",
        "let _: App<_> = app;",
        "_ = app;",
        "match app { _ => {} }",
        "if let _ = app {}",
        "let look = || match app { _ => {} }; look();",
        "let look = || { let _ = app; }; look();",
    ] {
        assert_routes(
            &format!(
                "fn main() {{ HttpServer::new(|| {{
                    let app = App::new().route(\"/a\", web::get().to(ok));
                    {look}
                    app.route(\"/b\", web::get().to(ok))
                }}); }}"
            ),
            ["GET /a ok", "GET /b ok"],
        )?;
    }
    Ok(())
}
