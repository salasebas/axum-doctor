# Actix Web fixtures

Each directory is a small Cargo project and the routes that `inspect routes` must list for it, in
`expected-routes.txt`. The tests only parse the projects, and never build or run them.

| Fixture | Covers |
| --- | --- |
| [builders](builders/) | `App`, `web::*`, `Files`, groups, default services, guards and path values |
| [macros](macros/) | Method attributes, `#[route]`, `#[routes]` and `#[scope]` |
| [configure](configure/) | Functions, methods and closures, in other files and crates, and an Actix Web 3 package |
| [branches](branches/) | `if`, `match`, `cfg`, loops, reassignment and early returns |
| [unresolved](unresolved/) | Registrations that cannot be read, in their place |
| [utoipa](utoipa/) | `utoipa-actix-web` and `utoipa-swagger-ui` |

Work out the expected routes from how Actix Web behaves before you compare them with the output.
Each project has a `Cargo.lock` with only its direct dependencies, so a scan needs no registry.

Run `cargo test -p actix-doctor --test fixtures` from the workspace root.
