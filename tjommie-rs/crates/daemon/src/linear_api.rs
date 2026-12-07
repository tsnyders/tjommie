//! Linear per project, task 2: Linear's GraphQL API, read only. `LinearApi` is what the service uses (tests fake it);
//! `HttpsLinear` is the real one. Queries and answers are built and read by the pure functions below.

use std::time::Duration;

use futures_util::future::BoxFuture;
use protocol::linear::{
    LinearAccount, LinearChoice, LinearTeam, LinearTeamFilters, ProjectLinearLink,
};
use serde_json::{Value, json};

pub const LINEAR_URL: &str = "https://api.linear.app/graphql";
const TIMEOUT: Duration = Duration::from_secs(20);
const RESPONSE_LIMIT: usize = 1024 * 1024;

/// A watched ticket, as the brief and `linear_tickets` show it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ticket {
    pub identifier: String,
    pub title: String,
    pub state: String,
    pub assignee: Option<String>,
    pub updated_at: String,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Comment {
    pub author: String,
    pub created_at: String,
    pub body: String,
}

/// One ticket in full, for `linear_ticket`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TicketDetail {
    pub ticket: Ticket,
    pub team_id: String,
    pub description: String,
    pub labels: Vec<String>,
    pub comments: Vec<Comment>,
    /// Linear has more comments than one read brings.
    pub more_comments: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinearError {
    /// 401 or 403: the key is wrong, revoked or lacks access.
    Refused,
    Unreachable(String),
    Failed(String),
}

impl LinearError {
    pub fn message(&self) -> String {
        match self {
            LinearError::Refused => {
                "Linear refused this account's key. Add it again in Settings, Accounts.".to_owned()
            }
            LinearError::Unreachable(why) => format!("Linear couldn't be reached: {why}"),
            LinearError::Failed(why) => format!("Linear said: {why}"),
        }
    }
}

type Answer<'a, T> = BoxFuture<'a, Result<T, LinearError>>;

/// Linear, read only.
pub trait LinearApi: Send + Sync {
    fn viewer<'a>(&'a self, key: &'a str) -> Answer<'a, LinearAccount>;
    fn teams<'a>(&'a self, key: &'a str) -> Answer<'a, Vec<LinearTeam>>;
    fn filters<'a>(&'a self, key: &'a str, team_id: &'a str) -> Answer<'a, LinearTeamFilters>;
    fn tickets<'a>(&'a self, key: &'a str, link: &'a ProjectLinearLink) -> Answer<'a, Vec<Ticket>>;
    /// `None` when Linear has no such ticket.
    fn ticket<'a>(&'a self, key: &'a str, identifier: &'a str) -> Answer<'a, Option<TicketDetail>>;
}

// ---- queries ----

const VIEWER: &str = "query { viewer { id name email } }";
const TEAMS: &str = "query { teams(first: 100) { nodes { id key name } } }";
const FILTERS: &str = "query($team: String!) { team(id: $team) { projects(first: 100) { nodes { id name } } labels(first: 200) { nodes { id name } } } }";
const TICKET_FIELDS: &str = "identifier title url updatedAt state { name } assignee { name }";

/// How many pages of 100 tickets a refresh reads at most.
const TICKET_PAGES: usize = 10;

/// The watched tickets' first page.
pub fn tickets_query(link: &ProjectLinearLink) -> Value {
    tickets_query_after(link, None)
}

/// The watched tickets' query: the team's issues not completed or cancelled, narrowed to the chosen Linear projects and
/// labels only when some are chosen; the page after `after`.
pub fn tickets_query_after(link: &ProjectLinearLink, after: Option<&str>) -> Value {
    let mut filter = json!({
        "team": { "id": { "eq": link.team_id } },
        "state": { "type": { "nin": ["completed", "canceled"] } },
    });
    if !link.project_ids.is_empty() {
        filter["project"] = json!({ "id": { "in": link.project_ids } });
    }
    if !link.label_ids.is_empty() {
        filter["labels"] = json!({ "some": { "id": { "in": link.label_ids } } });
    }
    let mut variables = json!({ "filter": filter });
    if let Some(after) = after {
        variables["after"] = json!(after);
    }
    json!({
        "query": format!("query($filter: IssueFilter!, $after: String) {{ issues(filter: $filter, first: 100, after: $after, orderBy: updatedAt) {{ nodes {{ {TICKET_FIELDS} }} pageInfo {{ hasNextPage endCursor }} }} }}"),
        "variables": variables,
    })
}

fn ticket_query(identifier: &str) -> Value {
    json!({
        "query": format!("query($id: String!) {{ issue(id: $id) {{ {TICKET_FIELDS} description team {{ id }} labels {{ nodes {{ name }} }} comments(first: 100) {{ nodes {{ body createdAt user {{ name }} }} pageInfo {{ hasNextPage }} }} }} }}"),
        "variables": { "id": identifier },
    })
}

// ---- answers ----

fn text(value: &Value, key: &str) -> String {
    value[key].as_str().unwrap_or_default().to_owned()
}

fn malformed(what: &str) -> LinearError {
    LinearError::Failed(format!("an answer without {what}"))
}

fn nodes<'a>(value: &'a Value, what: &str) -> Result<&'a Vec<Value>, LinearError> {
    value["nodes"].as_array().ok_or_else(|| malformed(what))
}

pub fn parse_viewer(data: &Value) -> Result<LinearAccount, LinearError> {
    let viewer = &data["viewer"];
    if !viewer["id"].is_string() {
        return Err(malformed("the account"));
    }
    Ok(LinearAccount {
        id: text(viewer, "id"),
        name: text(viewer, "name"),
        email: text(viewer, "email"),
    })
}

pub fn parse_teams(data: &Value) -> Result<Vec<LinearTeam>, LinearError> {
    Ok(nodes(&data["teams"], "teams")?
        .iter()
        .map(|team| LinearTeam {
            id: text(team, "id"),
            key: text(team, "key"),
            name: text(team, "name"),
        })
        .collect())
}

fn choices(value: &Value, what: &str) -> Result<Vec<LinearChoice>, LinearError> {
    Ok(nodes(value, what)?
        .iter()
        .map(|choice| LinearChoice {
            id: text(choice, "id"),
            name: text(choice, "name"),
        })
        .collect())
}

pub fn parse_filters(data: &Value) -> Result<LinearTeamFilters, LinearError> {
    let team = &data["team"];
    Ok(LinearTeamFilters {
        projects: choices(&team["projects"], "projects")?,
        labels: choices(&team["labels"], "labels")?,
    })
}

fn ticket_of(issue: &Value) -> Ticket {
    Ticket {
        identifier: text(issue, "identifier"),
        title: text(issue, "title"),
        state: text(&issue["state"], "name"),
        assignee: issue["assignee"]["name"].as_str().map(str::to_owned),
        updated_at: text(issue, "updatedAt"),
        url: text(issue, "url"),
    }
}

/// One page of tickets, and the cursor of the next page when Linear has more.
pub fn parse_tickets_page(data: &Value) -> Result<(Vec<Ticket>, Option<String>), LinearError> {
    let tickets = nodes(&data["issues"], "issues")?
        .iter()
        .map(ticket_of)
        .collect();
    let info = &data["issues"]["pageInfo"];
    let next = (info["hasNextPage"] == true)
        .then(|| info["endCursor"].as_str().map(str::to_owned))
        .flatten();
    Ok((tickets, next))
}

/// The tickets, most recently updated first.
pub fn parse_tickets(data: &Value) -> Result<Vec<Ticket>, LinearError> {
    let mut tickets: Vec<Ticket> = nodes(&data["issues"], "issues")?
        .iter()
        .map(ticket_of)
        .collect();
    tickets.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    Ok(tickets)
}

pub fn parse_ticket(data: &Value) -> Result<Option<TicketDetail>, LinearError> {
    let issue = &data["issue"];
    if issue.is_null() {
        return Ok(None);
    }
    let labels = issue["labels"]["nodes"]
        .as_array()
        .map(|labels| labels.iter().map(|label| text(label, "name")).collect())
        .unwrap_or_default();
    let comments = issue["comments"]["nodes"]
        .as_array()
        .map(|comments| {
            comments
                .iter()
                .map(|comment| Comment {
                    author: comment["user"]["name"]
                        .as_str()
                        .unwrap_or("Someone")
                        .to_owned(),
                    created_at: text(comment, "createdAt"),
                    body: text(comment, "body"),
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(Some(TicketDetail {
        ticket: ticket_of(issue),
        team_id: text(&issue["team"], "id"),
        description: text(issue, "description"),
        labels,
        comments,
        more_comments: issue["comments"]["pageInfo"]["hasNextPage"] == true,
    }))
}

/// Linear's HTTP answer as its `data`, or why it failed.
pub fn interpret(status: u16, body: &[u8]) -> Result<Value, LinearError> {
    if status == 401 || status == 403 {
        return Err(LinearError::Refused);
    }
    let parsed: Option<Value> = serde_json::from_slice(body).ok();
    if let Some(message) = parsed
        .as_ref()
        .and_then(|answer| answer["errors"].as_array())
        .and_then(|errors| errors.first())
        .and_then(|error| error["message"].as_str())
    {
        return Err(LinearError::Failed(message.to_owned()));
    }
    if !(200..300).contains(&status) {
        return Err(LinearError::Failed(format!("HTTP {status}")));
    }
    parsed
        .and_then(|answer| answer.get("data").cloned())
        .ok_or_else(|| malformed("data"))
}

// ---- the real client ----

/// Linear over HTTPS: POSTs to its GraphQL endpoint, no redirects, no proxy from the environment, https only.
pub struct HttpsLinear(reqwest::Client);

impl HttpsLinear {
    pub fn new() -> Result<Self, String> {
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .https_only(true)
            .build()
            .map_err(|error| error.to_string())?;
        Ok(HttpsLinear(client))
    }

    async fn post(&self, key: &str, body: Value) -> Result<Value, LinearError> {
        let mut response = self
            .0
            .post(LINEAR_URL)
            .timeout(TIMEOUT)
            .header("Authorization", key)
            .header("Content-Type", "application/json")
            .body(body.to_string())
            .send()
            .await
            .map_err(|error| LinearError::Unreachable(error.without_url().to_string()))?;
        let status = response.status().as_u16();
        let mut bytes = Vec::new();
        while bytes.len() <= RESPONSE_LIMIT {
            match response
                .chunk()
                .await
                .map_err(|error| LinearError::Unreachable(error.without_url().to_string()))?
            {
                Some(chunk) => bytes.extend_from_slice(&chunk),
                None => break,
            }
        }
        if bytes.len() > RESPONSE_LIMIT {
            return Err(LinearError::Failed("an answer too large to read".into()));
        }
        interpret(status, &bytes)
    }
}

impl LinearApi for HttpsLinear {
    fn viewer<'a>(&'a self, key: &'a str) -> Answer<'a, LinearAccount> {
        Box::pin(async move { parse_viewer(&self.post(key, json!({ "query": VIEWER })).await?) })
    }

    fn teams<'a>(&'a self, key: &'a str) -> Answer<'a, Vec<LinearTeam>> {
        Box::pin(async move { parse_teams(&self.post(key, json!({ "query": TEAMS })).await?) })
    }

    fn filters<'a>(&'a self, key: &'a str, team_id: &'a str) -> Answer<'a, LinearTeamFilters> {
        Box::pin(async move {
            let body = json!({ "query": FILTERS, "variables": { "team": team_id } });
            parse_filters(&self.post(key, body).await?)
        })
    }

    fn tickets<'a>(&'a self, key: &'a str, link: &'a ProjectLinearLink) -> Answer<'a, Vec<Ticket>> {
        Box::pin(async move {
            let mut tickets = Vec::new();
            let mut after: Option<String> = None;
            for _ in 0..TICKET_PAGES {
                let page = self
                    .post(key, tickets_query_after(link, after.as_deref()))
                    .await?;
                let (more, next) = parse_tickets_page(&page)?;
                tickets.extend(more);
                match next {
                    Some(next) => after = Some(next),
                    None => break,
                }
            }
            tickets.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
            Ok(tickets)
        })
    }

    fn ticket<'a>(&'a self, key: &'a str, identifier: &'a str) -> Answer<'a, Option<TicketDetail>> {
        Box::pin(async move { parse_ticket(&self.post(key, ticket_query(identifier)).await?) })
    }
}
