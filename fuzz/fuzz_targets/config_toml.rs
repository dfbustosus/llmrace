#![no_main]

use libfuzzer_sys::fuzz_target;
use llmrace::provider::Sampling;

const MAX_INPUT_BYTES: usize = 16 * 1024;

fuzz_target!(|data: &[u8]| {
    if data.len() > MAX_INPUT_BYTES {
        return;
    }
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };

    if let Ok(cfg) = llmrace::config::Config::from_toml_str(text) {
        for profile in cfg.profiles.values() {
            let sampling = Sampling {
                temperature: profile.temperature,
                top_p: profile.top_p,
                seed: profile.seed,
                system: profile.system.clone(),
                json_output: None,
            };
            let _ = sampling.checked();
        }
    }

    let _ = llmrace::suite::parse(text);
});
