use std::{
    panic::{catch_unwind, AssertUnwindSafe},
    process::{Command, Output},
};

use actix_behavior::{answer, ask};
use actix_web::{http::Method, rt::System, test::init_service, web, App, HttpRequest};

async fn hello() -> &'static str {
    "hello"
}

fn panic_message(run: impl FnOnce()) -> Option<String> {
    let panic = catch_unwind(AssertUnwindSafe(run)).err()?;
    let fixed = panic.downcast_ref::<&str>().map(|text| (*text).to_owned());
    fixed.or_else(|| panic.downcast_ref::<String>().cloned())
}

fn route_panic(pattern: &str) -> Option<String> {
    panic_message(|| {
        System::new().block_on(async {
            init_service(App::new().route(pattern, web::get().to(hello))).await;
        });
    })
}

fn scope_panic(prefix: &str) -> Option<String> {
    panic_message(|| {
        System::new().block_on(async {
            init_service(App::new().service(web::scope(prefix))).await;
        });
    })
}

fn captures(count: usize) -> String {
    (0..count).map(|index| format!("/{{c{index}}}")).collect()
}

#[test]
fn malformed_patterns_panic_in_routes_and_scopes() {
    let seventeen = captures(17);
    for (pattern, reason) in [
        ("/u/{id", "contains malformed dynamic segment"),
        ("/u/{id:[0-9]{2}", "contains malformed dynamic segment"),
        ("/u/{}", "empty capture group name"),
        ("/u/{:.*}", "empty capture group name"),
        ("/{id}/{id}", "duplicate capture group name"),
        ("/u/{user-id}", "invalid capture group character"),
        ("/u/{1}", "invalid capture group character"),
        ("/u/{*tail}", "invalid capture group character"),
        ("/u/{ id }", "invalid capture group character"),
        ("/u/{id:[0-9}", "unclosed character class"),
        ("/u/{id:(}", "unclosed group"),
        (r"/u/{id:(?=a)}", "look-around"),
        (
            "/u/{tail:.*}*",
            "custom regex is not supported for tail match",
        ),
        (
            seventeen.as_str(),
            "Only 16 dynamic segments are allowed, provided: 17",
        ),
    ] {
        for message in [route_panic(pattern), scope_panic(pattern)] {
            let message = message.unwrap_or_else(|| panic!("{pattern} is accepted"));
            assert!(message.contains(reason), "{pattern}: {message}");
        }
    }
}

#[test]
fn similar_patterns_start() {
    for pattern in [
        captures(16).as_str(),
        "/u/{id:[0-9]{2}}",
        "/u/{_id}",
        "/u/{user_id}",
        "/u/{user.id}",
        "/u/id}",
        "/u/{id}.json",
        "/u/{first}-{last}",
        "/u/{tail}*",
        "/u/{id}{ext}",
    ] {
        assert_eq!(route_panic(pattern), None, "{pattern}");
    }
}

#[test]
fn one_malformed_pattern_in_a_list_panics() {
    let message = panic_message(|| {
        System::new().block_on(async {
            init_service(App::new().service(web::resource(["/ok", "/u/{id"]).to(hello))).await;
        });
    });

    assert!(message.is_some_and(|message| message.contains("malformed dynamic segment")));
}

#[test]
fn building_the_app_does_not_read_the_pattern() {
    let message = panic_message(|| {
        drop(
            App::new()
                .route("/u/{id", web::get().to(hello))
                .service(web::resource("/u/{id").to(hello))
                .service(web::scope("/u/{id")),
        );
    });

    assert_eq!(message, None);
}

#[test]
fn external_resource_reads_the_pattern_while_the_app_is_built() {
    let message = panic_message(|| {
        drop(App::new().external_resource("user", "https://example.com/{id"));
    });

    assert!(message.is_some_and(|message| message.contains("malformed dynamic segment")));
}

#[test]
fn empty_resource_name_panics() {
    let message = panic_message(|| {
        System::new().block_on(async {
            init_service(App::new().service(web::resource("/u").name("").to(hello))).await;
        });
    });

    assert!(message.is_some());
}

#[actix_web::test]
async fn scope_and_child_may_repeat_a_name_and_exceed_sixteen_together() {
    async fn ids(request: HttpRequest) -> String {
        let values: Vec<_> = request
            .match_info()
            .iter()
            .map(|(_, value)| value)
            .collect();
        format!("{} {}", values.join(","), request.match_info().query("id"))
    }
    let repeated =
        App::new().service(web::scope("/users/{id}").route("/posts/{id}", web::get().to(ids)));
    let many =
        App::new().service(web::scope(&captures(10)).route(&captures(10), web::get().to(hello)));

    assert_eq!(
        ask(repeated, Method::GET, "/users/1/posts/2").await,
        answer(200, "1,2 1")
    );
    assert_eq!(
        ask(many, Method::GET, &"/x".repeat(20)).await,
        answer(200, "hello")
    );
}

fn serve(runtime: &str) -> Output {
    Command::new(env!("CARGO_BIN_EXE_serve"))
        .args([runtime, "/u/{id"])
        .output()
        .expect("the server program runs")
}

#[test]
fn process_binds_then_exits_with_an_error_when_its_workers_start() {
    for runtime in ["actix", "tokio"] {
        let output = serve(runtime);
        let stderr = String::from_utf8_lossy(&output.stderr);

        assert_eq!(output.status.code(), Some(1), "{runtime}: {stderr}");
        for expected in [
            "listening on 127.0.0.1:",
            "App built",
            r#"Pattern "{id" contains malformed dynamic segment"#,
            r#"Error: Custom { kind: Other, error: "A worker exited during startup" }"#,
        ] {
            assert!(stderr.contains(expected), "{runtime}: {stderr}");
        }
    }
}

fn compile(example: &str) -> Output {
    Command::new(env!("CARGO"))
        .args(["check", "--locked", "--features", "uncompilable"])
        .args(["--example", example])
        .args([
            "--manifest-path",
            concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml"),
        ])
        .output()
        .expect("cargo runs")
}

#[test]
fn macros_reject_the_pattern_at_compile_time() {
    for (example, reason) in [
        (
            "macro_unclosed_capture",
            "contains malformed dynamic segment",
        ),
        (
            "macro_scope_repeats_capture",
            "duplicate capture group name",
        ),
    ] {
        let output = compile(example);
        let stderr = String::from_utf8_lossy(&output.stderr);

        assert!(!output.status.success(), "{example} compiles");
        assert!(stderr.contains(reason), "{example}: {stderr}");
    }
}
