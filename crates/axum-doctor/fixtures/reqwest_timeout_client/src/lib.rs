pub fn outbound_client() {
    let _client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(5))
        .build();
}

