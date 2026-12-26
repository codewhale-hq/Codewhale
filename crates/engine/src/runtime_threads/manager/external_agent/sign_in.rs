use super::*;
use crate::external_agents::sign_in::AgentSignInOffer;
use crate::fleet::agents::{ExecutorUnavailable, record_sign_in};

const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(10 * 60);
static RUNNING: std::sync::LazyLock<parking_lot::Mutex<HashSet<String>>> =
    std::sync::LazyLock::new(Default::default);

struct RunningSignIn(String);

impl RunningSignIn {
    fn claim(agent_id: &str) -> Option<Self> {
        RUNNING
            .lock()
            .insert(agent_id.to_string())
            .then(|| Self(agent_id.to_string()))
    }
}

impl Drop for RunningSignIn {
    fn drop(&mut self) {
        RUNNING.lock().remove(&self.0);
    }
}

impl RuntimeThreadManager {
    pub async fn external_agent_sign_in_offer(
        &self,
        agent_id: &str,
        transport: Option<&str>,
        terminal: bool,
    ) -> Result<AgentSignInOffer> {
        let mut offer = self.sign_in_target(agent_id, transport).await?;
        let Some(launch) = offer.launch.clone() else {
            return Ok(offer);
        };
        let cwd = offer.cwd.clone();
        let abandoned = self.cancel_token.child_token();
        let _abandon = abandoned.clone().drop_guard();
        let permit = tokio::select! {
            permit = Arc::clone(&OPTIONS_PROBES).acquire_owned() => permit?,
            () = abandoned.cancelled() => bail!("Runtime is shutting down; execution admission is closed"),
        };
        offer.methods = tokio::task::spawn_blocking(move || -> Result<_> {
            let _permit = permit;
            let (_process, _client, identity) = connect(&cwd, &launch, terminal, abandoned)
                .map_err(|error| anyhow!("{}: {error}", launch.agent_name))?;
            Ok(identity.sign_in_methods)
        })
        .await
        .context("external agent sign-in worker failed")??;
        if !terminal {
            offer.methods.retain(|method| !method.needs_terminal());
        }
        Ok(offer)
    }

    pub async fn sign_in_external_agent(
        &self,
        agent_id: &str,
        transport: Option<&str>,
        method_id: &str,
        cancel: CancellationToken,
    ) -> Result<()> {
        self.sign_in_external_agent_within(agent_id, transport, method_id, cancel, SIGN_IN_TIMEOUT)
            .await
    }

    pub(crate) async fn sign_in_external_agent_within(
        &self,
        agent_id: &str,
        transport: Option<&str>,
        method_id: &str,
        cancel: CancellationToken,
        timeout: Duration,
    ) -> Result<()> {
        let target = self.sign_in_target(agent_id, transport).await?;
        let Some(launch) = target.launch else {
            return Err(not_offered(&target.agent_name));
        };
        let running = RunningSignIn::claim(agent_id).ok_or_else(|| {
            refuse(
                ExecutorUnavailable::SIGN_IN_RUNNING,
                format!(
                    "{} is already signing in. Finish or cancel that first.",
                    target.agent_name
                ),
            )
        })?;
        let abandoned = self.cancel_token.child_token();
        let _abandon = abandoned.clone().drop_guard();
        let stop = abandoned.clone();
        let method_id = method_id.to_string();
        let mut worker = tokio::task::spawn_blocking(move || {
            let _running = running;
            sign_in_blocking(&target.cwd, &launch, &method_id, timeout, abandoned)
        });
        tokio::select! {
            finished = &mut worker => finished,
            () = cancel.cancelled() => {
                stop.cancel();
                worker.await
            }
        }
        .context("external agent sign-in worker failed")?
    }

    async fn sign_in_target(
        &self,
        agent_id: &str,
        transport: Option<&str>,
    ) -> Result<AgentSignInOffer> {
        self.ensure_accepting_execution()?;
        let (agent_name, login) = crate::fleet::agents::agent_meta(agent_id).ok_or_else(|| {
            refuse(
                ExecutorUnavailable::UNKNOWN_AGENT,
                format!("No external agent is named `{agent_id}`."),
            )
        })?;
        let launch = match transport {
            Some(_) => crate::fleet::agents::launch_with_transport(agent_id, transport).await?,
            None => crate::fleet::agents::launch(agent_id).await?,
        };
        let cwd = self
            .session_store_binding()
            .data_dir
            .join("external-agents");
        tokio::fs::create_dir_all(&cwd)
            .await
            .context("creating the external agent log directory failed")?;
        Ok(AgentSignInOffer {
            agent_id: agent_id.to_string(),
            agent_name,
            login,
            methods: Vec::new(),
            launch: (launch.transport == ExternalAgentTransport::Acp).then_some(launch),
            cwd,
        })
    }
}

fn connect(
    cwd: &Path,
    launch: &ExternalAgentLaunch,
    terminal: bool,
    abandoned: CancellationToken,
) -> Result<(AgentProcess, AcpClient, AgentIdentity)> {
    let worker_id = format!("acp-sign-in-{}", runtime_record_id("probe"));
    let (process, mut client) = AgentProcess::spawn_with(cwd, worker_id, cwd, launch, true)?;
    client.abort_requests_on(Some(abandoned));
    let identity = client.initialize_for_sign_in(terminal, SETUP_TIMEOUT)?;
    Ok((process, client, identity))
}

fn sign_in_blocking(
    cwd: &Path,
    launch: &ExternalAgentLaunch,
    method_id: &str,
    timeout: Duration,
    abandoned: CancellationToken,
) -> Result<()> {
    let agent = launch.agent_name.as_str();
    let (process, mut client, identity) =
        connect(cwd, launch, false, abandoned).map_err(|error| sign_in_failure(agent, &error))?;
    if !identity
        .sign_in_methods
        .iter()
        .any(|method| method.id == method_id && !method.needs_terminal())
    {
        return Err(not_offered(agent));
    }
    client
        .authenticate(method_id, timeout)
        .map_err(|error| sign_in_failure(agent, &error.into()))?;
    drop(client);
    process.finish();
    record_sign_in(&launch.agent_id, true);
    Ok(())
}

fn not_offered(agent: &str) -> anyhow::Error {
    refuse(
        ExecutorUnavailable::SIGN_IN_METHOD_NOT_OFFERED,
        format!("{agent} does not offer that sign-in here."),
    )
}

fn sign_in_failure(agent: &str, error: &anyhow::Error) -> anyhow::Error {
    let acp = error.downcast_ref::<AcpError>();
    if acp.is_some_and(AcpError::is_cancelled) {
        return refuse(
            ExecutorUnavailable::SIGN_IN_CANCELLED,
            format!("{agent} sign-in was cancelled."),
        );
    }
    if acp.is_some_and(AcpError::is_timeout) {
        return refuse(
            ExecutorUnavailable::SIGN_IN_TIMED_OUT,
            format!("{agent} sign-in timed out. Try again when you are ready to finish it."),
        );
    }
    let reason = label(Some(&Value::String(error.to_string())), "no reason given");
    refuse(
        ExecutorUnavailable::SIGN_IN_FAILED,
        format!("{agent} could not sign in: {reason}"),
    )
}
