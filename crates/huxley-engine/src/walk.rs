//! The walk (ADR-021): a pass over the document against the journal that
//! records steps without side effects and control-flow decisions at once,
//! and schedules jobs for the rest. Nothing here touches the database;
//! [`crate::run`] loads the journal before and persists it after.

use std::collections::BTreeMap;

use huxley_expr::{Engine as Expr, ExprError, Scope};
use huxley_hwf::{
    ForeachStep, IfStep, Join, ParallelStep, Step, SwitchStep, TryStep, WaitForCallbackStep,
    WaitStep, Workflow,
};
use serde_json::{Map, Value as Json, json};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use uuid::Uuid;

use crate::journal::{Journal, Record, StepStatus, step_key};

/// Most items a `foreach` may iterate.
pub const MAX_FOREACH_ITEMS: usize = 10_000;

/// What a run's expressions can see besides `steps`.
#[derive(Debug, Clone, Default)]
pub struct RunContext {
    pub run_id: Uuid,
    pub org_id: Uuid,
    pub inputs: Json,
    /// Inputs that are secret (`writeOnly`): reading them taints.
    pub secret_inputs: std::collections::BTreeSet<String>,
    pub trigger: Json,
    /// Run-scoped variables (`run.vars`), updated by `set_var`.
    pub vars: Map<String, Json>,
    /// Workflow key/version, start time…: merged into `run`.
    pub meta: Map<String, Json>,
    pub actor: Json,
    /// Organization variables (`vars`).
    pub org_vars: Json,
    pub secrets: BTreeMap<String, String>,
    /// Where callback URLs point (`auth.public_url`), if set.
    pub public_url: Option<String>,
    /// The run's recorded `lookup()` answers, and the ones it still needs.
    pub lookups: std::sync::Arc<huxley_expr::Lookups>,
}

/// How a block or step stands after this pass.
#[derive(Debug, Clone, PartialEq)]
pub enum Flow {
    /// Finished, with the output of its last step and whether it is secret.
    Done(Json, bool),
    /// Waiting on a scheduled step.
    Pending,
    Failed(Json),
    /// A `return` ended the run with these outputs.
    Returned(Json),
}

/// The result of a whole pass.
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    Pending,
    Succeeded(Json),
    Failed(Json),
    /// Cancelled, with the error a cancel handler failed with, if one did.
    Cancelled(Option<Json>),
}

/// A step job to queue: now, or at a time (`wait`).
#[derive(Debug, Clone, PartialEq)]
pub struct Schedule {
    pub step_key: String,
    pub run_at: Option<OffsetDateTime>,
}

#[derive(Debug, Clone, Default)]
struct Frame {
    indices: Vec<usize>,
    locals: Map<String, Json>,
}

impl Frame {
    fn with(&self, name: &str, value: Json) -> Self {
        let mut next = self.clone();
        next.locals.insert(name.to_owned(), value);
        next
    }
}

pub fn error(kind: &str, message: impl Into<String>) -> Json {
    json!({ "kind": kind, "message": message.into() })
}

fn expr_error(e: &ExprError) -> Json {
    error("expression", e.to_string())
}

/// The kind of the error meaning "waiting for a `lookup()` answer": not a
/// failure. The step stays unrecorded; the engine fetches the answer and
/// walks again.
const LOOKUP_PENDING: &str = "lookup_pending";

fn is_lookup_pending(e: &Json) -> bool {
    e["kind"] == LOOKUP_PENDING
}

/// A `script` step's input, before expressions.
fn script_input(s: &huxley_hwf::ScriptStep) -> Json {
    let mut value = json!({ "script": s.script, "with": s.inputs });
    if !s.env.is_empty() {
        value["env"] = json!(s.env);
    }
    if !s.connections.is_empty() {
        value["connections"] = json!(s.connections);
    }
    value
}

/// An `approval` step's input: it expires `expires` after `now`.
fn approval_input(s: &huxley_hwf::ApprovalStep, now: OffsetDateTime) -> Json {
    // Validation checked `expires`; fall back to the default.
    let expires = huxley_hwf::duration::parse(s.expires.as_deref().unwrap_or("7d"))
        .or_else(|| huxley_hwf::duration::parse("7d"))
        .unwrap_or_default();
    json!({
        "title": s.title,
        "message": s.message,
        "approvers": s.approvers,
        "expires_at": (now + expires).format(&Rfc3339).unwrap_or_default(),
        "changes": s.changes,
    })
}

/// An `mcp.call` step's input, before expressions.
fn mcp_input(s: &huxley_hwf::McpCallStep) -> Json {
    json!({
        "server": s.server, "connection": s.connection, "tool": s.tool,
        "resource": s.resource, "prompt": s.prompt, "with": s.arguments,
    })
}

/// A storage step's input, before expressions (ADR-142).
fn storage_input(step: &Step) -> Json {
    let (storage, connection) = step.storage_target().unwrap_or_default();
    let with = match step {
        Step::StorageList(s) => serde_json::to_value(&s.object),
        Step::StorageGet(s) => serde_json::to_value(&s.object),
        Step::StoragePut(s) => serde_json::to_value(&s.object),
        Step::StorageHead(s) => serde_json::to_value(&s.object),
        Step::StorageDelete(s) => serde_json::to_value(&s.object),
        Step::StorageCopy(s) => serde_json::to_value(&s.object),
        Step::StoragePresign(s) => serde_json::to_value(&s.object),
        _ => Ok(Json::Null),
    }
    .unwrap_or(Json::Null);
    json!({ "storage": storage, "connection": connection, "with": with })
}

/// A `sql.query` step's input, before expressions.
fn sql_input(s: &huxley_hwf::SqlQueryStep, max_rows: Option<u32>) -> Json {
    json!({
        "database": s.database, "connection": s.connection, "sql": s.sql,
        "params": s.params, "max_rows": max_rows, "timeout": s.timeout,
    })
}

/// An `integration.action` step's input, before expressions.
fn action_input(s: &huxley_hwf::IntegrationActionStep) -> Json {
    let mut value = json!({ "action": s.action, "connection": s.connection, "inputs": s.inputs });
    if s.all_pages {
        value["all_pages"] = json!(true);
        value["max_pages"] = json!(s.max_pages);
    }
    value
}

fn is_container(step: &Step) -> bool {
    matches!(
        step,
        Step::If(_) | Step::Switch(_) | Step::Foreach(_) | Step::Parallel(_) | Step::Try(_)
    ) || !step.each_page().is_empty()
}

/// A paging step's input, before expressions: `http.request` and
/// `graphql.request` with `paginate` carry it beside the request.
fn paged_input(step: &Step) -> Option<Json> {
    let (paginate, max_pages) = match step {
        Step::HttpRequest(s) => (s.paginate.as_ref()?, s.max_pages),
        Step::GraphqlRequest(s) => (s.paginate.as_ref()?, s.max_pages),
        _ => return None,
    };
    Some(json!({ "request": with_block(step), "paginate": paginate, "max_pages": max_pages }))
}

pub struct Walker<'a> {
    expr: &'a Expr,
    ctx: &'a mut RunContext,
    journal: &'a mut Journal,
    now: OffsetDateTime,
    pub schedules: Vec<Schedule>,
}

impl<'a> Walker<'a> {
    pub fn new(
        expr: &'a Expr,
        ctx: &'a mut RunContext,
        journal: &'a mut Journal,
        now: OffsetDateTime,
    ) -> Self {
        Self {
            expr,
            ctx,
            journal,
            now,
            schedules: Vec::new(),
        }
    }

    /// Walks the whole run: its steps, then `on_success` or `on_error`, then
    /// `finally`.
    pub fn run(&mut self, workflow: &Workflow) -> Outcome {
        let root = Frame::default();
        let outcome = match self.block(&workflow.spec.steps, &root) {
            Flow::Pending => return Outcome::Pending,
            Flow::Returned(outputs) => Outcome::Succeeded(outputs),
            Flow::Done(..) => match &workflow.spec.outputs {
                None => Outcome::Succeeded(json!({})),
                Some(outputs) => {
                    let value = Json::Object(outputs.clone().into_iter().collect());
                    match self.eval(&value, &root) {
                        Ok((value, false)) => Outcome::Succeeded(value),
                        Ok((_, true)) => Outcome::Failed(error(
                            "outputs",
                            "the workflow's outputs include a secret",
                        )),
                        Err(e) if is_lookup_pending(&e) => return Outcome::Pending,
                        Err(e) => Outcome::Failed(e),
                    }
                }
            },
            Flow::Failed(e) if workflow.spec.on_error.is_empty() => Outcome::Failed(e),
            Flow::Failed(e) => {
                let frame = root.with("error", e.clone());
                match self.block(&workflow.spec.on_error, &frame) {
                    Flow::Pending => return Outcome::Pending,
                    _ => Outcome::Failed(e),
                }
            }
        };
        // On success: a failure here fails the run (and on_error doesn't run).
        let outcome = match outcome {
            Outcome::Succeeded(outputs) if !workflow.spec.on_success.is_empty() => {
                let frame = root.with("outputs", outputs.clone());
                match self.block(&workflow.spec.on_success, &frame) {
                    Flow::Pending => return Outcome::Pending,
                    Flow::Failed(e) => Outcome::Failed(e),
                    Flow::Done(..) | Flow::Returned(_) => Outcome::Succeeded(outputs),
                }
            }
            other => other,
        };
        self.finally(workflow, outcome)
    }

    /// Walks a cancelled run's `on_cancel`, then `finally`. Pending, or
    /// [`Outcome::Cancelled`] with the first failure, if one failed.
    pub fn cancelled(&mut self, workflow: &Workflow) -> Outcome {
        let root = Frame::default();
        let outcome = match self.block(&workflow.spec.on_cancel, &root) {
            Flow::Pending => return Outcome::Pending,
            Flow::Failed(e) => Outcome::Cancelled(Some(e)),
            Flow::Done(..) | Flow::Returned(_) => Outcome::Cancelled(None),
        };
        self.finally(workflow, outcome)
    }

    /// Walks `finally` after a run came to `outcome`. A failure here fails a
    /// run that succeeded; a failed or cancelled run stays as it was.
    fn finally(&mut self, workflow: &Workflow, outcome: Outcome) -> Outcome {
        if workflow.spec.finally.is_empty() {
            return outcome;
        }
        let (name, outputs, failure) = match &outcome {
            Outcome::Pending => return outcome,
            Outcome::Succeeded(outputs) => ("succeeded", outputs.clone(), Json::Null),
            Outcome::Failed(e) => ("failed", Json::Null, e.clone()),
            Outcome::Cancelled(e) => ("cancelled", Json::Null, e.clone().unwrap_or(Json::Null)),
        };
        let frame = Frame::default()
            .with("outcome", json!(name))
            .with("outputs", outputs)
            .with("error", failure);
        match (self.block(&workflow.spec.finally, &frame), outcome) {
            (Flow::Pending, _) => Outcome::Pending,
            (Flow::Failed(e), Outcome::Succeeded(_)) => Outcome::Failed(e),
            (Flow::Failed(e), Outcome::Cancelled(None)) => Outcome::Cancelled(Some(e)),
            (_, outcome) => outcome,
        }
    }

    fn scope(&self, frame: &Frame) -> Scope {
        let mut run = self.ctx.meta.clone();
        run.insert("id".into(), json!(self.ctx.run_id));
        run.insert("vars".into(), Json::Object(self.ctx.vars.clone()));
        let mut scope = Scope::new()
            .with_partly_secret("inputs", &self.ctx.inputs, &self.ctx.secret_inputs)
            .with("trigger", &self.ctx.trigger)
            .with("steps", &self.journal.visible(&frame.indices))
            .with("vars", &self.ctx.org_vars)
            .with("run", &Json::Object(run))
            .with("org", &json!({ "id": self.ctx.org_id }))
            .with("actor", &self.ctx.actor)
            .with("env", &json!({}))
            .with("connections", &json!({}))
            .with_secrets(self.ctx.secrets.clone())
            .with_lookups(self.ctx.lookups.clone());
        for (name, value) in &frame.locals {
            scope.insert(name, value);
        }
        scope
    }

    /// Evaluates a value. Tainted if it read a secret or the output of a step
    /// whose output is secret.
    fn eval(&self, value: &Json, frame: &Frame) -> Result<(Json, bool), Json> {
        let waiting = self.ctx.lookups.missing_count();
        let evaluated = self
            .expr
            .eval(value, &self.scope(frame))
            .map_err(|e| self.expr_failure(&e, waiting))?;
        let tainted = evaluated.tainted || self.reads_secret_output(value, frame);
        Ok((evaluated.value, tainted))
    }

    /// A condition, with Jinja truthiness.
    fn condition(&self, text: &str, frame: &Frame) -> Result<bool, Json> {
        let waiting = self.ctx.lookups.missing_count();
        self.expr
            .eval_condition(text, &self.scope(frame))
            .map_err(|e| self.expr_failure(&e, waiting))
    }

    /// An evaluation's error, or [`LOOKUP_PENDING`] if it stopped because it
    /// asked for a lookup the run hasn't recorded yet.
    fn expr_failure(&self, e: &ExprError, waiting_before: usize) -> Json {
        if self.ctx.lookups.missing_count() > waiting_before {
            error(LOOKUP_PENDING, "waiting for a lookup")
        } else {
            expr_error(e)
        }
    }

    fn reads_secret_output(&self, value: &Json, frame: &Frame) -> bool {
        let secret_ids: Vec<&str> = self
            .journal
            .records()
            .filter(|r| r.output_tainted && frame.indices.starts_with(&r.indices))
            .map(|r| r.step_id.as_str())
            .collect();
        if secret_ids.is_empty() {
            return false;
        }
        let mut strings = Vec::new();
        collect_strings(value, &mut strings);
        strings.iter().any(|s| {
            self.expr.references(s).is_ok_and(|refs| {
                refs.iter().any(|r| {
                    r.strip_prefix("steps.")
                        .and_then(|rest| rest.split('.').next())
                        .is_some_and(|id| secret_ids.contains(&id))
                })
            })
        })
    }

    fn block(&mut self, steps: &[Step], frame: &Frame) -> Flow {
        let mut last = (Json::Null, false);
        for step in steps {
            match self.step(step, frame) {
                Flow::Done(output, tainted) => last = (output, tainted),
                other => return other,
            }
        }
        Flow::Done(last.0, last.1)
    }

    /// Records a new step that settled immediately.
    fn settle_new(
        &mut self,
        step: &Step,
        frame: &Frame,
        result: Result<(Json, bool), Json>,
    ) -> Flow {
        if let Err(e) = &result
            && is_lookup_pending(e)
        {
            return Flow::Pending;
        }
        let common = step.common();
        let mut record = Record::new(
            common.id,
            step.type_name(),
            &frame.indices,
            StepStatus::Succeeded,
        );
        let flow = match result {
            Ok((output, tainted)) => {
                record.output = Some(output.clone());
                record.output_tainted = tainted;
                Flow::Done(output, tainted)
            }
            Err(e) => {
                record.status = StepStatus::Failed;
                record.error = Some(e.clone());
                if common.continue_on_error {
                    Flow::Done(e, false)
                } else {
                    Flow::Failed(e)
                }
            }
        };
        self.journal.put(record);
        flow
    }

    // Lists every step type: grows by a line with each one.
    #[allow(clippy::too_many_lines)]
    fn step(&mut self, step: &Step, frame: &Frame) -> Flow {
        let common = step.common();
        let key = step_key(common.id, &frame.indices);
        if let Some(record) = self.journal.get(&key) {
            match record.status {
                StepStatus::Succeeded | StepStatus::Skipped => {
                    return Flow::Done(
                        record.output.clone().unwrap_or(Json::Null),
                        record.output_tainted,
                    );
                }
                StepStatus::Failed if common.continue_on_error => {
                    return Flow::Done(record.error.clone().unwrap_or(Json::Null), false);
                }
                StepStatus::Failed | StepStatus::Cancelled => {
                    return Flow::Failed(
                        record
                            .error
                            .clone()
                            .unwrap_or_else(|| error("cancelled", "the step was cancelled")),
                    );
                }
                StepStatus::Running | StepStatus::Waiting if !is_container(step) => {
                    return Flow::Pending;
                }
                // A container in progress: carry on with its journaled decision.
                StepStatus::Running | StepStatus::Waiting => {}
            }
        } else if let Some(condition) = common.when {
            match self.condition(condition, frame) {
                Ok(true) => {}
                Ok(false) => {
                    let mut record = Record::new(
                        common.id,
                        step.type_name(),
                        &frame.indices,
                        StepStatus::Skipped,
                    );
                    record.output = Some(Json::Null);
                    self.journal.put(record);
                    return Flow::Done(Json::Null, false);
                }
                Err(e) => return self.settle_new(step, frame, Err(e)),
            }
        }

        match step {
            _ if !step.each_page().is_empty() => self.each_page_step(step, frame),
            Step::HttpRequest(_) | Step::GraphqlRequest(_) if paged_input(step).is_some() => {
                let value = paged_input(step).unwrap_or_default();
                self.external(step, &value, frame)
            }
            Step::Transform(s) => {
                let result = self.eval(&s.output, frame);
                self.settle_new(step, frame, result)
            }
            Step::SetVar(_) | Step::Return(_) | Step::Fail(_) => self.instant(step, frame),
            Step::Wait(s) => self.wait(step, s, frame),
            Step::HttpRequest(_)
            | Step::GraphqlRequest(_)
            | Step::FeedRead(_)
            | Step::Email(_)
            | Step::Notify(_)
            | Step::Announce(_)
            | Step::DatasetQuery(_)
            | Step::DatasetUpsert(_)
            | Step::ContactFind(_)
            | Step::ContactUpsert(_)
            | Step::CompanyGet(_)
            | Step::CompanyUpdate(_)
            | Step::TicketFromEmail(_)
            | Step::MailFetch(_)
            | Step::TicketEmbed(_)
            | Step::KbEmbed(_)
            | Step::TimesheetCheck(_)
            | Step::CsatSurvey(_)
            | Step::NpsSend(_)
            | Step::HealthCompute(_)
            | Step::SentimentRecord(_)
            | Step::TriageOptions(_)
            | Step::TriageApply(_)
            | Step::DispatchRecommend(_)
            | Step::WorkforceInsights(_)
            | Step::TicketInsight(_)
            | Step::KbDraft(_)
            | Step::KbTemplate(_)
            | Step::TimeSuggest(_)
            | Step::ReportSend(_)
            | Step::ChangeDecide(_)
            | Step::ScopeDecide(_)
            | Step::QuoteReview(_)
            | Step::InvoiceReview(_)
            | Step::InvoiceSyncResult(_)
            | Step::InvoiceUnpaid(_)
            | Step::InvoiceStatus(_)
            | Step::ExpenseReadReceipt(_)
            | Step::ExpenseReportDecide(_)
            | Step::ExpenseSyncResult(_)
            | Step::PurchaseOrderDecide(_)
            | Step::PurchaseOrderReorder(_)
            | Step::DashboardDecide(_)
            | Step::TimesheetDecide(_)
            | Step::TimeOffDecide(_)
            | Step::StorefrontDecide(_)
            | Step::GrcRecordTest(_)
            | Step::GrcExpiringEvidence(_)
            | Step::GrcRiskReviews(_)
            | Step::GrcPolicyReviews(_)
            | Step::GrcVendorReviews(_)
            | Step::GrcAccessMapSync(_)
            | Step::AdvisoryRecordCheck(_)
            | Step::AdvisoryReviewsDue(_)
            | Step::SalesLogEmail(_)
            | Step::MarketingAddToCampaign(_)
            | Step::MarketingSetMemberStatus(_)
            | Step::SignSend(_)
            | Step::SignVoid(_)
            | Step::SignGet(_)
            | Step::SecretLinkCreate(_)
            | Step::ScopeContext(_)
            | Step::ScopeWrite(_)
            | Step::ScopeEstimateContext(_)
            | Step::ScopeWriteEstimate(_)
            | Step::CalendarSync(_)
            | Step::CalendarWrite(_)
            | Step::ProjectStatus(_)
            | Step::ProjectReport(_)
            | Step::AssetSync(_)
            | Step::AssetWarranty(_)
            | Step::AssetExpiringWarranties(_)
            | Step::WorkforceExpiringCertifications(_)
            | Step::ContractRenew(_)
            | Step::ContractUpdate(_)
            | Step::AgentRunScript(_)
            | Step::AgentGetTask(_)
            | Step::AgentListDevices(_)
            | Step::AgentGetInventory(_)
            | Step::AgentSyncInventory(_)
            | Step::DiscoveryIngest(_)
            | Step::DiscoveryReconcile(_)
            | Step::DiscoveryListDevices(_)
            | Step::DiscoveryApprove(_)
            | Step::DiscoveryIgnore(_)
            | Step::DiscoveryScan(_)
            | Step::DiscoveryListProfiles(_)
            | Step::DiscoveryConnectedClients(_)
            | Step::DiscoveryMissingDevices(_)
            | Step::StoryMove(_)
            | Step::StoryUpdate(_)
            | Step::SalesOrderFromQuote(_)
            | Step::MarketingProcessBounce(_)
            | Step::ProjectMilestone(_)
            | Step::ProjectUpdate(_)
            | Step::ProjectGet(_)
            | Step::ProjectCreate(_)
            | Step::AdvisoryRecommendationConvert(_)
            | Step::AdvisoryReviewUpdate(_)
            | Step::StoryComment(_)
            | Step::StoryFind(_)
            | Step::StoryGet(_)
            | Step::StoryCreate(_)
            | Step::SignRemind(_)
            | Step::AgentQuarantineDevice(_)
            | Step::AgentRevokeDevice(_)
            | Step::SecretRequestCreate(_)
            | Step::VendorUpsert(_)
            | Step::VendorFind(_)
            | Step::MarketingOptOut(_)
            | Step::MarketingEmailRecipients(_)
            | Step::MarketingScheduleEmail(_)
            | Step::CampaignUpdateStatus(_)
            | Step::CampaignCreate(_)
            | Step::MarketingRemoveFromList(_)
            | Step::MarketingAddToList(_)
            | Step::ContractUsage(_)
            | Step::ContractGet(_)
            | Step::TeamLeads(_)
            | Step::ExpenseImportCardTransactions(_)
            | Step::ExpenseRequestSync(_)
            | Step::BillingRun(_)
            | Step::InvoiceSubmitForReview(_)
            | Step::InvoiceRequestSync(_)
            | Step::StorefrontDraftQuote(_)
            | Step::SalesFollowUps(_)
            | Step::QuoteCreateDraft(_)
            | Step::QuoteGet(_)
            | Step::SalesActivityCreate(_)
            | Step::OpportunityMove(_)
            | Step::OpportunityUpdate(_)
            | Step::OpportunityCreate(_)
            | Step::LeadUpdate(_)
            | Step::LeadCreate(_)
            | Step::GrcRequestAttestation(_)
            | Step::GrcRequestRiskAcceptance(_)
            | Step::GrcRequestSignoff(_)
            | Step::GrcRequestEvidence(_)
            | Step::ContactGet(_)
            | Step::AgentGetEvidence(_)
            | Step::TicketEmailReply(_)
            | Step::TicketCreate(_)
            | Step::TicketGet(_)
            | Step::TicketFind(_)
            | Step::TicketUpdate(_)
            | Step::TicketNote(_)
            | Step::TicketDispatch(_)
            | Step::TicketEscalate(_)
            | Step::AiPrompt(_)
            | Step::AiClassify(_)
            | Step::AiExtract(_) => self.external(step, &with_block(step), frame),
            Step::Subworkflow(s) => {
                let value = json!({
                    "workflow": s.workflow, "inputs": s.inputs, "wait": s.wait, "org_id": s.org_id,
                });
                self.external(step, &value, frame)
            }
            Step::WaitForCallback(s) => self.callback_step(step, s, frame),
            Step::Script(s) => self.external(step, &script_input(s), frame),
            Step::Approval(s) => {
                let value = approval_input(s, self.now);
                self.external(step, &value, frame)
            }
            Step::IntegrationAction(s) => self.external(step, &action_input(s), frame),
            Step::McpCall(s) => self.external(step, &mcp_input(s), frame),
            Step::SqlQuery(s) => self.external(step, &sql_input(s, s.max_rows), frame),
            Step::SqlExecute(s) => {
                let value = json!({
                    "database": s.database, "connection": s.connection, "sql": s.sql,
                    "params": s.params, "timeout": s.timeout,
                });
                self.external(step, &value, frame)
            }
            Step::RedisCommand(s) => {
                let value = json!({
                    "database": s.database, "connection": s.connection, "command": s.command,
                    "args": s.args, "timeout": s.timeout,
                });
                self.external(step, &value, frame)
            }
            Step::NosqlFind(s)
            | Step::NosqlGet(s)
            | Step::NosqlInsert(s)
            | Step::NosqlUpdate(s)
            | Step::NosqlDelete(s) => {
                let value = json!({
                    "database": s.database, "connection": s.connection,
                    "collection": s.collection, "with": s.operation, "timeout": s.timeout,
                });
                self.external(step, &value, frame)
            }
            Step::StorageList(_)
            | Step::StorageGet(_)
            | Step::StoragePut(_)
            | Step::StorageHead(_)
            | Step::StorageDelete(_)
            | Step::StorageCopy(_)
            | Step::StoragePresign(_) => self.external(step, &storage_input(step), frame),
            Step::If(s) => self.if_step(step, s, frame),
            Step::Switch(s) => self.switch_step(step, s, frame),
            Step::Foreach(s) => self.foreach_step(step, s, frame),
            Step::Parallel(s) => self.parallel_step(step, s, frame),
            Step::Try(s) => self.try_step(step, s, frame),
        }
    }

    /// `set_var`, `return` and `fail`: evaluated and settled at once.
    fn instant(&mut self, step: &Step, frame: &Frame) -> Flow {
        match step {
            Step::SetVar(s) => {
                let value = Json::Object(s.vars.clone().into_iter().collect());
                let result = match self.eval(&value, frame) {
                    Ok((_, true)) => Err(error(
                        "secret",
                        "set_var can't store secrets in run variables; use a transform step",
                    )),
                    Ok((Json::Object(vars), false)) => {
                        self.ctx.vars.extend(vars.clone());
                        Ok((Json::Object(vars), false))
                    }
                    Ok(_) => Err(error("expression", "set_var needs an object")),
                    Err(e) => Err(e),
                };
                self.settle_new(step, frame, result)
            }
            Step::Return(s) => {
                let value =
                    Json::Object(s.outputs.clone().unwrap_or_default().into_iter().collect());
                match self.eval(&value, frame) {
                    Ok((outputs, false)) => {
                        self.settle_new(step, frame, Ok((outputs.clone(), false)));
                        Flow::Returned(outputs)
                    }
                    Ok((_, true)) => self.settle_new(
                        step,
                        frame,
                        Err(error("secret", "return outputs can't include secrets")),
                    ),
                    Err(e) => self.settle_new(step, frame, Err(e)),
                }
            }
            Step::Fail(s) => {
                let failure = match self.eval(&json!(s.message), frame) {
                    Ok((message, _)) => {
                        let message = message
                            .as_str()
                            .map_or_else(|| message.to_string(), str::to_owned);
                        let mut e = error("fail", message);
                        if let Some(code) = &s.code {
                            e["code"] = json!(code);
                        }
                        e
                    }
                    Err(e) => e,
                };
                self.settle_new(step, frame, Err(failure))
            }
            _ => unreachable!("only instant steps"),
        }
    }

    /// Evaluates a step's input and schedules it.
    fn external(&mut self, step: &Step, value: &Json, frame: &Frame) -> Flow {
        match self.eval(value, frame) {
            Ok((input, tainted)) => {
                let mut record = Record::new(
                    step.id(),
                    step.type_name(),
                    &frame.indices,
                    StepStatus::Running,
                );
                record.input = Some(input);
                // A secret link's text is the secret, and a secret
                // request's link lets anyone answer it: sealed in the
                // history.
                record.tainted = tainted
                    || matches!(
                        step,
                        Step::SecretLinkCreate(_) | Step::SecretRequestCreate(_)
                    );
                self.schedules.push(Schedule {
                    step_key: record.step_key.clone(),
                    run_at: None,
                });
                self.journal.put(record);
                Flow::Pending
            }
            Err(e) => self.settle_new(step, frame, Err(e)),
        }
    }

    /// `wait_for_callback`: makes the step's single-use URL, evaluates
    /// `send` with `callback.url` in scope, and schedules the step job that
    /// records it, sends it, and parks until it's called or expires. The
    /// token is a credential, so the input is sealed.
    fn callback_step(&mut self, step: &Step, s: &WaitForCallbackStep, frame: &Frame) -> Flow {
        let Some(base) = self.ctx.public_url.clone() else {
            return self.settle_new(
                step,
                frame,
                Err(error(
                    "definition",
                    "callbacks need an address: set auth.public_url",
                )),
            );
        };
        let Some(expires) = huxley_hwf::duration::parse(s.expires.as_deref().unwrap_or("24h"))
        else {
            return self.settle_new(
                step,
                frame,
                Err(error("definition", "expires isn't a duration")),
            );
        };
        let mut bytes = [0u8; 32];
        getrandom::fill(&mut bytes).expect("the OS random source works");
        let token =
            base64::Engine::encode(&base64::engine::general_purpose::URL_SAFE_NO_PAD, bytes);
        let url = format!("{}/callbacks/{token}", base.trim_end_matches('/'));
        let send = match &s.send {
            Some(send) => {
                let inner = frame.with("callback", json!({ "url": url }));
                let value = serde_json::to_value(send).unwrap_or(Json::Null);
                match self.eval(&value, &inner) {
                    Ok((value, _)) => value,
                    Err(e) => return self.settle_new(step, frame, Err(e)),
                }
            }
            None => Json::Null,
        };
        let mut record = Record::new(
            step.id(),
            step.type_name(),
            &frame.indices,
            StepStatus::Running,
        );
        record.input = Some(json!({
            "token": token,
            "url": url,
            "expires_at": (self.now + expires).format(&Rfc3339).unwrap_or_default(),
            "send": send,
        }));
        record.tainted = true;
        self.schedules.push(Schedule {
            step_key: record.step_key.clone(),
            run_at: None,
        });
        self.journal.put(record);
        Flow::Pending
    }

    fn wait(&mut self, step: &Step, s: &WaitStep, frame: &Frame) -> Flow {
        let until = match (&s.duration, &s.until) {
            (Some(d), _) => huxley_hwf::duration::parse(d)
                .map(|d| self.now + d)
                .ok_or_else(|| error("expression", format!("{d:?} is not a duration"))),
            (None, Some(until)) => self.eval(&json!(until), frame).and_then(|(v, _)| {
                v.as_str()
                    .and_then(|t| OffsetDateTime::parse(t, &Rfc3339).ok())
                    .ok_or_else(|| error("expression", "wait.until must be an RFC 3339 timestamp"))
            }),
            (None, None) => Err(error("definition", "wait needs duration or until")),
        };
        match until {
            Ok(until) => {
                let until = until.max(self.now);
                let mut record = Record::new(
                    step.id(),
                    step.type_name(),
                    &frame.indices,
                    StepStatus::Waiting,
                );
                record.input = Some(json!({ "until": until.format(&Rfc3339).unwrap_or_default() }));
                self.schedules.push(Schedule {
                    step_key: record.step_key.clone(),
                    run_at: Some(until),
                });
                self.journal.put(record);
                Flow::Pending
            }
            Err(e) => self.settle_new(step, frame, Err(e)),
        }
    }

    /// The journaled decision of a container in progress, or `None` if it
    /// hasn't started (the caller then decides and calls [`Self::begin`]).
    fn decision(&self, step: &Step, frame: &Frame) -> Option<Json> {
        self.journal
            .get(&step_key(step.id(), &frame.indices))
            .and_then(|r| r.input.clone())
    }

    fn begin(&mut self, step: &Step, frame: &Frame, decision: Json) {
        let mut record = Record::new(
            step.id(),
            step.type_name(),
            &frame.indices,
            StepStatus::Running,
        );
        record.input = Some(decision);
        self.journal.put(record);
    }

    /// Records how a container's children came out.
    fn finish(&mut self, step: &Step, frame: &Frame, flow: Flow) -> Flow {
        let key = step_key(step.id(), &frame.indices);
        let continue_on_error = step.common().continue_on_error;
        let Some(record) = self.journal.get_mut(&key) else {
            return flow;
        };
        match flow {
            Flow::Done(output, tainted) => {
                record.status = StepStatus::Succeeded;
                record.output = Some(output.clone());
                record.output_tainted = tainted;
                Flow::Done(output, tainted)
            }
            Flow::Failed(e) => {
                record.status = StepStatus::Failed;
                record.error = Some(e.clone());
                if continue_on_error {
                    Flow::Done(e, false)
                } else {
                    Flow::Failed(e)
                }
            }
            Flow::Returned(outputs) => {
                record.status = StepStatus::Succeeded;
                record.output = Some(Json::Null);
                Flow::Returned(outputs)
            }
            Flow::Pending => Flow::Pending,
        }
    }

    fn if_step(&mut self, step: &Step, s: &IfStep, frame: &Frame) -> Flow {
        let branch = match self.decision(step, frame) {
            Some(d) => d["branch"].as_str().unwrap_or("else").to_owned(),
            None => match self.condition(&s.condition, frame) {
                Ok(yes) => {
                    let branch = if yes { "then" } else { "else" };
                    self.begin(step, frame, json!({ "branch": branch }));
                    branch.to_owned()
                }
                Err(e) => return self.settle_new(step, frame, Err(e)),
            },
        };
        let block = if branch == "then" {
            &s.then
        } else {
            &s.otherwise
        };
        let flow = self.block(block, frame);
        self.finish(step, frame, flow)
    }

    fn switch_step(&mut self, step: &Step, s: &SwitchStep, frame: &Frame) -> Flow {
        let case = if let Some(d) = self.decision(step, frame) {
            d["case"].as_u64().and_then(|c| usize::try_from(c).ok())
        } else {
            match self.choose_case(s, frame) {
                Ok((chosen, value)) => {
                    self.begin(step, frame, json!({ "case": chosen, "value": value }));
                    chosen
                }
                Err(e) => return self.settle_new(step, frame, Err(e)),
            }
        };
        let block = case
            .and_then(|i| s.cases.get(i))
            .map_or(&s.default, |c| &c.steps);
        let flow = self.block(block, frame);
        self.finish(step, frame, flow)
    }

    /// The first case whose `when` equals the switch's value.
    fn choose_case(&self, s: &SwitchStep, frame: &Frame) -> Result<(Option<usize>, Json), Json> {
        let (value, _) = self.eval(&json!(s.value), frame)?;
        for (i, case) in s.cases.iter().enumerate() {
            if self.eval(&case.when, frame)?.0 == value {
                return Ok((Some(i), value));
            }
        }
        Ok((None, value))
    }

    fn foreach_step(&mut self, step: &Step, s: &ForeachStep, frame: &Frame) -> Flow {
        let items = match self.decision(step, frame) {
            Some(d) => d["items"].as_array().cloned().unwrap_or_default(),
            None => match self.eval(&json!(s.items), frame) {
                Ok((Json::Array(items), _)) if items.len() <= MAX_FOREACH_ITEMS => {
                    self.begin(step, frame, json!({ "items": items }));
                    items
                }
                Ok((Json::Array(_), _)) => {
                    return self.settle_new(
                        step,
                        frame,
                        Err(error(
                            "limit",
                            format!("foreach iterates at most {MAX_FOREACH_ITEMS} items"),
                        )),
                    );
                }
                Ok((other, _)) => {
                    return self.settle_new(
                        step,
                        frame,
                        Err(error(
                            "expression",
                            format!("foreach items must be a list, not {other}"),
                        )),
                    );
                }
                Err(e) => return self.settle_new(step, frame, Err(e)),
            },
        };
        let concurrency = s.concurrency.unwrap_or(1).max(1) as usize;
        let name = s.item_name.as_deref().unwrap_or("item");
        let length = items.len();
        let mut outputs = vec![Json::Null; length];
        let (mut active, mut waiting, mut failure, mut tainted) = (0, false, None, false);
        for (i, item) in items.into_iter().enumerate() {
            let mut indices = frame.indices.clone();
            indices.push(i);
            if !self.journal.iteration_started(&indices)
                && (active >= concurrency || failure.is_some())
            {
                waiting = true;
                continue;
            }
            let mut inner = frame.with(name, item).with(
                "loop",
                json!({
                    "index": i + 1, "index0": i, "first": i == 0, "last": i + 1 == length,
                    "length": length, "revindex": length - i, "revindex0": length - i - 1,
                }),
            );
            inner.indices = indices;
            match self.block(&s.steps, &inner) {
                Flow::Done(output, secret) => {
                    outputs[i] = output;
                    tainted |= secret;
                }
                Flow::Pending => active += 1,
                Flow::Failed(e) => failure = failure.or(Some(e)),
                Flow::Returned(o) => return self.finish(step, frame, Flow::Returned(o)),
            }
        }
        // A failure stops new iterations; the step fails once the running
        // ones have settled.
        let flow = match failure {
            _ if active > 0 => Flow::Pending,
            Some(e) => Flow::Failed(e),
            None if waiting => Flow::Pending,
            None => Flow::Done(Json::Array(outputs), tainted),
        };
        self.finish(step, frame, flow)
    }

    /// A step with `each_page` (ADR-128): one journaled fetch per page,
    /// each scheduled once the previous page's steps are done, with where
    /// the next page is carried in the fetch's output. A page's items are
    /// dropped from the journal once its steps are done, so only one page
    /// is ever kept.
    fn each_page_step(&mut self, step: &Step, frame: &Frame) -> Flow {
        let key = step_key(step.id(), &frame.indices);
        let base = if let Some(d) = self.decision(step, frame) {
            d["request"].clone()
        } else {
            let value = match step {
                Step::IntegrationAction(s) => action_input(s),
                _ => paged_input(step).unwrap_or_default(),
            };
            match self.eval(&value, frame) {
                Ok((input, tainted)) => {
                    self.begin(step, frame, json!({ "request": input }));
                    if let Some(record) = self.journal.get_mut(&key) {
                        record.tainted = tainted;
                    }
                    input
                }
                Err(e) => return self.settle_new(step, frame, Err(e)),
            }
        };
        let tainted = self.journal.get(&key).is_some_and(|r| r.tainted);
        let max_pages = match step {
            Step::HttpRequest(s) => s.max_pages,
            Step::GraphqlRequest(s) => s.max_pages,
            Step::IntegrationAction(s) => s.max_pages,
            _ => None,
        }
        .map_or(crate::pages::DEFAULT_EACH_PAGE, u64::from)
        .clamp(1, u64::from(huxley_hwf::MAX_EACH_PAGE));
        let page_id = format!("{}{}", step.id(), crate::pages::PAGE_SUFFIX);
        let (mut seen, mut next) = (0, Json::Null);
        for number in 1..=max_pages {
            let mut indices = frame.indices.clone();
            indices.push(usize::try_from(number - 1).unwrap_or_default());
            let page_key = step_key(&page_id, &indices);
            let Some(record) = self.journal.get(&page_key) else {
                // Fetch it: a step job of its own, retried as the step is.
                let mut record =
                    Record::new(&page_id, step.type_name(), &indices, StepStatus::Running);
                let mut input = base.clone();
                input["page"] = json!({ "number": number, "next": next });
                record.input = Some(input);
                record.tainted = tainted;
                self.schedules.push(Schedule {
                    step_key: page_key,
                    run_at: None,
                });
                self.journal.put(record);
                return Flow::Pending;
            };
            match record.status {
                StepStatus::Running | StepStatus::Waiting => return Flow::Pending,
                StepStatus::Failed | StepStatus::Cancelled => {
                    let e = record
                        .error
                        .clone()
                        .unwrap_or_else(|| error("cancelled", "the page fetch was cancelled"));
                    return self.finish(step, frame, Flow::Failed(e));
                }
                StepStatus::Succeeded | StepStatus::Skipped => {}
            }
            let output = record.output.clone().unwrap_or(Json::Null);
            let count = output["count"].as_u64().unwrap_or(0);
            seen += count;
            let page = json!({
                "items": output.get("items").cloned().unwrap_or_else(|| json!([])),
                "number": number,
                "count": count,
            });
            let mut inner = frame.with("page", page);
            inner.indices = indices;
            match self.block(step.each_page(), &inner) {
                Flow::Done(..) => {}
                Flow::Pending => return Flow::Pending,
                Flow::Failed(e) => return self.finish(step, frame, Flow::Failed(e)),
                Flow::Returned(o) => return self.finish(step, frame, Flow::Returned(o)),
            }
            // This page is done: keep where the next one is, not its items.
            if output.get("items").is_some()
                && let Some(record) = self.journal.get_mut(&page_key)
            {
                record.output = Some(json!({ "count": count, "next": output["next"] }));
            }
            next = output["next"].clone();
            if next.is_null() {
                let done = json!({ "pages": number, "items_seen": seen, "truncated": false });
                return self.finish(step, frame, Flow::Done(done, false));
            }
        }
        let done = json!({ "pages": max_pages, "items_seen": seen, "truncated": true });
        self.finish(step, frame, Flow::Done(done, false))
    }

    fn parallel_step(&mut self, step: &Step, s: &ParallelStep, frame: &Frame) -> Flow {
        if self.decision(step, frame).is_none() {
            self.begin(step, frame, json!({}));
        }
        let mut outputs = Map::new();
        let (mut pending, mut failure, mut tainted) = (false, None, false);
        for branch in &s.branches {
            match self.block(&branch.steps, frame) {
                Flow::Done(output, secret) => {
                    if s.join == Join::Any {
                        let won = json!({ branch.id.clone(): output });
                        return self.finish(step, frame, Flow::Done(won, secret));
                    }
                    outputs.insert(branch.id.clone(), output);
                    tainted |= secret;
                }
                Flow::Pending => pending = true,
                Flow::Failed(e) => failure = failure.or(Some(e)),
                Flow::Returned(o) => return self.finish(step, frame, Flow::Returned(o)),
            }
        }
        let flow = match (pending, failure) {
            (true, _) => Flow::Pending,
            (false, Some(e)) => Flow::Failed(e),
            (false, None) => Flow::Done(Json::Object(outputs), tainted),
        };
        self.finish(step, frame, flow)
    }

    fn try_step(&mut self, step: &Step, s: &TryStep, frame: &Frame) -> Flow {
        if self.decision(step, frame).is_none() {
            self.begin(step, frame, json!({}));
        }
        let outcome = match self.block(&s.steps, frame) {
            Flow::Failed(e) if !s.catch.is_empty() => self.block(&s.catch, &frame.with("error", e)),
            other => other,
        };
        let flow = match outcome {
            Flow::Pending => Flow::Pending,
            Flow::Returned(o) => Flow::Returned(o),
            settled if s.finally.is_empty() => settled,
            settled => match self.block(&s.finally, frame) {
                Flow::Done(..) => settled,
                other => other,
            },
        };
        self.finish(step, frame, flow)
    }
}

fn collect_strings<'v>(value: &'v Json, out: &mut Vec<&'v str>) {
    match value {
        Json::String(s) => out.push(s),
        Json::Array(items) => items.iter().for_each(|v| collect_strings(v, out)),
        Json::Object(map) => map.values().for_each(|v| collect_strings(v, out)),
        _ => {}
    }
}

/// A GraphQL request bound to a GraphQL API (sc-356): the executor puts
/// in its URL and the connection's credentials, and takes these out.
fn graphql_with(step: &huxley_hwf::GraphqlRequestStep, mut request: Json) -> Json {
    if let Some(api) = &step.api {
        request["api"] = json!(api);
        if let Some(connection) = &step.connection {
            request["connection"] = json!(connection);
        }
    }
    request
}

/// A step's `with:` block, for steps that hand it straight to their executor.
#[allow(clippy::too_many_lines)] // one line per step
fn with_block(step: &Step) -> Json {
    let value = match step {
        Step::HttpRequest(s) => serde_json::to_value(&s.request),
        Step::GraphqlRequest(s) => serde_json::to_value(&s.request).map(|r| graphql_with(s, r)),
        Step::FeedRead(s) => serde_json::to_value(&s.feed),
        Step::Email(s) => serde_json::to_value(&s.email),
        Step::Notify(s) => serde_json::to_value(&s.notification),
        Step::Announce(s) => serde_json::to_value(&s.announcement),
        Step::DatasetQuery(s) => serde_json::to_value(&s.query),
        Step::DatasetUpsert(s) => serde_json::to_value(&s.upsert),
        Step::ContactFind(s) => serde_json::to_value(&s.find),
        Step::ContactUpsert(s) => serde_json::to_value(&s.contact),
        Step::CompanyGet(s) => serde_json::to_value(&s.company),
        Step::CompanyUpdate(s) => serde_json::to_value(&s.company),
        Step::TicketFromEmail(s) => serde_json::to_value(&s.email),
        Step::MailFetch(s) => serde_json::to_value(&s.fetch),
        Step::TicketEmbed(s) => serde_json::to_value(&s.embed),
        Step::KbEmbed(s) => serde_json::to_value(&s.embed),
        Step::TimesheetCheck(s) => serde_json::to_value(&s.check),
        Step::CsatSurvey(s) => serde_json::to_value(&s.survey),
        Step::NpsSend(s) => serde_json::to_value(&s.send),
        Step::HealthCompute(s) => serde_json::to_value(&s.compute),
        Step::SentimentRecord(s) => serde_json::to_value(&s.record),
        Step::TriageOptions(s) => serde_json::to_value(&s.options),
        Step::TriageApply(s) => serde_json::to_value(&s.apply),
        Step::DispatchRecommend(s) => serde_json::to_value(&s.recommend),
        Step::WorkforceInsights(s) => serde_json::to_value(&s.insights),
        Step::TicketInsight(s) => serde_json::to_value(&s.insight),
        Step::KbDraft(s) => serde_json::to_value(&s.draft),
        Step::KbTemplate(s) => serde_json::to_value(&s.lookup),
        Step::TimeSuggest(s) => serde_json::to_value(&s.suggest),
        Step::ReportSend(s) => serde_json::to_value(&s.report),
        Step::ChangeDecide(s) => serde_json::to_value(&s.decide),
        Step::ScopeDecide(s) => serde_json::to_value(&s.decide),
        Step::QuoteReview(s) => serde_json::to_value(&s.review),
        Step::InvoiceReview(s) => serde_json::to_value(&s.review),
        Step::InvoiceSyncResult(s) => serde_json::to_value(&s.result),
        Step::InvoiceUnpaid(s) => serde_json::to_value(&s.unpaid),
        Step::InvoiceStatus(s) => serde_json::to_value(&s.status),
        Step::ExpenseReadReceipt(s) => serde_json::to_value(&s.read),
        Step::ExpenseReportDecide(s) => serde_json::to_value(&s.decide),
        Step::ExpenseSyncResult(s) => serde_json::to_value(&s.result),
        Step::PurchaseOrderDecide(s) => serde_json::to_value(&s.decide),
        Step::PurchaseOrderReorder(s) => serde_json::to_value(&s.reorder),
        Step::DashboardDecide(s) => serde_json::to_value(&s.decide),
        Step::TimesheetDecide(s) => serde_json::to_value(&s.decide),
        Step::TimeOffDecide(s) => serde_json::to_value(&s.decide),
        Step::StorefrontDecide(s) => serde_json::to_value(&s.decide),
        Step::GrcRecordTest(s) => serde_json::to_value(&s.record),
        Step::GrcExpiringEvidence(s) => serde_json::to_value(&s.expiring),
        Step::GrcRiskReviews(s) => serde_json::to_value(&s.reviews),
        Step::GrcPolicyReviews(s) => serde_json::to_value(&s.reviews),
        Step::GrcVendorReviews(s) => serde_json::to_value(&s.reviews),
        Step::GrcAccessMapSync(s) => serde_json::to_value(&s.sync),
        Step::AdvisoryRecordCheck(s) => serde_json::to_value(&s.record),
        Step::AdvisoryReviewsDue(s) => serde_json::to_value(&s.reviews),
        Step::SalesLogEmail(s) => serde_json::to_value(&s.log),
        Step::MarketingAddToCampaign(s) => serde_json::to_value(&s.add),
        Step::MarketingSetMemberStatus(s) => serde_json::to_value(&s.set),
        Step::SignSend(s) => serde_json::to_value(&s.send),
        Step::SignVoid(s) => serde_json::to_value(&s.void),
        Step::SignGet(s) => serde_json::to_value(&s.get),
        Step::SecretLinkCreate(s) => serde_json::to_value(&s.create),
        Step::ScopeContext(s) => serde_json::to_value(&s.scope),
        Step::ScopeWrite(s) => serde_json::to_value(&s.write),
        Step::ScopeEstimateContext(s) => serde_json::to_value(&s.scope),
        Step::ScopeWriteEstimate(s) => serde_json::to_value(&s.write),
        Step::CalendarSync(s) => serde_json::to_value(&s.sync),
        Step::CalendarWrite(s) => serde_json::to_value(&s.write),
        Step::ProjectStatus(s) => serde_json::to_value(&s.status),
        Step::ProjectReport(s) => serde_json::to_value(&s.report),
        Step::AssetSync(s) => serde_json::to_value(&s.sync),
        Step::AssetWarranty(s) => serde_json::to_value(&s.warranty),
        Step::AssetExpiringWarranties(s) => serde_json::to_value(&s.expiring),
        Step::WorkforceExpiringCertifications(s) => serde_json::to_value(&s.expiring),
        Step::ContractRenew(s) => serde_json::to_value(&s.renew),
        Step::ContractUpdate(s) => serde_json::to_value(&s.update),
        Step::AgentRunScript(s) => serde_json::to_value(&s.run),
        Step::AgentGetTask(s) => serde_json::to_value(&s.task),
        Step::AgentListDevices(s) => serde_json::to_value(&s.devices),
        Step::AgentGetInventory(s) => serde_json::to_value(&s.inventory),
        Step::AgentSyncInventory(s) => serde_json::to_value(&s.sync),
        Step::DiscoveryIngest(s) => serde_json::to_value(&s.ingest),
        Step::DiscoveryReconcile(s) => serde_json::to_value(&s.reconcile),
        Step::DiscoveryListDevices(s) => serde_json::to_value(&s.devices),
        Step::DiscoveryApprove(s) => serde_json::to_value(&s.approve),
        Step::DiscoveryIgnore(s) => serde_json::to_value(&s.ignore),
        Step::DiscoveryScan(s) => serde_json::to_value(&s.scan),
        Step::DiscoveryListProfiles(s) => serde_json::to_value(&s.profiles),
        Step::DiscoveryConnectedClients(s) => serde_json::to_value(&s.clients),
        Step::DiscoveryMissingDevices(s) => serde_json::to_value(&s.missing),
        Step::StoryMove(s) => serde_json::to_value(&s.story),
        Step::StoryUpdate(s) => serde_json::to_value(&s.story),
        Step::SalesOrderFromQuote(s) => serde_json::to_value(&s.order),
        Step::MarketingProcessBounce(s) => serde_json::to_value(&s.bounce),
        Step::ProjectMilestone(s) => serde_json::to_value(&s.milestone),
        Step::ProjectUpdate(s) => serde_json::to_value(&s.project),
        Step::ProjectGet(s) => serde_json::to_value(&s.project),
        Step::ProjectCreate(s) => serde_json::to_value(&s.project),
        Step::AdvisoryRecommendationConvert(s) => serde_json::to_value(&s.convert),
        Step::AdvisoryReviewUpdate(s) => serde_json::to_value(&s.review),
        Step::StoryComment(s) => serde_json::to_value(&s.comment),
        Step::StoryFind(s) => serde_json::to_value(&s.find),
        Step::StoryGet(s) => serde_json::to_value(&s.story),
        Step::StoryCreate(s) => serde_json::to_value(&s.story),
        Step::SignRemind(s) => serde_json::to_value(&s.remind),
        Step::AgentQuarantineDevice(s) => serde_json::to_value(&s.device),
        Step::AgentRevokeDevice(s) => serde_json::to_value(&s.device),
        Step::SecretRequestCreate(s) => serde_json::to_value(&s.request),
        Step::VendorUpsert(s) => serde_json::to_value(&s.vendor),
        Step::VendorFind(s) => serde_json::to_value(&s.find),
        Step::MarketingOptOut(s) => serde_json::to_value(&s.contacts),
        Step::MarketingEmailRecipients(s) => serde_json::to_value(&s.email),
        Step::MarketingScheduleEmail(s) => serde_json::to_value(&s.email),
        Step::CampaignUpdateStatus(s) => serde_json::to_value(&s.campaign),
        Step::CampaignCreate(s) => serde_json::to_value(&s.campaign),
        Step::MarketingRemoveFromList(s) => serde_json::to_value(&s.list),
        Step::MarketingAddToList(s) => serde_json::to_value(&s.list),
        Step::ContractUsage(s) => serde_json::to_value(&s.usage),
        Step::ContractGet(s) => serde_json::to_value(&s.agreement),
        Step::TeamLeads(s) => serde_json::to_value(&s.user),
        Step::ExpenseImportCardTransactions(s) => serde_json::to_value(&s.import),
        Step::ExpenseRequestSync(s) => serde_json::to_value(&s.report),
        Step::BillingRun(s) => serde_json::to_value(&s.run),
        Step::InvoiceSubmitForReview(s) => serde_json::to_value(&s.invoice),
        Step::InvoiceRequestSync(s) => serde_json::to_value(&s.invoice),
        Step::StorefrontDraftQuote(s) => serde_json::to_value(&s.request),
        Step::SalesFollowUps(s) => serde_json::to_value(&s.follow_ups),
        Step::QuoteCreateDraft(s) => serde_json::to_value(&s.quote),
        Step::QuoteGet(s) => serde_json::to_value(&s.quote),
        Step::SalesActivityCreate(s) => serde_json::to_value(&s.activity),
        Step::OpportunityMove(s) => serde_json::to_value(&s.opportunity),
        Step::OpportunityUpdate(s) => serde_json::to_value(&s.opportunity),
        Step::OpportunityCreate(s) => serde_json::to_value(&s.opportunity),
        Step::LeadUpdate(s) => serde_json::to_value(&s.lead),
        Step::LeadCreate(s) => serde_json::to_value(&s.lead),
        Step::GrcRequestAttestation(s) => serde_json::to_value(&s.request),
        Step::GrcRequestRiskAcceptance(s) => serde_json::to_value(&s.request),
        Step::GrcRequestSignoff(s) => serde_json::to_value(&s.request),
        Step::GrcRequestEvidence(s) => serde_json::to_value(&s.request),
        Step::ContactGet(s) => serde_json::to_value(&s.contact),
        Step::AgentGetEvidence(s) => serde_json::to_value(&s.evidence),
        Step::TicketEmailReply(s) => serde_json::to_value(&s.reply),
        Step::TicketCreate(s) => serde_json::to_value(&s.ticket),
        Step::TicketGet(s) => serde_json::to_value(&s.ticket),
        Step::TicketFind(s) => serde_json::to_value(&s.ticket),
        Step::TicketUpdate(s) => serde_json::to_value(&s.ticket),
        Step::TicketNote(s) => serde_json::to_value(&s.ticket),
        Step::TicketDispatch(s) => serde_json::to_value(&s.ticket),
        Step::TicketEscalate(s) => serde_json::to_value(&s.ticket),
        Step::AiPrompt(s) => serde_json::to_value(&s.ai),
        Step::AiClassify(s) => serde_json::to_value(&s.ai),
        Step::AiExtract(s) => serde_json::to_value(&s.ai),
        _ => Ok(Json::Null),
    };
    value.unwrap_or(Json::Null)
}
