use roomkit::model::ErrorRecord;
use serde_json::Value;

mod provider;
mod words;

/// A known engine or provider failure, classified: a fixed explanation that
/// never carries the error's text. A view shows it alone, except for a
/// provider's refusal (HTTP 4xx), whose words follow it on one line, cut at
/// 300 characters, any key in them masked and a link's path kept: see
/// `explain`. No other error body, prompt or credential reaches a client.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Diagnostic {
    /// Stable classification for logs and support.
    pub code: &'static str,
    /// Human-readable explanation and recovery guidance.
    pub summary: &'static str,
    /// HTTP failure status from the provider record or a complete text envelope.
    pub http_status: Option<u16>,
    /// Request tokens and server capacity, when the server reports both on a context refusal.
    pub context_tokens: Option<(u64, u64)>,
}

/// Failures known by fragments: any listed fragment of the lowercase error
/// selects the entry.
type Known = &'static [(&'static [&'static str], &'static str, &'static str)];

/// Known failures read before a context refusal, most specific first.
const KNOWN: Known = &[
    (
        &[
            "install it in the model library before sending a message",
            "select the installed gguf in the model library",
        ],
        "local_model_missing",
        "The selected local model needs installed weights. Open /models to download it or choose an installed model, then resend your message.",
    ),
    (
        // Uzu's Vulkan backend, when the GPU has no room left for a buffer.
        &["does not fit in memory"],
        "local_model_memory",
        "The local model does not fit in the GPU memory. Lower the agent's context capacity, close other applications that use the GPU, or choose a smaller model, then resend your message.",
    ),
    (
        &["model returned no visible answer"],
        "provider_empty_response",
        "The model returned no visible answer. Retry, or adjust the output limit and reasoning effort.",
    ),
    (
        &[
            "credit balance is too low",
            "insufficient credit",
            "credit balance is insufficient",
        ],
        provider::PAYMENT.0,
        provider::PAYMENT.1,
    ),
    (
        &[
            "rate limit exceeded",
            "rate_limit_error",
            "too many requests",
        ],
        provider::QUOTA.0,
        provider::QUOTA.1,
    ),
    (
        &[
            "overloaded_error",
            "provider is overloaded",
            "api is overloaded",
        ],
        provider::OVERLOADED.0,
        provider::OVERLOADED.1,
    ),
    (
        &["responses api only", "takes no function tools"],
        "provider_model_refused",
        "This model cannot serve this request on the configured API. Choose another model or use a connection that speaks its API.",
    ),
    (
        &["terminal text differs"],
        "responses_text_mismatch",
        "The Responses stream and its final text disagree. Check the provider adapter and stream diagnostics.",
    ),
    (
        &["without a terminal response"],
        "responses_missing_terminal",
        "The Responses stream ended before its completion event. Retry or check provider connectivity.",
    ),
    (
        &["unexpected namespace"],
        "responses_namespace_mismatch",
        "The Responses tool call names an unexpected namespace. Check the provider adapter and tool declarations.",
    ),
    (
        &["requires an encrypted reasoning item"],
        "responses_missing_reasoning",
        "The Responses provider omitted encrypted reasoning required to continue the tool conversation.",
    ),
    (
        &[
            "unfinished output items",
            "missing items",
            "completed items conflict",
        ],
        "responses_inconsistent_items",
        "The Responses stream contains incomplete or conflicting output items. No pending tool calls were executed.",
    ),
    (
        &[
            "provider's answer is malformed",
            "the provider answered with a body it could not read:",
        ],
        "provider_malformed",
        "The provider returned an invalid response. Check protocol compatibility and host diagnostics.",
    ),
    (
        &["account must sign in", "not authorized model usage"],
        "account_sign_in_required",
        "Sign in to the provider again and authorize model usage.",
    ),
    (
        &["provider credentials are unavailable"],
        "credentials_unavailable",
        "Provider credentials could not be refreshed. Check the connection and account.",
    ),
    (
        &["process_timeout"],
        "engine_timeout",
        "The engine processing deadline expired. Check host limits and whether another operation is still running.",
    ),
    (
        &["timed out", "timeout"],
        "provider_timeout",
        "Model request timed out. Increase the provider timeout in your configuration, then retry.",
    ),
];

/// A refusal past the model's context window: read after access and quota
/// failures, and before the generic rejection it usually comes with. Tools
/// often fill the window more than the conversation, so a new conversation
/// is not the only remedy.
const CONTEXT_LIMIT: (&str, &str) = (
    "context_limit",
    "The request exceeds the model's context limit. Disconnect tools, compact the conversation or start a new one, or use a model with more capacity.",
);

/// Known failures read after a context refusal, most specific first.
const AFTER_CONTEXT: Known = &[
    (
        &["connect", "dns"],
        "provider_unreachable",
        "Cannot reach the model server. Check its address, network and availability.",
    ),
    (
        &["not a chat completion", "stream failed"],
        "provider_stream_error",
        "Provider returned an invalid or interrupted response. Check server logs and protocol compatibility.",
    ),
    (
        &["cancel", "kit_closed"],
        "cancelled",
        "Execution was cancelled or the engine shut down. Completed tool actions are retained.",
    ),
];

impl Diagnostic {
    /// Classify an engine error without copying arbitrary upstream text.
    pub fn classify(error: &str) -> Self {
        let lower = error.to_ascii_lowercase();
        let http_status = provider::status(&lower);
        Self::describe(&lower, http_status, None, None)
    }

    /// Classify a recorded failure using the provider's attributes when available.
    pub fn from_record(record: &ErrorRecord) -> Self {
        if record.attributes.is_empty() || !is_provider_record(record) {
            return Self::classify(&record.message);
        }
        let attributes = &record.attributes;
        let lower = record.message.to_ascii_lowercase();
        // A null status means the provider received no status. An absent
        // attribute allows a complete text envelope to supply it.
        let status = match attributes.get("status_code") {
            Some(value) => value
                .as_u64()
                .filter(|s| (400..=599).contains(s))
                .map(|s| s as u16),
            None => provider::status(&lower),
        };
        let retryable = attributes
            .get("retryable")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        Self::describe(
            &lower,
            status,
            attributes.get("context_overflow").and_then(Value::as_bool),
            Some(retryable),
        )
    }

    fn describe(
        lower: &str,
        http_status: Option<u16>,
        overflow: Option<bool>,
        retryable: Option<bool>,
    ) -> Self {
        let known = |table: Known| {
            table
                .iter()
                .find(|(fragments, ..)| fragments.iter().any(|f| lower.contains(f)))
                .map(|(_, code, summary)| (*code, *summary))
        };
        let (code, summary) = provider::usage_limit(lower, http_status)
            .or_else(|| provider::priority(http_status))
            .or_else(|| (overflow == Some(true)).then_some(CONTEXT_LIMIT))
            .or_else(|| known(KNOWN))
            .or_else(|| provider::request(lower, http_status))
            .or_else(|| (overflow.is_none() && reads_as_context_overflow(lower)).then_some(CONTEXT_LIMIT))
            .or_else(|| provider::fallback(http_status))
            .or_else(|| known(AFTER_CONTEXT))
            .or_else(|| retryable.map(provider::unclassified))
            .unwrap_or((
                "engine_failed",
                "Engine execution failed. Check the host diagnostics; completed tool actions may remain.",
            ));
        Self {
            code,
            summary,
            http_status,
            context_tokens: (code == CONTEXT_LIMIT.0)
                .then(|| llama_counts(lower))
                .flatten(),
        }
    }

    /// Whether the provider refused the request as past the model's context
    /// window.
    pub(crate) fn exceeds_context(&self) -> bool {
        self.code == CONTEXT_LIMIT.0
    }
}

/// Whether `lower` is a refusal past the model's context window as the kit
/// reads one, or the kit's own failure when its compaction cannot make room
/// ("Context too large but …").
fn reads_as_context_overflow(lower: &str) -> bool {
    lower.contains("context too large")
        || lower.contains("(exceed_context_size_error)")
        || lower.contains("(exceed_context_size_error, ")
        || llama_counts(lower).is_some()
        || roomkit_ai::is_context_overflow_message(lower)
}

/// llama.cpp reports both tokenizer measurements in its HTTP error message.
fn llama_counts(lower: &str) -> Option<(u64, u64)> {
    let (_, rest) = lower.split_once("request (")?;
    let (needed, rest) = rest.split_once(" tokens) exceeds the available context size (")?;
    let (capacity, _) = rest.split_once(" tokens)")?;
    Some((needed.parse().ok()?, capacity.parse().ok()?))
}

/// A provider can be identified by its recorded class or provider attribute.
fn is_provider_record(record: &ErrorRecord) -> bool {
    matches!(
        record.error_type.as_str(),
        "ProviderError" | "roomkit.providers.ai.base:ProviderError"
    ) || roomkit_core::ops::failure_log::is_provider_error(record)
}

/// Keep the attributes of a native stream error or a failure returned by a
/// kit call, so both use the same classifier as a buffered delivery.
pub(crate) fn record(error: &(dyn std::error::Error + Send + Sync + 'static)) -> ErrorRecord {
    use roomkit::RoomKitError;

    if let Some(
        RoomKitError::Channel { error: inner, .. }
        | RoomKitError::Router(inner)
        | RoomKitError::Identity(inner)
        | RoomKitError::Lock(inner),
    ) = error.downcast_ref::<RoomKitError>()
        && is_provider_record(inner)
    {
        return inner.clone();
    }
    let wire = roomkit::turns::ErrorClasses::default().record(error);
    ErrorRecord {
        attributes: Box::new(wire.attributes),
        ..ErrorRecord::new(wire.kind, error.to_string())
    }
}

/// `diagnostic`'s summary for `error`, with the words a provider refused the
/// request with below it.
pub(crate) fn told(diagnostic: &Diagnostic, record: &ErrorRecord) -> String {
    if let Some((needed, capacity)) = diagnostic.context_tokens {
        return format!(
            "The request needs {needed} tokens. The server context limit is {capacity} tokens. Increase the context size or shorten the request and retry."
        );
    }
    if !is_provider_record(record) {
        return diagnostic.summary.to_owned();
    }
    match words::says(&record.message, diagnostic.http_status) {
        Some(words) => format!("{}\nProvider says: {words}", diagnostic.summary),
        None => diagnostic.summary.to_owned(),
    }
}

#[cfg(test)]
mod tests;
