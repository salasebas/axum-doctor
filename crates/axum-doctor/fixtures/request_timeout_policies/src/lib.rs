mod admin;
mod public;

pub async fn run(listeners: [tokio::net::TcpListener; 3]) -> std::io::Result<()> {
    let [public, admin, partner] = listeners;
    tokio::try_join!(
        axum::serve(public, public::router()),
        axum::serve(admin, admin::router()),
        axum::serve(partner, public::partner_router()),
    )?;
    Ok(())
}
