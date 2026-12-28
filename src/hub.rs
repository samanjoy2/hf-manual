use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    time::Duration,
};

use anyhow::{Context, Result, bail, ensure};
use chrono::Utc;
use futures::{StreamExt, stream};
use reqwest::{
    Client, Method, StatusCode,
    header::{ACCEPT, LINK, RETRY_AFTER},
    redirect,
};
use serde_json::{Value, json};
use url::Url;

use crate::model::{
    Dataset, Decision, Metrics, Overview, Request, RequestKey, Status, parse_timestamp,
};

const HUB: &str = "https://huggingface.co";
const METADATA: [&str; 8] = [
    "downloads",
    "downloadsAllTime",
    "likes",
    "createdAt",
    "lastModified",
    "gated",
    "private",
    "tags",
];
const MAX_RETRY_DELAY: Duration = Duration::from_secs(20);
pub const MAX_SAFE_COUNT: u64 = 9_007_199_254_740_991;

pub struct Hub {
    client: Client,
}

struct Account {
    username: String,
    namespaces: Vec<String>,
}

impl Hub {
    pub fn new() -> Result<Self> {
        let client = Client::builder()
            .https_only(true)
            .redirect(redirect::Policy::none())
            .user_agent("HF-Access-Desk")
            .timeout(Duration::from_secs(30))
            .build()?;
        Ok(Self { client })
    }

    async fn api(
        &self,
        url: Url,
        token: &str,
        payload: Option<Value>,
    ) -> Result<(Value, Option<String>)> {
        ensure!(
            same_hub(&url),
            "An unexpected Hugging Face endpoint was rejected."
        );
        let read_only = payload.is_none();
        let method = if read_only { Method::GET } else { Method::POST };
        let mut attempt = 0;
        let response = loop {
            let mut request = self
                .client
                .request(method.clone(), url.clone())
                .bearer_auth(token)
                .header(ACCEPT, "application/json");
            if let Some(payload) = &payload {
                request = request.json(payload);
            }
            let response = request
                .send()
                .await
                .context("Could not reach Hugging Face.")?;
            let retry_after = response
                .headers()
                .get(RETRY_AFTER)
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.trim().parse().ok());
            match retry_delay(response.status(), read_only, attempt, retry_after) {
                Some(delay) => tokio::time::sleep(delay).await,
                None => break response,
            }
            attempt += 1;
        };
        let status = response.status();
        let link = response
            .headers()
            .get(LINK)
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        let bytes = response
            .bytes()
            .await
            .context("Could not read the Hugging Face response.")?;
        if !status.is_success() {
            let json: Value = serde_json::from_slice(&bytes).unwrap_or_default();
            let message = first_text([&json["error"], &json["message"]]);
            if message.is_empty() {
                bail!("Hugging Face returned HTTP {status}.");
            }
            let message: String = message
                .replace(token, "[redacted]")
                .chars()
                .take(500)
                .collect();
            bail!("HTTP {status} · {message}");
        }
        let value = if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes)
                .context("Hugging Face returned an unreadable response.")?
        };
        Ok((value, link))
    }

    async fn identify(&self, token: &str) -> Result<Account> {
        let (who, _) = self.api(endpoint("/api/whoami-v2"), token, None).await?;
        let username = first_text([&who["name"], &who["user"], &who["username"]]);
        ensure!(
            !username.is_empty(),
            "This token did not return a Hugging Face account."
        );
        let mut namespaces = BTreeSet::from([username.clone()]);
        for org in who["orgs"].as_array().into_iter().flatten() {
            let role = first_text([&org["roleInOrg"], &org["role"]]).to_ascii_lowercase();
            let name = first_text([&org["name"], &org["displayName"]]);
            if !name.is_empty() && matches!(role.as_str(), "" | "admin" | "write" | "contributor") {
                namespaces.insert(name);
            }
        }
        Ok(Account {
            username,
            namespaces: namespaces.into_iter().collect(),
        })
    }

    pub async fn validate_token(&self, token: &str) -> Result<String> {
        ensure!(
            token.len() >= 23
                && token.len() <= 512
                && token
                    .strip_prefix("hf_")
                    .is_some_and(|suffix| suffix.bytes().all(|byte| byte.is_ascii_alphanumeric())),
            "Enter a valid Hugging Face user access token."
        );
        Ok(self.identify(token).await?.username)
    }

    async fn catalog_for(
        &self,
        token: &str,
        namespace: &str,
        analytics: bool,
    ) -> (Vec<Dataset>, Result<()>) {
        let mut datasets = Vec::new();
        let result = async {
            let mut next = endpoint("/api/datasets");
            {
                let mut query = next.query_pairs_mut();
                query.append_pair("author", namespace);
                if analytics {
                    query.append_pair("limit", "100");
                    for field in METADATA {
                        query.append_pair("expand", field);
                    }
                } else {
                    query
                        .append_pair("limit", "500")
                        .append_pair("full", "true")
                        .append_pair("gated", "true");
                }
            }
            let mut visited = HashSet::new();
            for _ in 0..100 {
                ensure!(
                    visited.insert(next.clone()),
                    "Hugging Face repeated a dataset pagination link."
                );
                let (page, link) = self.api(next.clone(), token, None).await?;
                let page = page
                    .as_array()
                    .context("Unexpected Hugging Face dataset response.")?;
                datasets.extend(
                    page.iter()
                        .filter_map(normalize_dataset)
                        .filter(|dataset| analytics || dataset.gated()),
                );
                let Some(url) = next_page(link.as_deref(), &next, Some(namespace))? else {
                    return Ok(());
                };
                next = url;
            }
            bail!("The dataset catalog exceeded the pagination limit.");
        }
        .await;
        (datasets, result)
    }

    async fn catalog(
        &self,
        token: &str,
        analytics: bool,
    ) -> Result<(String, Vec<Dataset>, Vec<String>)> {
        let account = self.identify(token).await?;
        let mut results = stream::iter(account.namespaces)
            .map(|namespace| async move {
                let (datasets, result) = self.catalog_for(token, &namespace, analytics).await;
                (namespace, datasets, result)
            })
            .buffer_unordered(4);
        let mut datasets = BTreeMap::new();
        let mut errors = Vec::new();
        while let Some((namespace, repos, result)) = results.next().await {
            datasets.extend(
                repos
                    .into_iter()
                    .map(|dataset| (dataset.id.clone(), dataset)),
            );
            if let Err(error) = result {
                errors.push(format!("{namespace} · {error}"));
            }
        }
        errors.sort();
        Ok((account.username, datasets.into_values().collect(), errors))
    }

    async fn requests(
        &self,
        token: &str,
        dataset: &str,
        status: Status,
    ) -> (Vec<Request>, Result<()>) {
        let mut requests = Vec::new();
        let result = async {
            let mut url = dataset_endpoint(dataset)?;
            url.path_segments_mut()
                .unwrap()
                .extend(["user-access-request", status.api()]);
            let mut visited = HashSet::new();
            for _ in 0..100 {
                ensure!(
                    visited.insert(url.clone()),
                    "Hugging Face repeated an access request page."
                );
                let (payload, link) = self.api(url.clone(), token, None).await?;
                let rows = payload
                    .as_array()
                    .or_else(|| {
                        ["requests", "accessRequests", "items"]
                            .iter()
                            .find_map(|key| payload[key].as_array())
                    })
                    .context("Unexpected access request response.")?;
                requests.extend(
                    rows.iter()
                        .map(|row| normalize_request(row, dataset, status)),
                );
                let Some(next) = next_page(link.as_deref(), &url, None)? else {
                    return Ok(());
                };
                url = next;
            }
            bail!("The request queue exceeded the pagination limit.");
        }
        .await;
        (requests, result)
    }

    pub async fn overview(&self, token: &str) -> Result<Overview> {
        let (account, datasets, mut errors) = self.catalog(token, false).await?;
        let mut by_key = std::collections::HashMap::new();
        {
            let work = datasets
                .iter()
                .flat_map(|dataset| Status::ALL.map(|status| (&dataset.id, status)));
            let mut batches =
                stream::iter(work)
                    .map(|(id, status)| async move {
                        (id, status, self.requests(token, id, status).await)
                    })
                    .buffer_unordered(12);
            while let Some((id, status, (rows, result))) = batches.next().await {
                by_key.extend(rows.into_iter().map(|row| (row.key.clone(), row)));
                if let Err(error) = result {
                    errors.push(format!("{id} · {} · {error}", status.label()));
                }
            }
        }
        let mut requests: Vec<_> = by_key.into_values().collect();
        requests.sort_by(|a, b| {
            b.requested_time
                .cmp(&a.requested_time)
                .then_with(|| a.key.repo_id.cmp(&b.key.repo_id))
                .then_with(|| a.key.username.cmp(&b.key.username))
                .then_with(|| a.key.status.cmp(&b.key.status))
        });
        errors.sort();
        Ok(Overview {
            account,
            datasets,
            requests,
            errors,
            fetched_at: Utc::now(),
        })
    }

    pub async fn metadata(&self, token: &str) -> Result<(String, Vec<Dataset>, Vec<String>)> {
        let (account, datasets, mut errors) = self.catalog(token, true).await?;
        let mut results = stream::iter(datasets)
            .map(|mut dataset| async move {
                let result = async {
                    let mut url = dataset_endpoint(&dataset.id)?;
                    url.query_pairs_mut().append_pair("expand", "usedStorage");
                    let (payload, _) = self.api(url, token, None).await?;
                    Ok::<_, anyhow::Error>(count(&payload["usedStorage"]))
                }
                .await;
                let error = match result {
                    Ok(count) => {
                        dataset.metrics.used_storage = count;
                        None
                    }
                    Err(error) => Some(format!("{} · Storage unavailable · {error}", dataset.id)),
                };
                (dataset, error)
            })
            .buffer_unordered(4);
        let mut datasets = Vec::new();
        while let Some((dataset, error)) = results.next().await {
            datasets.push(dataset);
            errors.extend(error);
        }
        datasets.sort_by(|a, b| a.id.cmp(&b.id));
        errors.sort();
        Ok((account, datasets, errors))
    }

    pub async fn decide(
        &self,
        token: &str,
        action: Decision,
        items: Vec<RequestKey>,
        reason: &str,
    ) -> Vec<(RequestKey, Result<()>)> {
        stream::iter(items)
            .map(|item| async move {
                let result = async {
                    let mut url = dataset_endpoint(&item.repo_id)?;
                    url.path_segments_mut()
                        .unwrap()
                        .extend(["user-access-request", "handle"]);
                    let mut payload = json!({"status": action.api()});
                    if let Some(request_id) = &item.request_id {
                        payload["requestId"] = json!(request_id);
                    } else {
                        ensure!(
                            valid_handle(&item.username),
                            "Hugging Face did not provide a request ID or username."
                        );
                        payload["user"] = json!(item.username);
                    }
                    if let Some(field) = action.reason_field()
                        && !reason.is_empty()
                    {
                        payload[field] = json!(reason);
                    }
                    self.api(url, token, Some(payload)).await?;
                    Ok(())
                }
                .await;
                (item, result)
            })
            .buffered(5)
            .collect()
            .await
    }
}

/// Decides whether a response is worth retrying, and after how long.
fn retry_delay(
    status: StatusCode,
    read_only: bool,
    attempt: u32,
    retry_after: Option<u64>,
) -> Option<Duration> {
    // A gateway error leaves the outcome of a decision unknown, so only reads repeat after one.
    let transient = status == StatusCode::TOO_MANY_REQUESTS
        || (read_only && matches!(status.as_u16(), 502..=504));
    if !transient || attempt >= 2 {
        return None;
    }
    let delay = Duration::from_secs(retry_after.unwrap_or(1 << attempt));
    (delay <= MAX_RETRY_DELAY).then_some(delay)
}

fn count(value: &Value) -> Option<u64> {
    value.as_u64().filter(|count| *count <= MAX_SAFE_COUNT)
}

fn normalize_dataset(raw: &Value) -> Option<Dataset> {
    let id = first_text([&raw["id"], &raw["_id"]]);
    repo_parts(&id)?;
    let gate_mode = match &raw["gated"] {
        Value::Bool(true) => "Gated",
        Value::String(mode) if mode == "manual" => "Manual",
        Value::String(mode) if mode == "auto" => "Automatic",
        _ => "Open",
    };
    Some(Dataset {
        id,
        gate_mode: gate_mode.into(),
        private: raw["private"].as_bool().unwrap_or(false),
        created_at: raw["createdAt"].as_str().and_then(parse_timestamp),
        last_modified: raw["lastModified"].as_str().and_then(parse_timestamp),
        metrics: Metrics {
            downloads: count(&raw["downloads"]),
            downloads_all_time: count(&raw["downloadsAllTime"]),
            likes: count(&raw["likes"]),
            used_storage: count(&raw["usedStorage"]),
        },
    })
}

fn normalize_request(raw: &Value, dataset: &str, status: Status) -> Request {
    let user = &raw["user"];
    let username = first_text([
        &raw["username"],
        user,
        &user["username"],
        &user["name"],
        &user["user"],
        &user["handle"],
    ]);
    let request_id = raw["requestId"]
        .as_str()
        .filter(|id| !id.trim().is_empty())
        .map(str::to_owned);
    let status = serde_json::from_value(raw["status"].clone()).unwrap_or(status);
    let requested_at = first_text([&raw["time"], &raw["timestamp"], &raw["requestedAt"]]);
    Request {
        key: RequestKey {
            repo_id: dataset.into(),
            username,
            status,
            request_id,
        },
        full_name: first_text([
            &raw["fullname"],
            &raw["fullName"],
            &user["fullname"],
            &user["fullName"],
            &user["displayName"],
        ]),
        email: first_text([&raw["email"], &user["email"]]),
        requested_time: parse_timestamp(&requested_at),
        requested_at,
        reviewed_at: first_text([&raw["reviewedAt"], &raw["reviewed_at"]]),
        fields: if raw["fields"].is_null() {
            raw["extraFields"].clone()
        } else {
            raw["fields"].clone()
        },
    }
}

fn first_text<const N: usize>(values: [&Value; N]) -> String {
    values
        .into_iter()
        .find_map(|value| match value {
            Value::String(text) if !text.trim().is_empty() => Some(text.trim().into()),
            Value::Number(number) => Some(number.to_string()),
            _ => None,
        })
        .unwrap_or_default()
}

fn same_hub(url: &Url) -> bool {
    url.scheme() == "https"
        && url.host_str() == Some("huggingface.co")
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none()
}

fn next_page(link: Option<&str>, current: &Url, namespace: Option<&str>) -> Result<Option<Url>> {
    let Some(link) = link else { return Ok(None) };
    for entry in link.split(',') {
        let Some((destination, parameters)) = entry.trim().split_once('>') else {
            continue;
        };
        if !parameters
            .split(';')
            .any(|parameter| matches!(parameter.trim(), "rel=\"next\"" | "rel=next"))
        {
            continue;
        }
        let destination = destination
            .strip_prefix('<')
            .context("Invalid dataset pagination link.")?;
        let url = current.join(destination)?;
        let valid_author = namespace.is_none_or(|namespace| {
            let mut author = url.query_pairs().filter(|(key, _)| key == "author");
            author.next().is_some_and(|(_, value)| value == namespace) && author.next().is_none()
        });
        ensure!(
            same_hub(&url) && url.path() == current.path() && valid_author,
            "Hugging Face returned an invalid pagination link."
        );
        return Ok(Some(url));
    }
    Ok(None)
}

fn endpoint(path: &str) -> Url {
    Url::parse(HUB).unwrap().join(path).unwrap()
}

fn safe_segment(part: &str) -> bool {
    !part.is_empty()
        && !matches!(part, "." | "..")
        && part
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
}

fn valid_handle(username: &str) -> bool {
    username.len() <= 96
        && safe_segment(username)
        && username
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
}

fn repo_parts(id: &str) -> Option<(&str, &str)> {
    let (owner, name) = id.split_once('/')?;
    (safe_segment(owner) && safe_segment(name)).then_some((owner, name))
}

fn dataset_endpoint(id: &str) -> Result<Url> {
    let (owner, name) = repo_parts(id).context("Invalid dataset identifier.")?;
    let mut url = endpoint("/api/datasets");
    url.path_segments_mut().unwrap().extend([owner, name]);
    Ok(url)
}

pub fn profile_url(username: &str) -> Option<Url> {
    valid_handle(username).then(|| endpoint(&format!("/{username}")))
}

pub fn dataset_url(id: &str) -> Option<Url> {
    let (owner, name) = repo_parts(id)?;
    Some(endpoint(&format!("/datasets/{owner}/{name}")))
}

pub fn email_url(email: &str) -> Option<Url> {
    if email.is_empty() || email.chars().count() > 320 {
        return None;
    }
    let mut url = Url::parse("https://www.google.com/search").unwrap();
    url.query_pairs_mut().append_pair("q", email);
    Some(url)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api_routes_and_pagination_stay_on_hugging_face() {
        assert_eq!(
            dataset_endpoint("owner/repo").unwrap().path(),
            "/api/datasets/owner/repo"
        );
        assert!(dataset_endpoint("owner/../another").is_err());
        assert!(profile_url("https://example.com").is_none());
        let good = Some("</api/datasets?author=owner&cursor=a>; rel=\"next\"");
        assert!(
            next_page(good, &endpoint("/api/datasets"), Some("owner"))
                .unwrap()
                .is_some()
        );
        let hostile = Some("<https://example.com/api/datasets?author=owner>; rel=\"next\"");
        assert!(next_page(hostile, &endpoint("/api/datasets"), Some("owner")).is_err());
        assert!(next_page(good, &endpoint("/api/datasets"), Some("other")).is_err());
    }

    #[test]
    fn retries_transient_failures_without_repeating_uncertain_decisions() {
        let limited = StatusCode::TOO_MANY_REQUESTS;
        let gateway = StatusCode::BAD_GATEWAY;
        let seconds = |value| Some(Duration::from_secs(value));
        assert_eq!(retry_delay(limited, false, 0, Some(5)), seconds(5));
        assert_eq!(retry_delay(gateway, true, 1, None), seconds(2));
        assert_eq!(retry_delay(gateway, true, 2, None), None);
        assert_eq!(retry_delay(gateway, false, 0, None), None);
        assert_eq!(retry_delay(limited, true, 0, Some(300)), None);
        assert_eq!(retry_delay(StatusCode::UNAUTHORIZED, true, 0, None), None);
    }

    #[test]
    fn nested_request_and_unavailable_metrics_normalize() {
        let row = json!({"user":{"name":"reviewer","fullName":"Example User","email":"example@example.org"},
            "extraFields":{"purpose":"A test"}, "time":"2025-01-15T12:00:00.000Z"});
        let request = normalize_request(&row, "owner/repo", Status::Pending);
        assert_eq!(request.key.username, "reviewer");
        assert_eq!(request.name(), "Example User");
        assert_eq!(request.fields["purpose"], "A test");
        let hidden = normalize_request(
            &json!({"requestId": "example-id"}),
            "owner/repo",
            Status::Pending,
        );
        assert_eq!(hidden.key.request_id.as_deref(), Some("example-id"));
        assert!(hidden.key.username.is_empty());
        let dataset = normalize_dataset(
            &json!({"id":"owner/repo", "gated":"manual", "downloads":0, "likes":-1}),
        )
        .unwrap();
        assert_eq!(dataset.metrics.downloads, Some(0));
        assert_eq!(dataset.metrics.likes, None);
    }
}
