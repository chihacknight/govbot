//! "Improve tagging quality": what the app needs to hand an issue to Claude. The loop itself runs
//! in Claude through the govbot MCP tools (`sample_topic_bills`, `preview_topic_definition`,
//! `measure_topic_definition`, `save_topic_definition`); the app only builds the request (src/home/improveTagging.ts).

use serde_json::Value;

use super::{app_cli, blocking, command, run_output, workspace};

/// The built-in issue definitions (`govbot issues --list`), so the request can name the current
/// keywords. An issue of the person's own is described by their own words instead.
#[tauri::command]
pub async fn issue_presets() -> Result<Value, String> {
    blocking(|| {
        let mut c = command(app_cli());
        c.args(["issues", "--list"]).current_dir(workspace());
        let out = run_output(c, "govbot issues --list")?;
        serde_json::from_str(&out).map_err(|e| format!("govbot issues --list: {e}"))
    })
    .await
}

/// One issue's definition as it is in govbot.yml now (`govbot issues --show`): its keywords and
/// whether it was changed on this computer. An error (an issue not defined here yet) means the
/// window shows the built-in definition or the person's words instead.
#[tauri::command]
pub async fn issue_show(slug: String) -> Result<Value, String> {
    blocking(move || {
        super::politicians::valid_tag(&slug)?;
        let mut c = command(app_cli());
        c.args(["issues", "--show", &slug]).current_dir(workspace()); // govbot-contract: issues
        let out = run_output(c, "govbot issues --show")?;
        serde_json::from_str(&out).map_err(|e| format!("govbot issues --show: {e}"))
    })
    .await
}
