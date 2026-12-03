//! Codex CLI provider (`codex exec`), using the user's existing login.

use anyhow::{Context, Result};
use serde_json::Value;
use std::process::Command;

use super::{Provider, TIMEOUT, parse_json_text, run_with_stdin};

pub struct Codex {
    pub bin: String,
    /// `TT_CODEX_MODEL`; CLI default when unset.
    pub model: Option<String>,
}

impl Default for Codex {
    fn default() -> Self {
        Self {
            bin: std::env::var("TT_CODEX_BIN").unwrap_or_else(|_| "codex".into()),
            model: std::env::var("TT_CODEX_MODEL")
                .ok()
                .filter(|m| !m.is_empty()),
        }
    }
}

impl Codex {
    /// No tools: the shell and exec tools, apps, browser and web search are turned off and the
    /// user's config.toml (MCP servers) is not loaded, so message text cannot make the model
    /// run or read anything. The read-only sandbox stays on as a second fence. No saved
    /// session; prompt from stdin (`-`).
    pub fn args(&self, schema_file: &str, out_file: &str) -> Vec<String> {
        let mut args: Vec<String> = [
            "exec",
            "--ignore-user-config",
            "--disable",
            "shell_tool",
            "--disable",
            "unified_exec",
            "--disable",
            "apps",
            "--disable",
            "browser_use",
            "--disable",
            "browser_use_external",
            "--disable",
            "in_app_browser",
            "--disable",
            "tool_suggest",
            "--disable",
            "browser_use_full_cdp_access",
            "--disable",
            "computer_use",
            "--disable",
            "in_app_local_automation",
            "--disable",
            "code_mode_host",
            "--disable",
            "multi_agent",
            "--disable",
            "view_image",
            "--disable",
            "image_generation",
            "--disable",
            "plugins",
            "--disable",
            "hooks",
            "--disable",
            "skill_search",
            "--disable",
            "daemon_auto_start",
            "-c",
            "web_search=\"disabled\"",
            "-s",
            "read-only",
            "--skip-git-repo-check",
            "--ephemeral",
            "--color",
            "never",
            "--output-schema",
            schema_file,
            "-o",
            out_file,
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        if let Some(m) = &self.model {
            args.push("-m".into());
            args.push(m.clone());
        }
        args.push("-".into());
        args
    }
}

impl Provider for Codex {
    fn name(&self) -> &str {
        "codex"
    }

    fn complete(&self, prompt: &str, schema: &Value) -> Result<Value> {
        let dir = tempfile::tempdir()?;
        let schema_file = dir.path().join("schema.json");
        let out_file = dir.path().join("out.json");
        std::fs::write(&schema_file, schema.to_string())?;
        let mut cmd = Command::new(&self.bin);
        cmd.args(self.args(&schema_file.to_string_lossy(), &out_file.to_string_lossy()));
        cmd.current_dir(dir.path());
        run_with_stdin(cmd, prompt, TIMEOUT)?;
        let text = std::fs::read_to_string(&out_file)
            .context("codex wrote no final message (output file missing)")?;
        parse_json_text(&text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn args_are_read_only_and_read_stdin() {
        let c = Codex {
            bin: "codex".into(),
            model: None,
        };
        let a = c.args("/s.json", "/o.json");
        let pos = a.iter().position(|x| x == "-s").unwrap();
        assert_eq!(a[pos + 1], "read-only");
        assert!(a.contains(&"--ephemeral".to_string()));
        assert_eq!(a.last().unwrap(), "-");
        assert!(!a.iter().any(|x| x.contains("dangerously")));
        assert!(a.contains(&"--ignore-user-config".to_string()));
        for feature in [
            "shell_tool",
            "unified_exec",
            "apps",
            "browser_use",
            "computer_use",
            "plugins",
            "hooks",
            "multi_agent",
        ] {
            assert!(
                a.windows(2).any(|w| w[0] == "--disable" && w[1] == feature),
                "{feature} not disabled"
            );
        }
    }

    #[test]
    fn parse_json_text_handles_fences() {
        assert_eq!(parse_json_text("{\"a\":1}").unwrap()["a"], 1);
        assert_eq!(parse_json_text("```json\n{\"a\":2}\n```").unwrap()["a"], 2);
        assert!(parse_json_text("sure! here you go").is_err());
    }
}
