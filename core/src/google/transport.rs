//! The HTTP seam: a blocking trait the API code talks to, and its `ureq` implementation.

use std::time::Duration;

use super::GoogleError;

const TIMEOUT: Duration = Duration::from_secs(30);

/// Status and body of a completed HTTP exchange. Non-2xx statuses are not errors.
#[derive(Debug, Clone)]
pub struct Response {
    pub status: u16,
    pub body: String,
}

/// Blocking HTTP client. Transport failures (DNS, TLS, timeout, …) map to `GoogleError::Network`.
pub trait Transport: Send + Sync {
    /// GET with a bearer token.
    fn get(&self, url: &str, bearer: &str) -> Result<Response, GoogleError>;
    /// POST an `application/x-www-form-urlencoded` body.
    fn post_form(&self, url: &str, form: &[(&str, &str)]) -> Result<Response, GoogleError>;
}

/// Production transport: one pooled `ureq` agent (connection reuse, 30 s timeout).
pub struct UreqTransport(ureq::Agent);

impl UreqTransport {
    pub fn new() -> Self {
        let config = ureq::Agent::config_builder()
            .timeout_global(Some(TIMEOUT))
            .http_status_as_error(false)
            .build();
        Self(config.into())
    }
}

impl Default for UreqTransport {
    fn default() -> Self {
        Self::new()
    }
}

fn read(result: Result<ureq::http::Response<ureq::Body>, ureq::Error>) -> Result<Response, GoogleError> {
    let mut response = result.map_err(|e| GoogleError::Network(e.to_string()))?;
    let status = response.status().as_u16();
    let body = response.body_mut().read_to_string().map_err(|e| GoogleError::Network(e.to_string()))?;
    Ok(Response { status, body })
}

impl Transport for UreqTransport {
    fn get(&self, url: &str, bearer: &str) -> Result<Response, GoogleError> {
        read(self.0.get(url).header("Authorization", format!("Bearer {bearer}")).call())
    }

    fn post_form(&self, url: &str, form: &[(&str, &str)]) -> Result<Response, GoogleError> {
        read(self.0.post(url).send_form(form.iter().copied()))
    }
}

#[cfg(test)]
pub(crate) mod mock {
    use std::sync::Mutex;

    use super::*;

    /// A request as seen by the mock: GET carries `bearer`, POST carries `form`.
    #[derive(Debug, Clone)]
    pub struct Sent {
        pub url: String,
        pub bearer: Option<String>,
        pub form: Vec<(String, String)>,
    }

    type Responder = Box<dyn Fn(&Sent) -> Result<Response, GoogleError> + Send + Sync>;

    /// Records every request and answers through a closure.
    pub struct Mock {
        pub sent: Mutex<Vec<Sent>>,
        responder: Responder,
    }

    pub fn reply(status: u16, body: &str) -> Result<Response, GoogleError> {
        Ok(Response { status, body: body.to_string() })
    }

    impl Mock {
        pub fn new(responder: impl Fn(&Sent) -> Result<Response, GoogleError> + Send + Sync + 'static) -> Self {
            Self { sent: Mutex::default(), responder: Box::new(responder) }
        }

        pub fn requests(&self) -> Vec<Sent> {
            self.sent.lock().unwrap().clone()
        }

        fn handle(&self, sent: Sent) -> Result<Response, GoogleError> {
            let response = (self.responder)(&sent);
            self.sent.lock().unwrap().push(sent);
            response
        }
    }

    impl Transport for Mock {
        fn get(&self, url: &str, bearer: &str) -> Result<Response, GoogleError> {
            self.handle(Sent { url: url.into(), bearer: Some(bearer.into()), form: vec![] })
        }

        fn post_form(&self, url: &str, form: &[(&str, &str)]) -> Result<Response, GoogleError> {
            let form = form.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
            self.handle(Sent { url: url.into(), bearer: None, form })
        }
    }
}
