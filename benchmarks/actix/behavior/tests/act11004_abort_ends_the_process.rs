use std::{
    io::{BufRead, BufReader, Read},
    net::TcpStream,
    path::Path,
    process::{Child, Command, Stdio},
    time::Duration,
};

use actix_behavior::request;

struct Server {
    process: Child,
    address: String,
}

impl Server {
    fn start(program: &Path) -> Self {
        let mut process = Command::new(program)
            .stderr(Stdio::piped())
            .spawn()
            .expect("the server program runs");
        let stderr = process.stderr.take().expect("stderr is piped");
        let mut lines = BufReader::new(stderr).lines();
        let address = lines
            .by_ref()
            .map_while(Result::ok)
            .find_map(|line| line.strip_prefix("listening on ").map(str::to_owned))
            .expect("the server prints its address");
        std::thread::spawn(move || lines.for_each(drop));
        Self { process, address }
    }

    fn get(&self, path: &str) -> String {
        let mut stream = TcpStream::connect(&self.address).expect("the port is bound");
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .expect("the timeout is not zero");
        request(&mut stream, path).expect("the request is sent");
        let mut response = Vec::new();
        let _ = stream.read_to_end(&mut response);
        String::from_utf8_lossy(&response).into_owned()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

fn build_with_abort() -> std::path::PathBuf {
    let target = Path::new(env!("CARGO_TARGET_TMPDIR")).join("abort");
    let status = Command::new(env!("CARGO"))
        .args(["build", "--locked", "--profile", "abort", "--bin", "serve"])
        .args([
            "--manifest-path",
            concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml"),
        ])
        .arg("--target-dir")
        .arg(&target)
        .status()
        .expect("cargo runs");
    assert!(status.success());
    target
        .join("abort/serve")
        .with_extension(std::env::consts::EXE_EXTENSION)
}

#[test]
fn one_handler_panic_ends_the_process() {
    let mut server = Server::start(&build_with_abort());
    assert!(server.get("/").starts_with("HTTP/1.1 200 OK"));

    assert_eq!(server.get("/panic"), "");

    let status = server.process.wait().expect("the process ends");
    assert!(!status.success());
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        assert_eq!(status.signal(), Some(6));
    }
}

#[test]
fn default_panic_strategy_keeps_the_process() {
    let server = Server::start(Path::new(env!("CARGO_BIN_EXE_serve")));

    assert_eq!(server.get("/panic"), "");

    assert!(server.get("/").starts_with("HTTP/1.1 200 OK"));
}
