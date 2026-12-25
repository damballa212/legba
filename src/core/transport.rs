//! Shared connection pool for requests with per-request authentication.
//! Discord uses its own client with a fixed Authorization header.
use reqwest::{Client, redirect::Policy};
use std::{sync::LazyLock, time::Duration};

pub fn client() -> &'static Client {
    static HTTP: LazyLock<Client> = LazyLock::new(|| {
        Client::builder()
            .retry(reqwest::retry::never())
            .redirect(Policy::none())
            .connect_timeout(Duration::from_secs(4))
            .timeout(Duration::from_secs(15))
            .pool_idle_timeout(Duration::from_secs(60))
            .pool_max_idle_per_host(8)
            .build()
            .expect("HTTP client initialization failed")
    });
    &HTTP
}
