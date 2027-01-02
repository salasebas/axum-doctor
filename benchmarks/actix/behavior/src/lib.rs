use std::{
    io::{self, Read, Write},
    net::{SocketAddr, TcpStream},
    process::exit,
    sync::mpsc,
    thread,
    time::Duration,
};

use actix_web::{
    body::MessageBody,
    dev::{ServerHandle, ServiceFactory, ServiceRequest, ServiceResponse},
    http::{Method, StatusCode},
    rt::System,
    test::{call_service, init_service, read_body, TestRequest},
    web::ServiceConfig,
    App, Error, HttpServer,
};

#[derive(Debug, PartialEq, Eq)]
pub struct Answer {
    pub status: u16,
    pub body: String,
}

pub fn answer(status: u16, body: &str) -> Answer {
    Answer {
        status,
        body: body.to_owned(),
    }
}

pub async fn ask<T, B>(app: App<T>, method: Method, uri: &str) -> Answer
where
    T: ServiceFactory<
            ServiceRequest,
            Config = (),
            Response = ServiceResponse<B>,
            Error = Error,
            InitError = (),
        > + 'static,
    B: MessageBody,
{
    send(app, TestRequest::with_uri(uri).method(method)).await
}

pub async fn send<T, B>(app: App<T>, request: TestRequest) -> Answer
where
    T: ServiceFactory<
            ServiceRequest,
            Config = (),
            Response = ServiceResponse<B>,
            Error = Error,
            InitError = (),
        > + 'static,
    B: MessageBody,
{
    let service = init_service(app).await;
    let response = call_service(&service, request.to_request()).await;
    let status: StatusCode = response.status();
    let body = read_body(response).await;
    Answer {
        status: status.as_u16(),
        body: String::from_utf8_lossy(&body).into_owned(),
    }
}

#[derive(Clone, Copy)]
pub enum Earlier {
    Registered,
    Removed,
}

impl Earlier {
    pub fn add<C>(self, container: C, register: impl FnOnce(C) -> C) -> C {
        match self {
            Self::Registered => register(container),
            Self::Removed => container,
        }
    }
}

pub async fn assert_hidden<T, B>(
    app: impl Fn(Earlier) -> App<T>,
    request: impl Fn() -> TestRequest,
    actual: Answer,
    hidden_body: &str,
) where
    T: ServiceFactory<
            ServiceRequest,
            Config = (),
            Response = ServiceResponse<B>,
            Error = Error,
            InitError = (),
        > + 'static,
    B: MessageBody,
{
    let hidden = answer(200, hidden_body);
    assert_ne!(actual, hidden, "the two registrations answer alike");
    assert_eq!(
        send(app(Earlier::Removed), request()).await,
        hidden,
        "the later registration does not answer by itself"
    );
    assert_eq!(
        send(app(Earlier::Registered), request()).await,
        actual,
        "the earlier registration does not decide the answer"
    );
}

pub const STILL_RUNNING_EXIT_CODE: i32 = 86;

pub fn exit_if_still_running_after_a_minute() {
    thread::spawn(|| {
        thread::sleep(Duration::from_secs(60));
        eprintln!("the server is still running");
        exit(STILL_RUNNING_EXIT_CODE);
    });
}

pub fn wait_until_handler_runs(entered: &mpsc::Receiver<()>) {
    entered
        .recv_timeout(Duration::from_secs(10))
        .expect("the request reaches its handler within ten seconds");
}

pub struct RunningServer {
    pub address: SocketAddr,
    handle: ServerHandle,
    thread: Option<thread::JoinHandle<io::Result<()>>>,
}

impl RunningServer {
    pub fn with_one_worker(
        configure: impl Fn(&mut ServiceConfig) + Clone + Send + 'static,
    ) -> Self {
        let (started, ready) = mpsc::channel();
        let thread = thread::spawn(move || {
            System::new().block_on(async move {
                let server = HttpServer::new(move || App::new().configure(configure.clone()))
                    .workers(1)
                    .disable_signals()
                    .bind(("127.0.0.1", 0))?;
                let address = server.addrs()[0];
                let server = server.run();
                started
                    .send((address, server.handle()))
                    .map_err(io::Error::other)?;
                server.await
            })
        });
        let (address, handle) = ready.recv().expect("the server binds a local port");
        Self {
            address,
            handle,
            thread: Some(thread),
        }
    }

    pub fn connect(&self) -> TcpStream {
        let stream = TcpStream::connect(self.address).expect("the server accepts connections");
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .expect("the timeout is not zero");
        stream
    }

    pub fn get(&self, path: &str) -> io::Result<String> {
        let mut stream = self.connect();
        request(&mut stream, path)?;
        read_to_close(&mut stream)
    }
}

impl Drop for RunningServer {
    fn drop(&mut self) {
        drop(self.handle.stop(false));
        if let Some(thread) = self.thread.take() {
            let outcome = thread.join();
            if !thread::panicking() {
                outcome
                    .expect("the server thread does not panic")
                    .expect("the server stops cleanly");
            }
        }
    }
}

pub fn request(stream: &mut TcpStream, path: &str) -> io::Result<()> {
    write!(
        stream,
        "GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n"
    )
}

pub fn read_to_close(stream: &mut TcpStream) -> io::Result<String> {
    let mut response = String::new();
    stream.read_to_string(&mut response)?;
    Ok(response)
}
