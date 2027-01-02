use std::{
    io,
    net::SocketAddr,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
};

use actix_web::{
    rt::{net::TcpListener, spawn},
    test::{call_and_read_body, init_service, TestRequest},
    web, App,
};
use deadpool::managed::{Manager, Metrics, Pool, RecycleResult};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
};

struct Connect(SocketAddr);

impl Manager for Connect {
    type Type = TcpStream;
    type Error = io::Error;

    async fn create(&self) -> io::Result<TcpStream> {
        TcpStream::connect(self.0).await
    }

    async fn recycle(&self, _: &mut TcpStream, _: &Metrics) -> RecycleResult<io::Error> {
        Ok(())
    }
}

fn pool(address: SocketAddr) -> Pool<Connect> {
    Pool::builder(Connect(address))
        .max_size(4)
        .build()
        .expect("the pool has no timeouts that need a runtime")
}

async fn query(pool: &Pool<Connect>) -> u8 {
    let mut connection = pool.get().await.expect("the backend accepts connections");
    connection.write_all(&[7]).await.unwrap();
    connection.read_u8().await.unwrap()
}

async fn pool_in_handler(backend: web::Data<SocketAddr>) -> String {
    query(&pool(**backend)).await.to_string()
}

async fn shared_pool(pool: web::Data<Pool<Connect>>) -> String {
    query(&pool).await.to_string()
}

async fn echo_backend() -> (SocketAddr, Arc<AtomicUsize>) {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let address = listener.local_addr().unwrap();
    let accepted = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&accepted);
    spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            counter.fetch_add(1, Ordering::SeqCst);
            spawn(async move {
                while let Ok(byte) = stream.read_u8().await {
                    if stream.write_all(&[byte]).await.is_err() {
                        break;
                    }
                }
            });
        }
    });
    (address, accepted)
}

async fn connections_after_five_requests(path: &str) -> usize {
    let (address, accepted) = echo_backend().await;
    let service = init_service(
        App::new()
            .app_data(web::Data::new(address))
            .app_data(web::Data::new(pool(address)))
            .route("/pool-in-handler", web::get().to(pool_in_handler))
            .route("/shared-pool", web::get().to(shared_pool)),
    )
    .await;
    for _ in 0..5 {
        let request = TestRequest::with_uri(path).to_request();
        assert_eq!(call_and_read_body(&service, request).await, "7");
    }
    accepted.load(Ordering::SeqCst)
}

#[actix_web::test]
async fn pool_built_in_the_handler_never_reuses_a_connection() {
    assert_eq!(connections_after_five_requests("/pool-in-handler").await, 5);
}

#[actix_web::test]
async fn pool_in_app_data_reuses_one_connection() {
    assert_eq!(connections_after_five_requests("/shared-pool").await, 1);
}
