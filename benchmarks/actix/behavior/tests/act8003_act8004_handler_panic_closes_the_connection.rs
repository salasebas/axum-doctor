use std::{
    sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc, Arc, Mutex,
    },
    thread,
};

use actix_behavior::{read_to_close, request, RunningServer};
use actix_web::web;
use tokio::sync::Notify;

async fn unfinished() -> &'static str {
    todo!()
}

async fn panics() -> &'static str {
    panic!("the handler panicked")
}

async fn worker() -> String {
    format!("{:?}", thread::current().id())
}

fn body(response: &str) -> &str {
    response
        .split_once("\r\n\r\n")
        .expect("the response has a body")
        .1
}

#[test]
fn client_gets_no_response_and_the_same_worker_keeps_serving() {
    let starts = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&starts);
    let server = RunningServer::with_one_worker(move |config| {
        counted.fetch_add(1, Ordering::SeqCst);
        config
            .route("/todo", web::get().to(unfinished))
            .route("/panic", web::get().to(panics))
            .route("/worker", web::get().to(worker));
    });
    let before = server.get("/worker").unwrap();

    for path in ["/todo", "/panic"] {
        assert_eq!(server.get(path).unwrap(), "", "{path}");
    }

    let after = server.get("/worker").unwrap();
    assert!(after.starts_with("HTTP/1.1 200 OK"));
    assert_eq!(body(&before), body(&after));
    assert_eq!(starts.load(Ordering::SeqCst), 1);
}

#[test]
fn requests_on_other_connections_of_the_worker_finish() {
    let release = Arc::new(Notify::new());
    let gate = Arc::clone(&release);
    let (entered, waiting) = mpsc::channel();
    let server = RunningServer::with_one_worker(move |config| {
        let gate = Arc::clone(&gate);
        let entered = entered.clone();
        config.route("/panic", web::get().to(panics)).route(
            "/slow",
            web::get().to(move || {
                let gate = Arc::clone(&gate);
                let entered = entered.clone();
                async move {
                    entered.send(()).expect("the test is listening");
                    gate.notified().await;
                    "finished"
                }
            }),
        );
    });
    let mut slow = server.connect();
    request(&mut slow, "/slow").unwrap();
    waiting.recv().unwrap();

    assert_eq!(server.get("/panic").unwrap(), "");
    release.notify_one();

    assert!(read_to_close(&mut slow).unwrap().ends_with("finished"));
}

#[test]
fn mutex_held_by_the_panic_stays_poisoned_for_later_requests() {
    let shared = web::Data::new(Mutex::new(0_u32));
    let server = RunningServer::with_one_worker(move |config| {
        config
            .app_data(shared.clone())
            .route(
                "/panic",
                web::get().to(|shared: web::Data<Mutex<u32>>| async move {
                    let _held = shared.lock().unwrap();
                    panic!("the handler panicked");
                    #[allow(unreachable_code)]
                    ""
                }),
            )
            .route(
                "/locked",
                web::get().to(|shared: web::Data<Mutex<u32>>| async move {
                    shared.is_poisoned().to_string()
                }),
            );
    });

    assert_eq!(server.get("/panic").unwrap(), "");
    assert!(server.get("/locked").unwrap().ends_with("true"));
}
