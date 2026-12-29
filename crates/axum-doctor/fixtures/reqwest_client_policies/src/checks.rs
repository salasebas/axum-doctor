#[test]
fn builds() {
    let _ = reqwest::Client::builder().build();
}
