pub mod billing;

use reqwest::Client;
use sqlx::PgPool;

type Error = Box<dyn std::error::Error>;

pub async fn pay(pool: &PgPool, client: &Client, order: i64) -> Result<(), Error> {
    let mut tx = pool.begin().await?;
    sqlx::query("UPDATE orders SET state = 'paid' WHERE id = $1")
        .bind(order)
        .execute(&mut *tx)
        .await?;
    client.post("https://bank.example/charge").send().await?.error_for_status()?;
    tx.commit().await?;
    Ok(())
}

pub async fn pay_through_helper(pool: &PgPool, client: &Client, order: i64) -> Result<(), Error> {
    let mut tx = pool.begin().await?;
    sqlx::query("UPDATE orders SET state = 'paid' WHERE id = $1")
        .bind(order)
        .execute(&mut *tx)
        .await?;
    billing::charge(client).await?;
    tx.commit().await?;
    Ok(())
}

pub async fn pay_first(pool: &PgPool, client: &Client, order: i64) -> Result<(), Error> {
    billing::charge(client).await?;
    let mut tx = pool.begin().await?;
    sqlx::query("UPDATE orders SET state = 'paid' WHERE id = $1")
        .bind(order)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}
