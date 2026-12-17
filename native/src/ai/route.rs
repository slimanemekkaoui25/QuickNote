//! Which model was asked, how, and what had to be left out, as it is kept with each answer.

use serde::Serialize;
use serde_json::{Value, json};

use super::protocol::Protocol;
use super::{Model, Task};
use crate::api::Provider;
use crate::store::loose::hashed;

/// In the order the server writes it: its name is a hash of the whole.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Plan {
    provider: Provider,
    selected_model: String,
    candidate_models: Vec<String>,
    protocol: Protocol,
    task_kind: Task,
    response_format: &'static str,
    requested: Ways,
    capabilities: Powers,
    effective: Ways,
    fallback_policy: &'static str,
    warnings: Vec<&'static str>,
    reasons: Vec<String>,
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
struct Ways {
    streaming: bool,
    web_search: bool,
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
struct Powers {
    streaming: bool,
    system_instruction: bool,
    temperature: bool,
    web_search: bool,
}

#[derive(Debug, Clone)]
pub struct Route(Plan);

impl Route {
    pub fn new(model: &Model, task: Task, web: bool, streaming: bool) -> Route {
        let (provider, protocol) = (model.provider, model.protocol);
        let searches =
            provider == Provider::Gemini || (provider == Provider::OpenAi && protocol == Protocol::Responses);
        let candidates = model.candidates();
        let reasons = [
            "provider:user-selected".to_string(),
            "model:user-selected".into(),
            format!("protocol:{}", protocol.name()),
            if candidates.len() > 1 { "fallback:same-provider".into() } else { "fallback:none".into() },
        ];
        Route(Plan {
            provider,
            selected_model: model.name.clone(),
            candidate_models: candidates,
            protocol,
            task_kind: task,
            response_format: if task == Task::Structured { "json-by-prompt" } else { "text" },
            requested: Ways { streaming, web_search: web },
            capabilities: Powers {
                streaming: true,
                system_instruction: true,
                temperature: protocol != Protocol::Responses,
                web_search: searches,
            },
            effective: Ways { streaming, web_search: web && searches },
            fallback_policy: "same-provider-only",
            warnings: if web && !searches { vec!["web-search-unavailable"] } else { Vec::new() },
            reasons: reasons.into(),
        })
    }

    /// The same for one of the models Gemini is asked in turn.
    pub fn with(&self, model: &str) -> Route {
        let mut plan = self.0.clone();
        let first = plan.candidate_models.first().is_some_and(|first| first == model);
        plan.reasons.push(if first { "candidate:primary".into() } else { "candidate:fallback".into() });
        plan.selected_model = model.into();
        Route(plan)
    }

    /// The same once the provider refused to look on the web.
    pub fn without_web(&self) -> Route {
        let mut plan = self.0.clone();
        plan.effective.web_search = false;
        plan.warnings.push("web-search-provider-rejected");
        plan.reasons.push("fallback:web-search-disabled".into());
        Route(plan)
    }

    pub fn web(&self) -> bool {
        self.0.effective.web_search
    }

    pub fn kept(&self) -> Value {
        let text = serde_json::to_string(&self.0).unwrap_or_default();
        let mut kept = json!(self.0);
        kept["id"] = format!("model-route:{}", &hashed(&text)[..24]).into();
        kept["schemaVersion"] = "model-route.v1".into();
        kept
    }
}
