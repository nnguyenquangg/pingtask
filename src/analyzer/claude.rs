//! Claude Code CLI provider (`claude -p`), using the user's existing login.

use anyhow::{Context, Result, anyhow};
use serde_json::Value;
use std::process::Command;

use super::{Provider, TIMEOUT, parse_json_text, run_with_stdin};

pub struct Claude {
    pub bin: String,
    /// `TT_CLAUDE_MODEL`, e.g. `haiku` or `sonnet`; CLI default when unset.
    pub model: Option<String>,
}

impl Default for Claude {
    fn default() -> Self {
        Self {
            bin: std::env::var("TT_CLAUDE_BIN").unwrap_or_else(|_| "claude".into()),
            model: std::env::var("TT_CLAUDE_MODEL")
                .ok()
                .filter(|m| !m.is_empty()),
        }
    }
}

impl Claude {
    /// Arguments that keep the model a pure text-to-JSON function: no tools, no MCP servers,
    /// no settings (so no hooks), no skills or slash commands, no saved session.
    pub fn args(&self, schema: &Value) -> Vec<String> {
        let mut args: Vec<String> = [
            "-p",
            "--output-format",
            "json",
            "--tools",
            "",
            "--strict-mcp-config",
            "--disable-slash-commands",
            "--setting-sources",
            "",
            "--no-session-persistence",
            "--json-schema",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        args.push(schema.to_string());
        if let Some(m) = &self.model {
            args.push("--model".into());
            args.push(m.clone());
        }
        args
    }
}

impl Provider for Claude {
    fn name(&self) -> &str {
        "claude"
    }

    fn complete(&self, prompt: &str, schema: &Value) -> Result<Value> {
        let mut cmd = Command::new(&self.bin);
        cmd.args(self.args(schema));
        // A fresh empty directory: no project CLAUDE.md or settings are picked up.
        let dir = tempfile::tempdir()?;
        cmd.current_dir(dir.path());
        let out = run_with_stdin(cmd, prompt, TIMEOUT)?;
        parse_reply(&out)
    }
}

/// `claude -p --output-format json` prints one result object; with `--json-schema` the
/// validated value is in `structured_output`, otherwise `result` holds the text.
pub fn parse_reply(stdout: &str) -> Result<Value> {
    let reply: Value = serde_json::from_str(stdout.trim()).context("claude output is not JSON")?;
    if reply.get("is_error").and_then(Value::as_bool) == Some(true) {
        // Same fields as a failed exit: `api_error_status` (e.g. 429) and `result`.
        let detail = super::stdout_error_text(stdout.trim().as_bytes());
        let detail: String = crate::sanitize(&detail).chars().take(200).collect();
        let msg = format!("claude reported an error: {detail}");
        return Err(if super::is_outage(&detail.to_lowercase()) {
            super::Unavailable(msg).into()
        } else {
            anyhow!(msg)
        });
    }
    if let Some(v) = reply.get("structured_output").filter(|v| !v.is_null()) {
        return Ok(v.clone());
    }
    let text = reply
        .get("result")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("claude output has no result"))?;
    parse_json_text(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn args_disable_tools_and_mcp() {
        let c = Claude {
            bin: "claude".into(),
            model: Some("haiku".into()),
        };
        let a = c.args(&json!({"type": "object"}));
        let pos = a.iter().position(|x| x == "--tools").unwrap();
        assert_eq!(a[pos + 1], "");
        assert!(a.contains(&"--strict-mcp-config".to_string()));
        assert!(a.contains(&"--disable-slash-commands".to_string()));
        assert!(a.contains(&"--no-session-persistence".to_string()));
        assert_eq!(a[a.len() - 2..], ["--model".to_string(), "haiku".into()]);
    }

    #[test]
    fn parses_structured_output_then_result_text() {
        let v = parse_reply(
            r#"{"type":"result","is_error":false,"result":"","structured_output":{"tasks":[]}}"#,
        )
        .unwrap();
        assert_eq!(v, json!({"tasks": []}));
        let v = parse_reply(
            r#"{"is_error":false,"result":"```json\n{\"tasks\":[{\"title\":\"x\"}]}\n```"}"#,
        )
        .unwrap();
        assert_eq!(v["tasks"][0]["title"], "x");
        let e =
            parse_reply(r#"{"is_error":true,"result":"API Error: 429 rate limit"}"#).unwrap_err();
        assert!(e.downcast_ref::<super::super::Unavailable>().is_some());
        let e = parse_reply(r#"{"is_error":true,"api_error_status":529,"result":"API Error"}"#)
            .unwrap_err();
        assert!(e.downcast_ref::<super::super::Unavailable>().is_some());
        let e = parse_reply(r#"{"is_error":true,"result":"Prompt is too long"}"#).unwrap_err();
        assert!(e.downcast_ref::<super::super::Unavailable>().is_none());
    }
}
