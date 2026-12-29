use std::time::Duration;

use reqwest::{Client, ClientBuilder as HttpBuilder, Error};

pub struct OtherClient;

impl OtherClient {
    pub fn builder() -> Self {
        Self
    }

    pub fn build(self) -> Self {
        self
    }
}

pub fn unrelated() -> OtherClient {
    OtherClient::builder().build()
}

pub fn independent(limit: Duration) -> Result<(Client, Client), Error> {
    let timed = Client::builder().timeout(limit).build()?;
    let untimed = Client::builder().build()?;
    Ok((timed, untimed))
}

pub fn partial(limit: Duration) -> Result<Client, Error> {
    reqwest::Client::builder()
        .connect_timeout(limit)
        .read_timeout(limit)
        .build()
}

pub struct Service {
    pub http: Client,
}

impl Service {
    pub fn new() -> Result<Self, Error> {
        Ok(Self {
            http: HttpBuilder::new().build()?,
        })
    }
}

pub fn configured(limit: Option<Duration>) -> Result<Client, Error> {
    let mut builder = Client::builder();
    if let Some(limit) = limit {
        builder = builder.timeout(limit);
    }
    builder.build()
}

pub fn unfinished() -> HttpBuilder {
    Client::builder()
}

pub fn blocking() -> Result<reqwest::blocking::Client, Error> {
    reqwest::blocking::Client::builder().build()
}

#[cfg(test)]
mod tests {
    #[test]
    fn builds() {
        let _ = reqwest::Client::builder().build();
    }
}
