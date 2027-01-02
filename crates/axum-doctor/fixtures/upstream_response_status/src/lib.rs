pub struct Release {
    pub version: String,
}

pub struct Token {
    pub access_token: Option<String>,
    pub error: Option<String>,
}

pub async fn latest(client: &reqwest::Client) -> reqwest::Result<Release> {
    let response = client.get("https://example.com/latest").send().await?;
    let release: Release = response.json().await?;
    Ok(release)
}

pub async fn checked(client: &reqwest::Client) -> reqwest::Result<Release> {
    let response = client.get("https://example.com/checked").send().await?;
    response.error_for_status()?.json::<Release>().await
}

pub async fn download(url: &str) -> reqwest::Result<Vec<u8>> {
    let response = reqwest::get(url).await?;
    Ok(response.bytes().await?.to_vec())
}

pub async fn download_checked(client: &reqwest::Client) -> Option<Vec<u8>> {
    let response = client.get("https://example.com/file").send().await.ok()?;
    if !response.status().is_success() {
        return None;
    }
    Some(response.bytes().await.ok()?.to_vec())
}

pub async fn notify(client: &reqwest::Client) {
    match client.post("https://example.com/hook").send().await {
        Ok(_) => println!("sent"),
        Err(error) => eprintln!("{error}"),
    }
}

pub async fn exchange(client: &reqwest::Client) -> reqwest::Result<Token> {
    let request = client.post("https://example.com/token");
    request.send().await?.json::<Token>().await
}
