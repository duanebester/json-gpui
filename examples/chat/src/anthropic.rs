//! Minimal blocking Anthropic Messages API client for `examples/chat`.
//!
//! This is a deliberately tiny copy of the pattern used by
//! `chatai/src/services/agent/client.rs`. We only need the non-streaming
//! `/v1/messages` endpoint: send a system prompt + a list of user/assistant
//! turns, get back one completed assistant message, concatenate the text
//! blocks, and hand the resulting string off to the spec extractor.
//!
//! ## Why blocking?
//!
//! `smolhttp` is synchronous. The chat view drives requests from a GPUI
//! task via `smol::unblock(...)`, which runs the blocking call on
//! `smol`'s blocking-task pool and yields back to the foreground when the
//! response arrives. That keeps us off `tokio` and matches the rest of
//! the workspace.
//!
//! ## Why so few features?
//!
//! Tool calls, streaming, document blocks, and multi-modal content are
//! all out of scope for the v0.1 demo (see `docs/IMPL.md` §7.4). The
//! goal is just "send a prompt → get a `Spec` back" round-trips against a
//! real model.

use anyhow::{Result, anyhow};
use serde::{Deserialize, Serialize};

/// Default model used by the chat demo when the caller doesn't override it.
///
/// Sonnet is a good baseline for spec generation: it follows the catalog
/// prompt reliably and rarely wraps JSON in prose. Swap in Haiku for
/// latency-sensitive iteration or Opus for the hardest demo prompts.
pub const DEFAULT_MODEL: &str = "claude-sonnet-4-5-20250929";

/// Maximum tokens we ask for in the assistant response. Specs are tiny
/// compared to typical chat replies; 4k headroom is plenty for the demo
/// prompts and leaves the model room to think out loud before emitting
/// JSON if it needs to (we strip prose in the extractor).
pub const DEFAULT_MAX_TOKENS: u32 = 4096;

/// One turn in the conversation history sent to the API.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Message {
    /// Either `"user"` or `"assistant"`.
    pub role: Role,

    /// The turn's text. We only use plain text content blocks in this
    /// demo; the API accepts richer shapes but we don't need them.
    pub content: String,
}

impl Message {
    /// Build a user-role message.
    pub fn user(content: impl Into<String>) -> Self {
        Self {
            role: Role::User,
            content: content.into(),
        }
    }

    /// Build an assistant-role message.
    pub fn assistant(content: impl Into<String>) -> Self {
        Self {
            role: Role::Assistant,
            content: content.into(),
        }
    }
}

/// Conversation role. Anthropic's API requires alternating user/assistant
/// turns, starting with user.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    User,
    Assistant,
}

/// What we hand back to the chat view after a successful round-trip.
#[derive(Debug, Clone)]
pub struct AnthropicReply {
    /// Concatenated text from every `text` content block in the
    /// assistant's response. The extractor parses this into a `Spec`.
    pub text: String,

    /// Stop reason as reported by the API (`end_turn`, `max_tokens`, …).
    /// Surfaced for debugging; the demo doesn't act on it.
    #[allow(dead_code)]
    pub stop_reason: Option<String>,
}

// ---------------------------------------------------------------------------
// Wire types
// ---------------------------------------------------------------------------
//
// These mirror only the fields we read or write. Everything else is left
// off so unrelated API additions don't break deserialization.

#[derive(Debug, Serialize)]
struct ApiRequest<'a> {
    model: &'a str,
    max_tokens: u32,
    system: &'a str,
    messages: &'a [WireMessage<'a>],
}

#[derive(Debug, Serialize)]
struct WireMessage<'a> {
    role: &'a str,
    content: &'a str,
}

#[derive(Debug, Deserialize)]
struct ApiResponse {
    #[serde(default)]
    content: Vec<ContentBlock>,
    #[serde(default)]
    stop_reason: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type")]
enum ContentBlock {
    /// The only block type we read for the demo.
    #[serde(rename = "text")]
    Text { text: String },

    /// Anything else (tool_use, …) is preserved as-is by serde but
    /// ignored. We collapse it into a catch-all variant rather than
    /// rejecting the response so unknown future block types don't break
    /// us.
    #[serde(other)]
    Other,
}

/// Configuration for a single blocking request.
///
/// Held as a struct rather than positional args so callers can extend it
/// (temperature, tool definitions, …) without churning every call site.
#[derive(Debug, Clone)]
pub struct Request<'a> {
    pub api_key: &'a str,
    pub model: &'a str,
    pub system: &'a str,
    pub messages: &'a [Message],
    pub max_tokens: u32,
}

/// Send a non-streaming request to Anthropic's `/v1/messages` endpoint
/// and return the concatenated text of the assistant response.
///
/// Blocks on the calling thread; wrap in `smol::unblock(...)` from
/// async contexts.
pub fn send_blocking(request: Request<'_>) -> Result<AnthropicReply> {
    let wire_messages: Vec<WireMessage<'_>> = request
        .messages
        .iter()
        .map(|m| WireMessage {
            role: match m.role {
                Role::User => "user",
                Role::Assistant => "assistant",
            },
            content: &m.content,
        })
        .collect();

    let body = serde_json::to_string(&ApiRequest {
        model: request.model,
        max_tokens: request.max_tokens,
        system: request.system,
        messages: &wire_messages,
    })
    .map_err(|e| anyhow!("failed to serialize Anthropic request: {e}"))?;

    let response = smolhttp::Client::new("https://api.anthropic.com/v1/messages")
        .map_err(|e| anyhow!("failed to create HTTP client: {e}"))?
        .post()
        .headers(vec![
            ("x-api-key".to_string(), request.api_key.to_string()),
            ("anthropic-version".to_string(), "2023-06-01".to_string()),
            ("content-type".to_string(), "application/json".to_string()),
        ])
        .body(body.into())
        .send()
        .map_err(|e| anyhow!("Anthropic request failed: {e}"))?;

    let response_text = response.text();

    // Anthropic returns JSON with a top-level `error` object on failure.
    // We don't bother round-tripping that into a typed error — the raw
    // body is the most useful thing to surface to the user (and the
    // logs) when something goes wrong.
    if response_text.contains("\"error\"") && response_text.contains("\"type\"") {
        return Err(anyhow!("Anthropic API error: {response_text}"));
    }

    let parsed: ApiResponse = serde_json::from_str(&response_text).map_err(|e| {
        anyhow!("failed to parse Anthropic response: {e}\n\n--- body ---\n{response_text}")
    })?;

    let mut text = String::new();
    for block in parsed.content {
        if let ContentBlock::Text { text: t } = block {
            if !text.is_empty() {
                text.push('\n');
            }
            text.push_str(&t);
        }
    }

    if text.is_empty() {
        return Err(anyhow!(
            "Anthropic response contained no text blocks. \
             Raw body: {response_text}"
        ));
    }

    Ok(AnthropicReply {
        text,
        stop_reason: parsed.stop_reason,
    })
}
