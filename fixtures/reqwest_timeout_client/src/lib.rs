pub fn outbound_client() {
    let _builder = reqwest::Client::builder().timeout(std::time::Duration::from_secs(5));
}

