use std::{
    io::ErrorKind,
    sync::{mpsc, Arc, Mutex},
    time::Duration,
};

use actix_behavior::{read_to_close, request, wait_until_handler_runs, RunningServer};
use actix_web::web;

struct Blocked {
    server: RunningServer,
    entered: mpsc::Receiver<()>,
    release: mpsc::Sender<()>,
}

#[derive(Clone)]
struct Work {
    entered: mpsc::Sender<()>,
    release: Arc<Mutex<mpsc::Receiver<()>>>,
}

impl Work {
    fn run(&self) {
        self.entered.send(()).expect("the test is listening");
        self.release
            .lock()
            .expect("the work does not panic")
            .recv_timeout(Duration::from_secs(30))
            .expect("the test releases the work");
    }
}

fn start() -> Blocked {
    let (entered_sender, entered) = mpsc::channel();
    let (release, release_receiver) = mpsc::channel();
    let work = web::Data::new(Work {
        entered: entered_sender,
        release: Arc::new(Mutex::new(release_receiver)),
    });
    let server = RunningServer::with_one_worker(move |config| {
        config
            .app_data(work.clone())
            .route(
                "/blocking",
                web::get().to(|work: web::Data<Work>| async move {
                    work.run();
                    "blocking"
                }),
            )
            .route(
                "/offloaded",
                web::get().to(|work: web::Data<Work>| async move {
                    web::block(move || work.run())
                        .await
                        .expect("the work does not panic");
                    "offloaded"
                }),
            )
            .route("/quick", web::get().to(|| async { "quick" }));
    });
    Blocked {
        server,
        entered,
        release,
    }
}

#[test]
fn blocking_work_in_the_handler_stalls_another_request() {
    let blocked = start();
    let mut slow = blocked.server.connect();
    request(&mut slow, "/blocking").unwrap();
    wait_until_handler_runs(&blocked.entered);

    let mut quick = blocked.server.connect();
    quick
        .set_read_timeout(Some(Duration::from_millis(500)))
        .unwrap();
    request(&mut quick, "/quick").unwrap();
    let stalled = quick.peek(&mut [0]).unwrap_err();
    assert!(matches!(
        stalled.kind(),
        ErrorKind::WouldBlock | ErrorKind::TimedOut
    ));

    blocked.release.send(()).unwrap();
    quick
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    assert!(read_to_close(&mut quick).unwrap().ends_with("quick"));
    assert!(read_to_close(&mut slow).unwrap().ends_with("blocking"));
}

#[test]
fn web_block_leaves_the_worker_free() {
    let blocked = start();
    let mut slow = blocked.server.connect();
    request(&mut slow, "/offloaded").unwrap();
    wait_until_handler_runs(&blocked.entered);

    assert!(blocked.server.get("/quick").unwrap().ends_with("quick"));

    blocked.release.send(()).unwrap();
    assert!(read_to_close(&mut slow).unwrap().ends_with("offloaded"));
}
