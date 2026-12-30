use anyhow::{Context, Result};
use reqwest::header::{AUTHORIZATION, HeaderMap, HeaderValue, USER_AGENT};
use reqwest::{Client, Method, Response, StatusCode};
use serde::de::DeserializeOwned;

use crate::error::{ApiErrorDetail, CliError};

/// Default API base URL (overridable via ZYLORA_API_URL).
const DEFAULT_API_URL: &str = "https://api.zylora.dev";

/// API client for the Zylora engine.
pub struct ApiClient {
    client: Client,
    /// Same settings, but connects over IPv4 only. Used when a connection fails, because some
    /// networks have an unreliable IPv6 route and a failed TLS handshake is not retried on IPv4.
    client_v4: Client,
    base_url: String,
}

/// Server error response format.
#[derive(serde::Deserialize)]
struct ErrorEnvelope {
    error: ErrorBody,
}

#[derive(serde::Deserialize)]
struct ErrorBody {
    code: String,
    message: String,
    #[serde(default)]
    request_id: Option<String>,
    #[serde(default)]
    hint: Option<String>,
}

impl ApiClient {
    /// Create a new API client with the given auth token.
    pub fn new(token: String) -> Result<Self> {
        let base_url = std::env::var("ZYLORA_API_URL").unwrap_or_else(|_| DEFAULT_API_URL.into());
        let client = Self::build_client(&token, false)?;
        let client_v4 = Self::build_client(&token, true)?;

        Ok(Self {
            client,
            client_v4,
            base_url,
        })
    }

    fn build_client(token: &str, ipv4_only: bool) -> Result<Client> {
        let mut builder = Client::builder()
            .default_headers(Self::default_headers(token)?)
            .connect_timeout(std::time::Duration::from_secs(20))
            .timeout(std::time::Duration::from_secs(900));
        if ipv4_only {
            builder = builder.local_address(std::net::IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED));
        }
        builder.build().context("Failed to initialize HTTP client")
    }

    /// Send a request; if the connection itself fails (DNS, TCP or TLS), try once more over IPv4.
    async fn send(&self, req: reqwest::RequestBuilder) -> reqwest::Result<Response> {
        let req = req.build()?;
        let again = req.try_clone();
        match self.client.execute(req).await {
            Err(e) if e.is_connect() => match again {
                Some(retry) => self.client_v4.execute(retry).await,
                None => Err(e),
            },
            other => other,
        }
    }

    fn default_headers(token: &str) -> Result<HeaderMap> {
        let mut headers = HeaderMap::new();
        let auth_value = if token.starts_with("zy_") {
            // API key - use X-API-Key style, but server also accepts Bearer
            format!("Bearer {token}")
        } else {
            format!("Bearer {token}")
        };
        headers.insert(
            AUTHORIZATION,
            HeaderValue::from_str(&auth_value).context("Invalid auth token characters")?,
        );
        headers.insert(
            USER_AGENT,
            HeaderValue::from_static(concat!("zy-cli/", env!("CARGO_PKG_VERSION"))),
        );
        Ok(headers)
    }

    /// Return base URL (for constructing SSE endpoints etc.).
    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    /// GET request, deserialize JSON response.
    pub async fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T> {
        let resp = self.request(Method::GET, path, None::<&()>).await?;
        self.handle_response(resp).await
    }

    /// GET a list. Accepts a bare array or the paginated `{ "data": [...] }` envelope the API uses.
    pub async fn get_list<T: DeserializeOwned>(&self, path: &str) -> Result<Vec<T>> {
        let value: serde_json::Value = self.get(path).await?;
        list_from_value(value)
    }

    /// Send any request and return the status with the JSON body (or the text if it is not JSON).
    /// A non-2xx status is returned, not turned into an error, so callers can show the server's message.
    pub async fn raw(
        &self,
        method: Method,
        path: &str,
        body: Option<&serde_json::Value>,
    ) -> Result<(StatusCode, serde_json::Value)> {
        let resp = self.request(method, path, body).await?;
        let status = resp.status();
        let text = resp.text().await.context("Failed to read response")?;
        let value = serde_json::from_str(&text).unwrap_or(serde_json::Value::String(text));
        Ok((status, value))
    }

    /// GET with query parameters.
    pub async fn get_with_query<T: DeserializeOwned>(
        &self,
        path: &str,
        params: &[(&str, &str)],
    ) -> Result<T> {
        // Build the URL with proper encoding: a bare `+` in a timestamp would be read as a space.
        let url = reqwest::Url::parse_with_params(&format!("{}{path}", self.base_url), params)
            .context("Invalid request URL")?;
        let resp = self
            .send(self.client.get(url))
            .await
            .context("Request failed")?;
        self.handle_response(resp).await
    }

    /// POST request with JSON body.
    pub async fn post<T: DeserializeOwned, B: serde::Serialize>(
        &self,
        path: &str,
        body: &B,
    ) -> Result<T> {
        let resp = self.request(Method::POST, path, Some(body)).await?;
        self.handle_response(resp).await
    }

    /// POST that returns no body (204-style).
    pub async fn post_no_response<B: serde::Serialize>(&self, path: &str, body: &B) -> Result<()> {
        let resp = self.request(Method::POST, path, Some(body)).await?;
        self.check_status(resp).await
    }

    /// PUT request with JSON body.
    #[allow(dead_code)]
    pub async fn put<T: DeserializeOwned, B: serde::Serialize>(
        &self,
        path: &str,
        body: &B,
    ) -> Result<T> {
        let resp = self.request(Method::PUT, path, Some(body)).await?;
        self.handle_response(resp).await
    }

    /// PATCH request with JSON body.
    pub async fn patch<T: DeserializeOwned, B: serde::Serialize>(
        &self,
        path: &str,
        body: &B,
    ) -> Result<T> {
        let resp = self.request(Method::PATCH, path, Some(body)).await?;
        self.handle_response(resp).await
    }

    /// DELETE request.
    pub async fn delete(&self, path: &str) -> Result<()> {
        let resp = self.request(Method::DELETE, path, None::<&()>).await?;
        self.check_status(resp).await
    }

    /// Raw POST returning the response (for SSE streaming etc.). An error status is returned
    /// as the same structured error every other call gives.
    pub async fn post_raw<B: serde::Serialize>(&self, path: &str, body: &B) -> Result<Response> {
        let resp = self.request(Method::POST, path, Some(body)).await?;
        let status = resp.status();
        if status.is_success() {
            return Ok(resp);
        }
        Err(self.extract_error(resp, status).await)
    }

    /// Send a multipart form request (for file uploads). The form is built again for the IPv4
    /// retry, because a form cannot be sent twice.
    pub async fn upload<F>(&self, path: &str, make_form: F) -> Result<serde_json::Value>
    where
        F: Fn() -> Result<reqwest::multipart::Form>,
    {
        let url = format!("{}{path}", self.base_url);
        let first = self.client.post(&url).multipart(make_form()?).send().await;
        let resp = match first {
            Err(e) if e.is_connect() => {
                self.client_v4
                    .post(&url)
                    .multipart(make_form()?)
                    .send()
                    .await
            }
            other => other,
        }
        .context("Upload request failed")?;
        self.handle_response(resp).await
    }

    // ── Internal ─────────────────────────────────────────────────────────────

    async fn request<B: serde::Serialize>(
        &self,
        method: Method,
        path: &str,
        body: Option<&B>,
    ) -> Result<Response> {
        let url = format!("{}{path}", self.base_url);
        let mut req = self.client.request(method, &url);
        if let Some(b) = body {
            req = req.json(b);
        }
        self.send(req).await.context("Request failed")
    }

    async fn handle_response<T: DeserializeOwned>(&self, resp: Response) -> Result<T> {
        let status = resp.status();
        if status.is_success() {
            let body = resp.json::<T>().await.context("Failed to parse response")?;
            return Ok(body);
        }
        Err(self.extract_error(resp, status).await)
    }

    async fn check_status(&self, resp: Response) -> Result<()> {
        let status = resp.status();
        if status.is_success() {
            return Ok(());
        }
        Err(self.extract_error(resp, status).await)
    }

    async fn extract_error(&self, resp: Response, status: StatusCode) -> anyhow::Error {
        let request_id = resp
            .headers()
            .get("x-request-id")
            .and_then(|v| v.to_str().ok())
            .map(String::from);

        if let Ok(envelope) = resp.json::<ErrorEnvelope>().await {
            return CliError::Api(ApiErrorDetail {
                status: status.as_u16(),
                code: envelope.error.code,
                message: envelope.error.message,
                hint: envelope.error.hint,
                request_id: request_id.or(envelope.error.request_id),
            })
            .into();
        }

        CliError::Api(ApiErrorDetail {
            status: status.as_u16(),
            code: "unknown".into(),
            message: format!("HTTP {status}"),
            hint: None,
            request_id,
        })
        .into()
    }
}

/// A name or id that goes into a URL path. Anything that would lead somewhere else is refused.
pub fn segment<'a>(value: &'a str, what: &str) -> Result<&'a str> {
    let ok = !value.is_empty()
        && value != "."
        && value != ".."
        && !value
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || "/\\?#%".contains(c));
    if ok {
        return Ok(value);
    }
    Err(CliError::Usage(format!("'{value}' is not a {what}")).into())
}

/// Items from a list response: a bare array, or an object with a `data` array.
pub fn list_from_value<T: DeserializeOwned>(value: serde_json::Value) -> Result<Vec<T>> {
    let items = match value {
        serde_json::Value::Array(_) => value,
        serde_json::Value::Object(mut map) => map
            .remove("data")
            .filter(serde_json::Value::is_array)
            .context("Unexpected response: expected a list")?,
        _ => anyhow::bail!("Unexpected response: expected a list"),
    };
    serde_json::from_value(items).context("Failed to parse response")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_cannot_leave_its_path() {
        assert!(segment("my-fn_2.v", "function name").is_ok());
        for bad in [
            "",
            "..",
            "../auth/me",
            "a/b",
            "a?x=1",
            "a#b",
            "%2e%2e",
            "a b",
        ] {
            assert!(segment(bad, "function name").is_err(), "{bad:?}");
        }
    }

    #[test]
    fn default_api_url() {
        assert_eq!(DEFAULT_API_URL, "https://api.zylora.dev");
    }

    #[test]
    fn list_accepts_array_and_data_envelope() {
        let bare: Vec<u32> = list_from_value(serde_json::json!([1, 2])).unwrap();
        assert_eq!(bare, vec![1, 2]);
        let page: Vec<u32> =
            list_from_value(serde_json::json!({"data": [3], "pagination": {}})).unwrap();
        assert_eq!(page, vec![3]);
        assert!(list_from_value::<u32>(serde_json::json!({"nope": 1})).is_err());
    }
}
