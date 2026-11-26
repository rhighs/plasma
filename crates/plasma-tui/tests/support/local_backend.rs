use plasma_protocol::client::{
    Backend, BoxFuture, CommandRequest, MessageListQuery, PromptRequest, SessionCreateRequest,
    SessionListQuery, SessionUpdate, SyntheticRequest,
};
use plasma_protocol::{
    AclpDraft, AclpInfo, AclpProbe, AgentInfo, AttemptStatus, CommandAttempt, CommandInfo,
    CompactionSettings, ConfigEntry, ContextBreakdown, Error, FileDiff, FileEntry, FormAnswer,
    FormInfo, InboxUser, InputReceipt, IntegrationInfo, InterruptResponse, LocationInfo,
    LocationList, LocationQuery, McpCandidate, McpConfig, McpDraft, McpImported, McpLogin,
    McpSaved, McpServer, MessagePage, ModelInfo, ModelRef, ModelSelection, ModelSelectionUpdate,
    OAuthAttempt, PermissionReply, PermissionRequest, ProviderInfo, ProviderPatch, Result,
    RetryResponse, ServerInfo, SessionInfo, SessionPage, SkillInfo, SkillSettings,
    SkillSettingsPatch, TaskInfo, ToolsInfo, VcsFileStatus, VcsInfo,
};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

#[derive(Debug)]
pub struct Call {
    pub operation: &'static str,
    pub params: Vec<String>,
    pub query: Vec<(String, String)>,
    pub body: Value,
}

#[derive(Default)]
struct State {
    calls: Vec<Call>,
    responses: VecDeque<Result<Value>>,
}

#[derive(Clone)]
pub struct RecordingBackend(Arc<Mutex<State>>);

impl RecordingBackend {
    pub fn new(
        responses: impl IntoIterator<Item = Result<Value>>,
    ) -> (plasma_protocol::Client, Self) {
        let backend = Self(Arc::new(Mutex::new(State {
            calls: Vec::new(),
            responses: responses.into_iter().collect(),
        })));
        (plasma_protocol::Client::new(backend.clone()), backend)
    }

    pub fn finish(self) -> Vec<Call> {
        let mut state = self.0.lock().unwrap_or_else(|error| error.into_inner());
        assert!(
            state.responses.is_empty(),
            "unused responses; calls: {:?}",
            state.calls
        );
        std::mem::take(&mut state.calls)
    }

    fn record_raw(
        &self,
        operation: &'static str,
        params: &[&str],
        query: Vec<(&'static str, String)>,
        body: Value,
    ) -> Result<Value> {
        let mut state = self.0.lock().unwrap_or_else(|error| error.into_inner());
        state.calls.push(Call {
            operation,
            params: params.iter().map(|v| (*v).to_owned()).collect(),
            query: query.into_iter().map(|(k, v)| (k.to_owned(), v)).collect(),
            body,
        });
        let response = state.responses.pop_front();
        assert!(response.is_some(), "unexpected operation: {operation}");
        response.unwrap_or(Ok(Value::Null))
    }

    fn record<T: DeserializeOwned + Send + 'static>(
        &self,
        operation: &'static str,
        params: &[&str],
        query: Vec<(&'static str, String)>,
        body: Value,
    ) -> BoxFuture<'static, Result<T>> {
        let res = self
            .record_raw(operation, params, query, body)
            .and_then(|mut v| {
                if let Some(data) = v.as_object_mut().and_then(|m| m.remove("data")) {
                    v = data;
                }
                serde_json::from_value(v).map_err(|e| Error::Malformed(e.to_string()))
            });
        Box::pin(async move { res })
    }

    fn record_page<T: DeserializeOwned + Send + 'static>(
        &self,
        operation: &'static str,
        params: &[&str],
        query: Vec<(&'static str, String)>,
        body: Value,
    ) -> BoxFuture<'static, Result<T>> {
        let res = self
            .record_raw(operation, params, query, body)
            .and_then(|v| serde_json::from_value(v).map_err(|e| Error::Malformed(e.to_string())));
        Box::pin(async move { res })
    }

    fn record_unit(
        &self,
        operation: &'static str,
        params: &[&str],
        query: Vec<(&'static str, String)>,
        body: Value,
    ) -> BoxFuture<'static, Result<()>> {
        let res = self.record_raw(operation, params, query, body).map(|_| ());
        Box::pin(async move { res })
    }
}

fn loc_q(location: Option<&LocationQuery>) -> Vec<(&'static str, String)> {
    location
        .and_then(LocationQuery::get)
        .map(|d| vec![("location[directory]", d.to_owned())])
        .unwrap_or_default()
}

impl Backend for RecordingBackend {
    fn server_info(&self) -> BoxFuture<'_, Result<ServerInfo>> {
        self.record_page("server.info", &[], vec![], Value::Null)
    }
    fn model_selection(&self) -> BoxFuture<'_, Result<ModelSelection>> {
        self.record_page("model.selection.get", &[], vec![], Value::Null)
    }
    fn select_model<'a>(
        &'a self,
        u: &'a ModelSelectionUpdate,
    ) -> BoxFuture<'a, Result<ModelSelection>> {
        self.record_page(
            "model.selection.set",
            &[],
            vec![],
            serde_json::to_value(u).unwrap_or(Value::Null),
        )
    }
    fn config<'a>(
        &'a self,
        l: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, Result<Vec<ConfigEntry>>> {
        self.record_page("config.get", &[], loc_q(l), Value::Null)
    }
    fn location<'a>(&'a self, l: Option<&'a LocationQuery>) -> BoxFuture<'a, Result<LocationInfo>> {
        self.record_page("location.get", &[], loc_q(l), Value::Null)
    }
    fn vcs<'a>(&'a self, l: Option<&'a LocationQuery>) -> BoxFuture<'a, Result<VcsInfo>> {
        self.record("vcs.get", &[], loc_q(l), Value::Null)
    }
    fn reload_location(&self) -> BoxFuture<'_, Result<()>> {
        self.record_unit("location.reload", &[], vec![], Value::Null)
    }
    fn sessions<'a>(&'a self, q: &'a SessionListQuery) -> BoxFuture<'a, Result<SessionPage>> {
        let mut query = Vec::new();
        if let Some(l) = q.limit {
            query.push(("limit", l.to_string()));
        }
        if let Some(o) = q.order {
            query.push(("order", o.as_str().to_owned()));
        }
        if q.archived {
            query.push(("archived", "true".into()));
        }
        if q.tree {
            query.push(("tree", "true".into()));
        }
        self.record_page("session.list", &[], query, Value::Null)
    }
    fn create_session<'a>(
        &'a self,
        r: &'a SessionCreateRequest,
    ) -> BoxFuture<'a, Result<SessionInfo>> {
        self.record(
            "session.create",
            &[],
            vec![],
            serde_json::to_value(r).unwrap_or(Value::Null),
        )
    }
    fn active_sessions(&self) -> BoxFuture<'_, Result<Vec<String>>> {
        let res = self
            .record_raw("session.active", &[], vec![], Value::Null)
            .and_then(|v| {
                let map: std::collections::BTreeMap<String, Value> =
                    serde_json::from_value(v.get("data").cloned().unwrap_or(v))
                        .map_err(|e| Error::Malformed(e.to_string()))?;
                Ok(map.into_keys().collect())
            });
        Box::pin(async move { res })
    }
    fn session<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<SessionInfo>> {
        self.record("session.get", &[id], vec![], Value::Null)
    }
    fn messages<'a>(
        &'a self,
        id: &'a str,
        q: &'a MessageListQuery,
    ) -> BoxFuture<'a, Result<MessagePage>> {
        let mut query = Vec::new();
        if let Some(l) = q.limit {
            query.push(("limit", l.to_string()));
        }
        if let Some(o) = q.order {
            query.push(("order", o.as_str().to_owned()));
        }
        if let Some(c) = &q.cursor {
            query.push(("cursor", c.clone()));
        }
        self.record_page("session.message.list", &[id], query, Value::Null)
    }
    fn prompt<'a>(&'a self, id: &'a str, r: &'a PromptRequest) -> BoxFuture<'a, Result<InboxUser>> {
        self.record(
            "session.prompt",
            &[id],
            vec![],
            serde_json::to_value(r).unwrap_or(Value::Null),
        )
    }
    fn command<'a>(&'a self, id: &'a str, r: &'a CommandRequest) -> BoxFuture<'a, Result<()>> {
        self.record_unit(
            "session.command",
            &[id],
            vec![],
            serde_json::to_value(r).unwrap_or(Value::Null),
        )
    }
    fn shell<'a>(&'a self, id: &'a str, cmd: &'a str) -> BoxFuture<'a, Result<()>> {
        self.record_unit("session.shell", &[id], vec![], json!({ "command": cmd }))
    }
    fn user_shell<'a>(&'a self, id: &'a str, cmd: &'a str, bg: bool) -> BoxFuture<'a, Result<()>> {
        let body = if bg {
            json!({ "backgroundCommand": cmd })
        } else {
            json!({ "command": cmd })
        };
        self.record_unit("session.shell", &[id], vec![], body)
    }
    fn switch_model<'a>(&'a self, id: &'a str, m: &'a ModelRef) -> BoxFuture<'a, Result<()>> {
        self.record_unit("session.switchModel", &[id], vec![], json!({ "model": m }))
    }
    fn input<'a>(
        &'a self,
        id: &'a str,
        rid: &'a str,
    ) -> BoxFuture<'a, Result<Option<InputReceipt>>> {
        self.record("session.input.get", &[id, rid], vec![], Value::Null)
    }
    fn interrupt<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<InterruptResponse>> {
        self.record_page("session.interrupt", &[id], vec![], Value::Null)
    }
    fn permissions<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<Vec<PermissionRequest>>> {
        self.record("session.permission.list", &[id], vec![], Value::Null)
    }
    fn reply_permission<'a>(
        &'a self,
        id: &'a str,
        rid: &'a str,
        reply: PermissionReply,
        message: Option<&'a str>,
    ) -> BoxFuture<'a, Result<()>> {
        self.record_unit(
            "session.permission.reply",
            &[id, rid],
            vec![],
            json!({ "decision": reply, "message": message }),
        )
    }
    fn forms<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<Vec<FormInfo>>> {
        self.record("session.form.list", &[id], vec![], Value::Null)
    }
    fn reply_form<'a>(
        &'a self,
        id: &'a str,
        fid: &'a str,
        answer: FormAnswer,
    ) -> BoxFuture<'a, Result<()>> {
        self.record_unit(
            "session.form.reply",
            &[id, fid],
            vec![],
            json!({ "answer": answer }),
        )
    }
    fn cancel_form<'a>(&'a self, id: &'a str, fid: &'a str) -> BoxFuture<'a, Result<()>> {
        self.record_unit("session.form.cancel", &[id, fid], vec![], Value::Null)
    }
    fn questions(&self) -> BoxFuture<'_, Result<Vec<FormInfo>>> {
        self.record("question.list", &[], vec![], Value::Null)
    }
    fn reply_question<'a>(&'a self, qid: &'a str, answer: FormAnswer) -> BoxFuture<'a, Result<()>> {
        self.record_unit(
            "question.reply",
            &[qid],
            vec![],
            json!({ "answer": answer }),
        )
    }
    fn cancel_question<'a>(&'a self, qid: &'a str) -> BoxFuture<'a, Result<()>> {
        self.record_unit("question.cancel", &[qid], vec![], Value::Null)
    }
    fn commands<'a>(
        &'a self,
        l: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, Result<Vec<CommandInfo>>> {
        self.record("command.list", &[], loc_q(l), Value::Null)
    }
    fn models<'a>(&'a self, l: Option<&'a LocationQuery>) -> BoxFuture<'a, Result<Vec<ModelInfo>>> {
        self.record("model.list", &[], loc_q(l), Value::Null)
    }
    fn aclp<'a>(&'a self, l: Option<&'a LocationQuery>) -> BoxFuture<'a, Result<Vec<AclpInfo>>> {
        self.record("aclp.server.list", &[], loc_q(l), Value::Null)
    }
    fn aclp_set<'a>(
        &'a self,
        n: &'a str,
        enabled: bool,
        l: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, Result<AclpInfo>> {
        self.record(
            if enabled {
                "aclp.server.enable"
            } else {
                "aclp.server.disable"
            },
            &[n],
            loc_q(l),
            Value::Null,
        )
    }
    fn aclp_test<'a>(
        &'a self,
        n: &'a str,
        l: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, Result<AclpProbe>> {
        self.record("aclp.server.test", &[n], loc_q(l), Value::Null)
    }
    fn aclp_add<'a>(
        &'a self,
        d: &'a AclpDraft,
        l: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, Result<AclpInfo>> {
        self.record(
            "aclp.server.add",
            &[],
            loc_q(l),
            serde_json::to_value(d).unwrap_or(Value::Null),
        )
    }
    fn aclp_remove<'a>(
        &'a self,
        n: &'a str,
        l: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, Result<()>> {
        self.record_unit("aclp.server.remove", &[n], loc_q(l), Value::Null)
    }
    fn mcp_config<'a>(
        &'a self,
        n: &'a str,
        l: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, Result<McpConfig>> {
        self.record("mcp.server.get", &[n], loc_q(l), Value::Null)
    }
    fn mcp_set<'a>(
        &'a self,
        n: &'a str,
        d: &'a McpDraft,
        l: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, Result<McpSaved>> {
        self.record(
            "mcp.server.set",
            &[n],
            loc_q(l),
            serde_json::to_value(d).unwrap_or(Value::Null),
        )
    }
    fn mcp_remove<'a>(
        &'a self,
        n: &'a str,
        l: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, Result<()>> {
        self.record_unit("mcp.server.remove", &[n], loc_q(l), Value::Null)
    }
    fn mcp_login<'a>(
        &'a self,
        n: &'a str,
        l: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, Result<McpLogin>> {
        self.record("mcp.server.login", &[n], loc_q(l), Value::Null)
    }
    fn mcp_logout<'a>(
        &'a self,
        n: &'a str,
        l: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, Result<()>> {
        self.record_unit("mcp.server.logout", &[n], loc_q(l), Value::Null)
    }
    fn mcp_candidates<'a>(
        &'a self,
        l: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, Result<Vec<McpCandidate>>> {
        self.record("mcp.import.list", &[], loc_q(l), Value::Null)
    }
    fn mcp_import<'a>(
        &'a self,
        ids: &'a [String],
        l: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, Result<Vec<McpImported>>> {
        self.record("mcp.import.run", &[], loc_q(l), json!({ "ids": ids }))
    }
    fn agents<'a>(&'a self, l: Option<&'a LocationQuery>) -> BoxFuture<'a, Result<Vec<AgentInfo>>> {
        self.record("agent.list", &[], loc_q(l), Value::Null)
    }
    fn tasks<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<Vec<TaskInfo>>> {
        self.record("task.list", &[id], vec![], Value::Null)
    }
    fn task<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<TaskInfo>> {
        self.record("task.get", &[id], vec![], Value::Null)
    }
    fn cancel_task<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<TaskInfo>> {
        self.record("task.cancel", &[id], vec![], Value::Null)
    }
    fn restart_task<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<TaskInfo>> {
        self.record("task.restart", &[id], vec![], Value::Null)
    }
    fn find_files<'a>(
        &'a self,
        q: &'a str,
        limit: u32,
        l: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, Result<LocationList<FileEntry>>> {
        let mut query = loc_q(l);
        query.push(("query", q.to_owned()));
        query.push(("limit", limit.to_string()));
        self.record_page("fs.find", &[], query, Value::Null)
    }
    fn vcs_status<'a>(
        &'a self,
        l: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, Result<Vec<VcsFileStatus>>> {
        self.record("vcs.status", &[], loc_q(l), Value::Null)
    }
    fn update_session<'a>(
        &'a self,
        id: &'a str,
        u: &'a SessionUpdate,
    ) -> BoxFuture<'a, Result<()>> {
        self.record_unit(
            "session.update",
            &[id],
            vec![],
            serde_json::to_value(u).unwrap_or(Value::Null),
        )
    }
    fn move_session<'a>(&'a self, id: &'a str, d: &'a str) -> BoxFuture<'a, Result<()>> {
        self.record_unit("session.move", &[id], vec![], json!({ "directory": d }))
    }
    fn synthetic<'a>(&'a self, id: &'a str, r: &'a SyntheticRequest) -> BoxFuture<'a, Result<()>> {
        self.record_unit(
            "session.synthetic",
            &[id],
            vec![],
            serde_json::to_value(r).unwrap_or(Value::Null),
        )
    }
    fn compact<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<()>> {
        self.record_unit("session.compact", &[id], vec![], Value::Null)
    }
    fn retry<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<RetryResponse>> {
        self.record_page("session.retry", &[id], vec![], Value::Null)
    }
    fn cancel_inbox<'a>(&'a self, id: &'a str, iid: &'a str) -> BoxFuture<'a, Result<()>> {
        self.record_unit("session.inbox.cancel", &[id, iid], vec![], Value::Null)
    }
    fn wait_idle<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<()>> {
        self.record_unit("experimental.session.wait", &[id], vec![], Value::Null)
    }
    fn skills<'a>(&'a self, l: Option<&'a LocationQuery>) -> BoxFuture<'a, Result<Vec<SkillInfo>>> {
        self.record("skill.list", &[], loc_q(l), Value::Null)
    }
    fn skill_settings(&self) -> BoxFuture<'_, Result<SkillSettings>> {
        self.record("skill.settings.get", &[], vec![], Value::Null)
    }
    fn set_skill_settings<'a>(
        &'a self,
        p: &'a SkillSettingsPatch,
    ) -> BoxFuture<'a, Result<SkillSettings>> {
        self.record(
            "skill.settings.set",
            &[],
            vec![],
            serde_json::to_value(p).unwrap_or(Value::Null),
        )
    }
    fn set_compaction_at(&self, at: u8) -> BoxFuture<'_, Result<CompactionSettings>> {
        self.record("compaction.settings.set", &[], vec![], json!({ "at": at }))
    }
    fn mcp_servers<'a>(
        &'a self,
        l: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, Result<Vec<McpServer>>> {
        self.record("mcp.list", &[], loc_q(l), Value::Null)
    }
    fn mcp_connect<'a>(
        &'a self,
        l: Option<&'a LocationQuery>,
        s: &'a str,
        connect: bool,
    ) -> BoxFuture<'a, Result<()>> {
        self.record_unit(
            if connect {
                "experimental.mcp.connect"
            } else {
                "experimental.mcp.disconnect"
            },
            &[s],
            loc_q(l),
            Value::Null,
        )
    }
    fn integrations<'a>(
        &'a self,
        l: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, Result<Vec<IntegrationInfo>>> {
        self.record("integration.list", &[], loc_q(l), Value::Null)
    }
    fn connect_key<'a>(
        &'a self,
        l: Option<&'a LocationQuery>,
        i: &'a str,
        k: &'a str,
    ) -> BoxFuture<'a, Result<()>> {
        self.record_unit(
            "integration.connect.key",
            &[i],
            loc_q(l),
            json!({ "key": k }),
        )
    }
    fn providers<'a>(
        &'a self,
        l: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, Result<Vec<ProviderInfo>>> {
        self.record("provider.list", &[], loc_q(l), Value::Null)
    }
    fn provider<'a>(
        &'a self,
        l: Option<&'a LocationQuery>,
        p: &'a str,
    ) -> BoxFuture<'a, Result<ProviderInfo>> {
        self.record("provider.get", &[p], loc_q(l), Value::Null)
    }
    fn create_provider<'a>(
        &'a self,
        l: Option<&'a LocationQuery>,
        p: &'a str,
        b: &'a ProviderPatch,
    ) -> BoxFuture<'a, Result<ProviderInfo>> {
        self.record(
            "provider.create",
            &[p],
            loc_q(l),
            serde_json::to_value(b).unwrap_or(Value::Null),
        )
    }
    fn update_provider<'a>(
        &'a self,
        l: Option<&'a LocationQuery>,
        p: &'a str,
        b: &'a ProviderPatch,
    ) -> BoxFuture<'a, Result<ProviderInfo>> {
        self.record(
            "provider.update",
            &[p],
            loc_q(l),
            serde_json::to_value(b).unwrap_or(Value::Null),
        )
    }
    fn delete_provider<'a>(
        &'a self,
        l: Option<&'a LocationQuery>,
        p: &'a str,
    ) -> BoxFuture<'a, Result<()>> {
        self.record_unit("provider.delete", &[p], loc_q(l), Value::Null)
    }
    fn connect_custom<'a>(
        &'a self,
        l: Option<&'a LocationQuery>,
        i: &'a str,
        u: &'a str,
        k: Option<&'a str>,
    ) -> BoxFuture<'a, Result<()>> {
        self.record_unit(
            "integration.custom.connect",
            &[i],
            loc_q(l),
            json!({ "baseURL": u, "key": k }),
        )
    }
    fn connect_oauth<'a>(
        &'a self,
        l: Option<&'a LocationQuery>,
        i: &'a str,
        m: &'a str,
    ) -> BoxFuture<'a, Result<OAuthAttempt>> {
        self.record(
            "integration.oauth.connect",
            &[i],
            loc_q(l),
            json!({ "methodID": m }),
        )
    }
    fn oauth_status<'a>(
        &'a self,
        l: Option<&'a LocationQuery>,
        i: &'a str,
        a: &'a str,
    ) -> BoxFuture<'a, Result<AttemptStatus>> {
        self.record("integration.oauth.status", &[i, a], loc_q(l), Value::Null)
    }
    fn complete_oauth<'a>(
        &'a self,
        l: Option<&'a LocationQuery>,
        i: &'a str,
        a: &'a str,
        c: Option<&'a str>,
    ) -> BoxFuture<'a, Result<()>> {
        self.record_unit(
            "integration.oauth.complete",
            &[i, a],
            loc_q(l),
            json!({ "code": c }),
        )
    }
    fn connect_command<'a>(
        &'a self,
        l: Option<&'a LocationQuery>,
        i: &'a str,
        m: &'a str,
    ) -> BoxFuture<'a, Result<CommandAttempt>> {
        self.record(
            "integration.command.connect",
            &[i],
            loc_q(l),
            json!({ "methodID": m }),
        )
    }
    fn command_status<'a>(
        &'a self,
        l: Option<&'a LocationQuery>,
        i: &'a str,
        a: &'a str,
    ) -> BoxFuture<'a, Result<AttemptStatus>> {
        self.record("integration.command.status", &[i, a], loc_q(l), Value::Null)
    }
    fn context_breakdown<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<ContextBreakdown>> {
        self.record("session.contextBreakdown", &[id], vec![], Value::Null)
    }
    fn session_tools<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<ToolsInfo>> {
        self.record("session.tools", &[id], vec![], Value::Null)
    }
    fn session_diff<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<Vec<FileDiff>>> {
        self.record("session.diff", &[id], vec![], Value::Null)
    }
}
