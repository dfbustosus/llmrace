//! Live model discovery (`--models`) across every wire protocol.

use super::{
    anthropic_auth, bearer_or_none, build_request_headers, check_status, format_reqwest_error,
    gemini_auth, merge_header_maps, openai_auth, resolve_custom_headers, sign_bedrock_request,
    vertex_bearer_token, RequestAuth,
};
use crate::error::{Error, Result};
use crate::provider::spec::{self, ProviderSpec, Wire};
use serde_json::Value;

const MAX_MODELS_BODY_BYTES: usize = 4 * 1024 * 1024;

/// URL derivation via `Url::join` — proper RFC 3986 semantics instead of
/// string surgery, so custom endpoints with query strings, ports or trailing
/// paths resolve correctly.
fn models_url_for_spec(spec: &ProviderSpec, suffix: &str, replace_last: bool) -> Result<String> {
    let base = reqwest::Url::parse(&spec.endpoint)
        .map_err(|e| Error::Config(format!("invalid endpoint for {}: {e}", spec.id)))?;
    if !matches!(base.scheme(), "http" | "https") {
        return Err(Error::Config(format!(
            "invalid endpoint scheme for {}: {}",
            spec.id,
            base.scheme()
        )));
    }
    let mut url = base.clone();
    if replace_last {
        // ".../chat/completions" -> ".../chat" -> join("models") -> ".../models"
        let mut segments = base.path_segments().map(Iterator::collect::<Vec<_>>);
        if let Some(segs) = segments.as_mut() {
            if segs.last() == Some(&"completions") {
                segs.pop();
            }
            url.set_path(&segs.join("/"));
        }
    }
    url.join(suffix)
        .map(|u| u.to_string())
        .map_err(|e| Error::Config(format!("cannot join models path for {}: {e}", spec.id)))
}

fn ollama_tags_url(spec: &ProviderSpec) -> Result<String> {
    let mut base = reqwest::Url::parse(&spec.endpoint)
        .map_err(|e| Error::Config(format!("invalid endpoint for {}: {e}", spec.id)))?;
    if !matches!(base.scheme(), "http" | "https") {
        return Err(Error::Config(format!(
            "invalid endpoint scheme for {}: {}",
            spec.id,
            base.scheme()
        )));
    }
    base.set_query(None);
    base.set_fragment(None);
    let mut segs: Vec<String> = base
        .path_segments()
        .map(|iter| iter.map(str::to_string).collect())
        .unwrap_or_default();
    while segs.last().is_some_and(String::is_empty) {
        segs.pop();
    }
    let suffix = if segs.is_empty() {
        base.set_path("/");
        "api/tags"
    } else {
        base.set_path(&format!("/{}", segs.join("/")));
        "tags"
    };
    base.join(suffix)
        .map(|u| u.to_string())
        .map_err(|e| Error::Config(format!("cannot join tags path for {}: {e}", spec.id)))
}

/// Lists the models a provider currently offers, via its models endpoint.
///
/// OpenAI-compatible providers answer `GET …/models` with
/// `{"data":[{"id":…}]}`; Anthropic uses the same shape, Gemini returns
/// `{"models":[{"name":"models/<id>"}]}`, native Ollama answers
/// `GET …/api/tags` with `{"models":[{"name":…}]}`, and Cohere an array of
/// `{"name":…}`. The mock wire has no models endpoint.
pub async fn list_models(client: &reqwest::Client, spec: &ProviderSpec) -> Result<Vec<String>> {
    if spec.wire == Wire::Mock {
        return Err(Error::Config(format!(
            "{}: mock provider has no model listing",
            spec.id
        )));
    }
    if spec.wire == Wire::Bedrock {
        let region = spec::safe_env_segment("AWS_REGION", "us-east-1");
        let url = format!("https://bedrock.{region}.amazonaws.com/foundation-models");
        return list_bedrock_models(client, spec, &url).await;
    }
    let (url, headers) = if spec.wire == Wire::Vertex {
        // Resolve custom headers before network OAuth exchange so invalid
        // or colliding headers fail fast without touching GCP.
        let custom = resolve_custom_headers(spec)?;
        let region = spec::safe_env_segment("GOOGLE_CLOUD_REGION", "us-central1");
        let token = vertex_bearer_token(client).await?;
        let base = super::auth_headers(&RequestAuth::Bearer(token))?;
        (
            format!("https://{region}-aiplatform.googleapis.com/v1/publishers/google/models"),
            merge_header_maps(base, custom),
        )
    } else {
        let (url, auth) = match spec.wire {
            Wire::OpenAiCompat => {
                let key = spec.api_key()?;
                (
                    models_url_for_spec(spec, "models", true)?,
                    openai_auth(spec, key),
                )
            }
            Wire::OpenAiResponses => {
                let key = spec.api_key()?;
                (
                    models_url_for_spec(spec, "models", false)?,
                    openai_auth(spec, key),
                )
            }
            Wire::Anthropic => {
                let key = spec.api_key()?;
                (
                    models_url_for_spec(spec, "models", false)?,
                    anthropic_auth(key),
                )
            }
            Wire::Gemini => {
                let key = spec.api_key()?;
                (
                    spec.endpoint
                        .split("/models")
                        .next()
                        .unwrap_or(spec.endpoint.as_ref())
                        .trim_end_matches('/')
                        .to_string()
                        + "/models",
                    gemini_auth(key),
                )
            }
            Wire::Cohere => {
                let key = spec.api_key()?;
                (
                    spec.endpoint.trim_end_matches("/chat").to_string() + "/models",
                    bearer_or_none(key),
                )
            }
            Wire::Ollama => {
                let key = spec.api_key()?;
                (ollama_tags_url(spec)?, openai_auth(spec, key))
            }
            Wire::Bedrock | Wire::Vertex | Wire::Mock => unreachable!("handled above"),
        };
        let headers = build_request_headers(spec, &auth)?;
        (url, headers)
    };
    let resp = client
        .get(&url)
        .headers(headers)
        .send()
        .await
        .map_err(|e| Error::Stream(format_reqwest_error(Some(&spec.id), e)))?;
    let resp = check_status(spec, resp).await?;
    let raw = crate::util::read_body_capped(resp, MAX_MODELS_BODY_BYTES)
        .await
        .map_err(|e| Error::Stream(format_reqwest_error(Some(&spec.id), e)))?;
    let body: Value = serde_json::from_str(&raw)
        .map_err(|e| Error::Stream(format!("{}: invalid models response: {e}", spec.id)))?;
    let mut ids: Vec<String> = Vec::new();
    if let Some(data) = body.get("data").and_then(Value::as_array) {
        for m in data {
            if let Some(id) = m.get("id").and_then(Value::as_str) {
                ids.push(id.to_string());
            }
        }
    } else if let Some(models) = body.get("models").and_then(Value::as_array) {
        for m in models {
            if let Some(name) = m.get("name").and_then(Value::as_str) {
                // Gemini/Vertex names look like "models/gemini-2.0-flash";
                // Ollama tags (e.g. "hf.co/org/model:latest") must stay verbatim.
                let id = if matches!(spec.wire, Wire::Gemini | Wire::Vertex) {
                    name.rsplit('/').next().unwrap_or(name)
                } else {
                    name
                };
                if !id.is_empty() {
                    ids.push(id.to_string());
                }
            }
        }
    } else if let Some(arr) = body.as_array() {
        for m in arr {
            if let Some(name) = m.get("name").and_then(Value::as_str) {
                ids.push(name.to_string());
            }
        }
    }
    ids.sort();
    ids.dedup();
    Ok(ids)
}

/// GET ListFoundationModels with SigV4, returning model ids.
async fn list_bedrock_models(
    client: &reqwest::Client,
    spec: &ProviderSpec,
    url: &str,
) -> Result<Vec<String>> {
    let parsed = reqwest::Url::parse(url)
        .map_err(|e| Error::Config(format!("invalid bedrock models url: {e}")))?;
    let request = sign_bedrock_request(
        client,
        spec,
        reqwest::Method::GET,
        parsed,
        Vec::new(),
        "application/json",
    )?;
    let resp = request
        .send()
        .await
        .map_err(|e| Error::Stream(format_reqwest_error(Some(&spec.id), e)))?;
    let resp = check_status(spec, resp).await?;
    let raw = crate::util::read_body_capped(resp, MAX_MODELS_BODY_BYTES)
        .await
        .map_err(|e| Error::Stream(format_reqwest_error(Some(&spec.id), e)))?;
    let body: Value = serde_json::from_str(&raw)
        .map_err(|e| Error::Stream(format!("{}: invalid models response: {e}", spec.id)))?;
    let mut ids: Vec<String> = Vec::new();
    if let Some(models) = body.get("modelSummaries").and_then(Value::as_array) {
        for m in models {
            if let Some(id) = m.get("modelId").and_then(Value::as_str) {
                ids.push(id.to_string());
            }
        }
    }
    ids.sort();
    ids.dedup();
    Ok(ids)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn models_url_resolves_anthropic_openai_and_responses_and_rejects_bad_scheme() {
        assert_eq!(
            models_url_for_spec(&ProviderSpec::anthropic(), "models", false).expect("anthropic"),
            "https://api.anthropic.com/v1/models"
        );
        assert_eq!(
            models_url_for_spec(&ProviderSpec::openai(), "models", true).expect("openai"),
            "https://api.openai.com/v1/models"
        );
        assert_eq!(
            models_url_for_spec(&ProviderSpec::openai_responses(), "models", false)
                .expect("responses"),
            "https://api.openai.com/v1/models"
        );
        let mut bad = ProviderSpec::openai();
        bad.endpoint = std::sync::Arc::from("file:///etc/passwd");
        assert!(models_url_for_spec(&bad, "models", true).is_err());
    }

    #[test]
    fn ollama_tags_url_handles_standard_trailing_slash_subpath_root_and_bad_scheme() {
        let mut spec = ProviderSpec::ollama_native();
        assert_eq!(
            ollama_tags_url(&spec).expect("default"),
            "http://localhost:11434/api/tags"
        );

        spec.endpoint = std::sync::Arc::from("http://localhost:11434/api/chat/");
        assert_eq!(
            ollama_tags_url(&spec).expect("trailing slash"),
            "http://localhost:11434/api/tags"
        );

        spec.endpoint = std::sync::Arc::from("https://proxy:8443/ollama/api/chat?x=1#frag");
        assert_eq!(
            ollama_tags_url(&spec).expect("subpath with query"),
            "https://proxy:8443/ollama/api/tags"
        );

        spec.endpoint = std::sync::Arc::from("http://localhost:11434/");
        assert_eq!(
            ollama_tags_url(&spec).expect("bare root"),
            "http://localhost:11434/api/tags"
        );

        spec.endpoint = std::sync::Arc::from("file:///etc/passwd");
        assert!(ollama_tags_url(&spec).is_err());
    }
}
