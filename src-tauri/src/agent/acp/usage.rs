//! Account quota / usage-left reader for external ACP harnesses (e.g.
//! `agy usage --json`).

use std::process::Stdio;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::client::{AcpClient, AcpClientCallbacks};
use crate::agent::childproc::command as childproc_command;
use crate::config::ExternalHarnessConfig;

const USAGE_TIMEOUT: Duration = Duration::from_secs(10);

/// One quota window (e.g. 5-hour or weekly remaining fraction).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalUsageBucketDto {
    pub id: String,
    pub name: String,
    pub window: String,
    pub remaining_fraction: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reset_time: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// One model-family quota group (e.g. `"Gemini Models"` or `"Claude and GPT models"`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalUsageGroupDto {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub buckets: Vec<ExternalUsageBucketDto>,
}

/// Full usage snapshot for an external ACP harness.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalHarnessUsageDto {
    pub harness_id: String,
    pub groups: Vec<ExternalUsageGroupDto>,
}

/// Parse `agy usage --json` stdout into an [`ExternalHarnessUsageDto`].
pub fn parse_usage_json(harness_id: &str, raw: &str) -> Result<ExternalHarnessUsageDto, String> {
    let val: Value =
        serde_json::from_str(raw.trim()).map_err(|e| format!("invalid usage JSON: {e}"))?;
    let groups_val = val
        .pointer("/command/data/groups")
        .or_else(|| val.get("groups"))
        .and_then(Value::as_array)
        .ok_or_else(|| "usage JSON missing groups array".to_string())?;

    let mut groups = Vec::with_capacity(groups_val.len());
    for g in groups_val {
        let Some(name) = g.get("name").and_then(Value::as_str) else {
            continue;
        };
        let description = g
            .get("description")
            .and_then(Value::as_str)
            .map(str::to_string);
        let mut buckets = Vec::new();
        if let Some(arr) = g.get("buckets").and_then(Value::as_array) {
            for b in arr {
                let Some(frac) = b.get("remaining_fraction").and_then(Value::as_f64) else {
                    continue;
                };
                let id = b
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let bname = b
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or(&id)
                    .to_string();
                let window = b
                    .get("window")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let reset_time = b
                    .get("reset_time")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                let bdesc = b
                    .get("description")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                buckets.push(ExternalUsageBucketDto {
                    id,
                    name: bname,
                    window,
                    remaining_fraction: frac.clamp(0.0, 1.0),
                    reset_time,
                    description: bdesc,
                });
            }
        }
        if !buckets.is_empty() {
            groups.push(ExternalUsageGroupDto {
                name: name.to_string(),
                description,
                buckets,
            });
        }
    }

    Ok(ExternalHarnessUsageDto {
        harness_id: harness_id.to_string(),
        groups,
    })
}

// codex-acp exposes account limits through ACP without opening a conversation.
fn parse_quota(harness_id: &str, pools: &[Value]) -> ExternalHarnessUsageDto {
    let mut groups = Vec::new();
    for pool in pools {
        let Some(id) = pool["poolId"].as_str() else {
            continue;
        };
        let mut buckets = Vec::new();
        for meter in pool["meters"].as_array().into_iter().flatten() {
            let (Some(key), Some(used)) =
                (meter["meterId"].as_str(), meter["usedPercent"].as_f64())
            else {
                continue;
            };
            let duration = meter["window"].as_str().unwrap_or_default();
            let window = match duration {
                "P7D" => "weekly".to_owned(),
                d if d.starts_with("PT") => d[2..].to_ascii_lowercase(),
                d => d.trim_start_matches('P').to_ascii_lowercase(),
            };
            buckets.push(ExternalUsageBucketDto {
                id: key.to_owned(),
                name: meter["label"].as_str().unwrap_or(key).to_owned(),
                window,
                remaining_fraction: (1. - used / 100.).clamp(0., 1.),
                reset_time: meter["resetsAt"].as_str().map(str::to_owned),
                description: None,
            });
        }
        if !buckets.is_empty() {
            groups.push(ExternalUsageGroupDto {
                name: if id == "codex" {
                    "Codex"
                } else {
                    pool["label"].as_str().unwrap_or(id)
                }
                .to_owned(),
                description: pool["description"].as_str().map(str::to_owned),
                buckets,
            });
        }
    }
    ExternalHarnessUsageDto {
        harness_id: harness_id.to_owned(),
        groups,
    }
}

async fn fetch_quota(harness: &ExternalHarnessConfig) -> Result<ExternalHarnessUsageDto, String> {
    let client = AcpClient::spawn(
        &harness.command,
        &harness.args,
        &harness.env,
        &std::env::temp_dir(),
        AcpClientCallbacks::default(),
    )
    .map_err(|e| e.to_string())?;
    let result = tokio::time::timeout(USAGE_TIMEOUT, async {
        client.initialize().await?;
        client
            .request::<_, Value>("quota/status", &serde_json::json!({}))
            .await
    })
    .await;
    client.close_and_kill(None).await;
    let value = result
        .map_err(|_| format!("timed out fetching quota for '{}'", harness.id))?
        .map_err(|e| e.to_string())?;
    let pools = value["pools"].as_array().ok_or("missing quota pools")?;
    Ok(parse_quota(&harness.id, pools))
}

pub async fn fetch_acp_usage(
    harness: &ExternalHarnessConfig,
) -> Result<ExternalHarnessUsageDto, String> {
    let executable = std::path::Path::new(&harness.command)
        .file_stem()
        .and_then(|s| s.to_str());
    if harness.id == "codex-acp" || executable.is_some_and(|s| s.eq_ignore_ascii_case("codex-acp"))
    {
        return fetch_quota(harness).await;
    }
    let mut cmd = childproc_command(&harness.command);
    cmd.args(["usage", "--json"])
        .envs(&harness.env)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    let output = tokio::time::timeout(USAGE_TIMEOUT, cmd.output())
        .await
        .map_err(|_| format!("timed out fetching usage for '{}'", harness.id))?
        .map_err(|e| format!("failed to run '{} usage --json': {e}", harness.command))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "'{} usage --json' exited with {}: {}",
            harness.command,
            output.status,
            stderr.trim()
        ));
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    parse_usage_json(&harness.id, &stdout)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_agy_usage_json_groups_and_buckets() {
        let sample = r#"{
            "status": "SUCCESS",
            "command": {
                "name": "usage",
                "data": {
                    "groups": [
                        {
                            "name": "Gemini Models",
                            "description": "Models within this group: Gemini 4 Neon",
                            "buckets": [
                                {
                                    "id": "gemini-weekly",
                                    "name": "Weekly Limit Remaining",
                                    "window": "weekly",
                                    "remaining_fraction": 0.951,
                                    "reset_time": "2026-12-20T08:44:24Z"
                                },
                                {
                                    "id": "gemini-5h",
                                    "name": "Five Hour Limit Remaining",
                                    "window": "5h",
                                    "remaining_fraction": 0.805,
                                    "reset_time": "2026-12-13T15:26:22Z"
                                }
                            ]
                        }
                    ]
                }
            }
        }"#;

        let parsed = parse_usage_json("antigravity", sample).unwrap();
        assert_eq!(parsed.harness_id, "antigravity");
        assert_eq!(parsed.groups.len(), 1);
        assert_eq!(parsed.groups[0].name, "Gemini Models");
        assert_eq!(parsed.groups[0].buckets.len(), 2);
        assert_eq!(parsed.groups[0].buckets[1].window, "5h");
        assert!((parsed.groups[0].buckets[1].remaining_fraction - 0.805).abs() < 1e-6);
    }

    #[tokio::test]
    #[ignore = "requires codex login and codex-acp on PATH"]
    async fn installed_codex_acp_discovers_models_and_reads_quota_without_a_prompt() {
        let harness: ExternalHarnessConfig = serde_json::from_value(serde_json::json!({
            "id":"codex-acp", "name":"Codex", "command":"codex-acp"
        }))
        .unwrap();
        let models = crate::agent::acp::discovery::probe_acp_harness(&harness)
            .await
            .unwrap();
        assert!(models
            .iter()
            .any(|m| !m.id.is_empty() && !m.thinking_levels.is_empty()));
        let usage = fetch_acp_usage(&harness).await.unwrap();
        assert!(usage
            .groups
            .iter()
            .any(|g| g.name == "Codex" && !g.buckets.is_empty()));
    }

    #[test]
    fn codex_quota_converts_percent_and_iso_windows() {
        let dto = parse_quota("codex-acp", serde_json::json!([{"poolId":"codex","meters":[
            {"meterId":"primary","window":"PT5H","usedPercent":35,"resetsAt":"2027-01-02T00:00:00Z"},
            {"meterId":"secondary","window":"P7D","usedPercent":102}
        ]}]).as_array().unwrap());
        let b = &dto.groups[0].buckets;
        assert_eq!(b[0].remaining_fraction, 0.65);
        assert_eq!(b[0].window, "5h");
        assert_eq!(b[0].reset_time.as_deref(), Some("2027-01-02T00:00:00Z"));
        assert_eq!(b[1].window, "weekly");
        assert_eq!(b[1].remaining_fraction, 0.);
    }
}
