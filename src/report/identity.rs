//! Request and experiment identity hashing and workload citation helpers.

use crate::bench::LaneSummary;

/// The prompts a race sent, so `race.json` can name them.
#[derive(Debug, Clone)]
pub struct SentPrompts<'a> {
    /// Text a one-string race sent. A workload replaces it, round by round.
    pub prompt: &'a str,
    /// Workload drawn in measured-round order. Empty for a one-string race.
    pub workload: &'a [crate::workload::WorkloadPrompt],
    /// Warmup rounds. Measured rounds start after these, matching the engine.
    pub warmup: usize,
}

/// Hex SHA-256 of the request a race made: the prompt or workload (including
/// `expect`), `max_tokens`, sampling, the system prompt, and the tool task.
///
/// `tools` is the task name when `--tools` is set, and absent otherwise.
/// Unset sampling fields are empty. Round count is not part of the hash:
/// a longer sample of the same request stays the same request.
#[must_use]
pub fn request_sha256(
    sent_prompt: &str,
    workload: &[crate::workload::WorkloadPrompt],
    sampling: &crate::provider::Sampling,
    max_tokens: u64,
    tools: Option<&str>,
) -> String {
    request_sha256_with_images(sent_prompt, &[], workload, sampling, max_tokens, tools)
}

/// Hex SHA-256 of a request including any race-level multimodal `images`.
///
/// When both `images` and every workload item's `images` are empty, emits the
/// exact byte-for-byte digest of [`request_sha256`]. When images are attached,
/// hashes `(media_type, raw_bytes_sha256)` so an image loaded from disk and
/// the same image passed as a `data:` URI yield the exact same digest.
#[must_use]
pub fn request_sha256_with_images(
    sent_prompt: &str,
    images: &[crate::image::ImageAttachment],
    workload: &[crate::workload::WorkloadPrompt],
    sampling: &crate::provider::Sampling,
    max_tokens: u64,
    tools: Option<&str>,
) -> String {
    let mut body = String::from("llmrace-request-v1\n");
    push_field(&mut body, "max_tokens", &max_tokens.to_string());
    push_field(&mut body, "temperature", &fmt_opt_f64(sampling.temperature));
    push_field(&mut body, "top_p", &fmt_opt_f64(sampling.top_p));
    push_field(
        &mut body,
        "seed",
        &sampling.seed.map(|s| s.to_string()).unwrap_or_default(),
    );
    push_field(
        &mut body,
        "system",
        sampling.system.as_deref().unwrap_or(""),
    );
    if let Some(json_output) = &sampling.json_output {
        let value = match json_output {
            crate::provider::JsonOutput::Object => "object".to_string(),
            crate::provider::JsonOutput::Schema(schema) => schema.to_string(),
        };
        push_field(&mut body, "json_output", &value);
    }
    if let Some(effort) = sampling.reasoning_effort {
        push_field(&mut body, "reasoning_effort", effort.as_str());
    }
    if let Some(budget) = sampling.thinking_budget {
        push_field(&mut body, "thinking_budget", &budget.to_string());
    }
    if let Some(cache) = sampling.prompt_cache {
        push_field(&mut body, "prompt_cache", cache.as_str());
    }
    push_field(&mut body, "tools", tools.unwrap_or(""));
    if workload.is_empty() {
        push_field(&mut body, "prompt", sent_prompt);
        push_images_field(&mut body, images);
        push_field(&mut body, "workload", "");
    } else {
        push_field(&mut body, "prompt", "");
        let mut blob = String::new();
        for item in workload {
            push_field(&mut blob, "id", &item.id);
            push_field(&mut blob, "prompt", &item.prompt);
            push_field(&mut blob, "expect", item.expect.as_deref().unwrap_or(""));
            if item.expect_match != crate::workload::ExpectMatch::Exact {
                push_field(&mut blob, "match", item.expect_match.as_str());
            }
            if let Some(system) = &item.system {
                push_field(&mut blob, "system", system);
            }
            if !item.messages.is_empty() {
                let mut turns = String::new();
                for message in &item.messages {
                    push_field(&mut turns, "role", message.role.as_str());
                    push_field(&mut turns, "content", &message.content);
                }
                push_field(&mut blob, "messages", &turns);
            }
            if let Some(tool) = &item.tool {
                push_field(&mut blob, "tool", &tool.name);
                push_field(&mut blob, "tool_description", &tool.description);
                push_field(&mut blob, "tool_parameters", &tool.parameters.to_string());
            }
            if !item.tools.is_empty() {
                let mut tools_blob = String::new();
                for tool in &item.tools {
                    push_field(&mut tools_blob, "name", &tool.name);
                    push_field(&mut tools_blob, "description", &tool.description);
                    push_field(&mut tools_blob, "parameters", &tool.parameters.to_string());
                }
                push_field(&mut blob, "tools", &tools_blob);
            }
            if let Some(expect_tool) = &item.expect_tool {
                push_field(&mut blob, "expect_tool", expect_tool);
            }
            if let Some(rubric) = &item.rubric {
                push_field(&mut blob, "rubric", rubric);
            }
            push_images_field(&mut blob, &item.images);
        }
        push_field(&mut body, "workload", &blob);
    }
    crate::provider::sha256_hex(body.as_bytes())
}

fn push_images_field(out: &mut String, images: &[crate::image::ImageAttachment]) {
    if images.is_empty() {
        return;
    }
    let mut imgs_blob = String::new();
    for img in images {
        push_field(&mut imgs_blob, "media_type", img.media_type().as_mime());
        push_field(&mut imgs_blob, "sha256", img.sha256());
    }
    push_field(out, "images", &imgs_blob);
}

fn push_field(out: &mut String, name: &str, value: &str) {
    out.push_str(name);
    out.push(' ');
    out.push_str(&value.len().to_string());
    out.push('\n');
    out.push_str(value);
    out.push('\n');
}

/// Identity of execution settings as well as the request. Round count is
/// deliberately excluded so a longer sample can compare to its baseline.
/// Sweep variants include the actual resolved prompt texts.
pub fn experiment_sha256(
    config: &crate::bench::BenchConfig,
    variants: &[(String, String)],
) -> String {
    hash_experiment_manifest(&experiment_manifest(config, variants))
}

/// Execution settings recorded alongside the hash so it can be independently
/// reconstructed. The request itself is identified by its existing hash.
pub fn experiment_manifest(
    config: &crate::bench::BenchConfig,
    variants: &[(String, String)],
) -> serde_json::Value {
    experiment_manifest_with(config, variants)
}

pub(super) fn experiment_manifest_with<S: serde::Serialize>(
    config: &crate::bench::BenchConfig,
    variants: &[(S, S)],
) -> serde_json::Value {
    let request = request_sha256_with_images(
        &config.prompt,
        &config.images,
        &config.workload,
        &config.sampling,
        config.max_tokens,
        config.tools.then_some(config.tool_task.as_str()),
    );
    let mut manifest = serde_json::json!({
        "measurement_version": 2,
        "request_sha256": request,
        "concurrency": config.concurrency,
        "warmup": config.warmup,
        "warmup_mode": match config.warmup_mode {
            crate::bench::WarmupMode::SamePrompt => "same-prompt",
            crate::bench::WarmupMode::ConnectionProbe => "probe",
        },
        "retries": config.retries,
        "timeout_secs": config.timeout_secs,
        "duration_secs": config.duration_secs,
        "variants": variants,
    });
    if config.arrival_mode.is_open_loop() {
        if let Some(map) = manifest.as_object_mut() {
            map.insert(
                "arrival_mode".to_string(),
                serde_json::json!(config.arrival_mode.kind_name()),
            );
            if let Some(rps) = config.arrival_mode.target_rps().filter(|r| r.is_finite()) {
                map.insert("target_rps".to_string(), serde_json::json!(rps));
            }
            map.insert(
                "max_in_flight".to_string(),
                serde_json::json!(config.effective_max_in_flight()),
            );
        }
    }
    if let Some(map) = manifest.as_object_mut() {
        if let Some(rubric) = &config.rubric {
            let rubric_sha = crate::provider::sha256_hex(rubric.as_bytes());
            map.insert("rubric_sha256".to_string(), serde_json::json!(rubric_sha));
        }
        if let Some(provider) = &config.judge_provider {
            map.insert("judge_provider".to_string(), serde_json::json!(provider));
        }
        if let Some(model) = &config.judge_model {
            map.insert("judge_model".to_string(), serde_json::json!(model));
        }
    }
    manifest
}

pub(super) fn hash_experiment_manifest(manifest: &serde_json::Value) -> String {
    crate::provider::sha256_hex(manifest.to_string().as_bytes())
}

fn fmt_opt_f64(value: Option<f64>) -> String {
    value.map(|v| format!("{v:?}")).unwrap_or_default()
}

/// Prompt ids in measured-round order, and the SHA-256 of the prompt
/// texts those rounds sent, joined with a newline.
pub(super) fn citation(sent: &SentPrompts<'_>, rounds: usize) -> (Vec<String>, String) {
    let mut ids = Vec::with_capacity(rounds);
    let mut texts = Vec::with_capacity(rounds);
    for i in 0..rounds {
        let (id, text) =
            crate::workload::prompt_for(sent.prompt, sent.workload, sent.warmup, sent.warmup + i);
        if !sent.workload.is_empty() {
            ids.push(id.to_string());
        }
        texts.push(text.to_string());
    }
    let hash = crate::provider::sha256_hex(texts.join("\n").as_bytes());
    (ids, hash)
}

pub(super) fn counted_rounds(summaries: &[LaneSummary], fallback: usize) -> usize {
    let n = summaries
        .iter()
        .map(|s| s.measured_rounds())
        .max()
        .unwrap_or(0);
    if n == 0 {
        fallback
    } else {
        n
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::{PromptCache, ReasoningEffort, Sampling};

    #[test]
    fn request_sha256_preserves_default_digest_and_distinguishes_reasoning_controls() {
        let default_hash = request_sha256("hi", &[], &Sampling::default(), 64, None);
        assert_eq!(
            default_hash, "acd0e8f2cb3ffd0133daf910a2aa6e5a44ccaf587a05c8b73a98c50339dc1b22",
            "default Sampling request_sha256 must remain backward-compatible"
        );

        let off_hash = request_sha256(
            "hi",
            &[],
            &Sampling {
                reasoning_effort: Some(ReasoningEffort::Off),
                ..Sampling::default()
            },
            64,
            None,
        );
        let zero_budget_hash = request_sha256(
            "hi",
            &[],
            &Sampling {
                thinking_budget: Some(0),
                ..Sampling::default()
            },
            64,
            None,
        );
        let high_hash = request_sha256(
            "hi",
            &[],
            &Sampling {
                reasoning_effort: Some(ReasoningEffort::High),
                ..Sampling::default()
            },
            64,
            None,
        );
        let budget_hash = request_sha256(
            "hi",
            &[],
            &Sampling {
                thinking_budget: Some(2048),
                ..Sampling::default()
            },
            64,
            None,
        );
        let cache_5m_hash = request_sha256(
            "hi",
            &[],
            &Sampling {
                prompt_cache: Some(PromptCache::Ephemeral5m),
                ..Sampling::default()
            },
            64,
            None,
        );
        let cache_1h_hash = request_sha256(
            "hi",
            &[],
            &Sampling {
                prompt_cache: Some(PromptCache::Ephemeral1h),
                ..Sampling::default()
            },
            64,
            None,
        );

        assert_ne!(off_hash, default_hash, "Some(Off) must differ from None");
        assert_ne!(
            zero_budget_hash, default_hash,
            "Some(0) must differ from None"
        );
        assert_ne!(
            off_hash, zero_budget_hash,
            "Some(Off) must differ from Some(0)"
        );
        assert_ne!(high_hash, off_hash);
        assert_ne!(budget_hash, zero_budget_hash);
        assert_ne!(
            cache_5m_hash, default_hash,
            "5m cache must differ from None"
        );
        assert_ne!(
            cache_1h_hash, default_hash,
            "1h cache must differ from None"
        );
        assert_ne!(cache_5m_hash, cache_1h_hash, "5m cache must differ from 1h");
    }

    #[test]
    fn experiment_sha256_preserves_closed_loop_manifest_and_distinguishes_open_loop() {
        use crate::bench::{ArrivalMode, BenchConfig};

        let closed = BenchConfig {
            prompt: "hi".into(),
            max_tokens: 64,
            ..BenchConfig::default()
        };
        let closed_manifest = experiment_manifest(&closed, &[]);
        let closed_obj = closed_manifest.as_object().expect("manifest object");
        assert_eq!(
            closed_obj.len(),
            9,
            "closed-loop manifest must keep exact 9 keys"
        );
        assert!(!closed_obj.contains_key("arrival_mode"));
        assert!(!closed_obj.contains_key("target_rps"));
        assert!(!closed_obj.contains_key("max_in_flight"));
        let closed_hash = experiment_sha256(&closed, &[]);
        assert_eq!(
            closed_hash, "d2cd5a2dbfc06a5af2f117f6c0dd8f31d1ef755714153155cb1cc28373b60c37",
            "closed-loop experiment_sha256 must remain byte-for-byte backward-compatible"
        );

        let const_default_cap = BenchConfig {
            arrival_mode: ArrivalMode::ConstantRps(10.0),
            max_in_flight: None,
            ..closed.clone()
        };
        let const_explicit_64 = BenchConfig {
            arrival_mode: ArrivalMode::ConstantRps(10.0),
            max_in_flight: Some(ArrivalMode::DEFAULT_MAX_IN_FLIGHT),
            ..closed.clone()
        };
        let const_cap_16 = BenchConfig {
            arrival_mode: ArrivalMode::ConstantRps(10.0),
            max_in_flight: Some(16),
            ..closed.clone()
        };
        let const_20rps = BenchConfig {
            arrival_mode: ArrivalMode::ConstantRps(20.0),
            max_in_flight: None,
            ..closed.clone()
        };
        let poisson_10rps = BenchConfig {
            arrival_mode: ArrivalMode::PoissonRps(10.0),
            max_in_flight: None,
            ..closed.clone()
        };

        let h_default = experiment_sha256(&const_default_cap, &[]);
        let h_64 = experiment_sha256(&const_explicit_64, &[]);
        let h_16 = experiment_sha256(&const_cap_16, &[]);
        let h_20 = experiment_sha256(&const_20rps, &[]);
        let h_poisson = experiment_sha256(&poisson_10rps, &[]);

        assert_ne!(h_default, closed_hash);
        assert_eq!(
            h_default, h_64,
            "None and Some(DEFAULT_MAX_IN_FLIGHT) must hash identically"
        );
        assert_ne!(h_default, h_16, "max_in_flight must affect experiment hash");
        assert_ne!(h_default, h_20, "target_rps must affect experiment hash");
        assert_ne!(
            h_default, h_poisson,
            "constant vs poisson must affect experiment hash"
        );

        let open_manifest = experiment_manifest(&poisson_10rps, &[]);
        assert_eq!(open_manifest["arrival_mode"], "poisson");
        assert_eq!(open_manifest["target_rps"], 10.0);
        assert_eq!(open_manifest["max_in_flight"], 64);
    }

    #[test]
    fn identity_hashes_distinguish_multi_tools_expect_tool_rubric_and_judge() {
        use crate::bench::BenchConfig;
        use crate::tools::ToolDefinition;
        use crate::workload::WorkloadPrompt;

        let base_item = WorkloadPrompt::text("p1", "Hello");
        let h_base = request_sha256(
            "hi",
            std::slice::from_ref(&base_item),
            &Sampling::default(),
            64,
            None,
        );

        let mut with_tools = base_item.clone();
        with_tools.tools = vec![ToolDefinition {
            name: "get_time".into(),
            description: "Clock".into(),
            parameters: serde_json::json!({"type": "object"}),
        }];
        let h_tools = request_sha256(
            "hi",
            std::slice::from_ref(&with_tools),
            &Sampling::default(),
            64,
            None,
        );
        assert_ne!(h_tools, h_base);

        let mut with_expect = with_tools.clone();
        with_expect.expect_tool = Some("get_time".into());
        let h_expect = request_sha256(
            "hi",
            std::slice::from_ref(&with_expect),
            &Sampling::default(),
            64,
            None,
        );
        assert_ne!(h_expect, h_tools);

        let mut with_rubric = with_expect.clone();
        with_rubric.rubric = Some("Must be accurate".into());
        let h_rubric = request_sha256(
            "hi",
            std::slice::from_ref(&with_rubric),
            &Sampling::default(),
            64,
            None,
        );
        assert_ne!(h_rubric, h_expect);

        let base_cfg = BenchConfig {
            prompt: "hi".into(),
            max_tokens: 64,
            ..BenchConfig::default()
        };
        let judge_cfg = BenchConfig {
            rubric: Some("Grade strictly".into()),
            judge_provider: Some("openai".into()),
            judge_model: Some("gpt-4o-mini".into()),
            ..base_cfg.clone()
        };
        let manifest = experiment_manifest(&judge_cfg, &[]);
        assert_eq!(manifest["judge_provider"], "openai");
        assert_eq!(manifest["judge_model"], "gpt-4o-mini");
        assert_eq!(
            manifest["rubric_sha256"].as_str().map(str::len),
            Some(64),
            "rubric_sha256 must be a 64-char hex digest"
        );
        assert_ne!(
            experiment_sha256(&base_cfg, &[]),
            experiment_sha256(&judge_cfg, &[])
        );
    }

    #[test]
    fn request_sha256_with_images_preserves_text_hash_and_matches_data_uri_vs_bytes() {
        use crate::bench::BenchConfig;
        use crate::image::ImageAttachment;
        use crate::workload::WorkloadPrompt;

        let text_hash = request_sha256("hi", &[], &Sampling::default(), 64, None);
        let empty_imgs_hash =
            request_sha256_with_images("hi", &[], &[], &Sampling::default(), 64, None);
        assert_eq!(
            text_hash, empty_imgs_hash,
            "empty images must leave request_sha256 byte-for-byte unchanged"
        );

        let png_bytes = [
            0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, b'I', b'H',
            b'D', b'R', 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00,
            0x00,
        ];
        let from_bytes = ImageAttachment::from_bytes(&png_bytes).expect("png");
        let from_uri = ImageAttachment::from_data_uri(&from_bytes.to_data_uri()).expect("uri");
        let jpeg = ImageAttachment::from_bytes(&[0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10]).expect("jpg");

        let h_bytes = request_sha256_with_images(
            "hi",
            std::slice::from_ref(&from_bytes),
            &[],
            &Sampling::default(),
            64,
            None,
        );
        let h_uri = request_sha256_with_images(
            "hi",
            std::slice::from_ref(&from_uri),
            &[],
            &Sampling::default(),
            64,
            None,
        );
        let h_jpeg = request_sha256_with_images(
            "hi",
            std::slice::from_ref(&jpeg),
            &[],
            &Sampling::default(),
            64,
            None,
        );

        assert_ne!(h_bytes, text_hash);
        assert_eq!(
            h_bytes, h_uri,
            "raw bytes and data URI must hash identically"
        );
        assert_ne!(
            h_bytes, h_jpeg,
            "different images must produce distinct digests"
        );

        // Workload prompt images also affect request_sha256 and experiment_sha256
        let plain_wl = vec![WorkloadPrompt::text("v1", "Describe")];
        let img_wl = vec![WorkloadPrompt::text("v1", "Describe").with_image(from_bytes.clone())];
        assert_ne!(
            request_sha256("", &plain_wl, &Sampling::default(), 64, None),
            request_sha256("", &img_wl, &Sampling::default(), 64, None)
        );

        let cfg_img = BenchConfig {
            prompt: "hi".into(),
            max_tokens: 64,
            images: vec![from_bytes],
            ..BenchConfig::default()
        };
        assert_eq!(
            experiment_manifest(&cfg_img, &[])["request_sha256"].as_str(),
            Some(h_bytes.as_str())
        );
    }
}
