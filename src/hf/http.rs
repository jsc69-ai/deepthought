//! HTTP-Abstraktion (`HfHttp`) mit Redirect-Behandlung ohne Token-Weitergabe.

use super::*;

/// Anfrage an die HuggingFace-Schnittstelle.
pub struct HfRequest {
    pub url: String,
    pub bearer: Option<String>,
    pub range: Option<String>,
}

impl std::fmt::Debug for HfRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HfRequest")
            .field("url", &self.url)
            .field("bearer", &self.bearer.as_ref().map(|_| "<redacted>"))
            .field("range", &self.range)
            .finish()
    }
}

/// Gestreamte Antwort; der Body wird nie vollständig in den Speicher geladen.
pub struct HfResponse {
    pub status: u16,
    pub content_length: Option<u64>,
    pub content_range: Option<String>,
    pub location: Option<String>,
    /// `Link`-Header; HuggingFace verweist damit auf weitere Seiten einer Liste.
    pub link: Option<String>,
    pub body: Box<dyn Read + Send>,
}

impl std::fmt::Debug for HfResponse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HfResponse")
            .field("status", &self.status)
            .field("content_length", &self.content_length)
            .field("content_range", &self.content_range)
            .field("location", &self.location)
            .field("link", &self.link)
            .finish_non_exhaustive()
    }
}

/// Injizierbare HTTP-Schnittstelle für HuggingFace.
pub trait HfHttp: Send {
    fn send(&self, request: &HfRequest) -> Result<HfResponse, String>;
}

/// Reale HTTP-Umsetzung mit deaktivierten automatischen Weiterleitungen.
///
/// Weiterleitungen werden im Client manuell verfolgt, damit ein Token nur an
/// `https://huggingface.co` und nie an ein Weiterleitungsziel gesendet wird.
pub struct RealHfHttp {
    pub(super) client: Client,
}

impl RealHfHttp {
    pub fn new() -> Result<Self, String> {
        Self::with_idle_timeout(IDLE_TIMEOUT)
    }

    /// `idle` begrenzt beim blockierenden Client das Warten auf die Antwort und
    /// jeden einzelnen Lesevorgang, nicht die Gesamtdauer eines Downloads.
    pub(super) fn with_idle_timeout(idle: Duration) -> Result<Self, String> {
        let client = Client::builder()
            .redirect(Policy::none())
            .connect_timeout(Duration::from_secs(10))
            .timeout(idle)
            .build()
            .map_err(|error| format!("HTTP-Client für HuggingFace nicht verfügbar: {error}"))?;
        Ok(Self { client })
    }
}

impl HfHttp for RealHfHttp {
    fn send(&self, request: &HfRequest) -> Result<HfResponse, String> {
        let mut builder = self.client.get(&request.url);
        if let Some(token) = &request.bearer {
            let allowed = Url::parse(&request.url)
                .ok()
                .is_some_and(|url| url.scheme() == "https" && url.host_str() == Some(HF_HOST));
            if allowed {
                builder = builder.bearer_auth(token);
            }
        }
        if let Some(range) = &request.range {
            builder = builder.header(reqwest::header::RANGE, range);
        }
        let response = builder.send().map_err(|error| {
            format!(
                "Netzwerkanfrage an HuggingFace fehlgeschlagen: {}",
                error.without_url()
            )
        })?;
        let status = response.status().as_u16();
        let content_length = response.content_length();
        let content_range = header_text(&response, "content-range");
        let location = header_text(&response, "location");
        let link = header_text(&response, "link");
        Ok(HfResponse {
            status,
            content_length,
            content_range,
            location,
            link,
            body: Box::new(response),
        })
    }
}

pub(super) fn header_text(response: &reqwest::blocking::Response, name: &str) -> Option<String> {
    response
        .headers()
        .get(name)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned)
}
