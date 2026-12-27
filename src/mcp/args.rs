//! Typed MCP argument parsing helpers.

use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OutputFormat {
    Markdown,
    Json,
}

pub(crate) fn opt_format(args: &Value) -> std::result::Result<OutputFormat, String> {
    match opt_str(args, "format")? {
        None | Some("markdown") => Ok(OutputFormat::Markdown),
        Some("json") => Ok(OutputFormat::Json),
        Some(other) => Err(format!(
            "invalid format '{other}' (expected 'markdown' or 'json')"
        )),
    }
}

pub(crate) fn opt_slo(args: &Value) -> std::result::Result<Option<SloPolicy>, String> {
    let Some(obj) = opt_object(args, "slo")? else {
        return Ok(None);
    };
    let policy: SloPolicy =
        serde_json::from_value(obj).map_err(|e| format!("invalid 'slo': {e}"))?;
    policy
        .validate()
        .map_err(|e| format!("invalid 'slo': {e}"))?;
    if policy.is_empty() {
        return Ok(None);
    }
    Ok(Some(policy))
}

pub(crate) async fn await_race_cancellable<W: AsyncWrite + Unpin>(
    handle: RaceHandle,
    active_id: &Value,
    queue: &mut FrameQueue,
    out: &mut W,
) -> Result<Option<std::result::Result<RaceOutcome, String>>> {
    let mut finish_fut = Box::pin(handle.finish());
    loop {
        tokio::select! {
            res = &mut finish_fut => {
                return Ok(Some(res.map_err(|e| e.to_string())));
            }
            maybe = queue.rx.recv(), if !queue.stdin_eof => {
                match maybe {
                    None | Some(Ok(LineRead::Eof)) => {
                        queue.stdin_eof = true;
                    }
                    Some(Err(err)) => {
                        queue.io_error = Some(err);
                        queue.stdin_eof = true;
                    }
                    Some(Ok(frame)) => {
                        if let LineRead::Line(ref raw) = frame {
                            if let Some(cancel_id) = extract_cancelled_request_id(raw) {
                                if !active_id.is_null() && cancel_id == *active_id {
                                    drop(finish_fut);
                                    return Ok(None);
                                }
                                queue.cancel_queued(&cancel_id);
                                continue;
                            }
                        }
                        if let Err(LineRead::Line(raw)) = queue.push_pending(frame) {
                            if let Ok(v) = serde_json::from_str::<Value>(raw.trim()) {
                                if let Some(req_id) = v.get("id").filter(|id| !id.is_null()) {
                                    write(
                                        out,
                                        error(
                                            req_id.clone(),
                                            -32000,
                                            "server busy: pending request queue full",
                                        ),
                                    )
                                    .await?;
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

pub(crate) async fn call_tool<W: AsyncWrite + Unpin>(
    id: Value,
    msg: &Value,
    queue: &mut FrameQueue,
    out: &mut W,
    pricing: &McpPricing,
) -> Result<Option<Value>> {
    let params = &msg["params"];
    let name = params.get("name").and_then(Value::as_str).unwrap_or("");
    let args = match params.get("arguments") {
        None | Some(Value::Null) => json!({}),
        Some(v) if v.is_object() => v.clone(),
        Some(_) => {
            return Ok(Some(result(
                id,
                error_result("'arguments' must be a JSON object".into()),
            )));
        }
    };
    let outcome = match name {
        "llmrace_race" => match tool_race_cancellable(&args, &id, queue, out, pricing).await? {
            Some(res) => res,
            None => return Ok(None),
        },
        "llmrace_gate" => match tool_gate_cancellable(&args, &id, queue, out, pricing).await? {
            Some(res) => res,
            None => return Ok(None),
        },
        "llmrace_doctor" => tool_doctor().map(|text| ToolOutput {
            text,
            structured: None,
            is_error: false,
        }),
        "llmrace_list" => tool_list().map(|text| ToolOutput {
            text,
            structured: None,
            is_error: false,
        }),
        other => Err(format!("unknown tool '{other}'")),
    };
    match outcome {
        Ok(tool_out) => Ok(Some(result(id, render_tool_output(tool_out)))),
        Err(message) => Ok(Some(result(id, error_result(message)))),
    }
}

pub(crate) fn opt_usize_in_range(
    args: &Value,
    key: &str,
    min: usize,
    max: usize,
) -> Result<Option<usize>, String> {
    let Some(value) = args.get(key) else {
        return Ok(None);
    };
    let Some(raw) = value.as_u64() else {
        return Err(format!("'{key}' must be an integer in {min}..={max}"));
    };
    let parsed =
        usize::try_from(raw).map_err(|_| format!("'{key}' must be an integer in {min}..={max}"))?;
    if !(min..=max).contains(&parsed) {
        return Err(format!(
            "'{key}' must be an integer in {min}..={max}, got {parsed}"
        ));
    }
    Ok(Some(parsed))
}

pub(crate) fn opt_u64_in_range(
    args: &Value,
    key: &str,
    min: u64,
    max: u64,
) -> Result<Option<u64>, String> {
    let Some(value) = args.get(key) else {
        return Ok(None);
    };
    let Some(parsed) = value.as_u64() else {
        return Err(format!("'{key}' must be an integer in {min}..={max}"));
    };
    if !(min..=max).contains(&parsed) {
        return Err(format!(
            "'{key}' must be an integer in {min}..={max}, got {parsed}"
        ));
    }
    Ok(Some(parsed))
}

pub(crate) fn opt_f64_non_neg(args: &Value, key: &str) -> Result<Option<f64>, String> {
    let Some(value) = args.get(key) else {
        return Ok(None);
    };
    let Some(parsed) = value.as_f64() else {
        return Err(format!("'{key}' must be a finite nonnegative number"));
    };
    if !parsed.is_finite() || parsed < 0.0 {
        return Err(format!("'{key}' must be finite and nonnegative"));
    }
    Ok(Some(parsed))
}

pub(crate) fn opt_f64_in_range(
    args: &Value,
    key: &str,
    min: f64,
    max: f64,
) -> Result<Option<f64>, String> {
    let Some(value) = args.get(key) else {
        return Ok(None);
    };
    let Some(parsed) = value.as_f64() else {
        return Err(format!("'{key}' must be a finite number in {min}..={max}"));
    };
    if !parsed.is_finite() || !(min..=max).contains(&parsed) {
        return Err(format!(
            "'{key}' must be a finite number in {min}..={max}, got {parsed}"
        ));
    }
    Ok(Some(parsed))
}

pub(crate) fn opt_bool(args: &Value, key: &str) -> Result<Option<bool>, String> {
    let Some(value) = args.get(key) else {
        return Ok(None);
    };
    value
        .as_bool()
        .map(Some)
        .ok_or_else(|| format!("'{key}' must be a boolean"))
}

pub(crate) fn opt_str<'a>(args: &'a Value, key: &str) -> Result<Option<&'a str>, String> {
    let Some(value) = args.get(key) else {
        return Ok(None);
    };
    value
        .as_str()
        .map(Some)
        .ok_or_else(|| format!("'{key}' must be a string"))
}

pub(crate) fn opt_object(args: &Value, key: &str) -> Result<Option<Value>, String> {
    let Some(value) = args.get(key) else {
        return Ok(None);
    };
    if !value.is_object() {
        return Err(format!("'{key}' must be a JSON object"));
    }
    Ok(Some(value.clone()))
}

pub(crate) fn opt_images(args: &Value) -> Result<Vec<llmrace::image::ImageAttachment>, String> {
    let Some(value) = args.get("images") else {
        return Ok(Vec::new());
    };
    let Some(arr) = value.as_array() else {
        return Err("'images' must be an array of base64 data URI strings".into());
    };
    if arr.len() > llmrace::image::MAX_IMAGES_PER_PROMPT {
        return Err(format!(
            "'images' exceeds maximum of {} entries",
            llmrace::image::MAX_IMAGES_PER_PROMPT
        ));
    }
    let mut out = Vec::with_capacity(arr.len());
    for (idx, item) in arr.iter().enumerate() {
        let Some(uri) = item.as_str() else {
            return Err(format!(
                "'images[{idx}]' must be a 'data:image/<png|jpeg|webp|gif>;base64,...' string"
            ));
        };
        if !uri
            .get(..5)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("data:"))
        {
            return Err(format!(
                "'images[{idx}]' must be an inline 'data:image/<png|jpeg|webp|gif>;base64,...' URI (filesystem paths and remote URLs are not permitted over MCP)"
            ));
        }
        let parsed = llmrace::image::ImageAttachment::from_data_uri(uri)
            .map_err(|e| format!("'images[{idx}]': {e}"))?;
        out.push(parsed);
    }
    llmrace::image::validate_prompt_images(&out).map_err(|e| e.to_string())?;
    Ok(out)
}

pub(crate) async fn read_regular_file_bounded(
    path: &str,
    label: &'static str,
) -> Result<String, String> {
    read_regular_file_with_limit(path, label, MAX_FILE_BYTES).await
}

pub(crate) async fn read_regular_file_with_limit(
    path: &str,
    label: &'static str,
    max_bytes: usize,
) -> Result<String, String> {
    let path_owned = std::path::PathBuf::from(path);
    tokio::task::spawn_blocking(move || {
        llmrace::util::read_regular_file_bounded(&path_owned, max_bytes, label)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| format!("reading {label} {path}: task failed: {e}"))?
}

pub(crate) const MAX_PROVIDERS: usize = 64;

pub(crate) fn resolve_providers(args: &Value) -> Result<Vec<ProviderSpec>, String> {
    let names = args
        .get("providers")
        .and_then(Value::as_array)
        .ok_or("'providers' must be an array of provider ids")?;
    if names.is_empty() {
        return Err("'providers' must not be empty".to_string());
    }
    if names.len() > MAX_PROVIDERS {
        return Err(format!(
            "'providers' exceeds maximum of {MAX_PROVIDERS} entries"
        ));
    }
    let mut specs = Vec::with_capacity(names.len());
    for name in names {
        let name = name
            .as_str()
            .ok_or("each provider must be a string".to_string())?;
        specs.push(
            ProviderSpec::parse(name)
                .ok_or_else(|| format!("unknown provider '{name}' (try llmrace_list)"))?,
        );
    }
    Ok(specs)
}

pub(crate) fn resolve_mcp_judge(raw: &str) -> Result<llmrace::judge::JudgeConfig, String> {
    let (provider_id, model_override) = llmrace::judge::parse_judge_spec(raw)?;
    // Restrict MCP judges strictly to built-in registry providers (including "mock")
    // so untrusted MCP callers cannot inject arbitrary URLs or custom headers (SSRF).
    let spec = ProviderSpec::find(provider_id).ok_or_else(|| {
        format!(
            "unknown judge provider '{provider_id}' (only built-in providers are allowed; try llmrace_list)"
        )
    })?;
    let model = model_override
        .map(str::to_string)
        .unwrap_or_else(|| spec.default_model.to_string());
    let mut cfg = llmrace::judge::JudgeConfig::new(spec, model);
    cfg.concurrency = MCP_MAX_JUDGE_CONCURRENCY;
    cfg.timeout_secs = MCP_MAX_JUDGE_TIMEOUT_SECS;
    cfg.validate().map_err(|e| e.to_string())?;
    Ok(cfg)
}
