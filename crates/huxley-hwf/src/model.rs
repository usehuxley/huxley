//! HWF v1 document types.
//!
//! Field names are `snake_case`, except `apiVersion`. Every struct rejects
//! unknown fields, so a typo is an error rather than a silently ignored
//! setting. Strings that may hold Jinja (`{{ … }}`) are plain `String`s or
//! JSON values here; the expression engine checks them.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A workflow document.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(title = "Huxley Workflow Format v1")]
pub struct Workflow {
    /// Always `usehuxley.io/v1`.
    #[serde(rename = "apiVersion")]
    pub api_version: String,
    pub kind: DocumentKind,
    pub metadata: Metadata,
    pub spec: Spec,
    /// Canvas layout (node positions, notes). Ignored by the engine, so code
    /// edits and canvas edits don't conflict.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ui: Option<Value>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum DocumentKind {
    Workflow,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Metadata {
    /// Stable identifier, unique per owning organization: lowercase letters,
    /// digits and hyphens.
    pub key: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// The workflow's shared tags, by name, as Git sync and `huxley
    /// workflows pull` write them. Pushing the file sets the workflow's tags
    /// to these (new names become tags for callers who may manage tags);
    /// they aren't kept in its versions.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// The key of the engine project the workflow is in, as Git sync and
    /// `huxley workflows pull` write it. Pushing the file puts the workflow
    /// in that project (or takes it out of its own); it isn't kept in its
    /// versions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Spec {
    /// A JSON Schema (type `object`) for the run's inputs. It also drives the
    /// generated form for manual runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inputs: Option<Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub triggers: Vec<Trigger>,
    pub steps: Vec<Step>,
    /// The run's outputs, usually expressions over step outputs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outputs: Option<BTreeMap<String, Value>>,
    /// Steps run when the run fails and nothing caught the error. `error` is
    /// in scope. Shown as "On failure".
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub on_error: Vec<Step>,
    /// Steps run after the run's steps succeed and its outputs are worked
    /// out. `outputs` is in scope. If one fails, the run fails (`on_error`
    /// doesn't run). `return` isn't allowed here.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub on_success: Vec<Step>,
    /// Steps run when a started run is cancelled, after its steps in flight
    /// are cancelled. The run ends cancelled whatever they do; cancelling
    /// again stops them. `return` isn't allowed here.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub on_cancel: Vec<Step>,
    /// Steps run last, however the run ended (after `on_success`,
    /// `on_error` or `on_cancel`). `outcome` (`succeeded`, `failed` or
    /// `cancelled`), `outputs` and `error` are in scope. If one fails, a run
    /// that would have succeeded fails. Shown as "Always". `return` isn't
    /// allowed here.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub finally: Vec<Step>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings: Option<Settings>,
}

impl Spec {
    /// The workflow-level handler blocks, by key, in the order they can run.
    pub fn handlers(&self) -> [(&'static str, &[Step]); 4] {
        [
            ("on_error", &self.on_error),
            ("on_success", &self.on_success),
            ("on_cancel", &self.on_cancel),
            ("finally", &self.finally),
        ]
    }

    /// `steps` and every handler block, by key.
    pub fn blocks(&self) -> [(&'static str, &[Step]); 5] {
        let [a, b, c, d] = self.handlers();
        [("steps", &self.steps), a, b, c, d]
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    /// Fail the run if it takes longer than this, e.g. `1h`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout: Option<String>,
    /// At most this many runs of this workflow at once per organization.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub concurrency: Option<u32>,
}

// ------------------------------------------------------------------ triggers

/// What starts a run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Trigger {
    /// From the app, the API or the CLI.
    Manual(ManualTrigger),
    /// On a cron schedule or at an interval.
    Schedule(ScheduleTrigger),
    /// An HTTP request to the workflow's webhook URL.
    Webhook(WebhookTrigger),
    /// A domain event, such as `ticket.created`.
    Event(EventTrigger),
    /// New (or changed) items from an integration's list action, checked at
    /// an interval.
    Poll(PollTrigger),
    /// A form submission.
    Form(FormTrigger),
    /// Exposed as a tool to MCP clients and the assistant.
    McpTool(McpToolTrigger),
    /// A callback from an integration's vendor, received on one of its
    /// connections, such as a device going offline (ADR-129).
    IntegrationEvent(IntegrationEventTrigger),
}

impl Trigger {
    pub fn id(&self) -> Option<&str> {
        match self {
            Self::Manual(t) => t.id.as_deref(),
            Self::Schedule(t) => t.id.as_deref(),
            Self::Webhook(t) => t.id.as_deref(),
            Self::Event(t) => t.id.as_deref(),
            Self::Poll(t) => t.id.as_deref(),
            Self::Form(t) => t.id.as_deref(),
            Self::McpTool(t) => t.id.as_deref(),
            Self::IntegrationEvent(t) => t.id.as_deref(),
        }
    }

    /// Whether the trigger starts runs. Manual runs can't be switched off.
    pub const fn enabled(&self) -> bool {
        match self {
            Self::Manual(_) => true,
            Self::Schedule(t) => !t.disabled,
            Self::Webhook(t) => !t.disabled,
            Self::Event(t) => !t.disabled,
            Self::Poll(t) => !t.disabled,
            Self::Form(t) => !t.disabled,
            Self::McpTool(t) => !t.disabled,
            Self::IntegrationEvent(t) => !t.disabled,
        }
    }

    pub const fn type_name(&self) -> &'static str {
        match self {
            Self::Manual(_) => "manual",
            Self::Schedule(_) => "schedule",
            Self::Webhook(_) => "webhook",
            Self::Event(_) => "event",
            Self::Poll(_) => "poll",
            Self::Form(_) => "form",
            Self::McpTool(_) => "mcp_tool",
            Self::IntegrationEvent(_) => "integration_event",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ManualTrigger {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ScheduleTrigger {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Keep the trigger but start no runs from it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub disabled: bool,
    /// Five-field cron expression. Set this or `interval`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cron: Option<String>,
    /// e.g. `15m`. Set this or `cron`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interval: Option<String>,
    /// IANA time zone for `cron`; defaults to the organization's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timezone: Option<String>,
    /// Inputs for each scheduled run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inputs: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WebhookTrigger {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Keep the trigger but start no runs from it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub disabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth: Option<WebhookAuth>,
    #[serde(default)]
    pub response: WebhookResponse,
    /// How long a `sync` webhook waits for the run, e.g. `30s` (at most 5m).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WebhookResponse {
    /// `202 Accepted` with the run id, immediately.
    #[default]
    Async,
    /// Wait for the run and respond with its outputs.
    Sync,
}

/// How webhook callers prove who they are. Secrets are expressions, usually
/// a secret organization variable: `{{ vars.webhook_secret }}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum WebhookAuth {
    /// An HMAC of the body in a header.
    Hmac {
        secret: String,
        #[serde(default = "default_signature_header")]
        header: String,
        #[serde(default)]
        algorithm: HmacAlgorithm,
        /// Text before the hex digest, e.g. `sha256=`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        prefix: Option<String>,
        /// A signed timestamp header; requests older than 5 minutes are refused.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        timestamp_header: Option<String>,
    },
    /// `Authorization: Bearer <token>`.
    Bearer { token: String },
    /// HTTP basic authentication.
    Basic { username: String, password: String },
}

fn default_signature_header() -> String {
    "X-Signature".into()
}

/// A field that's present, even as `null`: `Some(Value::Null)`, so a
/// field given as `null` (to clear it) stays apart from one left out
/// (`None`, from `#[serde(default)]`). Plain `Option<Value>` turns `null`
/// into `None` and the step never sees it.
fn nullable<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(d).map(Some)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum HmacAlgorithm {
    #[default]
    Sha256,
    Sha512,
    Sha1,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EventTrigger {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Keep the trigger but start no runs from it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub disabled: bool,
    /// e.g. `ticket.created`.
    pub event: String,
    /// Start a run only when this expression is true. `event` is in scope.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filter: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct IntegrationEventTrigger {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Keep the trigger but start no runs from it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub disabled: bool,
    /// The integration's key.
    pub integration: String,
    /// The event type, or a list of them: `ticket.added`, `ticket.*` for
    /// every type starting `ticket.`, or `*` for all.
    pub event: EventNames,
    /// Only events received on this connection (its key). Default: any
    /// connection to the integration in the workflow's organization or
    /// below.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection: Option<String>,
    /// Start a run only when this expression is true. `event` is in scope:
    /// `type`, `payload`, `connection`, `received_at`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filter: Option<String>,
}

/// One event type or several.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum EventNames {
    One(String),
    Many(Vec<String>),
}

impl Default for EventNames {
    fn default() -> Self {
        Self::One(String::new())
    }
}

impl EventNames {
    pub fn names(&self) -> Vec<&str> {
        match self {
            Self::One(name) => vec![name.as_str()],
            Self::Many(names) => names.iter().map(String::as_str).collect(),
        }
    }

    /// Whether `event_type` is one of these: exactly, by a `prefix.*`
    /// pattern, or by `*`.
    pub fn matches(&self, event_type: &str) -> bool {
        self.names().into_iter().any(|pattern| {
            pattern == "*"
                || match pattern.strip_suffix(".*") {
                    Some(prefix) => event_type
                        .strip_prefix(prefix)
                        .is_some_and(|rest| rest.starts_with('.')),
                    None => pattern == event_type,
                }
        })
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PollTrigger {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Keep the trigger but start no runs from it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub disabled: bool,
    /// The list action: `<integration key>/<action key>`. Set this,
    /// `feed`, or `server` and `resource`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
    /// A feed to read instead of an action: its address, e.g.
    /// `https://example.com/feed.xml` (RSS, Atom or JSON Feed, read as
    /// `feed.read` reads it). Each new item starts a run with the item in
    /// `trigger.item` (and the feed's details in `trigger.feed`); the feed's
    /// `etag` and `last_modified` are kept between checks, so an unchanged
    /// feed isn't downloaded again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub feed: Option<String>,
    /// An MCP server's integration key, with `resource`: read that
    /// resource at each check instead of calling an action, and start a
    /// run when its content changes (its hash differs from the last
    /// check's). The resource as read is in `trigger.item` (`uri`,
    /// `contents`, `text`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server: Option<String>,
    /// The URI of the MCP resource to watch, e.g. `file:///status.json`.
    /// Only with `server`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resource: Option<String>,
    /// A connection key; default: the nearest one, as for action steps.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection: Option<String>,
    /// The action's inputs, passed as they are (not expressions).
    #[serde(default, rename = "with", skip_serializing_if = "Option::is_none")]
    pub inputs: Option<Value>,
    /// How often to check, e.g. `5m` (at least `1m`).
    pub interval: String,
    /// Headers to send with a feed's request, e.g. `Authorization: "Bearer
    /// {{ secrets.feed_token }}"`. Values are expressions over `vars`,
    /// `secrets` and `org`: keep tokens in secret variables, not in the
    /// document. Only for a feed.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub headers: BTreeMap<String, String>,
    /// Where the list is in the response, as a dotted path (e.g. `value`);
    /// by default the response is the list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub items: Option<String>,
    /// The field that identifies an item (dotted path; default `id`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_id: Option<String>,
    /// Start runs for new items only (default), or for changed ones too.
    #[serde(default)]
    pub on: PollOn,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PollOn {
    #[default]
    New,
    NewOrChanged,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FormTrigger {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Keep the trigger but start no runs from it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub disabled: bool,
    /// The form's key.
    pub form: String,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct McpToolTrigger {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Keep the trigger but start no runs from it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub disabled: bool,
    /// What the tool does, for the model. Defaults to the workflow's description.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

// --------------------------------------------------------------------- steps

/// A step: the fields every step has, plus its type's own.
///
/// Control-flow steps (`if`, `switch`, `foreach`, `parallel`, `try`) contain
/// nested step lists; there are no free-form edges (ADR-020).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
pub enum Step {
    /// Evaluate an expression into a value.
    #[serde(rename = "transform")]
    Transform(TransformStep),
    /// Set run-scoped variables (`run.vars`).
    #[serde(rename = "set_var")]
    SetVar(SetVarStep),
    /// Make an HTTP request.
    #[serde(rename = "http.request")]
    HttpRequest(HttpRequestStep),
    /// Send a GraphQL query or mutation.
    #[serde(rename = "graphql.request")]
    GraphqlRequest(GraphqlRequestStep),
    /// Read an RSS, Atom or JSON feed into a list of items.
    #[serde(rename = "feed.read")]
    FeedRead(FeedReadStep),
    /// Call an action of an imported integration through a connection.
    #[serde(rename = "integration.action")]
    IntegrationAction(IntegrationActionStep),
    /// Call a tool on an external MCP server (an integration of kind MCP
    /// server) through a connection (ADR-137).
    #[serde(rename = "mcp.call")]
    McpCall(McpCallStep),
    /// Run a SQL query on an external database (an integration of kind
    /// database) and get its rows (ADR-143).
    #[serde(rename = "sql.query")]
    SqlQuery(SqlQueryStep),
    /// Run a SQL statement that changes data (`INSERT`, `UPDATE`,
    /// `DELETE`, DDL) and get the number of rows it affected (ADR-143).
    #[serde(rename = "sql.execute")]
    SqlExecute(SqlExecuteStep),
    /// Run one allowlisted command on a Redis or Valkey database (an
    /// integration of kind database) and get its reply (ADR-143).
    #[serde(rename = "redis.command")]
    RedisCommand(RedisCommandStep),
    /// Find documents in a `NoSQL` database's collection (ADR-143).
    #[serde(rename = "nosql.find")]
    NosqlFind(NosqlStep),
    /// Get one document from a `NoSQL` database's collection (ADR-143).
    #[serde(rename = "nosql.get")]
    NosqlGet(NosqlStep),
    /// Insert documents into a `NoSQL` database's collection (ADR-143).
    #[serde(rename = "nosql.insert")]
    NosqlInsert(NosqlStep),
    /// Update documents in a `NoSQL` database's collection (ADR-143).
    #[serde(rename = "nosql.update")]
    NosqlUpdate(NosqlStep),
    /// Delete documents from a `NoSQL` database's collection (ADR-143).
    #[serde(rename = "nosql.delete")]
    NosqlDelete(NosqlStep),
    /// List objects in a bucket or container. (a storage integration: S3, S3-compatible or Azure Blob;
    /// ADR-142).
    #[serde(rename = "storage.list")]
    StorageList(StorageListStep),
    /// Read an object. (a storage integration: S3, S3-compatible or Azure Blob;
    /// ADR-142).
    #[serde(rename = "storage.get")]
    StorageGet(StorageGetStep),
    /// Write an object. (a storage integration: S3, S3-compatible or Azure Blob;
    /// ADR-142).
    #[serde(rename = "storage.put")]
    StoragePut(StoragePutStep),
    /// Read an object's size and metadata (or that it isn't there). (a storage integration: S3, S3-compatible or Azure Blob;
    /// ADR-142).
    #[serde(rename = "storage.head")]
    StorageHead(StorageHeadStep),
    /// Delete an object. (a storage integration: S3, S3-compatible or Azure Blob;
    /// ADR-142).
    #[serde(rename = "storage.delete")]
    StorageDelete(StorageDeleteStep),
    /// Copy an object within a storage connection. (a storage integration: S3, S3-compatible or Azure Blob;
    /// ADR-142).
    #[serde(rename = "storage.copy")]
    StorageCopy(StorageCopyStep),
    /// Make a time-limited URL to download or upload an object. (a storage integration: S3, S3-compatible or Azure Blob;
    /// ADR-142).
    #[serde(rename = "storage.presign")]
    StoragePresign(StoragePresignStep),
    /// Run `then` or `else` depending on a condition.
    #[serde(rename = "if")]
    If(IfStep),
    /// Run the first case whose `when` equals `value`.
    #[serde(rename = "switch")]
    Switch(SwitchStep),
    /// Run steps for each item of a list.
    #[serde(rename = "foreach")]
    Foreach(ForeachStep),
    /// Run branches at the same time.
    #[serde(rename = "parallel")]
    Parallel(ParallelStep),
    /// Handle errors from a block of steps.
    #[serde(rename = "try")]
    Try(TryStep),
    /// Pause for a duration or until a time.
    #[serde(rename = "wait")]
    Wait(WaitStep),
    /// Run another workflow.
    #[serde(rename = "subworkflow")]
    Subworkflow(SubworkflowStep),
    /// Park until an external system calls a single-use URL.
    #[serde(rename = "wait_for_callback")]
    WaitForCallback(WaitForCallbackStep),
    /// Park until one of the approvers approves or rejects.
    #[serde(rename = "approval")]
    Approval(ApprovalStep),
    /// Run a library script in a sandboxed runner.
    #[serde(rename = "script")]
    Script(ScriptStep),
    /// End the run successfully.
    #[serde(rename = "return")]
    Return(ReturnStep),
    /// End the run with an error.
    #[serde(rename = "fail")]
    Fail(FailStep),
    /// Send a notification to people.
    #[serde(rename = "core.notify")]
    Notify(NotifyStep),
    /// Send an announcement to client contacts in the portal (and staff).
    #[serde(rename = "core.announce")]
    Announce(AnnounceStep),
    /// Send an email to any address, through the instance's mail server.
    #[serde(rename = "core.email")]
    Email(EmailStep),
    /// Read rows of a dataset (the run's organization's and those below).
    #[serde(rename = "dataset.query")]
    DatasetQuery(DatasetQueryStep),
    /// Write rows to a dataset.
    #[serde(rename = "dataset.upsert")]
    DatasetUpsert(DatasetUpsertStep),
    /// Find contacts by email or external id (the `crm` module).
    #[serde(rename = "core.contact.find")]
    ContactFind(ContactFindStep),
    /// Create a contact, or update the one with the same email or external
    /// id (the `crm` module).
    #[serde(rename = "core.contact.upsert")]
    ContactUpsert(ContactUpsertStep),
    /// Read an organization's company details and sites (the `crm` module).
    #[serde(rename = "core.company.get")]
    CompanyGet(CompanyGetStep),
    /// Change an organization's company details (the `crm` module).
    #[serde(rename = "core.company.update")]
    CompanyUpdate(CompanyUpdateStep),
    /// Turn a received email into ticket work: a new ticket, or a reply on
    /// the ticket it belongs to (the `servicedesk` module).
    #[serde(rename = "core.ticket.from_email")]
    TicketFromEmail(TicketFromEmailStep),
    /// Open a ticket (the `servicedesk` module).
    #[serde(rename = "core.ticket.create")]
    TicketCreate(TicketCreateStep),
    /// Read a ticket, and optionally its notes (the `servicedesk` module).
    #[serde(rename = "core.ticket.get")]
    TicketGet(TicketGetStep),
    /// Find tickets (the `servicedesk` module).
    #[serde(rename = "core.ticket.find")]
    TicketFind(TicketFindStep),
    /// Change a ticket's fields or status (the `servicedesk` module).
    #[serde(rename = "core.ticket.update")]
    TicketUpdate(TicketUpdateStep),
    /// Add a note to a ticket (the `servicedesk` module).
    #[serde(rename = "core.ticket.note")]
    TicketNote(TicketNoteStep),
    /// Assign a ticket by its queue's dispatch strategy (the `servicedesk`
    /// module).
    #[serde(rename = "core.ticket.dispatch")]
    TicketDispatch(TicketDispatchStep),
    /// Escalate a ticket to the next support tier (the `servicedesk`
    /// module).
    #[serde(rename = "core.ticket.escalate")]
    TicketEscalate(TicketEscalateStep),
    /// Fetch new mail from IMAP and Microsoft 365 mailboxes (the `servicedesk`
    /// module).
    #[serde(rename = "core.mail.fetch")]
    MailFetch(MailFetchStep),
    /// Embed tickets for search by meaning (the `servicedesk` module).
    #[serde(rename = "core.ticket.embed")]
    TicketEmbed(TicketEmbedStep),
    /// Embed published knowledge base articles for search by meaning (the
    /// `knowledge` module).
    #[serde(rename = "core.kb.embed")]
    KbEmbed(KbEmbedStep),
    /// Find timesheets to remind people about (the `workforce` module).
    #[serde(rename = "core.timesheet.check")]
    TimesheetCheck(TimesheetCheckStep),
    /// Ask a resolved ticket's requester how it went (the `cx` module).
    #[serde(rename = "core.csat.survey")]
    CsatSurvey(CsatSurveyStep),
    /// Ask contacts how likely they are to recommend you (the `cx` module).
    #[serde(rename = "core.nps.send")]
    NpsSend(NpsSendStep),
    /// Score client companies' health for today (the `cx` module).
    #[serde(rename = "core.health.compute")]
    HealthCompute(HealthComputeStep),
    /// Record a client message's sentiment (the `cx` module).
    #[serde(rename = "core.sentiment.record")]
    SentimentRecord(SentimentRecordStep),
    /// What a ticket can be triaged to (the `servicedesk` module).
    #[serde(rename = "core.triage.options")]
    TriageOptions(TriageOptionsStep),
    /// Record (and apply) a triage answer (the `servicedesk` module).
    #[serde(rename = "core.triage.apply")]
    TriageApply(TriageApplyStep),
    /// Who should take a ticket, with reasons (the `servicedesk` module).
    #[serde(rename = "core.dispatch.recommend")]
    DispatchRecommend(DispatchRecommendStep),
    /// Skill gaps now (the `workforce` module).
    #[serde(rename = "core.workforce.insights")]
    WorkforceInsights(WorkforceInsightsStep),
    /// Record a ticket's AI summary, entities and next step (the
    /// `servicedesk` module).
    #[serde(rename = "core.ticket.insight")]
    TicketInsight(TicketInsightStep),
    /// Draft a knowledge article, into review (the `knowledge` module).
    #[serde(rename = "core.kb.draft")]
    KbDraft(KbDraftStep),
    /// Read a knowledge template by key (the `knowledge` module).
    #[serde(rename = "core.kb.template")]
    KbTemplate(KbTemplateStep),
    /// Suggest a time entry for whoever worked a ticket (the `servicedesk`
    /// module).
    #[serde(rename = "core.time.suggest")]
    TimeSuggest(TimeSuggestStep),
    /// Email a dashboard as a CSV, XLSX or PDF.
    #[serde(rename = "core.report.send")]
    ReportSend(ReportSendStep),
    /// Record a change's approval decision (the `servicedesk` module).
    #[serde(rename = "core.change.decide")]
    ChangeDecide(ChangeDecideStep),
    /// Record a project scope change's decision (the `projects` module).
    #[serde(rename = "core.project.scope.decide")]
    ScopeDecide(ScopeDecideStep),
    /// Record a quote review's decision (the `sales` module).
    #[serde(rename = "core.quote.review")]
    QuoteReview(QuoteReviewStep),
    /// Record an invoice review's decision (the `billing` module).
    #[serde(rename = "core.invoice.review")]
    InvoiceReview(InvoiceReviewStep),
    /// Record how an invoice's accounting sync went (the `billing` module).
    #[serde(rename = "core.invoice.sync_result")]
    InvoiceSyncResult(InvoiceSyncResultStep),
    /// List synced invoices still open in the accounting system (the `billing` module).
    #[serde(rename = "core.invoice.unpaid")]
    InvoiceUnpaid(InvoiceUnpaidStep),
    /// Record what the accounting system says is paid and due (the `billing` module).
    #[serde(rename = "core.invoice.status")]
    InvoiceStatus(InvoiceStatusStep),
    /// Read an expense's receipt with AI (the `expenses` module).
    #[serde(rename = "core.expense.read_receipt")]
    ExpenseReadReceipt(ExpenseReadReceiptStep),
    /// Record an expense report's decision (the `expenses` module).
    #[serde(rename = "core.expense.report_decide")]
    ExpenseReportDecide(ExpenseReportDecideStep),
    /// Record how sending an expense report to accounting went (the `billing` module).
    #[serde(rename = "core.expense.sync_result")]
    ExpenseSyncResult(ExpenseSyncResultStep),
    /// Approve or send back a submitted purchase order (the `inventory` module).
    #[serde(rename = "core.purchase_order.decide")]
    PurchaseOrderDecide(PurchaseOrderDecideStep),
    /// Draft purchase orders for low stock (the `inventory` module).
    #[serde(rename = "core.purchase_order.reorder")]
    PurchaseOrderReorder(PurchaseOrderReorderStep),
    /// Publish a submitted dashboard or send it back.
    #[serde(rename = "core.dashboard.decide")]
    DashboardDecide(DashboardDecideStep),
    /// Approve or reject a submitted timesheet (the `workforce` module).
    #[serde(rename = "core.timesheet.decide")]
    TimesheetDecide(TimesheetDecideStep),
    /// Approve or decline requested time off (the `workforce` module).
    #[serde(rename = "core.time_off.decide")]
    TimeOffDecide(TimeOffDecideStep),
    /// Approve or reject a storefront request waiting for a client approver
    /// (the `storefront` module).
    #[serde(rename = "core.storefront.decide")]
    StorefrontDecide(StorefrontDecideStep),
    /// Record what a compliance control test found (the `grc` module).
    #[serde(rename = "core.grc.record_test")]
    GrcRecordTest(GrcRecordTestStep),
    /// Announce compliance evidence about to expire (the `grc` module).
    #[serde(rename = "core.grc.expiring_evidence")]
    GrcExpiringEvidence(GrcExpiringEvidenceStep),
    /// Find risk reviews due and acceptances lapsing (the `grc` module).
    #[serde(rename = "core.grc.risk_reviews")]
    GrcRiskReviews(GrcRiskReviewsStep),
    /// Find policy reviews due (the `grc` module).
    #[serde(rename = "core.grc.policy_reviews")]
    GrcPolicyReviews(GrcPolicyReviewsStep),
    /// Find vendor reviews due and vendor documents expiring (the `grc` module).
    #[serde(rename = "core.grc.vendor_reviews")]
    GrcVendorReviews(GrcVendorReviewsStep),
    /// Refresh access maps from Huxley's own records (the `grc` module).
    #[serde(rename = "core.grc.access_map_sync")]
    GrcAccessMapSync(GrcAccessMapSyncStep),
    /// Record what an automatic check of a standard found (the `advisory` module).
    #[serde(rename = "core.advisory.record_check")]
    AdvisoryRecordCheck(AdvisoryRecordCheckStep),
    /// Create business reviews due by cadence, and find overdue action items (the `advisory` module).
    #[serde(rename = "core.advisory.reviews_due")]
    AdvisoryReviewsDue(AdvisoryReviewsDueStep),
    /// Log an email on the contacts and leads it's to or from (the `sales` module).
    #[serde(rename = "core.sales.log_email")]
    SalesLogEmail(SalesLogEmailStep),
    /// Add contacts to a marketing campaign (the `marketing` module).
    #[serde(rename = "core.marketing.add_to_campaign")]
    MarketingAddToCampaign(MarketingAddToCampaignStep),
    /// Set campaign members' status, e.g. attended (the `marketing` module).
    #[serde(rename = "core.marketing.set_member_status")]
    MarketingSetMemberStatus(MarketingSetMemberStatusStep),
    /// Send a document for signature from a template (the `signing` module).
    #[serde(rename = "core.sign.send")]
    SignSend(SignSendStep),
    /// Void an envelope that's out for signature (the `signing` module).
    #[serde(rename = "core.sign.void")]
    SignVoid(SignVoidStep),
    /// An envelope's status and recipients (the `signing` module).
    #[serde(rename = "core.sign.get")]
    SignGet(SignGetStep),
    /// Make a one-time secret link for a password (the `secret_links` module).
    #[serde(rename = "core.secret_link.create")]
    SecretLinkCreate(SecretLinkCreateStep),
    /// Gather a scope's discovery for drafting (the `sales` module).
    #[serde(rename = "core.scope.context")]
    ScopeContext(ScopeContextStep),
    /// Keep a drafted Scope of Work (the `sales` module).
    #[serde(rename = "core.scope.write")]
    ScopeWrite(ScopeWriteStep),
    /// Gather what estimating a scope reads (the `sales` module).
    #[serde(rename = "core.scope.estimate_context")]
    ScopeEstimateContext(ScopeEstimateContextStep),
    /// Keep a drafted estimate: WBS and BOM (the `sales` module).
    #[serde(rename = "core.scope.write_estimate")]
    ScopeWriteEstimate(ScopeWriteEstimateStep),
    /// Sync people's busy time from their calendars (the `workforce` module).
    #[serde(rename = "core.calendar.sync")]
    CalendarSync(CalendarSyncStep),
    /// Write an appointment to its person's calendar (the `workforce` module).
    #[serde(rename = "core.calendar.write")]
    CalendarWrite(CalendarWriteStep),
    /// Gather what happened on projects, for a status report.
    #[serde(rename = "core.project.status")]
    ProjectStatus(ProjectStatusStep),
    /// Save a project status report.
    #[serde(rename = "core.project.report")]
    ProjectReport(ProjectReportStep),
    /// Run a dataset → asset mapping rule (the `cmdb` module).
    #[serde(rename = "core.asset.sync")]
    AssetSync(AssetSyncStep),
    /// Record a warranty a lookup found (the `cmdb` module).
    #[serde(rename = "core.asset.set_warranty")]
    AssetWarranty(AssetWarrantyStep),
    /// Announce asset warranties about to end (the `cmdb` module).
    #[serde(rename = "core.asset.expiring_warranties")]
    AssetExpiringWarranties(AssetExpiringWarrantiesStep),
    /// Announce certifications about to expire (the `workforce` module).
    #[serde(rename = "core.workforce.expiring_certifications")]
    WorkforceExpiringCertifications(WorkforceExpiringCertificationsStep),
    /// Renew an agreement whose term has ended (the `contracts` module).
    #[serde(rename = "core.contract.renew")]
    ContractRenew(ContractRenewStep),
    /// Change an agreement's status and terms (the `contracts` module).
    #[serde(rename = "core.contract.update")]
    ContractUpdate(ContractUpdateStep),
    /// Run an approved script on Huxley Agent devices.
    #[serde(rename = "core.agent.run_script")]
    AgentRunScript(AgentRunScriptStep),
    /// A Huxley Agent task: its status and output.
    #[serde(rename = "core.agent.get_task")]
    AgentGetTask(AgentGetTaskStep),
    /// Huxley Agent devices in the run's organization and below.
    #[serde(rename = "core.agent.list_devices")]
    AgentListDevices(AgentListDevicesStep),
    /// A Huxley Agent device's latest inventory.
    #[serde(rename = "core.agent.get_inventory")]
    AgentGetInventory(AgentGetInventoryStep),
    /// An organization's Huxley Agent posture and runs, as evidence.
    #[serde(rename = "core.agent.get_evidence")]
    AgentGetEvidence(AgentGetEvidenceStep),
    // sc-333 slice 5: automations that were hidden in code.
    /// Merge a Huxley Agent device's inventory into its asset (the `cmdb`
    /// module).
    #[serde(rename = "core.agent.sync_inventory")]
    AgentSyncInventory(AgentSyncInventoryStep),
    // sc-357: network discovery (ADR-158), the `cmdb` module.
    /// Feed devices into network discovery (a DHCP server's leases, a
    /// vendor's API) and match them to assets.
    #[serde(rename = "core.discovery.ingest")]
    DiscoveryIngest(DiscoveryIngestStep),
    /// Match a discovery scan's devices to assets again.
    #[serde(rename = "core.discovery.reconcile")]
    DiscoveryReconcile(DiscoveryReconcileStep),
    /// Devices network discovery found.
    #[serde(rename = "core.discovery.list_devices")]
    DiscoveryListDevices(DiscoveryListDevicesStep),
    /// Keep discovered devices as assets (new ones, or merged into one).
    #[serde(rename = "core.discovery.approve")]
    DiscoveryApprove(DiscoveryApproveStep),
    /// Set discovered devices aside.
    #[serde(rename = "core.discovery.ignore")]
    DiscoveryIgnore(DiscoveryIgnoreStep),
    /// Scan a discovery profile's networks with one of its collectors.
    #[serde(rename = "core.discovery.scan")]
    DiscoveryScan(DiscoveryScanStep),
    /// Discovery profiles.
    #[serde(rename = "core.discovery.list_profiles")]
    DiscoveryListProfiles(DiscoveryListProfilesStep),
    /// The clients below with their own connection to an integration,
    /// for importing each one's devices in its own organization.
    #[serde(rename = "core.discovery.connected_clients")]
    DiscoveryConnectedClients(DiscoveryConnectedClientsStep),
    /// Mark discovered devices not seen lately as missing.
    #[serde(rename = "core.discovery.missing_devices")]
    DiscoveryMissingDevices(DiscoveryMissingDevicesStep),
    /// Move a story to another state (the `development` module).
    #[serde(rename = "core.story.move")]
    StoryMove(StoryMoveStep),
    /// Change a story's fields (the `development` module).
    #[serde(rename = "core.story.update")]
    StoryUpdate(StoryUpdateStep),
    /// Make the sales order of an accepted quote (the `sales` module).
    #[serde(rename = "core.sales_order.from_quote")]
    SalesOrderFromQuote(SalesOrderFromQuoteStep),
    /// Read a bounce report the marketing bounce mailbox received (the
    /// `marketing` module).
    #[serde(rename = "core.marketing.process_bounce")]
    MarketingProcessBounce(MarketingProcessBounceStep),
    /// Email a public note to the ticket's requester (the `servicedesk`
    /// module).
    #[serde(rename = "core.ticket.email_reply")]
    TicketEmailReply(TicketEmailReplyStep),
    /// Read one contact (the `crm` module).
    #[serde(rename = "core.contact.get")]
    ContactGet(ContactGetStep),
    /// Ask a client for evidence of a control (the `grc` module).
    #[serde(rename = "core.grc.request_evidence")]
    GrcRequestEvidence(GrcRequestEvidenceStep),
    /// Ask a client to sign off a program's control matrix (the `grc` module).
    #[serde(rename = "core.grc.request_signoff")]
    GrcRequestSignoff(GrcRequestSignoffStep),
    /// Ask a client contact to accept a risk (the `grc` module).
    #[serde(rename = "core.grc.request_risk_acceptance")]
    GrcRequestRiskAcceptance(GrcRequestRiskAcceptanceStep),
    /// Ask people to read a published policy and confirm it (the `grc` module).
    #[serde(rename = "core.grc.request_attestation")]
    GrcRequestAttestation(GrcRequestAttestationStep),
    /// Capture a sales lead (the `sales` module).
    #[serde(rename = "core.lead.create")]
    LeadCreate(LeadCreateStep),
    /// Change a sales lead (the `sales` module).
    #[serde(rename = "core.lead.update")]
    LeadUpdate(LeadUpdateStep),
    /// Open a sales opportunity (the `sales` module).
    #[serde(rename = "core.opportunity.create")]
    OpportunityCreate(OpportunityCreateStep),
    /// Change a sales opportunity's details (the `sales` module).
    #[serde(rename = "core.opportunity.update")]
    OpportunityUpdate(OpportunityUpdateStep),
    /// Move a sales opportunity to another stage (the `sales` module).
    #[serde(rename = "core.opportunity.move")]
    OpportunityMove(OpportunityMoveStep),
    /// Add a sales task, call, meeting or note (the `sales` module).
    #[serde(rename = "core.sales.activity.create")]
    SalesActivityCreate(SalesActivityCreateStep),
    /// Read a quote, with its lines and totals (the `sales` module).
    #[serde(rename = "core.quote.get")]
    QuoteGet(QuoteGetStep),
    /// Draft a quote (the `sales` module).
    #[serde(rename = "core.quote.create_draft")]
    QuoteCreateDraft(QuoteCreateDraftStep),
    /// Find the sales follow-ups due today (the `sales` module).
    #[serde(rename = "core.sales.follow_ups")]
    SalesFollowUps(SalesFollowUpsStep),
    /// Draft the quote for a storefront request (the `storefront` module).
    #[serde(rename = "core.storefront.draft_quote")]
    StorefrontDraftQuote(StorefrontDraftQuoteStep),
    /// Send an approved invoice to the accounting system (the `billing` module).
    #[serde(rename = "core.invoice.request_sync")]
    InvoiceRequestSync(InvoiceRequestSyncStep),
    /// Submit a draft invoice for review (the `billing` module).
    #[serde(rename = "core.invoice.submit_for_review")]
    InvoiceSubmitForReview(InvoiceSubmitForReviewStep),
    /// Run billing: draft invoices for what's billable (the `billing` module).
    #[serde(rename = "core.billing.run")]
    BillingRun(BillingRunStep),
    /// Send an approved expense report to the accounting system (the `expenses` module).
    #[serde(rename = "core.expense.request_sync")]
    ExpenseRequestSync(ExpenseRequestSyncStep),
    /// Import company card transactions, e.g. from a bank integration (the `expenses` module).
    #[serde(rename = "core.expense.import_card_transactions")]
    ExpenseImportCardTransactions(ExpenseImportCardTransactionsStep),
    /// Find the leads of a person's teams.
    #[serde(rename = "core.team.leads")]
    TeamLeads(TeamLeadsStep),
    /// Read an agreement (the `contracts` module).
    #[serde(rename = "core.contract.get")]
    ContractGet(ContractGetStep),
    /// What time fell under an agreement, and its totals (the `contracts` module).
    #[serde(rename = "core.contract.usage")]
    ContractUsage(ContractUsageStep),
    /// Add contacts to a static marketing list (the `marketing` module).
    #[serde(rename = "core.marketing.add_to_list")]
    MarketingAddToList(MarketingAddToListStep),
    /// Take contacts off a static marketing list (the `marketing` module).
    #[serde(rename = "core.marketing.remove_from_list")]
    MarketingRemoveFromList(MarketingRemoveFromListStep),
    /// Add a marketing campaign (the `marketing` module).
    #[serde(rename = "core.campaign.create")]
    CampaignCreate(CampaignCreateStep),
    /// Change a marketing campaign's status (the `marketing` module).
    #[serde(rename = "core.campaign.update_status")]
    CampaignUpdateStatus(CampaignUpdateStatusStep),
    /// Schedule a campaign email (the `marketing` module).
    #[serde(rename = "core.marketing.schedule_email")]
    MarketingScheduleEmail(MarketingScheduleEmailStep),
    /// Who a campaign email went to, e.g. who didn't open it (the `marketing` module).
    #[serde(rename = "core.marketing.email_recipients")]
    MarketingEmailRecipients(MarketingEmailRecipientsStep),
    /// Opt contacts out of marketing (the `marketing` module). Workflows can't opt anyone in.
    #[serde(rename = "core.marketing.opt_out")]
    MarketingOptOut(MarketingOptOutStep),
    /// Find vendors in the directory (the `inventory` or `grc` module).
    #[serde(rename = "core.vendor.find")]
    VendorFind(VendorFindStep),
    /// Add a vendor to the directory, or update it by name (the `inventory` or `grc` module).
    #[serde(rename = "core.vendor.upsert")]
    VendorUpsert(VendorUpsertStep),
    /// Ask a client for a password or file through a one-time link (the `secret_links` module).
    #[serde(rename = "core.secret_request.create")]
    SecretRequestCreate(SecretRequestCreateStep),
    /// Revoke a Huxley Agent device: it must enrol again to come back.
    #[serde(rename = "core.agent.revoke_device")]
    AgentRevokeDevice(AgentRevokeDeviceStep),
    /// Quarantine a Huxley Agent device until staff approve it again.
    #[serde(rename = "core.agent.quarantine_device")]
    AgentQuarantineDevice(AgentQuarantineDeviceStep),
    /// Remind an envelope's signers (the `sign` module).
    #[serde(rename = "core.sign.remind")]
    SignRemind(SignRemindStep),
    /// Make a story (the `development` module).
    #[serde(rename = "core.story.create")]
    StoryCreate(StoryCreateStep),
    /// Get a story (the `development` module).
    #[serde(rename = "core.story.get")]
    StoryGet(StoryGetStep),
    /// Find stories (the `development` module).
    #[serde(rename = "core.story.find")]
    StoryFind(StoryFindStep),
    /// Comment on a story (the `development` module).
    #[serde(rename = "core.story.comment")]
    StoryComment(StoryCommentStep),
    /// Change a business review (the `advisory` module).
    #[serde(rename = "core.advisory.review.update")]
    AdvisoryReviewUpdate(AdvisoryReviewUpdateStep),
    /// Turn an approved recommendation into work (the `advisory` module).
    #[serde(rename = "core.advisory.recommendation.convert")]
    AdvisoryRecommendationConvert(AdvisoryRecommendationConvertStep),
    /// Make a project, from a template if given (the `projects` module).
    #[serde(rename = "core.project.create")]
    ProjectCreate(ProjectCreateStep),
    /// Get a project (the `projects` module).
    #[serde(rename = "core.project.get")]
    ProjectGet(ProjectGetStep),
    /// Change a project (the `projects` module).
    #[serde(rename = "core.project.update")]
    ProjectUpdate(ProjectUpdateStep),
    /// Mark a project milestone reached (the `projects` module).
    #[serde(rename = "core.project.milestone")]
    ProjectMilestone(ProjectMilestoneStep),
    /// Ask the organization's AI provider; the answer is text.
    #[serde(rename = "ai.prompt")]
    AiPrompt(AiPromptStep),
    /// Have the AI pick one of a list of labels for some text.
    #[serde(rename = "ai.classify")]
    AiClassify(AiClassifyStep),
    /// Have the AI pull structured data (a JSON Schema) out of some text.
    #[serde(rename = "ai.extract")]
    AiExtract(AiExtractStep),
}

/// Declares a step struct with the common fields first.
macro_rules! step {
    ($(#[$meta:meta])* $name:ident { $($(#[$fmeta:meta])* pub $field:ident : $ty:ty,)* }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
        #[serde(deny_unknown_fields)]
        pub struct $name {
            /// Unique in the workflow: lowercase letters, digits, underscores.
            /// Other steps read this step's output as `steps.<id>.output`.
            pub id: String,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            pub name: Option<String>,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            pub description: Option<String>,
            /// Skip the step unless this expression is true.
            #[serde(default, rename = "if", skip_serializing_if = "Option::is_none")]
            pub when: Option<String>,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            pub retry: Option<RetryPolicy>,
            /// Fail the attempt after this long, e.g. `30s`.
            #[serde(default, skip_serializing_if = "Option::is_none")]
            pub timeout: Option<String>,
            /// Record the error as the step's output and carry on.
            #[serde(default, skip_serializing_if = "std::ops::Not::not")]
            pub continue_on_error: bool,
            /// Act on AI output without a person's approval. Text the AI
            /// read (an email, a ticket) can steer what it says, so a step
            /// that acts on `ai.prompt` or `ai.extract` output must
            /// otherwise run only once an approval step approves it.
            #[serde(default, skip_serializing_if = "std::ops::Not::not")]
            pub trust_ai: bool,
            $($(#[$fmeta])* pub $field: $ty,)*
        }
    };
}

step!(TransformStep {
    /// Any JSON value; strings may be expressions.
    pub output: Value,
});

step!(SetVarStep {
    pub vars: BTreeMap<String, Value>,
});

step!(HttpRequestStep {
    #[serde(rename = "with")]
    pub request: HttpRequest,
    /// Follow the response's pages (ADR-128): the output is
    /// `{items, pages, truncated}`, or with `each_page`
    /// `{pages, items_seen, truncated}`. Next-page URLs must stay on the
    /// first request's server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paginate: Option<crate::Pagination>,
    /// The most pages followed (default 20, at most 100; with `each_page`
    /// default 1000, at most 10000).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_pages: Option<u32>,
    /// Steps run once per page, with `page` (`items`, `number`) in scope;
    /// pages aren't kept. Needs `paginate`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub each_page: Vec<Step>,
});

step!(FeedReadStep {
    #[serde(rename = "with")]
    pub feed: FeedRead,
});

step!(GraphqlRequestStep {
    /// A GraphQL API added under Integrations, by its key, e.g. `github`
    /// (this organization's or the nearest one above that has it): the
    /// request goes to its endpoint with a connection's credentials, and
    /// `with.url` is left out (sc-356).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api: Option<String>,
    /// With `api`: a connection key. Default: the nearest connection to the
    /// API that the run's organization can use.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection: Option<String>,
    #[serde(rename = "with")]
    pub request: GraphqlRequest,
    /// Follow the response's pages, e.g. `{ style: relay, page_info:
    /// data.repository.issues.pageInfo, items: data.repository.issues.nodes }`
    /// (ADR-128). Paths start at the response body (`data.…`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paginate: Option<crate::Pagination>,
    /// The most pages followed (default 20, at most 100; with `each_page`
    /// default 1000, at most 10000).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_pages: Option<u32>,
    /// Steps run once per page, with `page` (`items`, `number`) in scope.
    /// Needs `paginate`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub each_page: Vec<Step>,
});

step!(IfStep {
    pub condition: String,
    #[serde(default)]
    pub then: Vec<Step>,
    #[serde(default, rename = "else", skip_serializing_if = "Vec::is_empty")]
    pub otherwise: Vec<Step>,
});

step!(SwitchStep {
    /// The expression to match.
    pub value: String,
    pub cases: Vec<SwitchCase>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub default: Vec<Step>,
});

step!(ForeachStep {
    /// An expression that evaluates to a list.
    pub items: String,
    /// The loop variable's name (default `item`); `loop.index` is also set.
    #[serde(default, rename = "as", skip_serializing_if = "Option::is_none")]
    pub item_name: Option<String>,
    /// How many items run at once (default 1, at most 50).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub concurrency: Option<u32>,
    pub steps: Vec<Step>,
});

step!(ParallelStep {
    pub branches: Vec<Branch>,
    #[serde(default)]
    pub join: Join,
});

step!(TryStep {
    pub steps: Vec<Step>,
    /// Run if a step in `steps` fails; `error` is in scope.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub catch: Vec<Step>,
    /// Run afterwards either way.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub finally: Vec<Step>,
});

step!(WaitStep {
    /// e.g. `10m`. Set this or `until`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration: Option<String>,
    /// An RFC 3339 timestamp, usually an expression. Set this or `duration`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<String>,
});

step!(IntegrationActionStep {
    /// `<integration key>/<action key>`, e.g. `tickets-api/createTicket`.
    pub action: String,
    /// A connection key. Default: the nearest connection to the
    /// integration that the run's organization can use.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection: Option<String>,
    /// The action's inputs: its parameters by name, and `body`.
    #[serde(default, rename = "with", skip_serializing_if = "Option::is_none")]
    pub inputs: Option<Value>,
    /// Follow every page (the action's pagination, set in the integration's
    /// overlay): the output is `{items, pages, truncated}`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub all_pages: bool,
    /// The most pages followed (default 20, at most 100; with `each_page`
    /// default 1000, at most 10000).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_pages: Option<u32>,
    /// Steps run once per page of the action's pagination, with `page`
    /// (`items`, `number`) in scope; pages aren't kept, and the output is
    /// `{pages, items_seen, truncated}` (ADR-128).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub each_page: Vec<Step>,
});

step!(McpCallStep {
    /// The MCP server's integration key, e.g. `vendor-docs` (this
    /// organization's or the nearest one above that has it).
    pub server: String,
    /// A connection key. Default: the nearest connection to the server
    /// that the run's organization can use.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection: Option<String>,
    /// The tool's name, as the server lists it. One of `tool`, `resource`
    /// and `prompt` (ADR-141).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    /// A resource to read instead: its URI (may be an expression), e.g.
    /// `docs://guides/setup`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resource: Option<String>,
    /// A prompt to get instead: its name, as the server lists it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    /// The tool's or prompt's arguments: an object (values may be
    /// expressions). A prompt's are sent as text.
    #[serde(default, rename = "with", skip_serializing_if = "Option::is_none")]
    pub arguments: Option<Value>,
});

step!(StorageListStep {
    /// The storage integration's key, e.g. `client-backups` (this
    /// organization's or the nearest one above that has it).
    pub storage: String,
    /// A connection key. Default: the nearest connection to the
    /// integration that the run's organization can use.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection: Option<String>,
    #[serde(default, rename = "with")]
    pub object: StorageList,
});

step!(StorageGetStep {
    /// The storage integration's key, e.g. `client-backups` (this
    /// organization's or the nearest one above that has it).
    pub storage: String,
    /// A connection key. Default: the nearest connection to the
    /// integration that the run's organization can use.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection: Option<String>,
    #[serde(rename = "with")]
    pub object: StorageGet,
});

step!(StoragePutStep {
    /// The storage integration's key, e.g. `client-backups` (this
    /// organization's or the nearest one above that has it).
    pub storage: String,
    /// A connection key. Default: the nearest connection to the
    /// integration that the run's organization can use.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection: Option<String>,
    #[serde(rename = "with")]
    pub object: StoragePut,
});

step!(StorageHeadStep {
    /// The storage integration's key, e.g. `client-backups` (this
    /// organization's or the nearest one above that has it).
    pub storage: String,
    /// A connection key. Default: the nearest connection to the
    /// integration that the run's organization can use.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection: Option<String>,
    #[serde(rename = "with")]
    pub object: StorageHead,
});

step!(StorageDeleteStep {
    /// The storage integration's key, e.g. `client-backups` (this
    /// organization's or the nearest one above that has it).
    pub storage: String,
    /// A connection key. Default: the nearest connection to the
    /// integration that the run's organization can use.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection: Option<String>,
    #[serde(rename = "with")]
    pub object: StorageDelete,
});

step!(StorageCopyStep {
    /// The storage integration's key, e.g. `client-backups` (this
    /// organization's or the nearest one above that has it).
    pub storage: String,
    /// A connection key. Default: the nearest connection to the
    /// integration that the run's organization can use.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection: Option<String>,
    #[serde(rename = "with")]
    pub object: StorageCopy,
});

step!(StoragePresignStep {
    /// The storage integration's key, e.g. `client-backups` (this
    /// organization's or the nearest one above that has it).
    pub storage: String,
    /// A connection key. Default: the nearest connection to the
    /// integration that the run's organization can use.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection: Option<String>,
    #[serde(rename = "with")]
    pub object: StoragePresign,
});

step!(SqlQueryStep {
    /// The database's integration key, e.g. `acme-erp` (this
    /// organization's or the nearest one above that has it).
    pub database: String,
    /// A connection key. Default: the nearest connection to the database
    /// that the run's organization can use.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection: Option<String>,
    /// One SQL statement, fixed (not an expression): values go in
    /// `params`, with the database's placeholders (`$1` on PostgreSQL,
    /// `?` on MySQL, `@P1` on SQL Server).
    pub sql: String,
    /// The statement's parameter values, in order (may be expressions).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub params: Vec<Value>,
    /// The most rows returned (default and at most the database's limit,
    /// 1000 unless it says otherwise); the rest are left out and the
    /// output says `truncated`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_rows: Option<u32>,
});

step!(SqlExecuteStep {
    /// The database's integration key, e.g. `acme-erp`.
    pub database: String,
    /// A connection key. Default: the nearest connection to the database
    /// that the run's organization can use.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection: Option<String>,
    /// The SQL statement, fixed (not an expression): values go in
    /// `params`.
    pub sql: String,
    /// The statement's parameter values, in order (may be expressions).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub params: Vec<Value>,
});

step!(RedisCommandStep {
    /// The database's integration key, e.g. `cache`.
    pub database: String,
    /// A connection key. Default: the nearest connection to the database
    /// that the run's organization can use.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection: Option<String>,
    /// The command, fixed (not an expression), from the allowlist:
    /// `GET`, `SET`, `DEL`, `EXPIRE`, `INCR`, `HGET`, `HSET`, `LPUSH`, …
    pub command: String,
    /// The command's arguments, in order (may be expressions), each sent
    /// as one bulk string.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<Value>,
});

step!(NosqlStep {
    /// The database's integration key, e.g. `crm-store`.
    pub database: String,
    /// A connection key. Default: the nearest connection to the database
    /// that the run's organization can use.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection: Option<String>,
    /// The collection (a Cosmos DB container, a `DynamoDB` table, an Azure
    /// table), fixed (not an expression).
    pub collection: String,
    /// The operation's fields (`filter`, `key`, `document`, `update`,
    /// `limit`, …), as an object; values may be expressions. Filters and
    /// documents are data, never text.
    #[serde(default, rename = "with", skip_serializing_if = "Option::is_none")]
    pub operation: Option<Value>,
});

step!(WaitForCallbackStep {
    /// How long the URL works, e.g. `2h` (default `24h`). After that the
    /// step fails with `kind: timeout`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires: Option<String>,
    /// Tells the other system where to call back, once the URL exists:
    /// `callback.url` is in scope here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub send: Option<CallbackSend>,
});

/// How a `wait_for_callback` step hands its URL over: an integration action
/// or a plain HTTP request (set one).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CallbackSend {
    /// `<integration key>/<action key>`, as in `integration.action`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection: Option<String>,
    /// The action's inputs.
    #[serde(default, rename = "with", skip_serializing_if = "Option::is_none")]
    pub inputs: Option<Value>,
    /// Or an HTTP request, as in `http.request`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request: Option<HttpRequest>,
}

step!(ScriptStep {
    /// The library script's key (this organization's or the nearest one
    /// above that has it).
    pub script: String,
    /// Its parameters.
    #[serde(default, rename = "with", skip_serializing_if = "Option::is_none")]
    pub inputs: Option<Value>,
    /// Environment variables for the script (names in upper case), e.g.
    /// from variables or secrets. Secret values are scrubbed from its
    /// output and logs.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, Value>,
    /// Connections whose credentials the script gets as environment
    /// variables: `NAME: <integration>` or `NAME: <integration>/<connection>`
    /// gives `NAME_URL` and `NAME_TOKEN` (OAuth 2.0, bearer), `NAME_KEY`
    /// (API key) or `NAME_USERNAME` and `NAME_PASSWORD` (basic), fetched
    /// when the script starts and scrubbed from its output and logs.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub connections: BTreeMap<String, String>,
});

step!(ApprovalStep {
    /// What's being decided; shown to approvers.
    pub title: String,
    /// More detail for approvers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// Who may decide: `user:<id>`, `team:<id>`, `role:<key>` (holders at the
    /// run's organization), and client contacts in the portal:
    /// `contact:<id>` or `client_approvers` (the run's company's client
    /// approvers and admins). The first decision counts.
    pub approvers: Value,
    /// How long approvers have, e.g. `3d` (default `7d`). After that the
    /// step fails with `kind: timeout`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires: Option<String>,
    /// Approvers may also ask for changes: the step's `decision` is then
    /// `approved`, `rejected` or `changes_requested`.
    #[serde(default, skip_serializing_if = "is_false")]
    pub changes: bool,
});

step!(SubworkflowStep {
    /// The other workflow's key.
    pub workflow: String,
    /// Run it in this organization (its id): the run's or one below it,
    /// e.g. to run an import with a client's own connections. Default: the
    /// run's. The workflow is still found from the run's organization.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub org_id: Option<Value>,
    /// Its inputs.
    #[serde(default, rename = "with", skip_serializing_if = "Option::is_none")]
    pub inputs: Option<Value>,
    /// Wait for it and use its outputs (default), or start it and carry on.
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub wait: bool,
});

step!(ReturnStep {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outputs: Option<BTreeMap<String, Value>>,
});

step!(FailStep {
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
});

step!(NotifyStep {
    #[serde(rename = "with")]
    pub notification: Notification,
});

step!(AnnounceStep {
    #[serde(rename = "with")]
    pub announcement: Announcement,
});

step!(EmailStep {
    #[serde(rename = "with")]
    pub email: EmailMessage,
});

step!(DatasetQueryStep {
    #[serde(rename = "with")]
    pub query: DatasetQuery,
});

step!(DatasetUpsertStep {
    #[serde(rename = "with")]
    pub upsert: DatasetUpsert,
});

step!(ContactFindStep {
    #[serde(rename = "with")]
    pub find: ContactFind,
});

step!(ContactUpsertStep {
    #[serde(rename = "with")]
    pub contact: Box<ContactUpsert>,
});

step!(CompanyGetStep {
    #[serde(default, rename = "with")]
    pub company: CompanyRef,
});

step!(CompanyUpdateStep {
    #[serde(rename = "with")]
    pub company: Box<CompanyUpdate>,
});

step!(TicketFromEmailStep {
    #[serde(rename = "with")]
    pub email: TicketFromEmail,
});

step!(TicketEmailReplyStep {
    #[serde(rename = "with")]
    pub reply: TicketEmailReply,
});

step!(TicketCreateStep {
    #[serde(rename = "with")]
    pub ticket: TicketCreate,
});

step!(TicketGetStep {
    #[serde(rename = "with")]
    pub ticket: TicketGet,
});

step!(TicketFindStep {
    #[serde(rename = "with")]
    pub ticket: TicketFind,
});

step!(TicketUpdateStep {
    #[serde(rename = "with")]
    pub ticket: TicketUpdate,
});

step!(TicketNoteStep {
    #[serde(rename = "with")]
    pub ticket: TicketNote,
});

step!(TicketDispatchStep {
    #[serde(rename = "with")]
    pub ticket: TicketDispatch,
});

step!(TicketEscalateStep {
    #[serde(rename = "with")]
    pub ticket: TicketEscalate,
});

step!(MailFetchStep {
    #[serde(default, rename = "with")]
    pub fetch: MailFetch,
});

step!(TicketEmbedStep {
    #[serde(default, rename = "with")]
    pub embed: TicketEmbed,
});

step!(KbEmbedStep {
    #[serde(default, rename = "with")]
    pub embed: KbEmbed,
});

step!(TimesheetCheckStep {
    #[serde(rename = "with")]
    pub check: TimesheetCheck,
});

step!(CsatSurveyStep {
    #[serde(rename = "with")]
    pub survey: CsatSurvey,
});

step!(NpsSendStep {
    #[serde(default, rename = "with")]
    pub send: NpsSend,
});

step!(HealthComputeStep {
    #[serde(default, rename = "with")]
    pub compute: HealthCompute,
});

step!(SentimentRecordStep {
    #[serde(rename = "with")]
    pub record: SentimentRecord,
});

step!(TriageOptionsStep {
    #[serde(default, rename = "with")]
    pub options: TriageOptions,
});

step!(TriageApplyStep {
    #[serde(rename = "with")]
    pub apply: TriageApply,
});

step!(DispatchRecommendStep {
    #[serde(rename = "with")]
    pub recommend: DispatchRecommend,
});

step!(WorkforceInsightsStep {
    #[serde(default, rename = "with")]
    pub insights: WorkforceInsights,
});

step!(TicketInsightStep {
    #[serde(rename = "with")]
    pub insight: TicketInsight,
});

step!(KbDraftStep {
    #[serde(rename = "with")]
    pub draft: KbDraft,
});

step!(KbTemplateStep {
    #[serde(rename = "with")]
    pub lookup: KbTemplateLookup,
});

step!(TimeSuggestStep {
    #[serde(rename = "with")]
    pub suggest: TimeSuggest,
});

step!(ReportSendStep {
    #[serde(rename = "with")]
    pub report: ReportSend,
});

step!(ChangeDecideStep {
    #[serde(rename = "with")]
    pub decide: ChangeDecide,
});

step!(ScopeDecideStep {
    #[serde(rename = "with")]
    pub decide: ScopeDecide,
});

step!(QuoteReviewStep {
    #[serde(rename = "with")]
    pub review: QuoteReview,
});

step!(InvoiceReviewStep {
    #[serde(rename = "with")]
    pub review: InvoiceReview,
});

step!(InvoiceSyncResultStep {
    #[serde(rename = "with")]
    pub result: InvoiceSyncResult,
});

step!(InvoiceUnpaidStep {
    #[serde(rename = "with")]
    pub unpaid: InvoiceUnpaid,
});

step!(InvoiceStatusStep {
    #[serde(rename = "with")]
    pub status: InvoiceStatus,
});

step!(ExpenseReadReceiptStep {
    #[serde(rename = "with")]
    pub read: ExpenseReadReceipt,
});

step!(ExpenseReportDecideStep {
    #[serde(rename = "with")]
    pub decide: ExpenseReportDecide,
});

step!(ExpenseSyncResultStep {
    #[serde(rename = "with")]
    pub result: ExpenseSyncResult,
});

step!(PurchaseOrderDecideStep {
    #[serde(rename = "with")]
    pub decide: PurchaseOrderDecide,
});

step!(PurchaseOrderReorderStep {
    #[serde(default, rename = "with")]
    pub reorder: PurchaseOrderReorder,
});

step!(DashboardDecideStep {
    #[serde(rename = "with")]
    pub decide: DashboardDecide,
});

step!(TimesheetDecideStep {
    #[serde(rename = "with")]
    pub decide: TimesheetDecide,
});

step!(TimeOffDecideStep {
    #[serde(rename = "with")]
    pub decide: TimeOffDecide,
});

step!(StorefrontDecideStep {
    #[serde(rename = "with")]
    pub decide: StorefrontDecide,
});

step!(GrcRecordTestStep {
    #[serde(rename = "with")]
    pub record: GrcRecordTest,
});

step!(GrcExpiringEvidenceStep {
    #[serde(default, rename = "with")]
    pub expiring: GrcExpiringEvidence,
});

step!(GrcRiskReviewsStep {
    #[serde(default, rename = "with")]
    pub reviews: GrcRiskReviews,
});

step!(GrcPolicyReviewsStep {
    #[serde(default, rename = "with")]
    pub reviews: GrcPolicyReviews,
});

step!(GrcVendorReviewsStep {
    #[serde(default, rename = "with")]
    pub reviews: GrcVendorReviews,
});

step!(GrcAccessMapSyncStep {
    #[serde(default, rename = "with")]
    pub sync: GrcAccessMapSync,
});

step!(AdvisoryRecordCheckStep {
    #[serde(rename = "with")]
    pub record: AdvisoryRecordCheck,
});

step!(AdvisoryReviewsDueStep {
    #[serde(default, rename = "with")]
    pub reviews: AdvisoryReviewsDue,
});

step!(SignSendStep {
    #[serde(rename = "with")]
    pub send: SignSend,
});

step!(SignVoidStep {
    #[serde(rename = "with")]
    pub void: SignVoid,
});

step!(SignGetStep {
    #[serde(rename = "with")]
    pub get: SignGet,
});

step!(SecretLinkCreateStep {
    #[serde(rename = "with")]
    pub create: SecretLinkCreate,
});

step!(SalesLogEmailStep {
    #[serde(rename = "with")]
    pub log: SalesLogEmail,
});

step!(MarketingAddToCampaignStep {
    #[serde(rename = "with")]
    pub add: MarketingAddToCampaign,
});

step!(MarketingSetMemberStatusStep {
    #[serde(rename = "with")]
    pub set: MarketingSetMemberStatus,
});

step!(ScopeContextStep {
    #[serde(rename = "with")]
    pub scope: ScopeContext,
});

step!(ScopeWriteStep {
    #[serde(rename = "with")]
    pub write: ScopeWrite,
});

step!(ScopeEstimateContextStep {
    #[serde(rename = "with")]
    pub scope: ScopeContext,
});

step!(ScopeWriteEstimateStep {
    #[serde(rename = "with")]
    pub write: ScopeWriteEstimate,
});

step!(CalendarSyncStep {
    #[serde(rename = "with", default, skip_serializing_if = "Option::is_none")]
    pub sync: Option<CalendarSync>,
});

step!(CalendarWriteStep {
    #[serde(rename = "with")]
    pub write: CalendarWrite,
});

step!(ProjectStatusStep {
    #[serde(rename = "with", default, skip_serializing_if = "Option::is_none")]
    pub status: Option<ProjectStatus>,
});

step!(ProjectReportStep {
    #[serde(rename = "with")]
    pub report: ProjectReport,
});

step!(AssetSyncStep {
    #[serde(rename = "with")]
    pub sync: AssetSync,
});

step!(AssetWarrantyStep {
    #[serde(rename = "with")]
    pub warranty: AssetWarranty,
});

step!(AssetExpiringWarrantiesStep {
    #[serde(default, rename = "with")]
    pub expiring: AssetExpiringWarranties,
});

step!(WorkforceExpiringCertificationsStep {
    #[serde(default, rename = "with")]
    pub expiring: WorkforceExpiringCertifications,
});

step!(ContractRenewStep {
    #[serde(rename = "with")]
    pub renew: ContractRenew,
});

step!(ContractUpdateStep {
    #[serde(rename = "with")]
    pub update: ContractUpdate,
});

step!(AgentRunScriptStep {
    #[serde(rename = "with")]
    pub run: AgentRunScript,
});

step!(AgentGetTaskStep {
    #[serde(rename = "with")]
    pub task: AgentGetTask,
});

step!(AgentListDevicesStep {
    #[serde(default, rename = "with")]
    pub devices: AgentListDevices,
});

step!(AgentGetInventoryStep {
    #[serde(rename = "with")]
    pub inventory: AgentGetInventory,
});

step!(AgentGetEvidenceStep {
    #[serde(default, rename = "with")]
    pub evidence: AgentGetEvidence,
});

// sc-333 slice 5.
step!(AgentSyncInventoryStep {
    #[serde(rename = "with")]
    pub sync: AgentSyncInventory,
});

// sc-357.
step!(DiscoveryIngestStep {
    #[serde(rename = "with")]
    pub ingest: DiscoveryIngest,
});

step!(DiscoveryReconcileStep {
    #[serde(rename = "with")]
    pub reconcile: DiscoveryReconcile,
});

step!(DiscoveryListDevicesStep {
    #[serde(default, rename = "with")]
    pub devices: DiscoveryListDevices,
});

step!(DiscoveryApproveStep {
    #[serde(rename = "with")]
    pub approve: DiscoveryApprove,
});

step!(DiscoveryIgnoreStep {
    #[serde(rename = "with")]
    pub ignore: DiscoveryIgnore,
});

step!(DiscoveryScanStep {
    #[serde(rename = "with")]
    pub scan: DiscoveryScan,
});

step!(DiscoveryListProfilesStep {
    #[serde(default, rename = "with")]
    pub profiles: DiscoveryListProfiles,
});

step!(DiscoveryConnectedClientsStep {
    #[serde(rename = "with")]
    pub clients: DiscoveryConnectedClients,
});

step!(DiscoveryMissingDevicesStep {
    #[serde(default, rename = "with")]
    pub missing: DiscoveryMissingDevices,
});

step!(StoryMoveStep {
    #[serde(rename = "with")]
    pub story: StoryMove,
});

step!(StoryUpdateStep {
    #[serde(rename = "with")]
    pub story: StoryUpdate,
});

step!(SalesOrderFromQuoteStep {
    #[serde(rename = "with")]
    pub order: SalesOrderFromQuote,
});

step!(MarketingProcessBounceStep {
    #[serde(rename = "with")]
    pub bounce: MarketingProcessBounce,
});

step!(ContactGetStep {
    #[serde(rename = "with")]
    pub contact: ContactGet,
});

step!(GrcRequestEvidenceStep {
    #[serde(rename = "with")]
    pub request: GrcRequestEvidence,
});

step!(GrcRequestSignoffStep {
    #[serde(rename = "with")]
    pub request: GrcRequestSignoff,
});

step!(GrcRequestRiskAcceptanceStep {
    #[serde(rename = "with")]
    pub request: GrcRequestRiskAcceptance,
});

step!(GrcRequestAttestationStep {
    #[serde(rename = "with")]
    pub request: GrcRequestAttestation,
});

step!(LeadCreateStep {
    #[serde(rename = "with")]
    pub lead: LeadCreate,
});

step!(LeadUpdateStep {
    #[serde(rename = "with")]
    pub lead: LeadUpdate,
});

step!(OpportunityCreateStep {
    #[serde(rename = "with")]
    pub opportunity: OpportunityCreate,
});

step!(OpportunityUpdateStep {
    #[serde(rename = "with")]
    pub opportunity: OpportunityUpdate,
});

step!(OpportunityMoveStep {
    #[serde(rename = "with")]
    pub opportunity: OpportunityMove,
});

step!(SalesActivityCreateStep {
    #[serde(rename = "with")]
    pub activity: SalesActivityCreate,
});

step!(QuoteGetStep {
    #[serde(rename = "with")]
    pub quote: QuoteGet,
});

step!(QuoteCreateDraftStep {
    #[serde(rename = "with")]
    pub quote: QuoteCreateDraft,
});

step!(SalesFollowUpsStep {
    #[serde(default, rename = "with")]
    pub follow_ups: SalesFollowUps,
});

step!(StorefrontDraftQuoteStep {
    #[serde(rename = "with")]
    pub request: StorefrontDraftQuote,
});

step!(InvoiceRequestSyncStep {
    #[serde(rename = "with")]
    pub invoice: InvoiceRequestSync,
});

step!(InvoiceSubmitForReviewStep {
    #[serde(rename = "with")]
    pub invoice: InvoiceSubmitForReview,
});

step!(BillingRunStep {
    #[serde(default, rename = "with")]
    pub run: BillingRun,
});

step!(ExpenseRequestSyncStep {
    #[serde(rename = "with")]
    pub report: ExpenseRequestSync,
});

step!(ExpenseImportCardTransactionsStep {
    #[serde(rename = "with")]
    pub import: ExpenseImportCardTransactions,
});

step!(TeamLeadsStep {
    #[serde(rename = "with")]
    pub user: TeamLeads,
});

step!(ContractGetStep {
    #[serde(rename = "with")]
    pub agreement: ContractGet,
});

step!(ContractUsageStep {
    #[serde(rename = "with")]
    pub usage: ContractUsage,
});

step!(MarketingAddToListStep {
    #[serde(rename = "with")]
    pub list: MarketingListMembers,
});

step!(MarketingRemoveFromListStep {
    #[serde(rename = "with")]
    pub list: MarketingListMembers,
});

step!(CampaignCreateStep {
    #[serde(rename = "with")]
    pub campaign: CampaignCreate,
});

step!(CampaignUpdateStatusStep {
    #[serde(rename = "with")]
    pub campaign: CampaignUpdateStatus,
});

step!(MarketingScheduleEmailStep {
    #[serde(default, rename = "with")]
    pub email: MarketingScheduleEmail,
});

step!(MarketingEmailRecipientsStep {
    #[serde(rename = "with")]
    pub email: MarketingEmailRecipients,
});

step!(MarketingOptOutStep {
    #[serde(rename = "with")]
    pub contacts: MarketingOptOut,
});

step!(VendorFindStep {
    #[serde(default, rename = "with")]
    pub find: VendorFind,
});

step!(VendorUpsertStep {
    #[serde(rename = "with")]
    pub vendor: VendorUpsert,
});

step!(SecretRequestCreateStep {
    #[serde(rename = "with")]
    pub request: SecretRequestCreate,
});

step!(AgentRevokeDeviceStep {
    #[serde(rename = "with")]
    pub device: AgentDeviceAction,
});

step!(AgentQuarantineDeviceStep {
    #[serde(rename = "with")]
    pub device: AgentDeviceAction,
});

step!(SignRemindStep {
    #[serde(rename = "with")]
    pub remind: SignRemind,
});

step!(StoryCreateStep {
    #[serde(rename = "with")]
    pub story: StoryCreate,
});

step!(StoryGetStep {
    #[serde(default, rename = "with")]
    pub story: StoryGet,
});

step!(StoryFindStep {
    #[serde(default, rename = "with")]
    pub find: StoryFind,
});

step!(StoryCommentStep {
    #[serde(rename = "with")]
    pub comment: StoryComment,
});

step!(AdvisoryReviewUpdateStep {
    #[serde(rename = "with")]
    pub review: AdvisoryReviewUpdate,
});

step!(AdvisoryRecommendationConvertStep {
    #[serde(rename = "with")]
    pub convert: AdvisoryRecommendationConvert,
});

step!(ProjectCreateStep {
    #[serde(rename = "with")]
    pub project: ProjectCreate,
});

step!(ProjectGetStep {
    #[serde(rename = "with")]
    pub project: ProjectRef,
});

step!(ProjectUpdateStep {
    #[serde(rename = "with")]
    pub project: ProjectUpdate,
});

step!(ProjectMilestoneStep {
    #[serde(rename = "with")]
    pub milestone: ProjectMilestone,
});

step!(AiPromptStep {
    #[serde(rename = "with")]
    pub ai: AiPrompt,
});

step!(AiClassifyStep {
    #[serde(rename = "with")]
    pub ai: AiClassify,
});

step!(AiExtractStep {
    #[serde(rename = "with")]
    pub ai: AiExtract,
});

const fn yes() -> bool {
    true
}

#[allow(clippy::trivially_copy_pass_by_ref)] // serde's skip_serializing_if signature
const fn is_false(value: &bool) -> bool {
    !*value
}

#[allow(clippy::trivially_copy_pass_by_ref)] // serde's skip_serializing_if signature
const fn is_true(value: &bool) -> bool {
    *value
}

/// The kinds of external database steps use (ADR-143).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DatabaseFamily {
    /// PostgreSQL, MySQL and MariaDB, SQL Server: `sql.*` steps.
    Sql,
    /// Redis and Valkey: `redis.command`.
    Redis,
    /// Document and key-value stores (`MongoDB` and compatible, Cosmos DB,
    /// `DynamoDB`, Azure Table Storage): `nosql.*` steps.
    Nosql,
}

impl DatabaseFamily {
    /// How the family is named in messages.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Sql => "SQL database",
            Self::Redis => "Redis database",
            Self::Nosql => "NoSQL database",
        }
    }
}

impl Step {
    /// For steps that call an AI provider (ADR-140): the `integration` and
    /// `connection` they name, if any. `None` for other steps.
    pub fn ai_target(&self) -> Option<(Option<&str>, Option<&str>)> {
        let (integration, connection) = match self {
            Self::AiPrompt(s) => (&s.ai.integration, &s.ai.connection),
            Self::AiClassify(s) => (&s.ai.integration, &s.ai.connection),
            Self::AiExtract(s) => (&s.ai.integration, &s.ai.connection),
            Self::ExpenseReadReceipt(s) => (&s.read.integration, &s.read.connection),
            _ => return None,
        };
        Some((integration.as_deref(), connection.as_deref()))
    }

    /// For storage steps (ADR-142): the storage integration and the
    /// connection they name. `None` for other steps.
    pub fn storage_target(&self) -> Option<(&str, Option<&str>)> {
        let (storage, connection) = match self {
            Self::StorageList(s) => (&s.storage, &s.connection),
            Self::StorageGet(s) => (&s.storage, &s.connection),
            Self::StoragePut(s) => (&s.storage, &s.connection),
            Self::StorageHead(s) => (&s.storage, &s.connection),
            Self::StorageDelete(s) => (&s.storage, &s.connection),
            Self::StorageCopy(s) => (&s.storage, &s.connection),
            Self::StoragePresign(s) => (&s.storage, &s.connection),
            _ => return None,
        };
        Some((storage.as_str(), connection.as_deref()))
    }

    /// For steps that use an external database (ADR-143): the family of
    /// database they need, its `database` key and the `connection` they
    /// name, if any. `None` for other steps.
    pub fn database_target(&self) -> Option<(DatabaseFamily, &str, Option<&str>)> {
        match self {
            Self::SqlQuery(s) => Some((
                DatabaseFamily::Sql,
                s.database.as_str(),
                s.connection.as_deref(),
            )),
            Self::SqlExecute(s) => Some((
                DatabaseFamily::Sql,
                s.database.as_str(),
                s.connection.as_deref(),
            )),
            Self::RedisCommand(s) => Some((
                DatabaseFamily::Redis,
                s.database.as_str(),
                s.connection.as_deref(),
            )),
            Self::NosqlFind(s)
            | Self::NosqlGet(s)
            | Self::NosqlInsert(s)
            | Self::NosqlUpdate(s)
            | Self::NosqlDelete(s) => Some((
                DatabaseFamily::Nosql,
                s.database.as_str(),
                s.connection.as_deref(),
            )),
            _ => None,
        }
    }

    /// The fields every step has.
    #[allow(clippy::too_many_lines)] // one line per kind of step
    pub fn common(&self) -> Common<'_> {
        macro_rules! common {
            ($($variant:ident),*) => {
                match self {
                    $(Self::$variant(s) => Common {
                        id: &s.id,
                        when: s.when.as_deref(),
                        retry: s.retry.as_ref(),
                        timeout: s.timeout.as_deref(),
                        continue_on_error: s.continue_on_error,
                        trust_ai: s.trust_ai,
                    },)*
                }
            };
        }
        common!(
            Transform,
            SetVar,
            HttpRequest,
            GraphqlRequest,
            FeedRead,
            IntegrationAction,
            McpCall,
            SqlQuery,
            SqlExecute,
            RedisCommand,
            NosqlFind,
            NosqlGet,
            NosqlInsert,
            NosqlUpdate,
            NosqlDelete,
            StorageList,
            StorageGet,
            StoragePut,
            StorageHead,
            StorageDelete,
            StorageCopy,
            StoragePresign,
            If,
            Switch,
            Foreach,
            Parallel,
            Try,
            Wait,
            Subworkflow,
            WaitForCallback,
            Approval,
            Script,
            Return,
            Fail,
            Notify,
            Announce,
            Email,
            DatasetQuery,
            DatasetUpsert,
            ContactFind,
            ContactUpsert,
            CompanyGet,
            CompanyUpdate,
            TicketFromEmail,
            MailFetch,
            TicketEmbed,
            KbEmbed,
            TimesheetCheck,
            CsatSurvey,
            NpsSend,
            HealthCompute,
            SentimentRecord,
            TriageOptions,
            TriageApply,
            DispatchRecommend,
            WorkforceInsights,
            TicketInsight,
            KbDraft,
            KbTemplate,
            TimeSuggest,
            ReportSend,
            ChangeDecide,
            ScopeDecide,
            QuoteReview,
            InvoiceReview,
            InvoiceSyncResult,
            InvoiceUnpaid,
            InvoiceStatus,
            ExpenseReadReceipt,
            ExpenseReportDecide,
            ExpenseSyncResult,
            PurchaseOrderDecide,
            PurchaseOrderReorder,
            DashboardDecide,
            TimesheetDecide,
            TimeOffDecide,
            StorefrontDecide,
            GrcRecordTest,
            GrcExpiringEvidence,
            GrcRiskReviews,
            GrcPolicyReviews,
            GrcVendorReviews,
            GrcAccessMapSync,
            AdvisoryRecordCheck,
            AdvisoryReviewsDue,
            SalesLogEmail,
            MarketingAddToCampaign,
            MarketingSetMemberStatus,
            SignSend,
            SignVoid,
            SignGet,
            SecretLinkCreate,
            ScopeContext,
            ScopeWrite,
            ScopeEstimateContext,
            ScopeWriteEstimate,
            CalendarSync,
            CalendarWrite,
            ProjectStatus,
            ProjectReport,
            AssetSync,
            AssetWarranty,
            AssetExpiringWarranties,
            WorkforceExpiringCertifications,
            ContractRenew,
            ContractUpdate,
            AgentRunScript,
            AgentGetTask,
            AgentListDevices,
            AgentGetInventory,
            AgentGetEvidence,
            AgentSyncInventory,
            DiscoveryIngest,
            DiscoveryReconcile,
            DiscoveryListDevices,
            DiscoveryApprove,
            DiscoveryIgnore,
            DiscoveryScan,
            DiscoveryListProfiles,
            DiscoveryConnectedClients,
            DiscoveryMissingDevices,
            StoryMove,
            StoryUpdate,
            SalesOrderFromQuote,
            MarketingProcessBounce,
            ProjectMilestone,
            ProjectUpdate,
            ProjectGet,
            ProjectCreate,
            AdvisoryRecommendationConvert,
            AdvisoryReviewUpdate,
            StoryComment,
            StoryFind,
            StoryGet,
            StoryCreate,
            SignRemind,
            AgentQuarantineDevice,
            AgentRevokeDevice,
            SecretRequestCreate,
            VendorUpsert,
            VendorFind,
            MarketingOptOut,
            MarketingEmailRecipients,
            MarketingScheduleEmail,
            CampaignUpdateStatus,
            CampaignCreate,
            MarketingRemoveFromList,
            MarketingAddToList,
            ContractUsage,
            ContractGet,
            TeamLeads,
            ExpenseImportCardTransactions,
            ExpenseRequestSync,
            BillingRun,
            InvoiceSubmitForReview,
            InvoiceRequestSync,
            StorefrontDraftQuote,
            SalesFollowUps,
            QuoteCreateDraft,
            QuoteGet,
            SalesActivityCreate,
            OpportunityMove,
            OpportunityUpdate,
            OpportunityCreate,
            LeadUpdate,
            LeadCreate,
            GrcRequestAttestation,
            GrcRequestRiskAcceptance,
            GrcRequestSignoff,
            GrcRequestEvidence,
            ContactGet,
            TicketEmailReply,
            TicketCreate,
            TicketGet,
            TicketFind,
            TicketUpdate,
            TicketNote,
            TicketDispatch,
            TicketEscalate,
            AiPrompt,
            AiClassify,
            AiExtract
        )
    }

    pub fn id(&self) -> &str {
        self.common().id
    }

    /// The `type` as written in HWF.
    #[allow(clippy::too_many_lines)] // one line per kind of step
    pub const fn type_name(&self) -> &'static str {
        match self {
            Self::Transform(_) => "transform",
            Self::SetVar(_) => "set_var",
            Self::HttpRequest(_) => "http.request",
            Self::GraphqlRequest(_) => "graphql.request",
            Self::FeedRead(_) => "feed.read",
            Self::IntegrationAction(_) => "integration.action",
            Self::McpCall(_) => "mcp.call",
            Self::StorageList(_) => "storage.list",
            Self::StorageGet(_) => "storage.get",
            Self::StoragePut(_) => "storage.put",
            Self::StorageHead(_) => "storage.head",
            Self::StorageDelete(_) => "storage.delete",
            Self::StorageCopy(_) => "storage.copy",
            Self::StoragePresign(_) => "storage.presign",
            Self::SqlQuery(_) => "sql.query",
            Self::SqlExecute(_) => "sql.execute",
            Self::RedisCommand(_) => "redis.command",
            Self::NosqlFind(_) => "nosql.find",
            Self::NosqlGet(_) => "nosql.get",
            Self::NosqlInsert(_) => "nosql.insert",
            Self::NosqlUpdate(_) => "nosql.update",
            Self::NosqlDelete(_) => "nosql.delete",
            Self::If(_) => "if",
            Self::Switch(_) => "switch",
            Self::Foreach(_) => "foreach",
            Self::Parallel(_) => "parallel",
            Self::Try(_) => "try",
            Self::Wait(_) => "wait",
            Self::Subworkflow(_) => "subworkflow",
            Self::WaitForCallback(_) => "wait_for_callback",
            Self::Approval(_) => "approval",
            Self::Script(_) => "script",
            Self::Return(_) => "return",
            Self::Fail(_) => "fail",
            Self::Notify(_) => "core.notify",
            Self::Announce(_) => "core.announce",
            Self::Email(_) => "core.email",
            Self::DatasetQuery(_) => "dataset.query",
            Self::DatasetUpsert(_) => "dataset.upsert",
            Self::ContactFind(_) => "core.contact.find",
            Self::ContactUpsert(_) => "core.contact.upsert",
            Self::CompanyGet(_) => "core.company.get",
            Self::CompanyUpdate(_) => "core.company.update",
            Self::TicketFromEmail(_) => "core.ticket.from_email",
            Self::MailFetch(_) => "core.mail.fetch",
            Self::TicketEmbed(_) => "core.ticket.embed",
            Self::KbEmbed(_) => "core.kb.embed",
            Self::TimesheetCheck(_) => "core.timesheet.check",
            Self::CsatSurvey(_) => "core.csat.survey",
            Self::NpsSend(_) => "core.nps.send",
            Self::HealthCompute(_) => "core.health.compute",
            Self::SentimentRecord(_) => "core.sentiment.record",
            Self::TriageOptions(_) => "core.triage.options",
            Self::TriageApply(_) => "core.triage.apply",
            Self::DispatchRecommend(_) => "core.dispatch.recommend",
            Self::WorkforceInsights(_) => "core.workforce.insights",
            Self::TicketInsight(_) => "core.ticket.insight",
            Self::KbDraft(_) => "core.kb.draft",
            Self::KbTemplate(_) => "core.kb.template",
            Self::TimeSuggest(_) => "core.time.suggest",
            Self::ReportSend(_) => "core.report.send",
            Self::ChangeDecide(_) => "core.change.decide",
            Self::ScopeDecide(_) => "core.project.scope.decide",
            Self::QuoteReview(_) => "core.quote.review",
            Self::InvoiceReview(_) => "core.invoice.review",
            Self::InvoiceSyncResult(_) => "core.invoice.sync_result",
            Self::InvoiceUnpaid(_) => "core.invoice.unpaid",
            Self::InvoiceStatus(_) => "core.invoice.status",
            Self::ExpenseReadReceipt(_) => "core.expense.read_receipt",
            Self::ExpenseReportDecide(_) => "core.expense.report_decide",
            Self::ExpenseSyncResult(_) => "core.expense.sync_result",
            Self::PurchaseOrderDecide(_) => "core.purchase_order.decide",
            Self::PurchaseOrderReorder(_) => "core.purchase_order.reorder",
            Self::DashboardDecide(_) => "core.dashboard.decide",
            Self::TimesheetDecide(_) => "core.timesheet.decide",
            Self::TimeOffDecide(_) => "core.time_off.decide",
            Self::StorefrontDecide(_) => "core.storefront.decide",
            Self::GrcRecordTest(_) => "core.grc.record_test",
            Self::GrcExpiringEvidence(_) => "core.grc.expiring_evidence",
            Self::GrcRiskReviews(_) => "core.grc.risk_reviews",
            Self::GrcPolicyReviews(_) => "core.grc.policy_reviews",
            Self::GrcVendorReviews(_) => "core.grc.vendor_reviews",
            Self::GrcAccessMapSync(_) => "core.grc.access_map_sync",
            Self::AdvisoryRecordCheck(_) => "core.advisory.record_check",
            Self::AdvisoryReviewsDue(_) => "core.advisory.reviews_due",
            Self::SalesLogEmail(_) => "core.sales.log_email",
            Self::MarketingAddToCampaign(_) => "core.marketing.add_to_campaign",
            Self::MarketingSetMemberStatus(_) => "core.marketing.set_member_status",
            Self::SignSend(_) => "core.sign.send",
            Self::SignVoid(_) => "core.sign.void",
            Self::SignGet(_) => "core.sign.get",
            Self::SecretLinkCreate(_) => "core.secret_link.create",
            Self::ScopeContext(_) => "core.scope.context",
            Self::ScopeWrite(_) => "core.scope.write",
            Self::ScopeEstimateContext(_) => "core.scope.estimate_context",
            Self::ScopeWriteEstimate(_) => "core.scope.write_estimate",
            Self::CalendarSync(_) => "core.calendar.sync",
            Self::CalendarWrite(_) => "core.calendar.write",
            Self::ProjectStatus(_) => "core.project.status",
            Self::ProjectReport(_) => "core.project.report",
            Self::AssetSync(_) => "core.asset.sync",
            Self::AssetWarranty(_) => "core.asset.set_warranty",
            Self::AssetExpiringWarranties(_) => "core.asset.expiring_warranties",
            Self::WorkforceExpiringCertifications(_) => "core.workforce.expiring_certifications",
            Self::ContractRenew(_) => "core.contract.renew",
            Self::ContractUpdate(_) => "core.contract.update",
            Self::AgentRunScript(_) => "core.agent.run_script",
            Self::AgentGetTask(_) => "core.agent.get_task",
            Self::AgentListDevices(_) => "core.agent.list_devices",
            Self::AgentGetInventory(_) => "core.agent.get_inventory",
            Self::AgentGetEvidence(_) => "core.agent.get_evidence",
            Self::AgentSyncInventory(_) => "core.agent.sync_inventory",
            Self::DiscoveryIngest(_) => "core.discovery.ingest",
            Self::DiscoveryReconcile(_) => "core.discovery.reconcile",
            Self::DiscoveryListDevices(_) => "core.discovery.list_devices",
            Self::DiscoveryApprove(_) => "core.discovery.approve",
            Self::DiscoveryIgnore(_) => "core.discovery.ignore",
            Self::DiscoveryScan(_) => "core.discovery.scan",
            Self::DiscoveryListProfiles(_) => "core.discovery.list_profiles",
            Self::DiscoveryConnectedClients(_) => "core.discovery.connected_clients",
            Self::DiscoveryMissingDevices(_) => "core.discovery.missing_devices",
            Self::StoryMove(_) => "core.story.move",
            Self::StoryUpdate(_) => "core.story.update",
            Self::SalesOrderFromQuote(_) => "core.sales_order.from_quote",
            Self::MarketingProcessBounce(_) => "core.marketing.process_bounce",
            Self::ProjectMilestone(_) => "core.project.milestone",
            Self::ProjectUpdate(_) => "core.project.update",
            Self::ProjectGet(_) => "core.project.get",
            Self::ProjectCreate(_) => "core.project.create",
            Self::AdvisoryRecommendationConvert(_) => "core.advisory.recommendation.convert",
            Self::AdvisoryReviewUpdate(_) => "core.advisory.review.update",
            Self::StoryComment(_) => "core.story.comment",
            Self::StoryFind(_) => "core.story.find",
            Self::StoryGet(_) => "core.story.get",
            Self::StoryCreate(_) => "core.story.create",
            Self::SignRemind(_) => "core.sign.remind",
            Self::AgentQuarantineDevice(_) => "core.agent.quarantine_device",
            Self::AgentRevokeDevice(_) => "core.agent.revoke_device",
            Self::SecretRequestCreate(_) => "core.secret_request.create",
            Self::VendorUpsert(_) => "core.vendor.upsert",
            Self::VendorFind(_) => "core.vendor.find",
            Self::MarketingOptOut(_) => "core.marketing.opt_out",
            Self::MarketingEmailRecipients(_) => "core.marketing.email_recipients",
            Self::MarketingScheduleEmail(_) => "core.marketing.schedule_email",
            Self::CampaignUpdateStatus(_) => "core.campaign.update_status",
            Self::CampaignCreate(_) => "core.campaign.create",
            Self::MarketingRemoveFromList(_) => "core.marketing.remove_from_list",
            Self::MarketingAddToList(_) => "core.marketing.add_to_list",
            Self::ContractUsage(_) => "core.contract.usage",
            Self::ContractGet(_) => "core.contract.get",
            Self::TeamLeads(_) => "core.team.leads",
            Self::ExpenseImportCardTransactions(_) => "core.expense.import_card_transactions",
            Self::ExpenseRequestSync(_) => "core.expense.request_sync",
            Self::BillingRun(_) => "core.billing.run",
            Self::InvoiceSubmitForReview(_) => "core.invoice.submit_for_review",
            Self::InvoiceRequestSync(_) => "core.invoice.request_sync",
            Self::StorefrontDraftQuote(_) => "core.storefront.draft_quote",
            Self::SalesFollowUps(_) => "core.sales.follow_ups",
            Self::QuoteCreateDraft(_) => "core.quote.create_draft",
            Self::QuoteGet(_) => "core.quote.get",
            Self::SalesActivityCreate(_) => "core.sales.activity.create",
            Self::OpportunityMove(_) => "core.opportunity.move",
            Self::OpportunityUpdate(_) => "core.opportunity.update",
            Self::OpportunityCreate(_) => "core.opportunity.create",
            Self::LeadUpdate(_) => "core.lead.update",
            Self::LeadCreate(_) => "core.lead.create",
            Self::GrcRequestAttestation(_) => "core.grc.request_attestation",
            Self::GrcRequestRiskAcceptance(_) => "core.grc.request_risk_acceptance",
            Self::GrcRequestSignoff(_) => "core.grc.request_signoff",
            Self::GrcRequestEvidence(_) => "core.grc.request_evidence",
            Self::ContactGet(_) => "core.contact.get",
            Self::TicketCreate(_) => "core.ticket.create",
            Self::TicketGet(_) => "core.ticket.get",
            Self::TicketFind(_) => "core.ticket.find",
            Self::TicketUpdate(_) => "core.ticket.update",
            Self::TicketNote(_) => "core.ticket.note",
            Self::TicketDispatch(_) => "core.ticket.dispatch",
            Self::TicketEscalate(_) => "core.ticket.escalate",
            Self::TicketEmailReply(_) => "core.ticket.email_reply",
            Self::AiPrompt(_) => "ai.prompt",
            Self::AiClassify(_) => "ai.classify",
            Self::AiExtract(_) => "ai.extract",
        }
    }

    /// The steps run once per page (`each_page`), if it has any.
    pub fn each_page(&self) -> &[Step] {
        match self {
            Self::HttpRequest(s) => &s.each_page,
            Self::GraphqlRequest(s) => &s.each_page,
            Self::IntegrationAction(s) => &s.each_page,
            _ => &[],
        }
    }

    /// Nested step lists, labelled by field (`then`, `cases[0]`, `branches[1]`…).
    pub fn blocks(&self) -> Vec<(String, &[Step])> {
        match self {
            Self::If(s) => vec![
                ("then".into(), &s.then[..]),
                ("else".into(), &s.otherwise[..]),
            ],
            Self::Switch(s) => {
                let mut blocks: Vec<(String, &[Step])> = s
                    .cases
                    .iter()
                    .enumerate()
                    .map(|(i, c)| (format!("cases[{i}].steps"), &c.steps[..]))
                    .collect();
                blocks.push(("default".into(), &s.default[..]));
                blocks
            }
            Self::Foreach(s) => vec![("steps".into(), &s.steps[..])],
            Self::HttpRequest(s) if !s.each_page.is_empty() => {
                vec![("each_page".into(), &s.each_page[..])]
            }
            Self::GraphqlRequest(s) if !s.each_page.is_empty() => {
                vec![("each_page".into(), &s.each_page[..])]
            }
            Self::IntegrationAction(s) if !s.each_page.is_empty() => {
                vec![("each_page".into(), &s.each_page[..])]
            }
            Self::Parallel(s) => s
                .branches
                .iter()
                .enumerate()
                .map(|(i, b)| (format!("branches[{i}].steps"), &b.steps[..]))
                .collect(),
            Self::Try(s) => vec![
                ("steps".into(), &s.steps[..]),
                ("catch".into(), &s.catch[..]),
                ("finally".into(), &s.finally[..]),
            ],
            _ => Vec::new(),
        }
    }

    /// Whether control never continues past this step in its block.
    pub const fn ends_block(&self) -> bool {
        match self {
            Self::Return(_) => true,
            Self::Fail(s) => !s.continue_on_error,
            _ => false,
        }
    }
}

/// The fields every step has, borrowed.
#[derive(Debug, Clone, Copy)]
pub struct Common<'a> {
    pub id: &'a str,
    pub when: Option<&'a str>,
    pub retry: Option<&'a RetryPolicy>,
    pub timeout: Option<&'a str>,
    pub continue_on_error: bool,
    pub trust_ai: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SwitchCase {
    /// Compared for equality with the switch's `value`.
    pub when: Value,
    pub steps: Vec<Step>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Branch {
    /// Unique within the step.
    pub id: String,
    pub steps: Vec<Step>,
}

/// When a `parallel` step finishes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Join {
    /// When every branch has finished (default). Any failure fails the step.
    #[default]
    All,
    /// When the first branch succeeds; the others are cancelled.
    Any,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RetryPolicy {
    /// Attempts in total, including the first (2 to 20).
    pub max_attempts: u32,
    #[serde(default)]
    pub backoff: Backoff,
    /// Delay before the first retry (default `1s`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delay: Option<String>,
    /// Longest delay between attempts (default `5m`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_delay: Option<String>,
    /// Which failures to retry: HTTP statuses (`429`), classes (`5xx`), or
    /// `timeout` / `network`. Empty retries every failure.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub on: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Backoff {
    Fixed,
    #[default]
    Exponential,
    /// Exponential with full jitter.
    Jitter,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HttpRequest {
    #[serde(default)]
    pub method: HttpMethod,
    pub url: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub headers: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub query: BTreeMap<String, Value>,
    /// Sent as JSON, unless `body_type` says otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<Value>,
    #[serde(default)]
    pub body_type: BodyType,
    /// Treat 4xx/5xx responses as success (they fail the step by default).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub allow_error_status: bool,
}

/// A GraphQL request (`graphql.request`): sent to `url` as a JSON POST.
/// Output: `{ data, errors, extensions, status, headers }`; `errors` in
/// the response fail the step unless `allow_errors`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GraphqlRequest {
    /// The GraphQL endpoint, e.g. `https://api.github.com/graphql`. Left out
    /// when the step names an `api`: its connection gives the URL.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub url: String,
    /// The query or mutation, in GraphQL.
    pub query: String,
    /// Its variables: an object (values may be expressions).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variables: Option<Value>,
    /// Which operation to run, when `query` has several.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation_name: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub headers: BTreeMap<String, String>,
    /// Treat a response with `errors` as success (the output keeps them).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub allow_errors: bool,
    /// Run `query` as a subscription (sc-375): over a WebSocket
    /// (graphql-transport-ws) to the same URL, collecting events until
    /// `events` have come or `seconds` have passed. Output: `{ events,
    /// count, ended, errors }`, `events` being each event's `data`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subscription: Option<GraphqlSubscription>,
}

/// How long a GraphQL subscription step listens (sc-375).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GraphqlSubscription {
    /// Stop after this many events (default 1, at most 1000).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub events: Option<u32>,
    /// Stop after this many seconds, with the events so far (default 30,
    /// at most 120).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seconds: Option<u32>,
    /// The `connection_init` message's payload, for servers that read
    /// credentials there rather than from the headers (values may be
    /// expressions, e.g. `{ authToken: "{{ secrets.token }}" }`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub init: Option<Value>,
}

/// The most events a GraphQL subscription step collects.
pub const MAX_SUBSCRIPTION_EVENTS: u32 = 1000;
/// The longest a GraphQL subscription step listens, in seconds.
pub const MAX_SUBSCRIPTION_SECONDS: u32 = 120;

/// A feed to read (`feed.read`): RSS 2.0, RSS 1.0 (RDF), Atom or JSON
/// Feed, fetched with a GET like `http.request` (same egress policy and
/// size limit). Output: `{ feed, items, total, truncated, latest,
/// not_modified, status, etag, last_modified }`; each item has `id`,
/// `title`, `link`, `published`, `updated` (RFC 3339), `summary`,
/// `content`, `authors`, `categories` and `enclosures`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FeedRead {
    /// The feed's address, e.g. `https://example.com/feed.xml`.
    pub url: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub headers: BTreeMap<String, String>,
    /// Only items published (or updated) after this time (RFC 3339), e.g.
    /// the `latest` of the last run. Items without a date are kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<Value>,
    /// At most this many items, in the feed's order (default 100, at most
    /// 1000).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<Value>,
    /// The `etag` of the last read: an unchanged feed answers
    /// `not_modified: true` with no items.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub etag: Option<Value>,
    /// The `last_modified` of the last read, like `etag`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_modified: Option<Value>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "UPPERCASE")]
pub enum HttpMethod {
    #[default]
    Get,
    Post,
    Put,
    Patch,
    Delete,
    Head,
    Options,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BodyType {
    #[default]
    Json,
    /// `application/x-www-form-urlencoded` from an object.
    Form,
    /// A string, sent as is.
    Text,
}

/// Rows to read (`dataset.query`). Output: `{ rows, total }`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DatasetQuery {
    /// The dataset's key: the run's organization's, or the nearest above.
    pub dataset: String,
    /// Column values rows must equal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filters: Option<Value>,
    /// Only this organization's rows (it must be the run's or below it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub org_id: Option<String>,
    /// A column to sort by; `-name` sorts descending.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order_by: Option<String>,
    /// At most this many rows (default 100, at most 1000).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<Value>,
}

/// Rows to write (`dataset.upsert`). Output: `{ written }`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DatasetUpsert {
    pub dataset: String,
    /// A list of rows (objects of column values), usually an expression.
    pub rows: Value,
    /// The organization the rows belong to (default: the run's).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub org_id: Option<String>,
    /// Replace all of that organization's rows (a full refresh).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replace: Option<Value>,
    /// Build each row from an item of `rows`: column name → dot path into
    /// the item (e.g. `upn: userPrincipalName`, `city: address.city`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub map: Option<Value>,
}

/// A received email to turn into ticket work (`core.ticket.from_email`):
/// skipped if it's automatic mail or a loop, added as a reply to the ticket
/// it belongs to (by its `[HX#…]` subject token or the messages it answers;
/// a resolved ticket reopens), or opened as a new ticket for its sender, per
/// its mailbox's rules. Its attachments go on the ticket. Output:
/// `{ outcome, detail, ticket_id, created }`; `outcome` is `ticket_created`,
/// `note_added`, `ticket_reopened`, `ignored_automatic`, `ignored_loop` or
/// `ignored_unknown_sender`. Running it again for the same email changes
/// nothing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TicketFromEmail {
    /// The email's id (from `email.received`).
    pub email_id: Value,
}

/// A public note to email to its ticket's requester
/// (`core.ticket.email_reply`), from the mailbox the ticket's mail came to
/// (else the nearest one at its organization or above). The subject carries
/// the ticket's `[HX#…]` token and the message continues the email thread,
/// so the requester's answer comes back to the ticket. Notes that aren't
/// for the requester (internal, written by them, already sent) are skipped.
/// Output: `{ sent: true, to, message_id }` or `{ sent: false, reason }`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TicketEmailReply {
    /// The note's id (from `ticket.note_added`).
    pub note_id: Value,
}

/// A ticket to open (`core.ticket.create`): at `org_id` (default: the run's
/// organization), with `title` and optionally `description`, `type` (a
/// ticket type's key, default `incident`), `impact` and `urgency` (1 high …
/// 3 low), `priority` (`p1`…`p4`, instead of the matrix), `queue_id`,
/// `requester_id` (a contact there), `assignee_user_id`,
/// `assignee_team_id`, `project_id` (a project of the same organization the
/// ticket is about) and `source` (default `workflow`). The SLA applies as
/// usual. Output: `{ ticket }`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TicketCreate {
    pub title: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub org_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<Value>,
    #[serde(default, rename = "type", skip_serializing_if = "Option::is_none")]
    pub ticket_type: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub impact: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub urgency: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub queue_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requester_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assignee_user_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assignee_team_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<Value>,
}

/// What a storage step lists (`storage.list`, ADR-142): objects in
/// `bucket` (default: the integration's) whose keys start with `prefix`.
/// With a `delimiter` (usually `/`), keys below it are folded into
/// `prefixes` (folders). At most `limit` objects (default 1000, at most
/// 10000); `cursor` is the previous output's, for the next page. Output:
/// `{ objects: [{key, size, modified, etag}], prefixes, cursor, truncated }`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StorageList {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bucket: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prefix: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delimiter: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<Value>,
}

/// An object to read (`storage.get`). `as`: `auto` (the default: UTF-8
/// as text, anything else as base64), `text`, `base64` or `json`. At most
/// `max_bytes` (default 5 MiB, at most 25 MiB). Output: `{ key, size,
/// content_type, etag, modified, metadata, encoding, content }`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StorageGet {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bucket: Option<Value>,
    pub key: Value,
    #[serde(default, rename = "as", skip_serializing_if = "Option::is_none")]
    pub read_as: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_bytes: Option<Value>,
}

/// An object to write (`storage.put`): one of `text`, `base64` (decoded
/// before upload) or `json` (any value, sent as JSON), at most 25 MiB; or
/// `from_url`, a download streamed into the object in parts (multipart or
/// block uploads), up to the server's `max_transfer_bytes` (5 GiB by
/// default), with `headers` for the download. `metadata` is an object of
/// text values. With `overwrite: false` the step fails (`kind: exists`) if
/// the object is already there. Output: `{ key, size, etag }` (and `parts`
/// with `from_url`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StoragePut {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bucket: Option<Value>,
    pub key: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base64: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub json: Option<Value>,
    /// An http(s) URL to download the object from (e.g. another storage's
    /// presigned URL), instead of `text`, `base64` or `json`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_url: Option<Value>,
    /// Headers for the `from_url` download: an object of text values.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub headers: Option<Value>,
    /// Default: `text/plain; charset=utf-8` for text, `application/json`
    /// for JSON, `application/octet-stream` for base64, the download's own
    /// for `from_url`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_type: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overwrite: Option<Value>,
}

/// An object to look at (`storage.head`). Output: `{ exists, key, size,
/// content_type, etag, modified, metadata }`; a missing object is
/// `exists: false`, not a failure.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StorageHead {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bucket: Option<Value>,
    pub key: Value,
}

/// An object to delete (`storage.delete`). Output: `{ key, deleted }`
/// (`deleted: false` when it wasn't there, where the service says so).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StorageDelete {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bucket: Option<Value>,
    pub key: Value,
}

/// An object to copy (`storage.copy`) to `to_key` in `to_bucket`
/// (default: the same bucket), through the same connection. Output:
/// `{ bucket, key, etag, status }`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StorageCopy {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bucket: Option<Value>,
    pub key: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_bucket: Option<Value>,
    pub to_key: Value,
}

/// A time-limited URL for an object (`storage.presign`): `method` `get`
/// (the default) or `put`, valid for `expires` (default `1h`, at most
/// `7d`). Azure needs a Shared Key connection. Output: `{ url, method,
/// expires_at }`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StoragePresign {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bucket: Option<Value>,
    pub key: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub method: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires: Option<Value>,
    /// For `put`: the content type the upload must send.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_type: Option<Value>,
}

/// A ticket to read (`core.ticket.get`), with its notes if `notes` is
/// true. Output: `{ ticket, notes }`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TicketGet {
    pub ticket_id: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<Value>,
}

/// Tickets to find (`core.ticket.find`) among the run's organization and
/// those below it (or `org_id`'s): by `queue_id`, `assignee` (a person's
/// id, or `none`), `state` (`open`, the default, `resolved`, `closed` or
/// `all`), `search` (title or number), `priority` (e.g. `p1,p2`) and
/// `project_id` (tickets related to that project), most urgent first, at most
/// `limit` (default 50). Output: `{ tickets, total }`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TicketFind {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub org_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub queue_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assignee: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub search: Option<Value>,
    /// Only these priorities, comma-separated: e.g. `p1,p2`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<Value>,
    /// Only tickets related to this project.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<Value>,
}

/// Changes to a ticket (`core.ticket.update`): any of `title`,
/// `description`, `impact`, `urgency`, `priority` (or `auto`), and
/// `queue_id`, `requester_id`, `assignee_user_id`, `assignee_team_id`,
/// `project_id` (`null` clears these and `description`); then `status` (a
/// status's key), with `resolution` where the status needs one. Applied to
/// the ticket as it is now. Output: `{ ticket }`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TicketUpdate {
    pub ticket_id: Value,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    pub title: Option<Value>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    pub description: Option<Value>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    pub impact: Option<Value>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    pub urgency: Option<Value>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    pub priority: Option<Value>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    pub queue_id: Option<Value>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    pub requester_id: Option<Value>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    pub assignee_user_id: Option<Value>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    pub assignee_team_id: Option<Value>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    pub project_id: Option<Value>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    pub status: Option<Value>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    pub resolution: Option<Value>,
}

/// A note to add (`core.ticket.note`): `body`, and `kind`: `internal` (the
/// default), `public` or `resolution`. Output: `{ note }`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TicketNote {
    pub ticket_id: Value,
    pub body: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<Value>,
}

/// A ticket to assign (`core.ticket.dispatch`) by its queue's strategy
/// (`round_robin`, `load` or `skills`), or `strategy` to use another. With
/// the `workforce` module on, people missing a required certification, away
/// or outside their hours are skipped. A ticket that's already assigned is
/// left alone unless `reassign` is true. Output: `{ assigned, assignee,
/// strategy, reason, considered }`; `reason` says why nobody was chosen
/// (`assigned`, `no_queue`, `manual`, `nobody_available`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TicketDispatch {
    pub ticket_id: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strategy: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reassign: Option<Value>,
}

/// A ticket to escalate (`core.ticket.escalate`) to the next support tier:
/// it takes that tier's queue and team and loses its assignee, with
/// `reason` on its activity. A ticket at no tier goes to the second tier.
/// A request waiting on it is approved. At the top tier, without tiers, or
/// once the ticket is closed the step fails with `input`, unless
/// `if_possible` is true: then it's left alone. Output: `{ escalated,
/// ticket, reason }`; `reason` (when not escalated) says why.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TicketEscalate {
    pub ticket_id: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub if_possible: Option<Value>,
}

/// Mail to fetch (`core.mail.fetch`): new messages from the enabled IMAP
/// and Microsoft 365 mailboxes at the run's organization and below, or just `mailbox_id`, up
/// to `limit` each (default 50). Each new message is kept and announced with
/// `email.received`. A mailbox that can't be reached is reported (and shown
/// on it) without failing the step. Output: `{ mailboxes: [{ mailbox_id,
/// address, fetched, new } | { mailbox_id, address, error }] }`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MailFetch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mailbox_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<Value>,
}

/// Tickets to embed (`core.ticket.embed`): those at the run's organization
/// and below whose embedding is missing or stale, newest changes first, up
/// to `limit` (default 200), by each organization's embeddings provider.
/// Does nothing when pgvector isn't installed (search by meaning is off). A
/// provider that fails is reported without failing the step. Output:
/// `{ available, embedded, errors: [{ org_id, error }] }`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TicketEmbed {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<Value>,
}

/// Articles to embed (`core.kb.embed`): published knowledge base articles
/// at the run's organization and below whose embedding is missing or stale
/// (their published title or text changed, they moved organization, or the
/// embeddings provider's model changed), up to `limit` (default 200), by
/// each organization's embeddings provider. Does nothing when pgvector
/// isn't installed. A provider that fails is reported without failing the
/// step. Output: `{ available, embedded, errors: [{ org_id, error }] }`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct KbEmbed {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<Value>,
}

/// What to look for in timesheets (`core.timesheet.check`), for reminders:
///
/// - `unsubmitted`: the last period that ended at least `days_late` days ago
///   (default 1), for people who log time or have a working schedule,
///   whose timesheet for it is open or rejected.
/// - `under_logged`: a day (`date`, `YYYY-MM-DD`; default yesterday) people
///   logged less than their schedule expects, not on time off.
/// - `missing_notes`: entries without notes in the current period.
///
/// Output: `{ check, people: [{ user_id, person, email, period_start,
/// period_end, status, logged_minutes, expected_minutes, missing_notes,
/// days_late, leads: [user ids], recipient, lead_recipients }] }`, where
/// `recipient` and `lead_recipients` are ready for `core.notify`'s `to`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TimesheetCheck {
    pub check: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub days_late: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub date: Option<Value>,
}

/// A satisfaction survey (`core.csat.survey`) for a resolved ticket: unless
/// its company opted out, it has no requester, they were asked about it in
/// the last week, or sampling leaves it out, the requester is asked (by
/// email with one-click rating links when email and the portal's address
/// are set up, and in the portal). Output: `{ sent, skipped, survey,
/// emailed }`, where `skipped` says why not (`opted_out`, `no_requester`,
/// `already_asked`, `sampled_out`, `not_resolved`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CsatSurvey {
    /// The ticket's id.
    pub ticket: Value,
}

/// A net promoter round (`core.nps.send`): contacts in the run's
/// organization and below who raised a ticket lately and weren't asked
/// lately (each company's Customer experience settings; companies can opt
/// out) are asked how likely they are to recommend you, 0 to 10, by email
/// when email and the portal's address are set up, and in the portal.
/// `campaign` names the round (default: the month, e.g. `2026-11`); `limit`
/// caps how many are asked (default 500). Output: `{ asked, emailed,
/// campaign }`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NpsSend {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub campaign: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<Value>,
}

/// Client health for today (`core.health.compute`): each client company in
/// the run's organization and below gets a score, 0 to 100, from weighted
/// factors (satisfaction, NPS, SLA misses, reopened tickets, ticket volume,
/// renewals, sentiment), with the reasons; those that dropped 10 points or
/// more from a week before (or as set below) emit `client.health_declining`, and those whose
/// messages turned negative emit `client.sentiment_declining` (at most
/// weekly). `decline_points` (1 to 100, default 10) and `window_days` (1
/// to 90, default 7) change what counts as declining. Output: `{
/// companies, declining: [{ org_id, name, score, previous, reasons }],
/// sentiment_falling: [{ org_id, name, recent, previous, explanations }]
/// }`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HealthCompute {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decline_points: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_days: Option<Value>,
}

/// A client message's sentiment to record (`core.sentiment.record`): the
/// ticket (in the run's organization or below), the note judged (none: the
/// ticket's description), `score` from -2 (very negative) to 2 (very
/// positive), and a one-line `reason`. Again for the same message replaces
/// it. Output: `{ id, org_id, ticket_id, score }`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SentimentRecord {
    pub ticket_id: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note_id: Option<Value>,
    pub score: Value,
    pub reason: Value,
}

/// What a ticket can be triaged to (`core.triage.options`): the queues at
/// `ticket_id`'s organization or above (or the run's organization's,
/// without one), and the priorities. Output: `{ queues: [{ id, name,
/// description }], queue_names (the names and "(none)"), priority_keys,
/// skill_names (the workforce skill catalog's and "(none)"), guide (a line
/// per queue, priority and skill, for a prompt) }`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TriageOptions {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ticket_id: Option<Value>,
}

/// A triage answer to record (`core.triage.apply`): `queue` (a name from
/// `core.triage.options`, or "(none)"), `priority` (`p1` to `p4`) and a
/// `reason`, and the `skills` it needs. With `ticket_id`, it's kept as the
/// ticket's suggestion and applied while no person has changed the ticket
/// and the organization lets triage apply (the queue only if it has none;
/// skills as the ticket's own requirements, at working level, if it has
/// none). With `evaluation_id` and `sample_id` (an accuracy
/// evaluation's run), it's recorded in the evaluation instead. Output: `{
/// mode, applied, queue_id, priority }`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TriageApply {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ticket_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evaluation_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sample_id: Option<Value>,
    pub queue: Value,
    pub priority: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<Value>,
    /// The skills the ticket needs, by name (from `skill_names`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skills: Option<Value>,
}

/// Who should take a ticket (`core.dispatch.recommend`), in the run's
/// organization or below: its queue's members (or those who may work
/// tickets there), ranked by required skills and certifications,
/// availability, open load, history in the queue and familiarity with the
/// client, at most `limit` (default 5). Output: `{ recommendations: [{
/// userId, name, score, qualified, available, reasons, cautions, … }], top
/// }`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DispatchRecommend {
    pub ticket_id: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<Value>,
}

/// Skill gaps now (`core.workforce.insights`): who meets each queue's and
/// ticket type's requirements, recent tickets worked without them, and
/// certifications expiring within `days` (default 60) with the work only
/// their holder is qualified for. Output: `{ coverage, unqualified,
/// expiring, summary }` (`summary`: a line per finding, most serious
/// first).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WorkforceInsights {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub days: Option<Value>,
}

/// A ticket's insight to record (`core.ticket.insight`), shown on the
/// ticket: a `summary`, the `entities` it mentions (`{ people, devices,
/// applications, errors }`, lists of names) and a `next_step`. Again
/// replaces it. Output: the insight.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TicketInsight {
    pub ticket_id: Value,
    pub summary: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entities: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_step: Option<Value>,
}

/// A knowledge article to draft (`core.kb.draft`): its `title` and `body`
/// (Markdown), at `org_id` (default the run's organization), tagged
/// `ai-draft`, submitted for review unless `submit` is false, and linked
/// to `ticket_id` if given. With `template` (a knowledge template's key),
/// the article takes the template's category, visibility and tags, and
/// its title when `title` is empty. Output: `{ article_id, status }`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct KbDraft {
    pub title: Value,
    pub body: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub org_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ticket_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub submit: Option<Value>,
}

/// A knowledge template to read (`core.kb.template`): the one with key
/// `template` at `org_id` (default the run's organization), else at the
/// nearest organization above it. Output: `{ found, key, name,
/// description, title, body, visibility, tags }`; `found` is false (and
/// the rest null) when there's none, so a workflow can carry on without
/// it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct KbTemplateLookup {
    pub template: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub org_id: Option<Value>,
}

/// A time entry to suggest (`core.time.suggest`): `minutes` on `ticket_id`
/// for `user_id` (default the ticket's assignee) with `notes`, unless they
/// logged time on it already or a suggestion is waiting. They accept it
/// (a real entry) or dismiss it from My time. Output: `{ suggestion }`
/// (null: skipped).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TimeSuggest {
    pub ticket_id: Value,
    pub minutes: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_id: Option<Value>,
}

/// A report to email (`core.report.send`): either a shared dashboard (at
/// the run's organization, above or below it) or a prebuilt one by key,
/// with the numbers of the run's organization and below over `range`
/// (default: the dashboard's), as `format` (`csv`, `xlsx` or `pdf`, the
/// default; a PDF on landscape `paper`, `a4` or `letter`); or a report (ADR-133) by key, found from the run's
/// organization up, rendered as a PDF with `params`, or for the record
/// `record_id` (a record kind's name, e.g. `invoice`, renders that kind's
/// PDF as its downloads do). It's attached to an email to `to` (`user:<id>`,
/// `team:<id>` or `role:<key>` entries, or email addresses) with an
/// optional `subject` and `message`. Output: `{ sent, file_name }`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReportSend {
    /// A dashboard: its id, or a prebuilt one's key. Give this or `report`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dashboard_id: Option<Value>,
    /// A report's key, or a record kind (`invoice`, `quote`,
    /// `purchase_order`, `business_review`, `ticket`, `agreement`, `policy`)
    /// for its PDF.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report: Option<Value>,
    /// For a record report: the record (at the run's organization or below).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub record_id: Option<Value>,
    /// The report's parameters, by key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<Value>,
    pub to: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range: Option<Value>,
    /// A dashboard PDF's paper: `a4` (the default) or `letter`, landscape.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paper: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<Value>,
}

/// A change's approval decision to record (`core.change.decide`): the
/// change ticket (in the run's organization or below, submitted for
/// approval), `decision` (`approved` or `rejected`, or a boolean), `by`
/// (who decided, e.g. the approval's `by`) and a `comment`. Raises
/// `change.approved` or `change.rejected`. Output: the change.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ChangeDecide {
    pub ticket_id: Value,
    pub decision: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment: Option<Value>,
}

/// A project scope change's decision to record
/// (`core.project.scope.decide`): `scope_change_id` (submitted, on a
/// project in the run's organization or below), `decision` (`approved` or
/// `rejected`, or a boolean), `by` and a `comment`. An approved change's
/// hours are added to the budget. Raises `project.scope_change_approved`
/// or `project.scope_change_rejected`. Output: the scope change.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ScopeDecide {
    pub scope_change_id: Value,
    pub decision: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment: Option<Value>,
}

/// A quote review's decision to record (`core.quote.review`): `review_id`
/// (from `quote.submitted_for_review`), `decision` (`approved`,
/// `changes_requested` or `rejected`, or a boolean), `by` and a `comment`.
/// Only the quote's open review counts: if the quote changed since, it
/// needs a new review and the step fails with `kind: conflict`. Raises
/// `quote.approved`, `quote.changes_requested` or `quote.rejected`, and
/// tells the quote's owner. Output: the quote's review state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QuoteReview {
    pub review_id: Value,
    pub decision: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment: Option<Value>,
}

/// An invoice review's decision to record (`core.invoice.review`):
/// `review_id` (from `invoice.submitted_for_review`), `decision`
/// (`approved`, `changes_requested` or `rejected`, or a boolean), `by` and
/// a `comment`. Only the invoice's open review counts: if it changed since,
/// it needs a new review and the step fails with `kind: conflict`. An
/// approved review approves the invoice (unless it's on hold). Raises
/// `invoice.review_approved`, `invoice.changes_requested` or
/// `invoice.rejected`, and tells whoever submitted it. Output: the
/// invoice's review state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InvoiceReview {
    pub review_id: Value,
    pub decision: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment: Option<Value>,
}

/// How an invoice's accounting sync went (`core.invoice.sync_result`), from
/// a sync pack's workflow on `invoice.sync_requested`: `invoice_id`, `ok`,
/// and when it synced the accounting system's `remote_id` (and optionally
/// `remote_number` and an https `remote_url` to view it); when it didn't,
/// the `error`. Synced, an approved invoice is marked sent and
/// `invoice.synced` raised; failed, it joins the sync error queue and
/// `invoice.sync_failed` is raised. Output: the invoice's sync.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InvoiceSyncResult {
    pub invoice_id: Value,
    pub ok: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_number: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_url: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<Value>,
}

/// Synced invoices still open (`core.invoice.unpaid`): those synced to
/// `target` (e.g. `quickbooks`) that aren't known to be paid, least
/// recently checked first (`needsLink` on the first check, when there's no
/// pay link yet), up to `limit` (default 200, at most 500).
/// Output: `{ invoices: [{ invoiceId, remoteId, reference, needsLink }] }`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InvoiceUnpaid {
    pub target: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<Value>,
}

/// What the accounting system says of invoices synced to `target`
/// (`core.invoice.status`): `statuses`, a list of `{ remote_id, amount_due,
/// amount_paid, status, pay_url }` (anything left out stays as it was).
/// An invoice whose amount due reaches zero raises `invoice.paid`; its
/// client's balance and overdue amount are worked out again, and past the
/// credit hold limits `company.credit_hold` is raised. Output: `{ updated,
/// unknown, paid }`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InvoiceStatus {
    pub target: Value,
    pub statuses: Value,
}

/// An expense whose receipt to read (`core.expense.read_receipt`):
/// `expense_id` (from `expense.receipt_added`), and optionally the
/// `integration`, `connection` and `model` (as for `ai.prompt`; default
/// the `ai_model` variable). The AI provider reads the receipt (a photo or PDF) for
/// the amount, tax, currency, date, vendor and what was bought; what it
/// read is kept beside the entry for the person to confirm, never applied
/// by itself. Output: the reading (anything unread is null).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExpenseReadReceipt {
    pub expense_id: Value,
    /// An AI provider integration's key (ADR-140), e.g. `openai`: this
    /// organization's or the nearest above. Default: the `ai_model`
    /// variable's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub integration: Option<String>,
    /// A connection key. Default: the nearest connection to the
    /// integration the run's organization can use.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection: Option<String>,
    /// The model, or an AI model variable (as for `ai.prompt`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<Value>,
}

/// An expense report's decision (`core.expense.report_decide`): `report_id`
/// (from `expense_report.submitted`), `decision` (`approved`,
/// `changes_requested` or `rejected`, or a boolean), `by` and a `comment`.
/// Approved locks its expenses; otherwise they go back to the person to
/// change and submit again. Raises `expense_report.approved`,
/// `.changes_requested` or `.rejected` and tells the person. Output: the
/// report.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExpenseReportDecide {
    pub report_id: Value,
    pub decision: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment: Option<Value>,
}

/// How sending an expense report to the accounting system went
/// (`core.expense.sync_result`), from a sync pack's workflow on
/// `expense_report.sync_requested`: `report_id`, `ok`, and when it synced
/// the bill's `remote_id` (and optionally `remote_number` and an https
/// `remote_url`); when it didn't, the `error`. Raises
/// `expense_report.synced` or `expense_report.sync_failed`. Output: the
/// report's accounting status.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExpenseSyncResult {
    pub report_id: Value,
    pub ok: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_number: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_url: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<Value>,
}

// ---- approvals that go through the approval step (sc-333 slice 4) ----

/// A submitted purchase order's decision (`core.purchase_order.decide`),
/// in the run's organization or below: `purchase_order_id` (from
/// `purchase_order.submitted`), then either `approval`, the id of an
/// approval step earlier in the run, whose decision, approver and comment
/// it takes, or `decision` (`approved` or `rejected`, or a boolean) made
/// by the workflow, with an optional `comment`. An approver must hold
/// `procurement:approve` at the order's organization and, where
/// submitters may not approve their own orders, not have submitted it.
/// Approved, the order can be sent; otherwise it goes back to draft with
/// the comment. Raises `purchase_order.approved` or `.rejected`. Output:
/// the order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PurchaseOrderDecide {
    pub purchase_order_id: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment: Option<Value>,
}

/// Purchase orders for low stock (`core.purchase_order.reorder`): drafts
/// one per vendor for what's at or under its reorder point at `org_id`'s
/// locations (the run's organization or one below it; default the run's),
/// as Reorder Low Stock does. Output: `{ orders, noVendor }`, the drafts
/// and what couldn't be ordered and why.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PurchaseOrderReorder {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub org_id: Option<Value>,
}

/// A dashboard submission's decision (`core.dashboard.decide`), in the
/// run's organization or below: `submission_id` (from
/// `dashboard.submitted`), then either `approval` (an approval step's id,
/// whose decision, approver and comment it takes) or `decision`
/// (`approved` or `rejected`, or a boolean) with an optional `comment`.
/// An approver must hold `dashboard:manage` at the submission's
/// organization and not be its author. Approved, the dashboard is
/// published to the audience asked for; otherwise it goes back to its
/// author. Raises `dashboard.published` or `dashboard.rejected`. Output:
/// the submission.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DashboardDecide {
    pub submission_id: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment: Option<Value>,
}

/// A submitted timesheet's decision (`core.timesheet.decide`):
/// `timesheet_id` (from `timesheet.submitted`), then either `approval` (an
/// approval step's id, whose decision, approver and comment it takes) or
/// `decision` (`approved` or `rejected`, or a boolean) with an optional
/// `comment`. An approver must be able to review the person's timesheets
/// in the app: lead a team they're in (with `timesheet:approve`), or hold
/// `workforce:manage` when they have no lead; never their own. Raises
/// `timesheet.approved` or `.rejected`. Output: the timesheet.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TimesheetDecide {
    pub timesheet_id: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment: Option<Value>,
}

/// Requested time off's decision (`core.time_off.decide`): `time_off_id`
/// (from `time_off.requested`), then either `approval` (an approval step's
/// id, whose decision, approver and comment it takes) or `decision`
/// (`approved` or `declined`, or a boolean) with an optional `comment`. An
/// approver must hold `workforce:manage`, and not be the person asking.
/// Raises `time_off.approved` or `.declined`. Output: the time off.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TimeOffDecide {
    pub time_off_id: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment: Option<Value>,
}

/// A storefront request's client approval (`core.storefront.decide`), in
/// the run's organization or below: `request_id` (from
/// `sales.storefront.approval_requested`), then either `approval` (an
/// approval step's id, whose decision, approver and comment it takes) or
/// `decision` (`approved` or `rejected`, or a boolean) made by the
/// workflow, with an optional `comment` for the requester. Whoever decided
/// an approval must be a client approver or client admin at the request's
/// company, other than the person who asked; staff can't approve for the
/// client. Approved, the request goes to sales (an opportunity opens);
/// rejected, it never does. Raises `sales.storefront.approval_decided`.
/// Output: the request.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StorefrontDecide {
    pub request_id: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment: Option<Value>,
}

/// What a compliance control test found (`core.grc.record_test`):
/// `test_id` (the control test this workflow runs for), `passed` (true or
/// false), and optionally a `summary` and the `data` behind the result.
/// It's kept as the control's evidence in the program, valid for the
/// test's validity period when it passed; a failure raises
/// `control.failed`. Output: the evidence.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GrcRecordTest {
    pub test_id: Value,
    pub passed: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

/// Compliance evidence about to expire (`core.grc.expiring_evidence`), in
/// the run's organization and below: current evidence whose valid-until
/// date is within `days` (default 14). Each piece raises
/// `evidence.expiring` once. Output: `{ evidence: [...] }`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GrcExpiringEvidence {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub days: Option<Value>,
}

/// Risk reminders (`core.grc.risk_reviews`), in the run's organization and
/// below: risks whose review is due within `days` (default 7), client
/// acceptances expiring within `days`, and acceptances that have lapsed
/// (their risks go back to identified). Each is announced once
/// (`risk.review_due`, `risk_acceptance.expiring`,
/// `risk_acceptance.expired`). Output: `{ reminders: [...] }`, each with
/// the risk owner as a `recipient`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GrcRiskReviews {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub days: Option<Value>,
}

/// Policy reminders (`core.grc.policy_reviews`), in the run's organization
/// and below: published policies whose review is due within `days`
/// (default 14), each announced once (`policy.review_due`), with how many
/// people haven't read them. Output: `{ reminders: [...] }`, each with the
/// policy owner as a `recipient`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GrcPolicyReviews {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub days: Option<Value>,
}

/// What an automatic check of a standard found
/// (`core.advisory.record_check`): `standard` (its key, e.g.
/// `identity.mfa-everyone`, or id), `aligned` (true or false), and
/// optionally `org_id` (the client; default the run's organization), a
/// `summary` and the `data` behind it. It becomes the client's alignment
/// with the standard (unless marked not applicable), and a drift to
/// misaligned raises `standard.misaligned`. Output: the alignment.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AdvisoryRecordCheck {
    pub standard: Value,
    pub aligned: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub org_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

/// Business review cadence (`core.advisory.reviews_due`), in the run's
/// organization and below: for each client whose service tier's cadence
/// says a review is due within its lead time, and that has none being
/// prepared, the next review is created (assigned to the vCIO, assembled)
/// and `review.due` raised; and each action item past its due date raises
/// `action_item.overdue` once. Output: `{ reminders: [...] }`, each with a
/// `kind` (`review_due`, `action_item_overdue`) and a `recipient`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AdvisoryReviewsDue {}

/// Sends a document for signature (`core.sign.send`), from a template or
/// from a Huxley record.
///
/// - From a template: `template_id`, the `org_id` it's for (default the
///   run's organization; it must be the run's organization or below), and
///   `roles`, a map of the template's role keys to who takes each:
///   `{ user_id }` (staff), `{ contact_id }`, or `{ name, email }`.
/// - From a record: `source`, `{ quote: <id> }` (a sent quote),
///   `{ agreement: <id> }` or `{ policy: <id> }` (its published version),
///   at the run's organization or below. Its PDF is sent with a signature
///   page, one block per signer. `recipients` lists who signs, in order:
///   `{ user_id }`, `{ contact_id }` or `{ name, email }`, each with an
///   optional `step` (default 1) and `cc: true` for a copy only. A quote's
///   contact signs it when no one's listed. Signing a quote accepts it;
///   signing a policy records each contact's and staff member's attestation.
///
/// Optionally a `title`, a `message`, `require_code` (true or false),
/// `expires_in_days`, and `send` (default true; false leaves a draft).
/// Output: the envelope (`id`, `status`, `recipients`...). Then
/// `envelope.completed` and the other `envelope.*` events follow it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SignSend {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub org_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roles: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recipients: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub require_code: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_in_days: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub send: Option<Value>,
}

/// Voids an envelope out for signature (`core.sign.void`): `envelope_id`
/// and a `reason` (signers still due to sign are told it). Output: the
/// envelope.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SignVoid {
    pub envelope_id: Value,
    pub reason: Value,
}

/// A one-time secret link (`core.secret_link.create`, ADR-148) for `text`
/// (a password, say) or a `file`, or both, at the run's organization or
/// `org_id` below it. A `file` is an object with its content as `base64`
/// (or `content` with `encoding` `base64` or `text`, so a `storage.get`
/// step's output can be passed as it is), and optional `name` (default:
/// the last part of its `key`) and `content_type`; files must be allowed in
/// Settings → Secret Links, and fit their size limit. The secret is
/// encrypted with a new key that's only in the link; the step's input and
/// output are sealed in the run's history, and steps that use the output
/// (`url`) are too. Optional: `label` (for staff), `views` and
/// `expires_in` (e.g. `24h`; defaults and limits from Settings → Secret
/// Links), `passphrase`, `contact_id` (only that contact, signed in to the
/// portal, may open it), `retrieval_step` (ask for a click first; default
/// from the settings), `ticket_id`. Output: `{ id, url, expires_at, views }`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SecretLinkCreate {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub org_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub views: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_in: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub passphrase: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contact_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retrieval_step: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ticket_id: Option<Value>,
}

/// An envelope (`core.sign.get`) in the run's organization or below:
/// `envelope_id`. Output: the envelope, with its `status` (`draft`,
/// `sent`, `completed`, `declined`, `voided`, `expired`), recipients and
/// their statuses, and `final_sha256` once sealed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SignGet {
    pub envelope_id: Value,
}

/// Vendor reminders (`core.grc.vendor_reviews`), in the run's organization
/// and below: active vendors whose review is due within `days` (default
/// 30), and their documents (SOC 2 reports, insurance certificates…)
/// expiring within `days`, each announced once (`vendor.review_due`,
/// `vendor_document.expiring`). Output: `{ reminders: [...] }`, each with a
/// `kind` and the vendor owner as a `recipient`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GrcVendorReviews {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub days: Option<Value>,
}

/// Access map refresh (`core.grc.access_map_sync`, ADR-160): runs the
/// access map's Import From Huxley for `org_id` (the run's organization or
/// one below it), or, left out, for every organization at or below the
/// run's whose access map has been started (has nodes) and has Compliance
/// on. Output: `{ organizations: [{ orgId, orgName, nodesAdded,
/// nodesUpdated, nodesDisabled, nodesEnabled, edgesAdded, edgesRemoved }],
/// synced }`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GrcAccessMapSync {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub org_id: Option<Value>,
}

/// An email to log (`core.sales.log_email`): `email_id`, from a mailbox's
/// `email.received`. It's filed as an activity on each contact it's from or
/// to (on their client's latest open opportunity, if any) and on open leads
/// with those addresses. Output: `{ logged, unmatched: [address] }`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SalesLogEmail {
    pub email_id: Value,
}

/// Contacts to add to a campaign (`core.marketing.add_to_campaign`):
/// `campaign_id` (in the run's organization or below), and `contact_ids`
/// (one id or a list) or a `list_id`, or both. With `status` (and `note`),
/// it's set on them too, e.g. `registered` for a webinar sign-up. Contacts
/// already in it stay. Output: `{ added, already, changed }`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MarketingAddToCampaign {
    pub campaign_id: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contact_ids: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub list_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<Value>,
}

/// Campaign members' status (`core.marketing.set_member_status`):
/// `campaign_id`, `contact_ids` (one id or a list), `status` (`targeted`,
/// `sent`, `responded`, `registered`, `attended`, `no_show`, `converted`,
/// `unsubscribed` or `bounced`) and an optional `note`. Contacts who aren't members are
/// skipped. Output: `{ changed }`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MarketingSetMemberStatus {
    pub campaign_id: Value,
    pub contact_ids: Value,
    pub status: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<Value>,
}

/// A scope to draft (`core.scope.context`): `scope_id`. Output: `{ text,
/// sections, sources }`: the opportunity, its discovery numbered [1], [2]…,
/// the client's environment, agreements and past approved scopes, as text
/// for the AI; the sections to write (`key: title: guidance`, skipping
/// those people edited); and what each source number stands for.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ScopeContext {
    pub scope_id: Value,
}

/// A drafted Scope of Work to keep (`core.scope.write`): `scope_id`;
/// `sections` (`[{ key, body, sources: [n] }]`) and `questions`
/// (`[{ section, question }]`) as the AI wrote them; or `error`, when
/// drafting failed. Sections people edited are left alone. Output: `{ written }`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ScopeWrite {
    pub scope_id: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sections: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub questions: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<Value>,
}

/// A drafted estimate to keep (`core.scope.write_estimate`): `scope_id`;
/// `tasks` (`[{ phase, name, role: n, low, likely, high, milestone,
/// deliverable }]`), `items` (`[{ product: n, name, quantity, basis,
/// alternate }]`) and `risk` as the AI wrote them, numbers picking from
/// `core.scope.estimate_context`'s lists; or `error`. Rows people edited
/// are kept. Output: the estimate.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ScopeWriteEstimate {
    pub scope_id: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tasks: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub items: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub risk: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<Value>,
}

/// Whose calendars to sync (`core.calendar.sync`): everyone set up (from
/// Microsoft 365 or an iCalendar feed), or `user_id`. Busy blocks are
/// replaced from a day back to 60 days ahead. Output: `{ people, blocks,
/// failed: [{ user_id, error }] }`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CalendarSync {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_id: Option<Value>,
}

/// An appointment or a sales meeting to write to its person's calendar
/// (`core.calendar.write`): `appointment_id` (a ticket's appointment) or
/// `activity_id` (a meeting on a deal or lead), one of them. When writing
/// back is on (and their calendar is Microsoft 365) the event is created,
/// kept in step when it moves or changes hands, and removed when it's
/// cancelled. Output: `{ written, action, event_id }` or `{ written: false,
/// reason }`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CalendarWrite {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub appointment_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activity_id: Option<Value>,
}

/// What to gather for status reports (`core.project.status`): one
/// `project_id`, or every active project in the run's organization and
/// below; over the last `days` (default 7). Output: `{ projects: [{
/// project_id, name, client, status, period_start, period_end, health,
/// health_reasons, budget_hours, used_hours, burn_percent,
/// hours_in_period, tasks_done, tasks_total, completed, waiting, overdue,
/// milestones_reached, milestones_upcoming, scope_changes_pending,
/// manager_recipient }] }`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProjectStatus {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub days: Option<Value>,
}

/// A status report to save (`core.project.report`): `project_id` (in the
/// run's organization or below), `body` (Markdown), `client_visible`
/// (shown in the portal; default false), `period_start` and `period_end`
/// (`YYYY-MM-DD`), `author` (default "AI status reports"). Raises
/// `project.status_report`. Output: the report.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProjectReport {
    pub project_id: Value,
    pub body: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_visible: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub period_start: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub period_end: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<Value>,
}

/// Mapping rules to run (`core.asset.sync`): a dataset's rows become
/// assets, matched, updated and created by the rule. Give `mapping_id` for
/// one rule, or `dataset` (a dataset's key) for every rule on it that's on.
/// Run it after the step that fills the dataset. Output: `{ rows, created,
/// updated, unchanged, skipped, problems: [{ row, reason }] }`, summed over
/// the rules, plus `mappings` (how many ran) given `dataset`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AssetSync {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mapping_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dataset: Option<Value>,
}

/// Runs an approved library script on Huxley Agent devices
/// (`core.agent.run_script`, design §6.10.5.5): the script's published
/// version (or `version`), which needs enough approvals in the org root's
/// policy, on `devices` (a list of device IDs, at most 25 of one client),
/// with `parameters` checked against the approved schema and `secrets`
/// filled from vault items. Each device checks everything again before it
/// runs anything. With `wait` (the
/// default) the step waits for every device to finish, up to the step's
/// `timeout` (default the task timeout plus how long an offline device may
/// still pick it up). Output: `{ tasks: [{ id, deviceId, hostname, status,
/// exitCode, stdout, stderr, reason }], allSucceeded }`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AgentRunScript {
    /// The library script's key.
    pub script: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<Value>,
    pub devices: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parameters: Option<Value>,
    /// The vault item that fills each of the script's secret slots:
    /// `{ slot: vault item id }`. Only the IDs pass through the workflow:
    /// each device gets the values sealed to its own key. Whoever the run
    /// acts as needs `vault:reveal` where each item is, and an item must
    /// belong to each device's own client or the provider.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secrets: Option<Value>,
    /// Seconds each device lets the script run (default 300).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_secs: Option<Value>,
    /// How long an offline device may still pick the task up (default 60).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_in_minutes: Option<Value>,
    /// Wait for every device to finish (default true).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wait: Option<Value>,
}

/// A Huxley Agent task (`core.agent.get_task`) in the run's organization or
/// below: `{ id, deviceId, hostname, status, exitCode, stdout, stderr,
/// reason, ... }`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AgentGetTask {
    pub task_id: Value,
}

/// Huxley Agent devices (`core.agent.list_devices`) in the run's
/// organization and below, optionally only those with a `status` (e.g.
/// `active`) or `os` (`windows`, `macos`, `linux`), or not seen for
/// `offline_minutes` (`agent.device_offline` comes after ten; a scheduled
/// workflow can wait longer). Output: `{ devices }`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AgentListDevices {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub os: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offline_minutes: Option<Value>,
}

/// A Huxley Agent device's inventory into the CMDB
/// (`core.agent.sync_inventory`): its latest inventory is matched to an
/// asset of the device's organization (the device's id, then serial
/// number, then hostname) and merged, as asset sync does. `create_missing`
/// (default true) makes an asset (of the asset type named by the device's
/// role, Server or Workstation) for a device that matches none;
/// `conflict` is `manual_wins` (default: values someone set by hand are
/// kept) or `source_wins`. A device at the run's organization or below.
/// Output: `{ deviceId, assetId, outcome: created | updated | unchanged |
/// not_found | skipped, problem }`; `synced: false` if the device hasn't
/// sent an inventory.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AgentSyncInventory {
    pub device_id: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub create_missing: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conflict: Option<Value>,
}

/// Devices fed into network discovery (`core.discovery.ingest`) from
/// somewhere other than a collector's scan: a DHCP server's leases, a
/// vendor's API. `hosts` is a list in the discovery results format (each
/// `{ ip, macs: [{ mac, via }], hostname, open_tcp, snmp, mdns, ssdp,
/// netbios }`; `via` is `dhcp` or `api` for imports). They're kept as a
/// scan of `org_id` (default: the run's organization, or one below it) at
/// `site_id`, named by `source` (default `import`), and matched to
/// devices found before and to assets at once. `create_missing` is
/// `review` (default: new devices wait for review), `auto` (sure ones
/// become assets) or `never`. Raises `discovery.device_found`,
/// `discovery.device_changed` and `discovery.review_needed`. Output: `{
/// scanId, found, new, changed, linked, created, review, links, deviceIds
/// }` (`links`: how many links between devices the hosts show).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DiscoveryIngest {
    pub hosts: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub org_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub site_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub create_missing: Option<Value>,
}

/// A discovery scan's devices matched to assets again
/// (`core.discovery.reconcile`), from the results it kept. `create_missing`
/// as for `core.discovery.ingest` (default: the scan's profile's, or
/// `review`). A scan at the run's organization or below. Output: as
/// `core.discovery.ingest`'s.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DiscoveryReconcile {
    pub scan_id: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub create_missing: Option<Value>,
}

/// Devices network discovery found (`core.discovery.list_devices`) at the
/// run's organization and below, most recently seen first, optionally only
/// those with a `status` (`new`, `approved`, `ignored` or `managed`), at
/// `org_id` or `site_id`, of a `suggested_type` (an asset type's key), or
/// `missing` (not seen lately). `limit` is 1 to 1000 (default 200).
/// Output: `{ devices }`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DiscoveryListDevices {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub org_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub site_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggested_type: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub missing: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<Value>,
}

/// Discovered devices kept as assets (`core.discovery.approve`):
/// `device_ids` (up to 200) each become a new asset of `type_key` (default:
/// its suggested type), or one device is merged into the existing asset
/// `merge_into`. The run's identity (the person who started it, or the
/// workflow's run-as service account) needs `discovery:review` at each
/// device's organization. Raises `discovery.device_approved`. Output: `{
/// devices, problems: [{ id, reason }] }`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DiscoveryApprove {
    pub device_ids: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub type_key: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merge_into: Option<Value>,
}

/// Discovered devices set aside (`core.discovery.ignore`): `device_ids`
/// (up to 200), with an optional `reason`. They leave the review queue,
/// and scans stop updating their assets. The run's identity needs
/// `discovery:review`, as for `core.discovery.approve`. Raises
/// `discovery.device_ignored`. Output: `{ devices, problems }`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DiscoveryIgnore {
    pub device_ids: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<Value>,
}

/// A discovery profile's scan (`core.discovery.scan`) with its first
/// collector that's ready: one of the profile's organization's own agent
/// devices, online, with `[discovery]` in its local config and no scan
/// open. A collector that doesn't take the scan within the profile's
/// `pickupSecs` hands it to the next. The profile must be at the run's
/// organization or below. Optionally only some of the profile's `ranges`
/// (each inside one of its own) or `methods`, or a `collector` of its to
/// try first. The scan needs every gate open: the MSP's opt-in for the
/// client, the client not having switched discovery off, and the signed
/// agent policy. With `wait` (the default) the step waits until the scan
/// has finished and its results are in, up to the step's `timeout`.
/// Output: `{ scanId, profileId, deviceId, status, succeeded, reason,
/// found, refusedRanges, stats }`. The `huxley/network-discovery` pack
/// matches what it found when `discovery.scan_finished` is raised.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DiscoveryScan {
    pub profile_id: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub collector: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ranges: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub methods: Option<Value>,
    /// Wait for the scan to finish (default true).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wait: Option<Value>,
}

/// Discovery profiles (`core.discovery.list_profiles`) at the run's
/// organization and below (or `org_id` and below), optionally only
/// `enabled` ones, at `site_id`, or `allowed` ones (where scans may run
/// now: the MSP opted the client in and the client hasn't switched
/// discovery off). Output: `{ profiles: [{ id, orgId, siteId, name,
/// ranges, methods, collectors, createMissing, enabled, lastScan, ... }]
/// }`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DiscoveryListProfiles {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allowed: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub org_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub site_id: Option<Value>,
}

/// The organizations below the run's (or below `org_id`, which is the
/// run's or one below it) that have their own connection to the
/// `integration` (its key, e.g. `unifi`), for importing each client's
/// devices with its own connection (`core.discovery.connected_clients`):
/// run the import as a `subworkflow` with `org_id` set to each one. Only
/// organizations with Assets and CMDB on are listed, and clients that
/// have switched network discovery off in the portal are left out.
/// Output: `{ clients: [{ orgId, name, connections: [key] }], skipped: [{
/// orgId, name, reason }] }`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DiscoveryConnectedClients {
    pub integration: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub org_id: Option<Value>,
}

/// Discovered devices no scan has seen for `days` (1 to 365, default 14)
/// marked missing (`core.discovery.missing_devices`), at the run's
/// organization and below (or `org_id` and below). Each one is announced
/// once, as `discovery.device_missing`; a device seen again is no longer
/// missing. Ignored devices and agents' own are left out. Output: `{
/// count, devices: [{ id, orgId, siteId, status, assetId, displayName,
/// ips, lastSeen }] }`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DiscoveryMissingDevices {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub days: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub org_id: Option<Value>,
}

/// A story to move (`core.story.move`), to `state_id`, or to the first
/// state of a `category` (`unstarted`, `started` or `done`). It goes to the
/// bottom of that column, and raises `story.state_changed` if it moved.
/// Output: the story.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StoryMove {
    pub story_id: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<Value>,
}

/// Changes to a story (`core.story.update`); what's left out stays as it
/// is. `title`, `description` (Markdown), `story_type` (`feature`, `bug`
/// or `chore`), `owner_ids` and `label_ids` (lists of ids, replacing
/// them), `estimate` (points), `deadline` (`YYYY-MM-DD`), `epic_id`,
/// `iteration_id`, `billable` and `archived` (true or false). An empty
/// string clears `estimate`, `deadline`, `epic_id` or `iteration_id`.
/// Raises `story.updated`. Output: the story.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StoryUpdate {
    pub story_id: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub story_type: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_ids: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label_ids: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub estimate: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deadline: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub epic_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub iteration_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub billable: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archived: Option<Value>,
}

/// The sales order of an accepted quote (`core.sales_order.from_quote`),
/// at the run's organization or below: made with the lines agreed to (the
/// options taken), or the one it has already. A quote that isn't accepted
/// fails with `conflict`. Raises `sales_order.created`. Output: the order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SalesOrderFromQuote {
    pub quote_id: Value,
}

/// A message the marketing bounce mailbox received, read as a bounce
/// report (`core.marketing.process_bounce`; `email_id` from
/// `email.received`, at the run's organization or below). A permanent
/// failure counts only if the report names a campaign email Huxley sent:
/// its VERP return path token or its Message-ID (for emails sent without
/// a token, such as through Microsoft Graph, an address emailed in the
/// last 30 days). It suppresses the address and marks the member bounced
/// (raising `marketing.email.bounced`); anything else changes nothing, so
/// a forged report can't suppress others. Each message is read once. Mail
/// from another mailbox fails with `input`. Output: `{ outcome: bounced |
/// delayed | unmatched | not_a_report, bounced: [addresses], matched_by:
/// [verp | message_id | recent_recipient] }`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MarketingProcessBounce {
    pub email_id: Value,
}

/// A Huxley Agent device's latest inventory (`core.agent.get_inventory`):
/// hardware, OS, disks, network, software. Output: the inventory.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AgentGetInventory {
    pub device_id: Value,
}

/// An organization's Huxley Agent posture and what ran on its devices
/// (`core.agent.get_evidence`), for GRC control tests and audits: the
/// signing root, the signed policy's rules, the organization's controls,
/// approvers, devices, and runs by script with who approved them, over the
/// last `days` (default 30, at most 366). `org_id`: the run's organization
/// or one below it (default: the run's). Output: the evidence.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AgentGetEvidence {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub org_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub days: Option<Value>,
}

/// A warranty to record (`core.asset.set_warranty`) for an asset at the
/// run's organization or below, as found by a lookup (`source`, e.g.
/// `dell`): added, or updated if the lookup recorded one with the same
/// `reference`. Dates are `YYYY-MM-DD`; `kind` is `manufacturer` (the
/// default), `extended`, `support` or `other`. Output: the warranty.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AssetWarranty {
    pub asset_id: Value,
    pub source: Value,
    pub ends_on: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub starts_on: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<Value>,
}

/// Asset warranties about to end (`core.asset.expiring_warranties`), in
/// the run's organization and below: warranties of assets in use (not
/// retired or disposed) ending within `days` (default 60, at most 365).
/// Each is announced once (`asset.warranty_expiring`, at the asset's
/// organization); a new end date re-arms it. Output: `{ warranties:
/// [{ warrantyId, assetId, orgId, orgName, name, kind, provider,
/// reference, endsOn, daysLeft, link }] }`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AssetExpiringWarranties {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub days: Option<Value>,
}

/// Certifications about to expire (`core.workforce.expiring_certifications`):
/// certifications people hold that expire within `days` (default 30, at
/// most 365). Each is announced once (`certification.expiring`); renewing
/// it re-arms it. Output: `{ certifications: [{ held_id, user_id, person,
/// vendor, certification, expires_on, days_left, leads: [user ids],
/// recipient, lead_recipients }] }`, where `recipient` (the person) and
/// `lead_recipients` (their team leads) are ready for `core.notify`'s `to`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WorkforceExpiringCertifications {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub days: Option<Value>,
}

/// An agreement to renew (`core.contract.renew`), at the run's
/// organization or below: an active one whose term has ended rolls on to
/// a new term, as an automatic renewal does. The new term starts the day
/// after the last one ended and is as long, or ends on `ends_on`
/// (`YYYY-MM-DD`). A term still running can't be renewed early (change
/// its end date with `core.contract.update`). Raises `contract.renewed`.
/// Output: the agreement.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ContractRenew {
    pub agreement_id: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ends_on: Option<Value>,
}

/// Changes to an agreement (`core.contract.update`), at the run's
/// organization or below; what's left out stays as it is. `status` is
/// `draft`, `active` or `cancelled` (e.g. active once it's signed);
/// `ends_on` (`YYYY-MM-DD`) moves the end of its term and re-arms the
/// renewal notice; `auto_renew` (true or false); `renewal_notice_days`
/// (0 to 365); `notes`. Output: the agreement.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ContractUpdate {
    pub agreement_id: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ends_on: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_renew: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub renewal_notice_days: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<Value>,
}

/// Contacts to find (`core.contact.find`): by `email`, by `external_id`
/// (e.g. `{ entra: "<object id>" }`), or both. Among the run's organization
/// and those below it, or `org_id` and those below it. Output:
/// `{ contacts, total }`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ContactFind {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email: Option<Value>,
    /// One external id: `{ <system>: <id> }`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub org_id: Option<String>,
}

/// A contact to create or update (`core.contact.upsert`). It's matched by
/// `match` (`email`, the default, or an external id's system, e.g.
/// `entra`) among the contacts of `org_id` (default: the run's
/// organization); a match is updated with the fields given, otherwise a
/// contact is created there. A field that's `null` keeps its value unless
/// `clear_nulls` is true. Output: `{ contact, created }`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ContactUpsert {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub org_id: Option<String>,
    /// What identifies the contact: `email` or an external id's system.
    #[serde(default, rename = "match", skip_serializing_if = "Option::is_none")]
    pub match_on: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_name: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_name: Option<Value>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    pub email: Option<Value>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    pub phone: Option<Value>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    pub mobile: Option<Value>,
    /// At the contact's primary company.
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    pub job_title: Option<Value>,
    /// Identities elsewhere, merged into the contact's: `{ entra: "…" }`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_ids: Option<Value>,
    /// `true`: a field given as `null` (or an expression that comes out
    /// `null`) clears `email`, `phone`, `mobile` or `job_title`, so the
    /// contact mirrors its source. By default `null` keeps the value, so a
    /// sync that maps a missing field to `null` doesn't wipe it. Names are
    /// never cleared.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub clear_nulls: bool,
}

/// Which organization (`core.company.get`): `org_id`, default the run's.
/// Output: `{ company, sites }`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CompanyRef {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub org_id: Option<String>,
}

/// Company details to change (`core.company.update`); fields left out stay
/// as they are, and `null` clears `website`, `phone` or `notes`. Output:
/// `{ company }`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CompanyUpdate {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub org_id: Option<String>,
    /// `client`, `vendor`, `partner` or `prospect`.
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    pub relationship: Option<Value>,
    /// `active`, `inactive`, `onboarding` or `offboarding`.
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    pub status: Option<Value>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    pub website: Option<Value>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    pub phone: Option<Value>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    pub notes: Option<Value>,
}

/// A prompt (`ai.prompt`). Output: `{ text, model }`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AiPrompt {
    pub prompt: String,
    /// Text from outside (an email, a ticket) for the prompt to work on.
    /// It's fenced off from the instructions and the model is told to
    /// treat it only as data: put outside text here rather than in
    /// `prompt`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<String>,
    /// Instructions for the model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system: Option<String>,
    /// An AI provider integration's key (ADR-140), e.g. `openai`: this
    /// organization's or the nearest above. Default: the `ai_model`
    /// variable's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub integration: Option<String>,
    /// A connection key. Default: the nearest connection to the
    /// integration the run's organization can use.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection: Option<String>,
    /// The model, e.g. `claude-haiku-5-5`, or an AI model variable
    /// (`{{ vars.ai_fast }}`) for the integration, connection and model
    /// together. Default: the integration's default model, or the
    /// `ai_model` variable's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<Value>,
}

/// Picking a label (`ai.classify`). Output: `{ label, model }`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AiClassify {
    /// What to classify.
    pub text: String,
    /// The labels to choose from (a list, or an expression giving one).
    pub labels: Value,
    /// What the labels mean, or how to choose.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instructions: Option<String>,
    /// An AI provider integration's key (ADR-140), e.g. `openai`: this
    /// organization's or the nearest above. Default: the `ai_model`
    /// variable's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub integration: Option<String>,
    /// A connection key. Default: the nearest connection to the
    /// integration the run's organization can use.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection: Option<String>,
    /// The model, or an AI model variable (as for `ai.prompt`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

/// Pulling out data (`ai.extract`). Output: the data, as the schema says.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AiExtract {
    /// What to extract from.
    pub text: String,
    /// A JSON Schema (an object) of what to extract.
    pub schema: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instructions: Option<String>,
    /// An AI provider integration's key (ADR-140), e.g. `openai`: this
    /// organization's or the nearest above. Default: the `ai_model`
    /// variable's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub integration: Option<String>,
    /// A connection key. Default: the nearest connection to the
    /// integration the run's organization can use.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection: Option<String>,
    /// The model, or an AI model variable (as for `ai.prompt`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

/// A contact to read (`core.contact.get`): `contact_id`, at the run's
/// organization or below. Output: the contact (`name`, `first_name`,
/// `last_name`, `email`, `phone`, `mobile`, `org_id`, `companies`…).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ContactGet {
    pub contact_id: Value,
}

/// Evidence to ask a client for (`core.grc.request_evidence`): in
/// `program_id` (at the run's organization or below), for `control_id`,
/// with a `title`, optional `instructions` and `due_on` (`YYYY-MM-DD`).
/// `contact_id` (a contact of the program's company) answers it; left out,
/// any of its client approvers or admins can. Shown in their portal, and
/// raises `evidence.requested`. Output: the request.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GrcRequestEvidence {
    pub program_id: Value,
    pub control_id: Value,
    pub title: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instructions: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contact_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub due_on: Option<Value>,
}

/// A sign-off to ask for (`core.grc.request_signoff`): the client of
/// `program_id` (at the run's organization or below) signs off its control
/// matrix in their portal. Raises `grc.signoff_requested`. Output: the
/// program's sign-off status.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GrcRequestSignoff {
    pub program_id: Value,
}

/// A risk acceptance to ask for (`core.grc.request_risk_acceptance`):
/// `contact_id` (a contact of the risk's company) reads `statement` (the
/// risk and what not fixing it means, in business terms) and accepts or
/// declines `risk_id` (at the run's organization or below) in their
/// portal, until `expires_on` (`YYYY-MM-DD`, in the future). One request
/// per risk waits at a time. Raises `risk_acceptance.requested`. Output:
/// the acceptance.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GrcRequestRiskAcceptance {
    pub risk_id: Value,
    pub contact_id: Value,
    pub statement: Value,
    pub expires_on: Value,
}

/// A policy attestation to ask for (`core.grc.request_attestation`):
/// people read the published version of `policy_id` (at the run's
/// organization or below) and confirm it. Name at least one of
/// `contact_ids` (contacts of the policy's company), `all_portal_contacts`
/// (true: every one of its contacts with portal access), `user_ids` and
/// `team_ids` (staff). People already asked are left as they are. Raises
/// `policy.attestation_requested`. Output: `{ asked }`, how many were
/// newly asked.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GrcRequestAttestation {
    pub policy_id: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contact_ids: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub all_portal_contacts: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_ids: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team_ids: Option<Value>,
}

/// A lead to capture (`core.lead.create`) at `org_id` (the run's
/// organization or below; default the run's): `company_name`, and
/// optionally `first_name`, `last_name`, `email`, `phone`, `source`,
/// `notes`, `owner_id`, `campaign_id` and `status` (`new`, the default, or
/// `working`). Raises `sales.lead.created`. Output: the lead.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LeadCreate {
    pub company_name: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub org_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_name: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_name: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phone: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub campaign_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<Value>,
}

/// Changes to a lead (`core.lead.update`), at the run's organization or
/// below: `company_name`, `first_name`, `last_name`, `email`, `phone`,
/// `source`, `notes`, `owner_id`, `campaign_id` and `status` (`new` or
/// `working`); what's left out stays as it is. A converted lead can't
/// change. Output: the lead.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LeadUpdate {
    pub lead_id: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub company_name: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_name: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_name: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phone: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub campaign_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<Value>,
}

/// An opportunity to open (`core.opportunity.create`) for the client
/// `org_id` (the run's organization or below; default the run's): a
/// `name`, and optionally `description`, `stage_id` (default the first
/// open stage), `amount` and `recurring` (monthly), `currency` (default
/// USD), `probability` (overrides the stage's), `close_date`
/// (`YYYY-MM-DD`), `forecast` (`pipeline`, `best_case`, `commit`,
/// `omitted`), `owner_id`, `contact_id`, `source` and `campaign_id`.
/// Output: the opportunity.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OpportunityCreate {
    pub name: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub org_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub amount: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recurring: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub currency: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub probability: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub close_date: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forecast: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contact_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub campaign_id: Option<Value>,
}

/// Changes to an opportunity (`core.opportunity.update`), at the run's
/// organization or below: `name`, `description`, `amount`, `recurring`,
/// `currency`, `probability`, `close_date`, `forecast`, `owner_id`,
/// `contact_id`, `source` and `campaign_id`; what's left out stays as it
/// is. Move it between stages with `core.opportunity.move`. Output: the
/// opportunity.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OpportunityUpdate {
    pub opportunity_id: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub amount: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recurring: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub currency: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub probability: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub close_date: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forecast: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contact_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub campaign_id: Option<Value>,
}

/// A stage to move an opportunity to (`core.opportunity.move`), at the
/// run's organization or below: `stage_id`, or `stage` (its name). A won
/// or lost stage closes it, optionally with a `reason_id` and
/// `reason_note`. Raises `sales.opportunity.stage_changed` (and `won` or
/// `lost`). Output: the opportunity.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OpportunityMove {
    pub opportunity_id: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason_note: Option<Value>,
}

/// A sales activity to add (`core.sales.activity.create`): `kind`
/// (`task`, `call`, `meeting` or `note`) and `subject`, on a `lead_id`,
/// `opportunity_id`, `quote_id` or `contact_id` at the run's organization
/// or below; optionally `body`, `owner_id`, `due_at`, `starts_at`,
/// `ends_at` (RFC 3339 times), `duration_minutes`, `outcome`, `location`
/// and `done` (true for a call or meeting that happened). A meeting over
/// one of its owner's ticket appointments is refused. Output: the
/// activity.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SalesActivityCreate {
    pub kind: Value,
    pub subject: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lead_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opportunity_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quote_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contact_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub due_at: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub starts_at: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ends_at: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_minutes: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub done: Option<Value>,
}

/// A quote to read (`core.quote.get`): `quote_id`, at the run's
/// organization or below. Output: the quote, with its `status`, lines and
/// totals.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QuoteGet {
    pub quote_id: Value,
}

/// A draft quote (`core.quote.create_draft`) for the client `org_id` (the
/// run's organization or below; default the opportunity's, else the
/// run's): a `title`, and optionally `opportunity_id`, `currency`,
/// `valid_until` (`YYYY-MM-DD`), `contact_id`, `owner_id`, `intro`,
/// `terms` and `lines` (each with `product_id`, or a `name`; `quantity`,
/// `unit_price`, `billing` (`one_time`, `monthly`, `quarterly`, `annual`),
/// `description`, `discount_pct`, `optional`…). People review and send it.
/// Raises `sales.quote.created`. Output: the quote.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QuoteCreateDraft {
    pub title: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub org_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opportunity_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub currency: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub valid_until: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contact_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub intro: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terms: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lines: Option<Value>,
}

/// What to follow up today (`core.sales.follow_ups`), in the run's
/// organization and below. Run daily, each comes up once: sent quotes
/// expiring in exactly `quotes_expiring_days` days (default 7), open
/// tasks that fell due in the last day (`overdue_tasks`, default true),
/// and open opportunities whose close date was yesterday (`past_close`,
/// default true). Output: `{ follow_ups: [...], total }`, each with a
/// `kind` (`quote_expiring`, `task_overdue`, `past_close`), `title`, `on`,
/// `link` and the owner as a `recipient`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SalesFollowUps {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quotes_expiring_days: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overdue_tasks: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub past_close: Option<Value>,
}

/// A storefront request to quote (`core.storefront.draft_quote`):
/// `request_id`, at the run's organization or below, once it's reached
/// sales (not waiting for approval, rejected or cancelled). Its lines
/// (products at their catalog price, the rest at the estimate) and
/// anything not listed become a draft quote for the request's opportunity
/// and requester. Output: the quote.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StorefrontDraftQuote {
    pub request_id: Value,
}

/// An invoice to send to accounting (`core.invoice.request_sync`):
/// `invoice_id`, an approved (or sent) invoice at the run's organization
/// or below. Raises `invoice.sync_requested` for the sync workflow, or
/// fails saying what to map first. For syncing on a condition instead of
/// on every approval. Output: its sync status.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InvoiceRequestSync {
    pub invoice_id: Value,
}

/// A draft invoice to submit for review (`core.invoice.submit_for_review`):
/// `invoice_id`, at the run's organization or below. Raises
/// `invoice.submitted_for_review` for the review workflow. Output: its
/// review status.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InvoiceSubmitForReview {
    pub invoice_id: Value,
}

/// A billing run (`core.billing.run`) for the provider `org_id` (the
/// run's organization or below; default the run's): draft invoices for
/// what's billable between `from` and `to` (`YYYY-MM-DD`; default the
/// start of this month to today), one per client and currency; only
/// `client_ids`' when given. Raises `invoice.created` for each and
/// `billing_run.completed`. Output: the run, with how many `invoices` it
/// made.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BillingRun {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub org_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_ids: Option<Value>,
}

/// An expense report to send to accounting (`core.expense.request_sync`):
/// `report_id`, an approved report at the run's organization or below. It
/// goes as a bill to the person: raises `expense_report.sync_requested`
/// for the sync workflow, or fails saying what to map first. Output: its
/// accounting status.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExpenseRequestSync {
    pub report_id: Value,
}

/// Card transactions to import (`core.expense.import_card_transactions`)
/// for the MSP `org_id` (the run's organization or below; default the
/// run's): `rows` (at most 5,000), each with `posted_on` (`YYYY-MM-DD`),
/// `description`, `amount`, and optionally `merchant`, `currency`,
/// `card_last4`, `external_id` (the bank's ID: a row imported before is
/// skipped) and `user_id` (whose card). Each is matched to an expense
/// where it clearly fits. Output: `{ imported, skipped, matched }`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExpenseImportCardTransactions {
    pub rows: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub org_id: Option<Value>,
}

/// A person whose team leads to find (`core.team.leads`): `user_id`.
/// Output: `{ leads, recipients, total }`: the active leads of their
/// teams (not them), as user ids and as `user:<id>` recipients for
/// `core.notify` or an approval. Empty when they have none: fall back as
/// you like (e.g. `role:admin`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TeamLeads {
    pub user_id: Value,
}

/// An agreement to read (`core.contract.get`): `agreement_id`, at the
/// run's organization or below. Output: the agreement, with its status,
/// term, allowances (`monthlyMinutes`, `blockMinutes`) and lines.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ContractGet {
    pub agreement_id: Value,
}

/// An agreement's usage (`core.contract.usage`): `agreement_id`, at the
/// run's organization or below, between `from` and `to` (`YYYY-MM-DD`;
/// default the start of this month to today); with `approved_only`,
/// only time on approved timesheets. Output: `{ entries, coveredMinutes,
/// billableMinutes, amount, currency, from, to }`, to compare with its
/// allowances (e.g. on a schedule, for block-hour alerts).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ContractUsage {
    pub agreement_id: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approved_only: Option<Value>,
}

/// Contacts to put on, or take off, a static marketing list
/// (`core.marketing.add_to_list`, `core.marketing.remove_from_list`):
/// `list_id`, at the run's organization or below, and `contact_ids` (one id
/// or a list), in the list's organizations. A dynamic list's contacts come
/// from its filter, so it's refused. Output: `{ added }` or `{ removed }`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MarketingListMembers {
    pub list_id: Value,
    pub contact_ids: Value,
}

/// A campaign to add (`core.campaign.create`) at the provider `org_id`
/// (the run's organization or below; default the run's, which must then
/// be a provider): `name`, and optionally `kind` (`email`, `event`,
/// `webinar`, `advertising`, `content`, `other`), `status` (`planned`,
/// `active`, `completed`, `cancelled`), `starts_on`, `ends_on`
/// (`YYYY-MM-DD`), `owner_id`, `description`, `budget`,
/// `expected_revenue` and `currency`. Output: the campaign.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CampaignCreate {
    pub name: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub org_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub starts_on: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ends_on: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_revenue: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub currency: Option<Value>,
}

/// A campaign's new status (`core.campaign.update_status`): `campaign_id`,
/// at the run's organization or below, and `status` (`planned`, `active`,
/// `completed`, `cancelled`). Raises `marketing.campaign.status_changed`
/// when it changes. Output: the campaign.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CampaignUpdateStatus {
    pub campaign_id: Value,
    pub status: Value,
}

/// A campaign email to schedule (`core.marketing.schedule_email`): a
/// draft's `email_id`, or a new one for `campaign_id` with `subject`,
/// `body` (Markdown; `{{ }}` is a workflow expression here, so for merge
/// fields write a draft in Marketing and give its `email_id`) and
/// optionally `statuses` (the member statuses that get it; default every
/// member still reachable).
/// Sent at `at` (RFC 3339; default now, at most a year ahead). Consent,
/// unsubscribes and suppressions apply as for any campaign email. Raises
/// `marketing.email.sent` when it's been sent. Output: the email.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MarketingScheduleEmail {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub campaign_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub statuses: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<Value>,
}

/// A campaign email's recipients (`core.marketing.email_recipients`):
/// `email_id`, at the run's organization or below; only those it was sent
/// to unless `sent_only` is false; with `opened` or `clicked` (true or
/// false), only those who did or didn't. Output: `{ total, contact_ids }`,
/// e.g. to follow up people who didn't open it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MarketingEmailRecipients {
    pub email_id: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opened: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clicked: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sent_only: Option<Value>,
}

/// Contacts to opt out of marketing (`core.marketing.opt_out`):
/// `contact_ids` (one id or a list, at most 1,000), at the run's
/// organization or below, with an optional `note`. Recorded with the
/// source `workflow`. There's no opt-in step: consent comes from the
/// person or from staff. Output: `{ opted_out, already }`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MarketingOptOut {
    pub contact_ids: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<Value>,
}

/// Vendors to find (`core.vendor.find`): those the run's organization can
/// see (at a provider, its directory; at a client, the vendors it uses),
/// by exact `name` (ignoring case) or `q` (name contains), optionally only
/// those `client_id` uses, and with `include_inactive`. Output: `{ vendor,
/// vendors }` (`vendor`: the first, or null).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VendorFind {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub q: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub include_inactive: Option<Value>,
}

/// A vendor to add or update (`core.vendor.upsert`): the run's provider
/// organization's vendor by `name` (ignoring case) gets what's given (what
/// you leave out stays as it is), or is added. Not from a client run: the
/// directory is the provider's. With `client_id` (a client below the run's
/// organization), marks it as using the vendor. Output: `{ vendor, created
/// }`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VendorUpsert {
    pub name: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_number: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phone: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub website: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<Value>,
    /// Three letters, e.g. `USD` (the default for a new vendor).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub currency: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payment_terms: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_id: Option<Value>,
}

/// A secret request to make (`core.secret_request.create`): asks the run's
/// organization (or `org_id` below it) to send a password or file through
/// a one-time link in the client portal. `message` is shown to them,
/// `label` only to staff; `contact_id` limits answering to that contact
/// signed in to the portal; `allow_file` lets them send a file;
/// `expires_in` is how long it waits (a duration, e.g. `72h`). Output: `{
/// id, url, expires_at }`: the link to send them, sealed in the run's
/// history. What they send never reaches the workflow: staff open it, or
/// save it to the vault, from the request.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SecretRequestCreate {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub org_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contact_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ticket_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allow_file: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_in: Option<Value>,
}

/// A Huxley Agent device to revoke or quarantine
/// (`core.agent.revoke_device`, `core.agent.quarantine_device`), at the
/// run's organization or below, with an optional `reason`. Its certificate
/// stops working on its next call. A quarantined device comes back only
/// when staff approve it; a revoked one must enrol again. No step approves
/// a device. Output: the device.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AgentDeviceAction {
    pub device_id: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<Value>,
}

/// An envelope whose signers to remind (`core.sign.remind`): emails the
/// current step's signers (or only `recipient_id`) their link again, as
/// Remind does; each is reminded at most once an hour. The envelope is at
/// the run's organization or below. Output: `{ reminded }`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SignRemind {
    pub envelope_id: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recipient_id: Option<Value>,
}

/// A story to make (`core.story.create`) at the run's organization (or
/// `org_id` below it): `title`, and optionally `description` (markdown),
/// `story_type` (`feature`, `bug` or `chore`), `state_id` (default: the
/// first not-started state), `epic_id`, `iteration_id`, `owner_ids`,
/// `label_ids`, `estimate` (points), `deadline` (YYYY-MM-DD) and
/// `billable`. Raises `story.created`. Output: the story.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StoryCreate {
    pub title: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub story_type: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub epic_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub iteration_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_ids: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label_ids: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub estimate: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deadline: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub billable: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub org_id: Option<Value>,
}

/// A story to read (`core.story.get`), by `story_id` or `number` (`42` or
/// `DEV-42`), at the run's organization or below. Output: the story.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StoryGet {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub story_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub number: Option<Value>,
}

/// Stories to find (`core.story.find`) at the run's organization or
/// below: by `search` (title words, or a number such as `DEV-42`),
/// `org_id`, `state_id`, `epic_id`, `iteration_id`, `owner_id`,
/// `label_id`, `story_type` and `archived`; at most `limit` (default 100,
/// at most 500). Output: `{ stories }`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StoryFind {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub search: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub org_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub epic_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub iteration_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub story_type: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archived: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<Value>,
}

/// A comment on a story (`core.story.comment`), at the run's organization
/// or below: `body` (markdown, up to 10,000 characters), optionally a
/// reply to `parent_id`, telling `mentions` (user ids). Raises
/// `story.commented`. Output: the comment.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StoryComment {
    pub story_id: Value,
    pub body: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mentions: Option<Value>,
}

/// A business review to change (`core.advisory.review.update`), at the
/// run's organization or below: what's given of `title`, `period_start`,
/// `period_end` (YYYY-MM-DD), `owner_id`, `due_on`, `meeting_at` (RFC
/// 3339), `location`, `summary`, `talking_points`, `notes` and `shared`
/// replaces the review's; the rest stays. Once delivered, only its notes
/// and sharing change. Output: the review.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AdvisoryReviewUpdate {
    pub review_id: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub period_start: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub period_end: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub due_on: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meeting_at: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub talking_points: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shared: Option<Value>,
}

/// An approved recommendation to turn into work
/// (`core.advisory.recommendation.convert`), at the run's organization or
/// below: `into` a `ticket`, a `project` (from `template_id`, starting
/// `start_on`, YYYY-MM-DD, default today) or an `opportunity`, with that
/// module on at the client. Output: `{ into, id, link }`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AdvisoryRecommendationConvert {
    pub recommendation_id: Value,
    pub into: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_on: Option<Value>,
}

/// A project to make (`core.project.create`) for a client company
/// (`org_id`, the run's organization or below; default the run's):
/// `name`, `start_on` (YYYY-MM-DD), and optionally `description`,
/// `manager_user_id`, `end_on`, `budget_hours`, `billing_method`,
/// `template_id` (its phases, milestones and task tickets),
/// `assignees` (a template task's key → a user id), `thresholds` and
/// `agreement_id`. Output: the project.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProjectCreate {
    pub name: Value,
    pub start_on: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub org_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manager_user_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_on: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget_hours: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub billing_method: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assignees: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thresholds: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agreement_id: Option<Value>,
}

/// A project (`core.project.get`) at the run's organization or below, by
/// `project_id`. Output: the project, with its budget burn, health,
/// progress, phases, milestones and tasks.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProjectRef {
    pub project_id: Value,
}

/// A project to change (`core.project.update`), at the run's organization
/// or below: what's given of `name`, `description`, `manager_user_id`,
/// `status` (`planned`, `active`, `on_hold`, `completed` or `cancelled`),
/// `end_on`, `budget_hours`, `billing_method`, `thresholds`,
/// `portal_visible`, `agreement_id`, `fee_amount`, `cost_budget` and
/// `qc_required` changes; the rest stays. Output: the project.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProjectUpdate {
    pub project_id: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manager_user_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_on: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget_hours: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub billing_method: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thresholds: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub portal_visible: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agreement_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fee_amount: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost_budget: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qc_required: Option<Value>,
}

/// A project milestone to mark (`core.project.milestone`): `milestone_id`,
/// or the `milestone`'s name, on `project_id` (at the run's organization
/// or below), reached, or not with `reached: false`. Reaching one raises
/// `project.milestone_reached`. Output: the project.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProjectMilestone {
    pub project_id: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub milestone_id: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub milestone: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reached: Option<Value>,
}

/// An email to send (`core.email`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EmailMessage {
    /// An address or a list of them (at most 20); each gets their own copy.
    /// Also `contact:<id>` (a contact at the run's organization or below)
    /// and `client_approvers` (the run's company's client approvers and
    /// client admins with portal access).
    pub to: Value,
    pub subject: String,
    /// The plain-text body.
    pub text: String,
    /// An HTML body, sent alongside the text. Not with `link`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub html: Option<String>,
    /// A button under the text: where it goes. An `https://` address, or a
    /// path (starting with `/`) in the client portal of the run's
    /// organization (its portal domain, else the instance's portal
    /// address). With it, the email has Huxley's simple layout.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    /// The button's label (default `Open`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub button: Option<String>,
    /// A first line, such as `Hello,` (with `link`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub greeting: Option<String>,
    /// A small last line, such as why they're getting it (with `link`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub footer: Option<String>,
}

/// An announcement (`core.announce`, ADR-135): shown to client contacts in
/// the portal (a banner until read or expired) and, optionally, to staff as
/// a notification. Clients are limited to the run's organization and those
/// below it where the portal is on; staff only from a workflow at the top
/// organization. Output: `{ announcement_id, staff_recipients,
/// client_recipients }`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Announcement {
    /// At most 200 characters.
    pub title: String,
    /// Markdown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    /// `info` (the default), `warning` or `critical` (critical ignores
    /// staff's notification preferences).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub severity: Option<String>,
    /// A path in the app the recipient uses (the portal for clients), or an
    /// `https://` address.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    /// Also email it.
    #[serde(default, skip_serializing_if = "is_false")]
    pub email: bool,
    /// When the portal banner stops showing: a timestamp.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<String>,
    /// When the portal banner stops showing: a duration from now, such as
    /// `3d`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_in: Option<String>,
    /// Client contacts: `all` (every client in the run's organization and
    /// below), or a client organization id or a list of them (with their
    /// sub-organizations).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clients: Option<Value>,
    /// Only the clients' client admins.
    #[serde(default, skip_serializing_if = "is_false")]
    pub admins_only: bool,
    /// Staff (only from a workflow at the top organization): `everyone`,
    /// or `user:<id>`, `team:<id>`, `role:<key>`, or a list of those.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub staff: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Notification {
    /// Who: `user:<id>`, `team:<id>`, `role:<key>`, `account_team:<role
    /// name>` (the client's account team in that role), `permission:<key>`
    /// (the active people who hold that permission at the run's
    /// organization), or a list of those.
    pub to: Value,
    /// Who to notify instead when `to` finds no one, e.g. `role:admin` for
    /// a client without an account manager. The same forms as `to`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback: Option<Value>,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// A link in the app.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// The kind of notification, for people's channel preferences:
    /// `workflow.notification` (the default), `ticket.assigned`,
    /// `ticket.replied` or `ticket.sla`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// People not to notify (user ids), e.g. whoever made the change.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exclude: Option<Value>,
}
