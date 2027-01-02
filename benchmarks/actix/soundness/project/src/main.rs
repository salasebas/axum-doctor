mod cases;
mod handlers;

use std::{collections::BTreeMap, future::Future};

use actix_web::{
    dev::{ServiceFactory, ServiceRequest, ServiceResponse},
    http::Method,
    rt::{Runtime, System},
    test::{call_service, init_service, read_body, TestRequest},
    App, Error,
};

const METHODS: [Method; 3] = [Method::GET, Method::POST, Method::PUT];
const PATHS: [&str; 18] = [
    "/", "/a", "/b", "/c", "/a/", "/a/a", "/a/b", "/a/c", "/b/a", "/b/b", "/c/b", "/a/a/a",
    "/a/a/b", "/a/b/a", "/a/b/b", "/b/a/b", "/b/b/b", "/a/b/a/b",
];

/// What `App::new()` needs to become a service.
pub trait Entry:
    ServiceFactory<
        ServiceRequest,
        Config = (),
        Response = ServiceResponse,
        Error = Error,
        InitError = (),
    > + 'static
{
}

impl<T> Entry for T where
    T: ServiceFactory<
            ServiceRequest,
            Config = (),
            Response = ServiceResponse,
            Error = Error,
            InitError = (),
        > + 'static
{
}

/// The handler that answered each request, for each of the eight settings of a case.
type Answers = Vec<Vec<Option<String>>>;

pub struct Recorder {
    runtime: Runtime,
    cases: BTreeMap<&'static str, Answers>,
}

impl Recorder {
    pub fn record<T: Entry, F>(&mut self, case: &'static str, app: impl Fn(bool, bool, bool) -> F)
    where
        F: Future<Output = App<T>>,
    {
        let settings = (0..8).map(|bits| (bits & 1 != 0, bits & 2 != 0, bits & 4 != 0));
        let answers = settings
            .map(|(a, b, c)| {
                self.runtime.block_on(async {
                    let service = init_service(app(a, b, c).await).await;
                    let mut answers = Vec::new();
                    for (method, path) in requests() {
                        let request = TestRequest::with_uri(path).method(method).to_request();
                        let response = call_service(&service, request).await;
                        let has_answer = response.status().is_success();
                        let body = read_body(response).await;
                        answers.push(has_answer.then(|| handler_name(&body)));
                    }
                    answers
                })
            })
            .collect();
        self.cases.insert(case, answers);
    }
}

fn requests() -> impl Iterator<Item = (Method, &'static str)> {
    METHODS
        .into_iter()
        .flat_map(|method| PATHS.map(|path| (method.clone(), path)))
}

/// The path of a handler inside this crate, which is how the analyzer names it.
fn handler_name(body: &[u8]) -> String {
    let path = String::from_utf8_lossy(body);
    path.split_once("::")
        .map_or_else(|| path.to_string(), |(_, path)| path.to_owned())
}

fn main() {
    let _system = System::new();
    let mut recorder = Recorder {
        runtime: Runtime::new().expect("the runtime starts"),
        cases: BTreeMap::new(),
    };
    cases::record_all(&mut recorder);
    let requests: Vec<_> = requests()
        .map(|(method, path)| (method.to_string(), path))
        .collect();
    println!(
        "{}",
        serde_json::json!({ "requests": requests, "cases": recorder.cases })
    );
}
