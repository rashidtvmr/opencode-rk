//! Bounded in-memory form lifecycle for session and location-global owners.
use crate::{event_bus::{EventBus, ServerEvent}, parse_session_id, ApiFailure, AppState};
use axum::{extract::{Extension, Path, Query, State}, http::StatusCode, Json};
use opencode_rk_contracts::{FormDetail, FormField, FormId, FormInfo, FormOwner, FormReply, FormState, FormStatus};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{collections::{BTreeMap, HashMap}, sync::{Arc, Mutex}, time::Duration};
use tokio::sync::watch;

pub(crate) const MAX_FORMS: usize = 1024;
pub(crate) const MAX_FIELDS: usize = 64;
pub(crate) const MAX_FORM_BYTES: usize = 64 * 1024;
/// Leave room for the JSON-RPC result/action envelope under the MCP frame cap.
pub(crate) const MAX_ANSWER_BYTES: usize = 60 * 1024;
pub(crate) const MAX_LOCATION_BYTES: usize = 4096;
/// A location-global elicitation cannot hold an MCP tool call forever. The
/// runtime uses the same bound for its outbound tools/call wait.
pub(crate) const GLOBAL_FORM_TIMEOUT: Duration = Duration::from_secs(300);

/// Invoked once, after the terminal state is committed and the waiter is
/// notified. The MCP bridge uses this to answer/reject the captured JSON-RPC
/// request. Removing the callback under the same lock as the state transition
/// is what makes duplicate/late replies harmless.
pub(crate) type FormCompletion = Arc<dyn Fn(FormDetail) + Send + Sync>;

#[derive(Default)]
struct FormInner {
    forms: HashMap<FormId, FormDetail>,
    /// Settle signal per form: a `watch` so an awaiting producer sees the
    /// terminal status without a missed-notify race.
    waiters: HashMap<FormId, watch::Sender<FormStatus>>,
    completions: HashMap<FormId, FormCompletion>,
}

#[derive(Clone, Default)]
pub(crate) struct FormService(Arc<Mutex<FormInner>>);

impl FormService {
    fn lock(&self) -> Result<std::sync::MutexGuard<'_, FormInner>, ApiFailure> {
        self.0.lock().map_err(ApiFailure::internal)
    }

    fn validate(form: &FormInfo) -> Result<(), ApiFailure> {
        match form.owner() {
            FormOwner::Session { session_id } if session_id.is_empty() || session_id.len() > 128 || session_id.chars().any(char::is_control) => {
                return Err(ApiFailure::bad_request("invalid form owner"));
            }
            FormOwner::Location { location } => {
                validate_location(&location)?;
            }
            _ => {}
        }
        if form.title.is_empty()
            || form.title.len() > 512
            || form.fields.is_empty()
            || form.fields.len() > MAX_FIELDS
            || serde_json::to_vec(form).map_or(true, |bytes| bytes.len() > MAX_FORM_BYTES)
        {
            return Err(ApiFailure::bad_request("invalid form"));
        }
        let mut keys = std::collections::BTreeSet::new();
        if form.fields.iter().any(|field| {
            !keys.insert(field.key.as_str())
                || field.key.is_empty()
                || field.key.len() > 128
                || field.key.chars().any(char::is_control)
                || !matches!(field.field_type.as_str(), "string"|"number"|"integer"|"boolean"|"multiselect"|"external")
        }) {
            return Err(ApiFailure::bad_request("invalid form field"));
        }
        Ok(())
    }

    fn insert(
        &self,
        form: FormInfo,
        completion: Option<FormCompletion>,
    ) -> Result<FormDetail, ApiFailure> {
        Self::validate(&form)?;
        let mut inner = self.lock()?;
        if inner.forms.len() >= MAX_FORMS {
            return Err(ApiFailure {
                status: StatusCode::SERVICE_UNAVAILABLE,
                code: "form_capacity",
                message: "form capacity reached".into(),
            });
        }
        let detail = FormDetail {
            form,
            state: FormState { status: FormStatus::Pending, answer: None, message: None },
        };
        // Reject before inserting: replacing an existing entry could resurrect
        // a settled form while its waiter still holds the old terminal value.
        if inner.forms.contains_key(&detail.form.id) {
            return Err(ApiFailure::bad_request("form id already exists"));
        }
        inner.forms.insert(detail.form.id.clone(), detail.clone());
        let (settle, _) = watch::channel(FormStatus::Pending);
        inner.waiters.insert(detail.form.id.clone(), settle);
        if let Some(completion) = completion {
            inner.completions.insert(detail.form.id.clone(), completion);
        }
        Ok(detail)
    }

    pub(crate) fn create(&self, form: FormInfo) -> Result<FormDetail, ApiFailure> {
        self.insert(form, None)
    }

    /// Store a location-global form and arm its bounded lifetime. The callback
    /// is the only production consumer of the eventual answer/cancel.
    pub(crate) fn create_global(
        &self,
        form: FormInfo,
        completion: FormCompletion,
    ) -> Result<FormDetail, ApiFailure> {
        self.create_global_with_timeout(form, completion, GLOBAL_FORM_TIMEOUT)
    }

    fn create_global_with_timeout(
        &self,
        form: FormInfo,
        completion: FormCompletion,
        timeout_after: Duration,
    ) -> Result<FormDetail, ApiFailure> {
        if !matches!(form.owner(), FormOwner::Location { .. }) {
            return Err(ApiFailure::bad_request("location owner required"));
        }
        let detail = self.insert(form, Some(completion))?;
        let owner = detail.form.owner();
        let FormOwner::Location { location } = owner else { unreachable!("validated location owner") };
        let id = detail.form.id.clone();
        let service = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(timeout_after).await;
            match service.cancel_owner(
                &FormOwner::Location { location },
                &id,
                Some("form timed out".into()),
            ) {
                Ok(_) | Err(ApiFailure { status: StatusCode::CONFLICT | StatusCode::NOT_FOUND, .. }) => {}
                Err(_) => {}
            }
        });
        Ok(detail)
    }

    pub(crate) fn list(&self, session: &str) -> Result<Vec<FormInfo>, ApiFailure> {
        let owner = FormOwner::Session { session_id: session.to_owned() };
        self.list_owner(&owner)
    }

    pub(crate) fn list_location(&self, location: &str) -> Result<Vec<FormInfo>, ApiFailure> {
        validate_location(location)?;
        self.list_owner(&FormOwner::Location { location: location.to_owned() })
    }

    fn list_owner(&self, owner: &FormOwner) -> Result<Vec<FormInfo>, ApiFailure> {
        let mut forms = self.lock()?
            .forms
            .values()
            .filter(|form| form.form.owner() == *owner && form.state.status == FormStatus::Pending)
            .map(|form| form.form.clone())
            .collect::<Vec<_>>();
        forms.sort_by(|left, right| left.id.cmp(&right.id));
        Ok(forms)
    }

    pub(crate) fn get(&self, session: &str, id: &FormId) -> Result<FormDetail, ApiFailure> {
        self.get_owner(&FormOwner::Session { session_id: session.to_owned() }, id)
    }

    pub(crate) fn get_location(&self, location: &str, id: &FormId) -> Result<FormDetail, ApiFailure> {
        validate_location(location)?;
        self.get_owner(&FormOwner::Location { location: location.to_owned() }, id)
    }

    fn get_owner(&self, owner: &FormOwner, id: &FormId) -> Result<FormDetail, ApiFailure> {
        self.lock()?
            .forms
            .get(id)
            .filter(|form| form.form.owner() == *owner)
            .cloned()
            .ok_or_else(|| ApiFailure::not_found("form not found"))
    }

    fn validate_answer(detail: &FormDetail, answer: &BTreeMap<String, Value>) -> Result<(), ApiFailure> {
        if answer.len() > detail.form.fields.len()
            || serde_json::to_vec(answer).map_or(true, |bytes| bytes.len() > MAX_ANSWER_BYTES)
        {
            return Err(ApiFailure::bad_request("invalid form answer"));
        }
        for (key, value) in answer {
            let Some(field) = detail.form.fields.iter().find(|field| &field.key == key) else {
                return Err(ApiFailure::bad_request("answer contains unknown field"));
            };
            let valid = match field.field_type.as_str() {
                "string" => value.is_string(),
                "number" => value.is_number(),
                "integer" => value.as_i64().is_some()
                    || value.as_u64().is_some()
                    || value.as_f64().is_some_and(|number| number.fract() == 0.0),
                "boolean" | "external" => value.is_boolean(),
                "multiselect" => value.as_array().is_some_and(|items| items.iter().all(Value::is_string)),
                _ => false,
            };
            if !valid {
                return Err(ApiFailure::bad_request("answer has the wrong field type"));
            }
        }
        Ok(())
    }

    fn settle(
        &self,
        owner: &FormOwner,
        id: &FormId,
        status: FormStatus,
        answer: Option<BTreeMap<String, Value>>,
        message: Option<String>,
    ) -> Result<(FormDetail, bool), ApiFailure> {
        let (detail, completion) = {
            let mut inner = self.lock()?;
            let current = inner.forms.get_mut(id)
                .filter(|form| form.form.owner() == *owner)
                .ok_or_else(|| ApiFailure::not_found("form not found"))?;
            if current.state.status != FormStatus::Pending {
                return Err(ApiFailure::conflict("form already settled"));
            }
            if message.as_ref().is_some_and(|message| message.len() > 4096) {
                return Err(ApiFailure::bad_request("form message too large"));
            }
            if status == FormStatus::Answered {
                Self::validate_answer(current, answer.as_ref().expect("answered form carries an answer"))?;
            }
            current.state = FormState { status, answer: answer.clone(), message: message.clone() };
            if let Some(settle) = inner.waiters.get(id) {
                settle.send_replace(status);
            }
            let completion = inner.completions.remove(id);
            (current.clone(), completion)
        };
        let completed = completion.is_some();
        if let Some(completion) = completion {
            completion(detail.clone());
        }
        Ok((detail, completed))
    }

    pub(crate) fn reply(&self, session: &str, id: &FormId, reply: FormReply) -> Result<(), ApiFailure> {
        self.reply_owner(&FormOwner::Session { session_id: session.to_owned() }, id, reply)?;
        Ok(())
    }

    pub(crate) fn reply_location(&self, location: &str, id: &FormId, reply: FormReply) -> Result<bool, ApiFailure> {
        validate_location(location)?;
        self.reply_owner(&FormOwner::Location { location: location.to_owned() }, id, reply)
    }

    fn reply_owner(&self, owner: &FormOwner, id: &FormId, reply: FormReply) -> Result<bool, ApiFailure> {
        let (_, completed) = self.settle(owner, id, FormStatus::Answered, Some(reply.answer), None)?;
        Ok(completed)
    }

    pub(crate) fn cancel(&self, session: &str, id: &FormId, message: Option<String>) -> Result<(), ApiFailure> {
        self.cancel_owner(&FormOwner::Session { session_id: session.to_owned() }, id, message)?;
        Ok(())
    }

    pub(crate) fn cancel_location(&self, location: &str, id: &FormId, message: Option<String>) -> Result<bool, ApiFailure> {
        validate_location(location)?;
        self.cancel_owner(&FormOwner::Location { location: location.to_owned() }, id, message)
    }

    pub(crate) fn cancel_owner(&self, owner: &FormOwner, id: &FormId, message: Option<String>) -> Result<bool, ApiFailure> {
        let (_, completed) = self.settle(owner, id, FormStatus::Cancelled, None, message)?;
        Ok(completed)
    }

    /// Await a session form's terminal status. Dropping the future is safe.
    pub(crate) async fn wait_settled(&self, session: &str, id: &FormId) -> Result<FormDetail, ApiFailure> {
        self.wait_settled_owner(&FormOwner::Session { session_id: session.to_owned() }, id).await
    }

    pub(crate) async fn wait_settled_owner(&self, owner: &FormOwner, id: &FormId) -> Result<FormDetail, ApiFailure> {
        let (mut rx, current) = {
            let inner = self.lock()?;
            let detail = inner.forms.get(id)
                .filter(|form| form.form.owner() == *owner)
                .ok_or_else(|| ApiFailure::not_found("form not found"))?;
            let rx = inner.waiters.get(id).expect("form owns a settle channel").subscribe();
            (rx, detail.state.status)
        };
        if current == FormStatus::Pending {
            while rx.changed().await.is_ok() {
                if *rx.borrow_and_update() != FormStatus::Pending { break; }
            }
        }
        self.get_owner(owner, id)
    }
}

pub(crate) fn validate_location(location: &str) -> Result<(), ApiFailure> {
    if location.is_empty()
        || location.len() > MAX_LOCATION_BYTES
        || location.chars().any(char::is_control)
    {
        return Err(ApiFailure::bad_request("invalid form location"));
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(rename_all="camelCase", deny_unknown_fields)]
pub(crate) struct CreateForm { #[serde(default)] id: Option<FormId>, title: String, #[serde(default)] metadata: Option<BTreeMap<String, Value>>, fields: Vec<FormField> }
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CancelQuery { message: Option<String> }
#[derive(Deserialize)]
pub(crate) struct LocationQuery { location: String }
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct GlobalCancelQuery { location: String, message: Option<String> }
pub(crate) async fn session_exists(state: &AppState, session: opencode_rk_contracts::SessionId) -> Result<(), ApiFailure> {
    let exists = state.sessions.get(session).await.is_ok();
    if exists { Ok(()) } else { Err(ApiFailure::not_found("session not found")) }
}

pub(crate) async fn list(State(state): State<AppState>, Extension(forms): Extension<FormService>, Path(raw): Path<String>) -> Result<Json<Value>, ApiFailure> {
    let session = parse_session_id(&raw)?; session_exists(&state, session).await?;
    Ok(Json(json!({"data": forms.list(&raw)?})))
}
pub(crate) async fn create(State(state): State<AppState>, Extension(forms): Extension<FormService>, Extension(events): Extension<EventBus>, Path(raw): Path<String>, Json(input): Json<CreateForm>) -> Result<Json<Value>, ApiFailure> {
    let session = parse_session_id(&raw)?; session_exists(&state, session).await?;
    let form = forms.create(FormInfo {
        id: input.id.unwrap_or_else(FormId::generate),
        session_id: raw.clone(),
        title: input.title,
        metadata: input.metadata,
        fields: input.fields,
    }.with_owner(FormOwner::Session { session_id: raw.clone() }))?;
    let _ = events.publish(ServerEvent::FormCreated { form: form.form.clone() });
    Ok(Json(json!({"data": form.form})))
}
pub(crate) async fn get(State(state): State<AppState>, Extension(forms): Extension<FormService>, Path((raw, form)): Path<(String,String)>) -> Result<Json<Value>, ApiFailure> {
    let session = parse_session_id(&raw)?; session_exists(&state, session).await?;
    let id = FormId::new(form).map_err(|error| ApiFailure::bad_request(error.to_string()))?;
    Ok(Json(json!({"data": forms.get(&raw, &id)?})))
}
pub(crate) async fn reply(State(state): State<AppState>, Extension(forms): Extension<FormService>, Extension(events): Extension<EventBus>, Path((raw, form)): Path<(String,String)>, Json(reply): Json<FormReply>) -> Result<StatusCode, ApiFailure> {
    let session = parse_session_id(&raw)?; session_exists(&state, session).await?;
    let id = FormId::new(form).map_err(|error| ApiFailure::bad_request(error.to_string()))?;
    forms.reply(&raw, &id, reply.clone())?;
    let _ = events.publish(ServerEvent::FormReplied { id, session_id: raw, answer: reply.answer });
    Ok(StatusCode::NO_CONTENT)
}
pub(crate) async fn cancel(State(state): State<AppState>, Extension(forms): Extension<FormService>, Extension(events): Extension<EventBus>, Path((raw, form)): Path<(String,String)>, Query(query): Query<CancelQuery>) -> Result<StatusCode, ApiFailure> {
    let session = parse_session_id(&raw)?; session_exists(&state, session).await?;
    let id = FormId::new(form).map_err(|error| ApiFailure::bad_request(error.to_string()))?;
    forms.cancel(&raw, &id, query.message)?;
    let _ = events.publish(ServerEvent::FormCancelled { id, session_id: raw });
    Ok(StatusCode::NO_CONTENT)
}

/// Location-global routes deliberately do not call `session_exists`: their
/// owner is a real location, not a synthetic `"global"` session. They remain
/// under the router's authenticated `/api/*` middleware.
pub(crate) async fn global_list(Extension(forms): Extension<FormService>, Query(query): Query<LocationQuery>) -> Result<Json<Value>, ApiFailure> {
    Ok(Json(json!({"data": forms.list_location(&query.location)?})))
}
pub(crate) async fn global_get(Extension(forms): Extension<FormService>, Path(form): Path<String>, Query(query): Query<LocationQuery>) -> Result<Json<Value>, ApiFailure> {
    let id = FormId::new(form).map_err(|error| ApiFailure::bad_request(error.to_string()))?;
    Ok(Json(json!({"data": forms.get_location(&query.location, &id)?})))
}
pub(crate) async fn global_reply(Extension(forms): Extension<FormService>, Path(form): Path<String>, Query(query): Query<LocationQuery>, Json(reply): Json<FormReply>) -> Result<StatusCode, ApiFailure> {
    let id = FormId::new(form).map_err(|error| ApiFailure::bad_request(error.to_string()))?;
    forms.reply_location(&query.location, &id, reply)?;
    Ok(StatusCode::NO_CONTENT)
}
pub(crate) async fn global_cancel(Extension(forms): Extension<FormService>, Path(form): Path<String>, Query(query): Query<GlobalCancelQuery>) -> Result<StatusCode, ApiFailure> {
    let id = FormId::new(form).map_err(|error| ApiFailure::bad_request(error.to_string()))?;
    forms.cancel_location(&query.location, &id, query.message)?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;
    use opencode_rk_contracts::{FormField, FormReply};
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn field(key: &str) -> FormField {
        FormField {
            key: key.into(),
            field_type: "string".into(),
            properties: BTreeMap::from([("title".into(), json!("T"))]),
        }
    }
    fn info(id: &str, session: &str) -> FormInfo {
        FormInfo {
            id: FormId::new(id).unwrap(),
            session_id: session.into(),
            title: "Questions".into(),
            metadata: None,
            fields: vec![field("q0")],
        }
    }
    fn global(id: &str, location: &str) -> FormInfo {
        info(id, "").with_owner(FormOwner::Location { location: location.into() })
    }
    fn answer(pairs: &[(&str, Value)]) -> FormReply {
        FormReply {
            answer: pairs.iter().map(|(key, value)| ((*key).to_owned(), value.clone())).collect(),
        }
    }

    #[test]
    fn create_rejects_empty_fields_and_duplicate_ids() {
        let forms = FormService::default();
        let mut invalid = info("frm_a", "ses_a");
        invalid.fields.clear();
        assert_eq!(forms.create(invalid).unwrap_err().status, StatusCode::BAD_REQUEST);
        let first = forms.create(info("frm_a", "ses_a")).unwrap();
        let mut duplicate = info("frm_a", "ses_a");
        duplicate.title = "Different".into();
        duplicate.fields = vec![field("q9")];
        assert_eq!(forms.create(duplicate).unwrap_err().status, StatusCode::BAD_REQUEST);
        let survivor = forms.get("ses_a", &first.form.id).unwrap();
        assert_eq!(survivor.form.title, "Questions");
        assert_eq!(survivor.form.fields.len(), 1);
        assert_eq!(survivor.form.fields[0].key, "q0");
        assert_eq!(survivor.state.status, FormStatus::Pending);
    }

    #[test]
    fn reply_validates_fields_and_settles_exactly_once() {
        let forms = FormService::default();
        let form = forms.create(info("frm_a", "ses_a")).unwrap();
        assert_eq!(form.state.status, FormStatus::Pending);
        assert_eq!(forms.reply("ses_a", &form.form.id, answer(&[("nope", json!("x"))])).unwrap_err().status, StatusCode::BAD_REQUEST);
        assert_eq!(forms.get("ses_a", &form.form.id).unwrap().state.status, FormStatus::Pending);
        forms.reply("ses_a", &form.form.id, answer(&[("q0", json!("A"))])).unwrap();
        let settled = forms.get("ses_a", &form.form.id).unwrap();
        assert_eq!(settled.state.status, FormStatus::Answered);
        assert_eq!(settled.state.answer.as_ref().unwrap().get("q0"), Some(&json!("A")));
        assert_eq!(forms.reply("ses_a", &form.form.id, answer(&[("q0", json!("B"))])).unwrap_err().status, StatusCode::CONFLICT);
        assert_eq!(forms.reply("ses_a", &form.form.id, answer(&[("q0", json!(4))])).unwrap_err().status, StatusCode::CONFLICT, "settled state wins over payload validation");
    }

    #[test]
    fn cancel_settles_once_and_records_the_message() {
        let forms = FormService::default();
        let form = forms.create(info("frm_a", "ses_a")).unwrap();
        forms.cancel("ses_a", &form.form.id, Some("nobody".into())).unwrap();
        let settled = forms.get("ses_a", &form.form.id).unwrap();
        assert_eq!(settled.state.status, FormStatus::Cancelled);
        assert_eq!(settled.state.message.as_deref(), Some("nobody"));
        assert_eq!(forms.cancel("ses_a", &form.form.id, None).unwrap_err().status, StatusCode::CONFLICT);
    }

    #[test]
    fn list_is_session_scoped_and_pending_only() {
        let forms = FormService::default();
        forms.create(info("frm_a", "ses_a")).unwrap();
        let other = forms.create(info("frm_b", "ses_b")).unwrap();
        assert_eq!(forms.list("ses_a").unwrap().len(), 1);
        forms.reply("ses_b", &other.form.id, answer(&[])).unwrap();
        assert!(forms.list("ses_b").unwrap().is_empty(), "settled forms drop out of the list");
    }

    #[test]
    fn get_is_session_scoped() {
        let forms = FormService::default();
        let form = forms.create(info("frm_a", "ses_a")).unwrap();
        assert_eq!(forms.get("ses_b", &form.form.id).unwrap_err().status, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn wait_settled_resolves_on_reply_and_cancel_without_a_missed_notify() {
        let forms = FormService::default();
        let replied = forms.create(info("frm_a", "ses_a")).unwrap();
        let cancelled = forms.create(info("frm_b", "ses_a")).unwrap();
        let waiting_reply = {
            let forms = forms.clone();
            let id = replied.form.id.clone();
            tokio::spawn(async move { forms.wait_settled("ses_a", &id).await })
        };
        let waiting_cancel = {
            let forms = forms.clone();
            let id = cancelled.form.id.clone();
            tokio::spawn(async move { forms.wait_settled("ses_a", &id).await })
        };
        forms.reply("ses_a", &replied.form.id, answer(&[("q0", json!("A"))])).unwrap();
        forms.cancel("ses_a", &cancelled.form.id, None).unwrap();
        assert_eq!(waiting_reply.await.unwrap().unwrap().state.status, FormStatus::Answered);
        assert_eq!(waiting_cancel.await.unwrap().unwrap().state.status, FormStatus::Cancelled);
        assert_eq!(forms.wait_settled("ses_a", &replied.form.id).await.unwrap().state.status, FormStatus::Answered);
        let missing = FormId::new("frm_missing").unwrap();
        assert_eq!(forms.wait_settled("ses_a", &missing).await.unwrap_err().status, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn location_global_forms_are_isolated_and_complete_exactly_once() {
        let forms = FormService::default();
        let calls = Arc::new(AtomicUsize::new(0));
        let callback_calls = calls.clone();
        let form = forms.create_global(global("frm_global", "/a"), Arc::new(move |detail| {
            callback_calls.fetch_add(1, Ordering::SeqCst);
            assert_eq!(detail.state.status, FormStatus::Answered);
        })).unwrap();
        forms.create_global(global("frm_other", "/b"), Arc::new(|_| panic!("wrong location settled"))).unwrap();
        assert_eq!(forms.list_location("/a").unwrap().len(), 1);
        assert_eq!(forms.list_location("/b").unwrap().len(), 1);
        assert!(forms.list("").unwrap().is_empty());
        assert_eq!(forms.reply_location("/b", &form.form.id, answer(&[("q0", json!("wrong"))])).unwrap_err().status, StatusCode::NOT_FOUND);
        assert!(forms.reply_location("/a", &form.form.id, answer(&[("q0", json!("right"))])).unwrap());
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(forms.reply_location("/a", &form.form.id, answer(&[("q0", json!("late"))])).unwrap_err().status, StatusCode::CONFLICT);
        assert_eq!(forms.cancel_location("/a", &form.form.id, None).unwrap_err().status, StatusCode::CONFLICT);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert!(forms.list_location("/a").unwrap().is_empty());
    }

    #[tokio::test]
    async fn global_timeout_cancel_is_a_terminal_single_settlement() {
        let forms = FormService::default();
        let calls = Arc::new(AtomicUsize::new(0));
        let callback_calls = calls.clone();
        let form = forms.create_global_with_timeout(global("frm_timeout", "/a"), Arc::new(move |detail| {
            callback_calls.fetch_add(1, Ordering::SeqCst);
            assert_eq!(detail.state.status, FormStatus::Cancelled);
            assert_eq!(detail.state.message.as_deref(), Some("form timed out"));
        }), Duration::from_millis(10)).unwrap();
        tokio::time::sleep(Duration::from_millis(30)).await;
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(forms.get_location("/a", &form.form.id).unwrap().state.status, FormStatus::Cancelled);
        assert_eq!(forms.reply_location("/a", &form.form.id, answer(&[])).unwrap_err().status, StatusCode::CONFLICT);
    }

    #[tokio::test]
    async fn fresh_service_does_not_resurrect_restarted_global_forms() {
        let first = FormService::default();
        let form = first.create_global(global("frm_restart", "/a"), Arc::new(|_| {})).unwrap();
        let restarted = FormService::default();
        assert!(restarted.list_location("/a").unwrap().is_empty());
        assert_eq!(restarted.get_location("/a", &form.form.id).unwrap_err().status, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn location_global_routes_are_registered_authenticated_and_owner_checked() {
        use axum::{body::{Body, to_bytes}, http::Request};
        use opencode_rk_catalog::Catalog;
        use opencode_rk_sessions::SessionService;
        use opencode_rk_storage::Storage;
        use tower::ServiceExt;

        let dir = tempfile::tempdir().unwrap();
        let sessions = SessionService::new(Arc::new(Storage::open_in_memory(dir.path().join("blobs")).unwrap()));
        let auth = crate::daemon_auth::DaemonAuth::mint().unwrap();
        let app = crate::router_with_events(
            AppState { sessions, catalog: Arc::new(Catalog::default()) },
            Some(auth.clone()),
            EventBus::new(8),
        );
        let send = |method: &'static str, path: &'static str, token: Option<&str>| {
            let app = app.clone();
            let token = token.map(str::to_owned);
            async move {
                let mut request = Request::builder().method(method).uri(path).header("content-type", "application/json");
                if let Some(token) = token { request = request.header("authorization", format!("Bearer {token}")); }
                let response = app.oneshot(request.body(Body::from("{}")).unwrap()).await.unwrap();
                let status = response.status();
                let bytes = to_bytes(response.into_body(), 64 * 1024).await.unwrap();
                (status, serde_json::from_slice::<Value>(&bytes).unwrap_or(Value::Null))
            }
        };
        assert_eq!(send("GET", "/api/form/global?location=/a", None).await.0, StatusCode::UNAUTHORIZED);
        let (status, listed) = send("GET", "/api/form/global?location=/a", Some(auth.token())).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(listed["data"], json!([]));
        assert_eq!(send("POST", "/api/form/global/frm_missing/reply?location=/a", None).await.0, StatusCode::UNAUTHORIZED);
        assert_eq!(send("POST", "/api/form/global/frm_missing/reply?location=/a", Some(auth.token())).await.0, StatusCode::NOT_FOUND);
        assert_eq!(send("POST", "/api/form/global/frm_missing/reply?location=/b", Some(auth.token())).await.0, StatusCode::NOT_FOUND);
        assert_eq!(send("GET", "/api/form/global", Some(auth.token())).await.0, StatusCode::BAD_REQUEST);

        // Exercise the same production handlers with a populated store so the
        // route/auth assertion is not merely an empty-list smoke test.
        let forms = FormService::default();
        let calls = Arc::new(AtomicUsize::new(0));
        let callback_calls = calls.clone();
        let form = forms.create_global(global("frm_route", "/a"), Arc::new(move |_| {
            callback_calls.fetch_add(1, Ordering::SeqCst);
        })).unwrap();
        forms.create_global(global("frm_route_b", "/b"), Arc::new(|_| {})).unwrap();
        let form_app = axum::Router::new()
            .route("/api/form/global", get(global_list))
            .route("/api/form/global/{form}", get(global_get).delete(global_cancel))
            .route("/api/form/global/{form}/reply", post(global_reply))
            .layer(axum::Extension(forms))
            .layer(axum::Extension(auth.clone()))
            .layer(axum::middleware::from_fn_with_state(auth.clone(), crate::daemon_auth::require_bearer));
        let send_forms = |method: &'static str, path: String, token: Option<&str>| {
            let app = form_app.clone();
            let token = token.map(str::to_owned);
            async move {
                let mut request = Request::builder().method(method).uri(path).header("content-type", "application/json");
                if let Some(token) = token { request = request.header("authorization", format!("Bearer {token}")); }
                let response = app.oneshot(request.body(Body::from(r#"{"answer":{"q0":"A"}}"#)).unwrap()).await.unwrap();
                let status = response.status();
                let bytes = to_bytes(response.into_body(), 64 * 1024).await.unwrap();
                (status, serde_json::from_slice::<Value>(&bytes).unwrap_or(Value::Null))
            }
        };
        assert_eq!(send_forms("GET", "/api/form/global?location=/a".into(), None).await.0, StatusCode::UNAUTHORIZED);
        let (status, listed) = send_forms("GET", "/api/form/global?location=/a".into(), Some(auth.token())).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(listed["data"][0]["id"], json!(form.form.id));
        assert_eq!(listed["data"][0]["owner"], json!({"type":"location","location":"/a"}));
        let (_, other) = send_forms("GET", "/api/form/global?location=/b".into(), Some(auth.token())).await;
        assert_eq!(other["data"][0]["id"], json!("frm_route_b"));
        let reply_path = format!("/api/form/global/{}/reply?location=/a", form.form.id);
        assert_eq!(send_forms("POST", format!("/api/form/global/{}/reply?location=/wrong", form.form.id), Some(auth.token())).await.0, StatusCode::NOT_FOUND);
        assert_eq!(send_forms("POST", reply_path.clone(), Some(auth.token())).await.0, StatusCode::NO_CONTENT);
        assert_eq!(send_forms("POST", reply_path, Some(auth.token())).await.0, StatusCode::CONFLICT);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        let cancel_path = format!("/api/form/global/frm_route_b?location=/b&message=escape");
        assert_eq!(send_forms("DELETE", cancel_path, Some(auth.token())).await.0, StatusCode::NO_CONTENT);
        let (_, cleared) = send_forms("GET", "/api/form/global?location=/b".into(), Some(auth.token())).await;
        assert_eq!(cleared["data"], json!([]));
    }
}
