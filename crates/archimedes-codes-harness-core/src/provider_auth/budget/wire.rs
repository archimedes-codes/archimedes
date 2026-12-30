//! LiteLLM budget wire-parse types and HTTP pollers (`/key/info`,
//! `/v2/user/info` + `/user/info` fallback, `/team/info?team_id=…`).

use serde::Deserialize;

use super::{classify_status, should_probe, BudgetEndpoint, DenialMemory, PollStatus};

// ── the wire-parse types ────────────────────────────────────────────────────
//
// Lenient by design: `#[serde(default)]` on every field and NO
// `deny_unknown_fields` — the LiteLLM JSON is the authority and it carries many
// fields this task ignores. Two eras of `/key/info` are accepted (the
// documented `info` sub-object and the modern top-level keys), because proxies
// in the wild serve both.

/// `/key/info` (see the module docs for the two accepted eras).
///
/// THE WIRE IS SNAKE_CASE (LiteLLM is a FastAPI app and its models are
/// snake_case), so these INBOUND types carry the field names as the wire spells
/// them and add camelCase `alias`es for a proxy that camelCases. DEVIATION from
/// the plan, which put `#[serde(rename_all = "camelCase")]` on the parse types:
/// that would have rejected every documented LiteLLM response body (`max_budget`
/// would only match a `maxBudget` key) and silently produced `None` facts for a
/// perfectly readable endpoint. camelCase belongs on the OUTBOUND DTO
/// (`commands::settings::ProviderBudgetDto`) and only there.
#[derive(Debug, Clone, PartialEq, Deserialize)]
struct KeyInfoResponse {
    #[serde(default)]
    info: Option<KeyInfoBody>,
    #[serde(default)]
    spend: Option<f64>,
    #[serde(default, alias = "maxBudget")]
    max_budget: Option<f64>,
    #[serde(default, alias = "budgetResetAt")]
    budget_reset_at: Option<String>,
    #[serde(default, alias = "teamId")]
    team_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
struct KeyInfoBody {
    #[serde(default)]
    spend: Option<f64>,
    #[serde(default, alias = "teamId")]
    team_id: Option<String>,
}

/// `/v2/user/info` (or the `/user/info` fallback): the user's own
/// spend/max_budget plus the team memberships.
#[derive(Debug, Clone, PartialEq, Deserialize)]
struct UserInfoResponse {
    #[serde(default, alias = "userId")]
    user_id: Option<String>,
    #[serde(default)]
    spend: Option<f64>,
    #[serde(default, alias = "maxBudget")]
    max_budget: Option<f64>,
    #[serde(default, alias = "budgetResetAt")]
    budget_reset_at: Option<String>,
    /// The older era carries the user's spend nested here.
    #[serde(default, alias = "userInfo")]
    user_info: Option<UserInfoBody>,
    /// The older `/user/info` fallback embeds full team objects here.
    #[serde(default)]
    teams: Vec<TeamIdWire>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
struct UserInfoBody {
    #[serde(default)]
    spend: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(untagged)]
enum TeamIdWire {
    Id(String),
    Row(UserTeamRow),
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
struct UserTeamRow {
    #[serde(default, alias = "teamId")]
    team_id: Option<String>,
    #[serde(default, alias = "teamAlias")]
    team_alias: Option<String>,
    #[serde(default)]
    spend: Option<f64>,
    #[serde(default, alias = "maxBudget")]
    max_budget: Option<f64>,
    #[serde(default, alias = "budgetResetAt")]
    budget_reset_at: Option<String>,
    // `team_memberships[].max_budget_in_team` (the MEMBER-scoped cap inside a
    // team) is deliberately NOT parsed: the row T8 renders for a team is the
    // SHARED team budget from `/team/info`, and a second, differently-scoped
    // number on the same row would be indistinguishable from it in the UI.
    // Parsing a field nothing renders would be dead code with a wire contract.
}

/// `/team/info?team_id={id}`: the SHARED team budget.
#[derive(Debug, Clone, PartialEq, Deserialize)]
struct TeamInfoResponse {
    #[serde(default)]
    team_info: Option<TeamInfoBody>,
    #[serde(default, alias = "teamId")]
    team_id: Option<String>,
    #[serde(default, alias = "teamAlias")]
    team_alias: Option<String>,
    #[serde(default)]
    spend: Option<f64>,
    #[serde(default, alias = "maxBudget")]
    max_budget: Option<f64>,
    #[serde(default, alias = "budgetResetAt")]
    budget_reset_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
struct TeamInfoBody {
    #[serde(default, alias = "teamId")]
    team_id: Option<String>,
    #[serde(default, alias = "teamAlias")]
    team_alias: Option<String>,
    #[serde(default)]
    spend: Option<f64>,
    #[serde(default, alias = "maxBudget")]
    max_budget: Option<f64>,
    #[serde(default, alias = "budgetResetAt")]
    budget_reset_at: Option<String>,
}

/// `remaining = max_budget - spend`, and ONLY when both are numbers and the
/// budget is positive — an unlimited key (`max_budget` absent or `0`) has no
/// "remaining" to show, and inventing one would render a fake cap.
pub(super) fn remaining_of(spend: Option<f64>, max_budget: Option<f64>) -> Option<f64> {
    match (spend, max_budget) {
        (Some(spend), Some(max)) if max > 0.0 => Some(max - spend),
        _ => None,
    }
}

/// The key-level budget row (`/key/info`).
#[derive(Debug, Clone, PartialEq)]
pub struct KeyBudget {
    pub spend: Option<f64>,
    pub max_budget: Option<f64>,
    pub remaining: Option<f64>,
    pub budget_reset_at: Option<String>,
}

/// The user-level budget row (`/v2/user/info`), plus the team ids the fan-out
/// runs on (extracted from the SAME response — never a second lookup).
#[derive(Debug, Clone, PartialEq)]
pub struct UserBudget {
    pub user_id: Option<String>,
    pub spend: Option<f64>,
    pub max_budget: Option<f64>,
    pub remaining: Option<f64>,
    pub budget_reset_at: Option<String>,
    pub team_ids: Vec<String>,
}

/// One team-level budget row (`/team/info?team_id=…`).
#[derive(Debug, Clone, PartialEq)]
pub struct TeamBudget {
    pub team_id: Option<String>,
    pub team_alias: Option<String>,
    pub spend: Option<f64>,
    pub max_budget: Option<f64>,
    pub remaining: Option<f64>,
    pub budget_reset_at: Option<String>,
}

/// One provider's budget facts for one tick. A `None`/empty member means "this
/// key cannot read that endpoint (or it did not answer)" — which is exactly the
/// row the DTO omits, never an error.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct BudgetFacts {
    pub key: Option<KeyBudget>,
    pub user: Option<UserBudget>,
    pub teams: Vec<TeamBudget>,
}

// ── the pollers ─────────────────────────────────────────────────────────────

/// The management root for one provider base (the SAME rule
/// `catalog::discover_litellm_models` applies to `{base}/model/info`: the base
/// as configured, only the trailing slash trimmed — no `/v1` retwist, no
/// `/v1` strip).
fn management_root(base_url: &str) -> &str {
    base_url.trim_end_matches('/')
}

/// What one HTTP probe produced (the pollers' shared decision input).
enum Probe {
    /// 2xx with a JSON body.
    Answered(serde_json::Value),
    /// A denial-class status (see [`classify_status`]).
    Denied,
    /// 429 — transient, never remembered.
    Transient,
    /// A transport failure, an unparseable 2xx body, or an unclassified status:
    /// neither a denial nor an answer, so NO memory entry.
    Inconclusive,
}

/// One bounded GET with the bearer. NEVER errors and NEVER logs (the loop owns
/// the logging discipline — a denied hop must stay silent).
async fn probe(
    client: &reqwest::Client,
    url: &str,
    bearer: &str,
    query: &[(&str, String)],
) -> Probe {
    let mut request = client.get(url).bearer_auth(bearer);
    if !query.is_empty() {
        request = request.query(query);
    }
    let Ok(response) = request.send().await else {
        return Probe::Inconclusive;
    };
    match classify_status(response.status().as_u16()) {
        PollStatus::Ok => match response.json::<serde_json::Value>().await {
            Ok(body) => Probe::Answered(body),
            // A 2xx that will not parse is not an answer and not a denial.
            Err(_) => Probe::Inconclusive,
        },
        PollStatus::Denied => Probe::Denied,
        PollStatus::Transient => Probe::Transient,
        PollStatus::Unknown => Probe::Inconclusive,
    }
}

async fn poll_key_info_with_team(
    client: &reqwest::Client,
    base_url: &str,
    bearer: &str,
    memory: &mut DenialMemory,
) -> (Option<KeyBudget>, Option<String>) {
    if !should_probe(memory, base_url, BudgetEndpoint::KeyInfo) {
        return (None, None);
    }
    let url = format!("{}/key/info", management_root(base_url));
    match probe(client, &url, bearer, &[]).await {
        Probe::Answered(body) => {
            let Ok(parsed) = serde_json::from_value::<KeyInfoResponse>(body) else {
                return (None, None);
            };
            let spend = parsed
                .info
                .as_ref()
                .and_then(|info| info.spend)
                .or(parsed.spend);
            let team_id = parsed
                .info
                .as_ref()
                .and_then(|info| info.team_id.clone())
                .or(parsed.team_id)
                .filter(|id| !id.trim().is_empty());
            (
                Some(KeyBudget {
                    spend,
                    max_budget: parsed.max_budget,
                    remaining: remaining_of(spend, parsed.max_budget),
                    budget_reset_at: parsed.budget_reset_at,
                }),
                team_id,
            )
        }
        Probe::Denied => {
            memory.deny(base_url, BudgetEndpoint::KeyInfo);
            (None, None)
        }
        Probe::Transient | Probe::Inconclusive => (None, None),
    }
}

/// `GET {base}/key/info` — the key's own spend/budget.
///
/// Effective spend = the documented nested `info.spend`, falling back to the
/// modern top-level `spend`; max budget = the top-level `max_budget`. A denial
/// records the `key_info` hop straight away (this hop has no fallback).
pub async fn poll_key_info(
    client: &reqwest::Client,
    base_url: &str,
    bearer: &str,
    memory: &mut DenialMemory,
) -> Option<KeyBudget> {
    poll_key_info_with_team(client, base_url, bearer, memory)
        .await
        .0
}

/// `GET {base}/v2/user/info`, falling back to `GET {base}/user/info`.
///
/// The fallback ordering rule (made explicit because a 500 could go either
/// way): a denial-class status on `/v2` is a fallback trigger FIRST. A 2xx from
/// the fallback serves this tick and records NO memory at all — a hop that just
/// answered is never in the scoreboard. The `user_info` entry is written only
/// when the fallback ALSO fails denied-or-5xx, and it is keyed to the `user_info`
/// hop alone (which suppresses both shapes, since the fallback is only ever
/// reached through the primary). A 429 on `/v2` is transient and takes NO
/// fallback (it is a rate limit on that endpoint, not evidence it is absent).
pub async fn poll_user_info(
    client: &reqwest::Client,
    base_url: &str,
    bearer: &str,
    memory: &mut DenialMemory,
) -> Option<UserBudget> {
    if !should_probe(memory, base_url, BudgetEndpoint::UserInfo) {
        return None;
    }
    let root = management_root(base_url);
    let primary = format!("{root}/v2/user/info");
    match probe(client, &primary, bearer, &[]).await {
        Probe::Answered(body) => user_budget_from(body),
        Probe::Transient | Probe::Inconclusive => None,
        Probe::Denied => {
            let fallback = format!("{root}/user/info");
            match probe(client, &fallback, bearer, &[]).await {
                // The fallback answered: serve it, remember nothing (the `/v2`
                // hop is merely absent here, which the fallback already papers
                // over — and a memory entry would silence the pair for an
                // interval for nothing).
                Probe::Answered(body) => user_budget_from(body),
                // BOTH hops failed denied-class (or the fallback denied and the
                // primary already did): only now is the hop worth quieting.
                Probe::Denied => {
                    memory.deny(base_url, BudgetEndpoint::UserInfo);
                    None
                }
                Probe::Transient | Probe::Inconclusive => None,
            }
        }
    }
}

fn user_budget_from(body: serde_json::Value) -> Option<UserBudget> {
    let parsed: UserInfoResponse = serde_json::from_value(body).ok()?;
    let spend = parsed
        .spend
        .or_else(|| parsed.user_info.as_ref().and_then(|nested| nested.spend));
    let team_ids = parsed
        .teams
        .iter()
        .filter_map(|row| match row {
            TeamIdWire::Id(id) => Some(id.clone()),
            TeamIdWire::Row(row) => row.team_id.clone(),
        })
        .collect();
    Some(UserBudget {
        user_id: parsed.user_id,
        spend,
        max_budget: parsed.max_budget,
        remaining: remaining_of(spend, parsed.max_budget),
        budget_reset_at: parsed.budget_reset_at,
        team_ids,
    })
}

/// `GET {base}/team/info?team_id={id}` — one team's SHARED budget.
pub async fn poll_team_info(
    client: &reqwest::Client,
    base_url: &str,
    bearer: &str,
    team_id: &str,
    memory: &mut DenialMemory,
) -> Option<TeamBudget> {
    if !should_probe(memory, base_url, BudgetEndpoint::TeamInfo) {
        return None;
    }
    let url = format!("{}/team/info", management_root(base_url));
    let query = [("team_id", team_id.to_string())];
    match probe(client, &url, bearer, &query).await {
        Probe::Answered(body) => {
            let parsed: TeamInfoResponse = serde_json::from_value(body).ok()?;
            let nested = parsed.team_info;
            let team_alias = nested
                .as_ref()
                .and_then(|team| team.team_alias.clone())
                .or(parsed.team_alias);
            let spend = nested.as_ref().and_then(|team| team.spend).or(parsed.spend);
            let max_budget = nested
                .as_ref()
                .and_then(|team| team.max_budget)
                .or(parsed.max_budget);
            let budget_reset_at = nested
                .as_ref()
                .and_then(|team| team.budget_reset_at.clone())
                .or(parsed.budget_reset_at);
            Some(TeamBudget {
                // The response is authoritative for the id, but a proxy that
                // omits it must not lose the row it just answered for.
                team_id: Some(
                    parsed
                        .team_id
                        .clone()
                        .or_else(|| nested.and_then(|team| team.team_id))
                        .unwrap_or_else(|| team_id.to_string()),
                ),
                team_alias,
                spend,
                max_budget,
                remaining: remaining_of(spend, max_budget),
                budget_reset_at,
            })
        }
        Probe::Denied => {
            memory.deny(base_url, BudgetEndpoint::TeamInfo);
            None
        }
        Probe::Transient | Probe::Inconclusive => None,
    }
}

/// One provider's budget tick: probe the entitled hops, collect the facts.
///
/// Order matters: when `/key/info` names the key's own `team_id`, only that
/// team is polled (a virtual key belongs to that single team, so other teams
/// the user belongs to would show unrelated budgets). Otherwise the user hop
/// names the team ids the team fan-out runs on, so a denied user hop means NO
/// team hops this tick (nothing was named). Per hop: a denial-class verdict
/// enters `deny_memory`, a 429 does NOT, a transport failure does NOT. Never
/// `Err` — a failed poll is a `None` fact, never a panicking tick, and never a
/// log line from here (the caller logs the newly-recorded denials, so a
/// suppressed hop logs nothing at all).
pub async fn poll_all(
    client: &reqwest::Client,
    base_url: &str,
    bearer: &str,
    deny_memory: &mut DenialMemory,
) -> BudgetFacts {
    let (key, key_team_id) = poll_key_info_with_team(client, base_url, bearer, deny_memory).await;
    let user = poll_user_info(client, base_url, bearer, deny_memory).await;
    let team_ids: Vec<String> = if let Some(key_team_id) = key_team_id {
        vec![key_team_id]
    } else {
        user.as_ref()
            .map(|u| u.team_ids.clone())
            .unwrap_or_default()
    };
    let mut teams = Vec::new();
    for team_id in &team_ids {
        // The team hop shares the scoreboard (one `TeamInfo` entry per
        // base): a proxy that refuses `/team/info` refuses it for every id,
        // so the second id is not worth a request either.
        if let Some(team) = poll_team_info(client, base_url, bearer, team_id, deny_memory).await {
            teams.push(team);
        }
    }
    BudgetFacts { key, user, teams }
}
