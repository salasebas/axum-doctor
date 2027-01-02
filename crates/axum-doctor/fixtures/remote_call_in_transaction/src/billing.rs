use reqwest::{Client, Error};

pub async fn charge(client: &Client) -> Result<(), Error> {
    request(client).await
}

async fn request(client: &Client) -> Result<(), Error> {
    client.post("https://bank.example/charge").send().await?.error_for_status()?;
    Ok(())
}
