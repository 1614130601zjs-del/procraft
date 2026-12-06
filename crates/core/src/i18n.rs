use std::collections::HashMap;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    LazyLock, RwLock,
};

mod simplified_chinese;

type Messages = [(&'static str, &'static str)];

static LANGUAGE: LazyLock<RwLock<HashMap<&'static str, &'static str>>> =
    LazyLock::new(|| RwLock::new(HashMap::new()));
static SIMPLIFIED_CHINESE: AtomicBool = AtomicBool::new(false);

fn is_simplified_chinese(tag: &str) -> bool {
    let tag = tag
        .split(['.', '@'])
        .next()
        .unwrap_or_default()
        .replace('_', "-")
        .to_ascii_lowercase();
    matches!(
        tag.as_str(),
        "zh" | "zh-cn" | "zh-sg" | "zh-my" | "zh-hans"
    ) || tag.starts_with("zh-cn-")
        || tag.starts_with("zh-sg-")
        || tag.starts_with("zh-my-")
        || tag.starts_with("zh-hans-")
}

#[uniffi::export]
pub fn configure_app_language(preferred: Vec<String>) -> HashMap<String, String> {
    let use_chinese = preferred.iter().any(|tag| is_simplified_chinese(tag));
    let mut messages = HashMap::new();
    if use_chinese {
        for &(source, translated) in simplified_chinese::MESSAGES {
            messages.insert(source, translated);
        }
    }
    let native = messages
        .iter()
        .map(|(&source, &translated)| (source.to_owned(), translated.to_owned()))
        .collect();
    *LANGUAGE.write().unwrap_or_else(|e| e.into_inner()) = messages;
    SIMPLIFIED_CHINESE.store(use_chinese, Ordering::Relaxed);
    native
}

pub fn app_language() -> &'static str {
    if SIMPLIFIED_CHINESE.load(Ordering::Relaxed) {
        "zh-Hans"
    } else {
        "en"
    }
}

pub fn tr(source: &str) -> &str {
    LANGUAGE
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .get(source)
        .copied()
        .unwrap_or(source)
}

pub fn trf(source: &str, args: &[(&str, &dyn std::fmt::Display)]) -> String {
    use std::fmt::Write as _;

    let template = tr(source);
    let mut output = String::new();
    let mut rest = template;
    while let Some((before, after_open)) = rest.split_once('{') {
        output.push_str(before);
        let Some((key, after_close)) = after_open.split_once('}') else {
            output.push('{');
            output.push_str(after_open);
            return output;
        };
        if let Some((_, value)) = args.iter().find(|(name, _)| *name == key) {
            let _ = write!(output, "{value}");
        } else {
            output.push('{');
            output.push_str(key);
            output.push('}');
        }
        rest = after_close;
    }
    output.push_str(rest);
    output
}
