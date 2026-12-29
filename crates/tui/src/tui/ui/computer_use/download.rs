use super::*;
use crossterm::event::{KeyEvent, MouseEvent};
use ratatui::{buffer::Buffer, layout::Rect};

struct Download {
    pager: PagerView,
    task: tokio::task::JoinHandle<()>,
    completion: tokio::sync::oneshot::Receiver<ComputerUseAction>,
}

impl Drop for Download {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl ModalView for Download {
    fn kind(&self) -> ModalKind {
        ModalKind::Pager
    }
    fn handle_key(&mut self, key: KeyEvent) -> ViewAction {
        self.pager.handle_key(key)
    }
    fn handle_mouse(&mut self, event: MouseEvent) -> ViewAction {
        self.pager.handle_mouse(event)
    }
    fn render(&self, area: Rect, buf: &mut Buffer) {
        self.pager.render(area, buf)
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
    fn tick(&mut self) -> ViewAction {
        use tokio::sync::oneshot::error::TryRecvError;
        match self.completion.try_recv() {
            Ok(action) => ViewAction::EmitAndClose(ViewEvent::ComputerUseConfirmed(action)),
            Err(TryRecvError::Empty) => ViewAction::None,
            Err(TryRecvError::Closed) => ViewAction::Close,
        }
    }
}

pub(super) fn start(app: &mut App, network: NetworkPolicy, previous: Option<String>) {
    let mut pager = PagerView::from_text(
        TITLE,
        &app.tr(MessageId::PluginComputerUseChecking),
        width(app),
    );
    pager.set_locale(app.ui_locale);
    let (sender, completion) = tokio::sync::oneshot::channel();
    let locale = app.ui_locale;
    let task = tokio::spawn(async move {
        let download = match installer::prepare_latest(&network, DEFAULT_MAX_SIZE_BYTES).await {
            Ok(RemotePreviewOutcome::Ready(prepared)) => Ok(Arc::new(prepared)),
            Ok(
                RemotePreviewOutcome::NetworkDenied(host)
                | RemotePreviewOutcome::NeedsApproval(host),
            ) => Err(tr(locale, MessageId::PluginComputerUseBlocked).replace("{host}", &host)),
            Err(error) => Err(format!("{error:#}")),
        };
        let _ = sender.send(ComputerUseAction::Install { previous, download });
    });
    app.view_stack.push(Download {
        pager,
        task,
        completion,
    });
    app.needs_redraw = true;
}
