use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use codewhale_account_cli::{
    AccountClient, CloudAnswer, CloudModelChoice, CloudPower, CloudRefusal, CloudRefusalReason,
    CloudSession, CloudSessionInfo, CloudStart, CloudStartCancel, CloudStartRequest,
    CloudStartState, CloudStartStep, cloud_provider_secrets,
};
use codewhale_config::ConfigStore;

use crate::tui::account_login::{ACCOUNT_SIGN_IN_ENABLED, AccountLoginView};
use crate::tui::app::App;
use crate::tui::thread_session::ThreadSource;

const CANCEL_CHECK: Duration = Duration::from_millis(100);

pub enum CloudLaunch {
    Session(Box<CloudSession>),
    Task {
        task: Option<String>,
        model: CloudModelChoice,
    },
}

pub(crate) enum StartUpdate {
    At(CloudStartState),
    Step(CloudStartStep),
    Opened(CloudSessionInfo, Box<dyn ThreadSource>),
    NotOpened,
}

#[derive(Debug)]
pub(crate) enum StartCommand {
    Answer(CloudAnswer),
    Retry,
}

pub(crate) struct StartRun {
    pub updates: Receiver<StartUpdate>,
    pub commands: Sender<StartCommand>,
    pub cancel: Box<dyn Fn() -> bool + Send>,
}

impl Drop for StartRun {
    fn drop(&mut self) {
        (self.cancel)();
    }
}

pub(crate) trait ThreadLauncher: Send {
    fn begin(&self, request: CloudStartRequest, open: bool) -> StartRun;
    fn sign_in(&self, app: &mut App) -> bool;
}

#[derive(Default)]
struct Cancel {
    stopped: AtomicBool,
    start: OnceLock<CloudStartCancel>,
}

impl Cancel {
    fn cancel(&self) -> bool {
        self.stopped.store(true, Ordering::SeqCst);
        self.start.get().is_none_or(CloudStartCancel::cancel)
    }

    fn arm(&self, start: CloudStartCancel) {
        let start = self.start.get_or_init(|| start);
        if self.stopped.load(Ordering::SeqCst) {
            start.cancel();
        }
    }

    fn wait(&self, limit: Duration) {
        let until = Instant::now() + limit;
        while !self.stopped.load(Ordering::SeqCst) {
            let Some(left) = until.checked_duration_since(Instant::now()) else {
                return;
            };
            std::thread::sleep(left.min(CANCEL_CHECK));
        }
    }
}

pub(crate) struct CloudLauncher {
    pub profile: Option<String>,
    pub config_path: Option<PathBuf>,
}

impl ThreadLauncher for CloudLauncher {
    fn begin(&self, request: CloudStartRequest, open: bool) -> StartRun {
        let (updates, received) = mpsc::channel();
        let (commands, answers) = mpsc::channel();
        let cancel = Arc::new(Cancel::default());
        let worker = Worker {
            profile: self.profile.clone(),
            config_path: self.config_path.clone(),
            open,
            updates,
            answers,
            cancel: cancel.clone(),
        };
        if let Err(error) = std::thread::Builder::new()
            .name("cw-cloud-start".into())
            .spawn(move || {
                let _ = worker.run(request);
            })
        {
            tracing::warn!(%error, "cloud start thread did not start");
        }
        StartRun {
            updates: received,
            commands,
            cancel: Box::new(move || cancel.cancel()),
        }
    }

    fn sign_in(&self, app: &mut App) -> bool {
        if ACCOUNT_SIGN_IN_ENABLED {
            app.view_stack.push(AccountLoginView::new(
                self.profile.clone(),
                false,
                app.ui_locale,
            ));
        }
        ACCOUNT_SIGN_IN_ENABLED
    }
}

pub(crate) fn unreachable(task: String) -> CloudRefusal {
    CloudRefusal {
        reason: CloudRefusalReason::Unreachable,
        pending_create: None,
        task,
        computer: None,
        power: CloudPower::Asleep,
        thread_id: None,
        may_have_sent: false,
        code: None,
    }
}

struct Worker {
    profile: Option<String>,
    config_path: Option<PathBuf>,
    open: bool,
    updates: Sender<StartUpdate>,
    answers: Receiver<StartCommand>,
    cancel: Arc<Cancel>,
}

impl Worker {
    fn run(self, request: CloudStartRequest) -> Option<()> {
        let prepared = AccountClient::new(self.profile.as_deref(), None)
            .and_then(|account| Ok((account, ConfigStore::load(self.config_path.clone())?)));
        let Ok((account, config)) = prepared else {
            let refusal = unreachable(request.task);
            return self.send(StartUpdate::Step(CloudStartStep::Refused(refusal)));
        };
        let mut start =
            CloudStart::new(account.clone(), &config, &cloud_provider_secrets(), request);
        self.cancel.arm(start.cancel_handle());
        loop {
            let step = start.advance();
            self.send(StartUpdate::At(start.state()))?;
            self.send(StartUpdate::Step(step.clone()))?;
            match step {
                CloudStartStep::Progress(_) => {}
                CloudStartStep::Wait { after, .. } => self.cancel.wait(after),
                CloudStartStep::AskRegion(_)
                | CloudStartStep::AskLostWork(_)
                | CloudStartStep::AskKey(_) => {
                    if let StartCommand::Answer(answer) = self.answers.recv().ok()? {
                        let _ = start.answer(answer);
                    }
                }
                CloudStartStep::Refused(refusal) => {
                    if let Some(id) = refusal.thread_id.filter(|_| refusal.may_have_sent) {
                        self.show(&account, &id)?;
                    }
                    while !matches!(self.answers.recv().ok()?, StartCommand::Retry) {}
                }
                CloudStartStep::Sent(sent) => return self.show(&account, &sent.thread_id),
                CloudStartStep::Cancelled(_) => return Some(()),
            }
        }
    }

    fn show(&self, account: &AccountClient, thread: &str) -> Option<()> {
        if !self.open {
            return Some(());
        }
        self.send(match account.open_cloud_session(thread) {
            Ok(session) => StartUpdate::Opened(session.info.clone(), Box::new(session)),
            Err(_) => StartUpdate::NotOpened,
        })
    }

    fn send(&self, update: StartUpdate) -> Option<()> {
        self.updates.send(update).ok()
    }
}
