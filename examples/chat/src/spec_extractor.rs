//! Pull a [`Spec`] out of a raw LLM reply.
//!
//! Models are *supposed* to emit pure JSON, but in practice they:
//!
//! - Wrap output in ` ```json … ``` ` (or ` ``` … ``` `) fences.
//! - Prepend a sentence like "Here's the UI you asked for:" before the
//!   JSON.
//! - Append a closing remark like "Let me know if you'd like changes!"
//!   after the closing brace.
//!
//! A tight system prompt cuts most of this down, but not all. The
//! extractor here runs a tiered strategy from cheapest to most tolerant:
//!
//! 1. **Whole-body parse.** If the reply already deserializes as a
//!    [`Spec`], we're done. Tight prompts with Sonnet hit this branch
//!    almost every time.
//! 2. **Fence-strip.** Pull the first ```` ``` ```` block out (with or
//!    without a `json` language tag) and parse that. Handles the common
//!    "wrapped in fences" failure mode.
//! 3. **Brace-walk.** Find the first `{` and walk forward, tracking
//!    string state and brace depth, until the matching `}`. Parse that
//!    substring. Handles the "prose before/after JSON" mode.
//!
//! Each step's parse error is preserved so callers can surface a useful
//! message when *all three* strategies fail.
//!
//! ## Strict vs. tolerant
//!
//! `docs/IMPL.md` §7.4 calls out that strict-mode (fail loudly on any
//! prose) and tolerant-mode (best-effort recovery) are both desirable.
//! [`extract`] is the tolerant default — it tries everything before
//! giving up. [`extract_strict`] only runs step 1, so callers iterating
//! on the system prompt can see exactly when the model is going off
//! the rails.

use anyhow::{Result, anyhow};
use json_gpui::Spec;

/// Best-effort spec extraction.
///
/// Tries (in order) whole-body parse, fence-strip parse, and
/// brace-walk parse. Returns the first one that succeeds, or an error
/// summarizing every attempt's failure if none do.
pub fn extract(reply: &str) -> Result<Spec> {
    let trimmed = reply.trim();

    let direct_err = match serde_json::from_str::<Spec>(trimmed) {
        Ok(spec) => return Ok(spec),
        Err(e) => e,
    };

    let fence_err = match extract_from_fence(trimmed) {
        Some(Ok(spec)) => return Ok(spec),
        Some(Err(e)) => Some(e),
        None => None,
    };

    let brace_err = match extract_from_braces(trimmed) {
        Some(Ok(spec)) => return Ok(spec),
        Some(Err(e)) => Some(e),
        None => None,
    };

    let mut detail = format!("direct parse: {direct_err}");
    if let Some(e) = fence_err {
        detail.push_str(&format!("\nfence-strip parse: {e}"));
    } else {
        detail.push_str("\nfence-strip parse: no fenced block found");
    }
    if let Some(e) = brace_err {
        detail.push_str(&format!("\nbrace-walk parse: {e}"));
    } else {
        detail.push_str("\nbrace-walk parse: no `{` found");
    }

    Err(anyhow!(
        "could not extract a Spec from the assistant reply.\n{detail}\n\n\
         --- raw reply ---\n{reply}"
    ))
}

/// Strict spec extraction.
///
/// Only succeeds when the *entire* reply (after `trim`) parses as a
/// [`Spec`]. Use this when iterating on the system prompt: it surfaces
/// any prose or fence the model emitted, instead of silently rescuing
/// it.
#[allow(dead_code)]
pub fn extract_strict(reply: &str) -> Result<Spec> {
    let trimmed = reply.trim();
    serde_json::from_str::<Spec>(trimmed)
        .map_err(|e| anyhow!("strict parse failed: {e}\n\n--- raw reply ---\n{reply}"))
}

/// Pull the first fenced block out of `s` (if any) and try to parse it
/// as a [`Spec`].
///
/// Returns:
/// - `None` — no fence found, caller should try another strategy.
/// - `Some(Ok(spec))` — fence found and parsed cleanly.
/// - `Some(Err(_))` — fence found but the contents wouldn't parse.
fn extract_from_fence(s: &str) -> Option<Result<Spec>> {
    // Look for the first ``` (optionally followed by a language tag).
    let start = s.find("```")?;
    let after_open = &s[start + 3..];

    // Skip an optional language tag and the newline that ends the
    // opening fence line. Models sometimes write ```json, ```JSON,
    // ```javascript, etc. — we accept anything up to the first
    // newline.
    let body_start_rel = after_open.find('\n').map(|i| i + 1).unwrap_or(0);
    let body_and_rest = &after_open[body_start_rel..];

    // The closing fence is the next ``` we see. If there isn't one,
    // assume the model forgot to close it and use the rest of the
    // string.
    let body = match body_and_rest.find("```") {
        Some(end) => &body_and_rest[..end],
        None => body_and_rest,
    };

    Some(
        serde_json::from_str::<Spec>(body.trim())
            .map_err(|e| anyhow!("fenced block did not parse: {e}")),
    )
}

/// Walk from the first `{` in `s` to its matching `}` and try to parse
/// the slice as a [`Spec`].
///
/// This is deliberately a tiny hand-rolled scanner rather than a
/// dependency. It tracks:
///
/// - `depth` — current nesting level of unescaped `{`/`}` pairs.
/// - `in_string` — whether we're currently inside a JSON string
///   literal (so braces in strings don't perturb depth).
/// - `escape` — whether the previous character inside a string was an
///   unescaped backslash.
///
/// Returns:
/// - `None` — no `{` found in the input.
/// - `Some(Ok(spec))` — found a balanced `{...}` slice that parsed.
/// - `Some(Err(_))` — found a slice but it wouldn't parse, or the
///   braces never balanced.
fn extract_from_braces(s: &str) -> Option<Result<Spec>> {
    let bytes = s.as_bytes();
    let start = bytes.iter().position(|&b| b == b'{')?;

    let mut depth: usize = 0;
    let mut in_string = false;
    let mut escape = false;
    let mut end: Option<usize> = None;

    for (i, &b) in bytes.iter().enumerate().skip(start) {
        if in_string {
            if escape {
                escape = false;
            } else if b == b'\\' {
                escape = true;
            } else if b == b'"' {
                in_string = false;
            }
            continue;
        }

        match b {
            b'"' => in_string = true,
            b'{' => depth += 1,
            b'}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    end = Some(i + 1);
                    break;
                }
            }
            _ => {}
        }
    }

    let end = match end {
        Some(e) => e,
        None => {
            return Some(Err(anyhow!(
                "found `{{` at byte {start} but never reached a matching `}}`"
            )));
        }
    };

    let candidate = &s[start..end];
    Some(
        serde_json::from_str::<Spec>(candidate)
            .map_err(|e| anyhow!("brace-walk slice did not parse: {e}")),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINIMAL_SPEC: &str = r#"{
      "root": "r",
      "elements": {
        "r": { "type": "Label", "props": { "text": "hi" } }
      }
    }"#;

    #[test]
    fn direct_parse_round_trips() {
        let spec = extract(MINIMAL_SPEC).expect("direct parse");
        assert_eq!(spec.root, "r");
    }

    #[test]
    fn fence_with_json_tag() {
        let reply = format!("Here you go:\n\n```json\n{MINIMAL_SPEC}\n```\n");
        let spec = extract(&reply).expect("fence-strip parse");
        assert_eq!(spec.root, "r");
    }

    #[test]
    fn fence_without_language_tag() {
        let reply = format!("```\n{MINIMAL_SPEC}\n```");
        let spec = extract(&reply).expect("untagged fence parse");
        assert_eq!(spec.root, "r");
    }

    #[test]
    fn unterminated_fence_still_parses() {
        // Some models forget the closing fence. We should still be
        // able to recover via brace-walk even if fence-strip also
        // produces something.
        let reply = format!("```json\n{MINIMAL_SPEC}\n");
        let spec = extract(&reply).expect("recovers from unterminated fence");
        assert_eq!(spec.root, "r");
    }

    #[test]
    fn prose_before_and_after_json() {
        let reply = format!(
            "Sure! Here's the spec you requested:\n\n{MINIMAL_SPEC}\n\nLet me know if you'd like changes."
        );
        let spec = extract(&reply).expect("brace-walk parse");
        assert_eq!(spec.root, "r");
    }

    #[test]
    fn braces_inside_strings_do_not_throw_off_walk() {
        // The label's text contains a literal `{`, which a naive
        // depth counter would treat as opening a new object.
        let spec_with_brace_in_string = r#"{
          "root": "r",
          "elements": {
            "r": { "type": "Label", "props": { "text": "a { b } c" } }
          }
        }"#;
        let reply = format!("preamble\n\n{spec_with_brace_in_string}\n\npostamble");
        let spec = extract(&reply).expect("brace-walk handles strings");
        assert_eq!(spec.root, "r");
    }

    #[test]
    fn escaped_quotes_inside_strings_are_handled() {
        let weird = r#"{
          "root": "r",
          "elements": {
            "r": { "type": "Label", "props": { "text": "she said \"hi}\"" } }
          }
        }"#;
        let reply = format!("note: {weird} done");
        let spec = extract(&reply).expect("brace-walk handles escapes");
        assert_eq!(spec.root, "r");
    }

    #[test]
    fn strict_rejects_fenced_input() {
        let reply = format!("```json\n{MINIMAL_SPEC}\n```");
        assert!(
            extract_strict(&reply).is_err(),
            "strict mode must not unwrap fences"
        );
    }

    #[test]
    fn empty_reply_errors_clearly() {
        let err = extract("").unwrap_err().to_string();
        assert!(err.contains("could not extract a Spec"));
    }

    #[test]
    fn malformed_json_errors_surface_every_attempt() {
        let reply = "```json\n{not even valid}\n```";
        let err = extract(reply).unwrap_err().to_string();
        assert!(err.contains("direct parse:"));
        assert!(err.contains("fence-strip parse:"));
    }
}
