use std::sync::atomic::AtomicBool;
use std::sync::mpsc::Receiver;

use super::{Ended, LinkCommand, LinkEvent};
use crate::wire::Hello;

const UNAVAILABLE: &str = "Collaborate is not available in a web page";

pub(super) fn run_socket(
    _: &str,
    _: Hello,
    _: &Receiver<LinkCommand>,
    _: &dyn Fn(LinkEvent),
    _: &AtomicBool,
) -> Ended {
    Ended::Dropped(UNAVAILABLE.into(), false)
}

pub(super) mod reqwest {
    pub use http::StatusCode;
    pub use url::Url;

    pub type Result<T> = std::result::Result<T, &'static str>;

    pub mod blocking {
        use std::time::Duration;

        use http::{HeaderMap, StatusCode};
        use serde::Serialize;
        use serde::de::DeserializeOwned;

        use super::super::UNAVAILABLE;
        use super::Result;

        #[derive(Clone)]
        pub struct Client;

        impl Client {
            pub fn builder() -> ClientBuilder {
                ClientBuilder
            }

            pub fn get(&self, _: impl AsRef<str>) -> RequestBuilder {
                RequestBuilder
            }

            pub fn head(&self, _: impl AsRef<str>) -> RequestBuilder {
                RequestBuilder
            }

            pub fn post(&self, _: impl AsRef<str>) -> RequestBuilder {
                RequestBuilder
            }

            pub fn put(&self, _: impl AsRef<str>) -> RequestBuilder {
                RequestBuilder
            }

            pub fn delete(&self, _: impl AsRef<str>) -> RequestBuilder {
                RequestBuilder
            }
        }

        pub struct ClientBuilder;

        impl ClientBuilder {
            pub fn connect_timeout(self, _: Duration) -> Self {
                self
            }

            pub fn timeout(self, _: Duration) -> Self {
                self
            }

            pub fn user_agent(self, _: &str) -> Self {
                self
            }

            pub fn build(self) -> Result<Client> {
                Ok(Client)
            }
        }

        pub struct RequestBuilder;

        impl RequestBuilder {
            pub fn bearer_auth(self, _: impl std::fmt::Display) -> Self {
                self
            }

            pub fn json(self, _: &(impl Serialize + ?Sized)) -> Self {
                self
            }

            pub fn header(self, _: &str, _: impl AsRef<str>) -> Self {
                self
            }

            pub fn body(self, _: impl Into<Vec<u8>>) -> Self {
                self
            }

            pub fn send(self) -> Result<Response> {
                Err(UNAVAILABLE)
            }
        }

        pub enum Response {}

        impl Response {
            pub fn status(&self) -> StatusCode {
                match *self {}
            }

            pub fn headers(&self) -> &HeaderMap {
                match *self {}
            }

            pub fn text(self) -> Result<String> {
                match self {}
            }

            pub fn json<T: DeserializeOwned>(self) -> Result<T> {
                match self {}
            }

            pub fn bytes(self) -> Result<Vec<u8>> {
                match self {}
            }
        }
    }
}
