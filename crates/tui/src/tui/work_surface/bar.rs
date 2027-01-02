use super::model::{DockTabHitbox, DockTabTarget, RailPanel, WorkSurfacePlacement};
use super::{facts, interaction, render};
use crate::tui::app::App;
use crate::tui::tideline::{
    InspectDetail, InteractionAction, InteractionFocus, InteractionTarget, InteractionTargetId,
};
use crate::tui::underwater::LaunchAction;
use codewhale_localization::MessageId;
use codewhale_ratatui::{
    Bar, BarFact, BarLayout, BarOutcome, BarPreview, BarSize, BarState, BarTab, BarTarget,
    BarWords, Light, LightField, LogoShow, Paint, State, Theme, WorkbarPlacement,
};
use std::time::{Duration, Instant};

use crossterm::event::{
    KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::{
    Frame,
    layout::{Position, Rect},
};
use unicode_width::UnicodeWidthStr;

#[derive(Clone, Debug, Default)]
pub(super) struct SessionBar {
    state: BarState,
    drawn: Option<Drawn>,
    pressed: Option<Press>,
    readings: Vec<(String, Option<Instant>)>,
}

#[derive(Clone, Debug)]
struct Press {
    target: BarTarget,
    area: Rect,
    tab: Option<String>,
}

const FRESH: Duration = Duration::from_millis(1_100);
const DUSK: f32 = 0.34;

impl SessionBar {
    pub(super) fn dragging(&self) -> bool {
        self.pressed.is_some() || self.state.carrying().is_some()
    }

    fn read(&mut self, facts: &[BarFact<'static>], animates: bool) {
        let first = self.readings.len() != facts.len();
        let was = std::mem::take(&mut self.readings);
        self.readings = facts
            .iter()
            .enumerate()
            .map(|(index, fact)| {
                let now: String = fact.parts.iter().map(|part| part.0.as_ref()).collect();
                let (old, since) = was.get(index).cloned().unwrap_or_default();
                let since = if !first && animates && old != now && !now.is_empty() {
                    Some(Instant::now())
                } else {
                    since.filter(|since| since.elapsed() < FRESH)
                };
                (now, since)
            })
            .collect();
    }

    fn fresh(&self, index: usize) -> Option<f32> {
        let since = self.readings.get(index)?.1?.elapsed();
        (since < FRESH).then(|| 1.0 - since.as_secs_f32() / FRESH.as_secs_f32())
    }
}

#[derive(Clone, Debug)]
struct Drawn {
    frame: Rect,
    tabs: Vec<BarTab<'static>>,
    facts: Vec<BarFact<'static>>,
    open: Option<usize>,
    open_rows: u16,
    words: BarWords,
    theme: Theme,
    show: LogoShow,
    whale: Option<codewhale_ratatui::Picture<'static>>,
    compact: bool,
    beyond: usize,
}

impl Drawn {
    fn widget(&self, state: BarState) -> Bar<'_> {
        let bar = Bar::new(&self.tabs, &self.facts)
            .state(&state)
            .open_fact(self.open)
            .selected(Some(0))
            .open_rows(self.open_rows)
            .show(self.show)
            .compact(self.compact)
            .strip_brand(false)
            .beyond(self.beyond)
            .words(&self.words);
        match self.whale {
            Some(whale) => bar.whale(whale),
            None => bar,
        }
    }
}

impl From<WorkSurfacePlacement> for WorkbarPlacement {
    fn from(edge: WorkSurfacePlacement) -> Self {
        match edge {
            WorkSurfacePlacement::Top => Self::Top,
            WorkSurfacePlacement::Bottom => Self::Bottom,
            WorkSurfacePlacement::Left => Self::Left,
            WorkSurfacePlacement::Right => Self::Right,
            WorkSurfacePlacement::Off => Self::Off,
        }
    }
}

impl From<WorkbarPlacement> for WorkSurfacePlacement {
    fn from(edge: WorkbarPlacement) -> Self {
        match edge {
            WorkbarPlacement::Top => Self::Top,
            WorkbarPlacement::Bottom => Self::Bottom,
            WorkbarPlacement::Left => Self::Left,
            WorkbarPlacement::Right => Self::Right,
            WorkbarPlacement::Off => Self::Off,
        }
    }
}

fn tabs(app: &App) -> Vec<BarTab<'static>> {
    let title = app
        .cloud_thread
        .as_ref()
        .map(|thread| thread.title().to_owned())
        .or_else(|| app.session_title.clone())
        .filter(|title| {
            let title = title.trim();
            !title.is_empty()
                && title != codewhale_engine::session_manager::DEFAULT_SESSION_TITLE
                && title != app.tr(MessageId::SessionsNewSessionTitle)
        })
        .unwrap_or_else(|| app.tr(MessageId::OneSeaNewConversation).into_owned());
    let active = app.current_session_id.clone().unwrap_or_default();
    let mut tab = BarTab::new(active, title);
    if matches!(
        crate::tui::underwater::ShellPhase::from_app(app),
        crate::tui::underwater::ShellPhase::Approval | crate::tui::underwater::ShellPhase::Waiting
    ) {
        tab = tab.state(State::NeedsYou);
    } else if app.is_loading {
        tab = tab.state(State::Working);
    }
    let mut tabs = vec![tab];
    if app.cloud_thread.is_none() && !app.launch.visible && app.launch.workspace == app.workspace {
        tabs.extend(
            app.launch
                .recent
                .iter()
                .filter(|item| Some(&item.id) != app.current_session_id.as_ref())
                .map(|item| BarTab::new(item.id.clone(), item.title.clone())),
        );
    }
    tabs
}

pub(crate) fn modal_room(app: &App, frame: Rect) -> Rect {
    let bar = &app.work_surface.bar;
    bar.drawn.as_ref().map_or(frame, |drawn| {
        drawn
            .widget(bar.state)
            .layout(drawn.frame)
            .content
            .intersection(frame)
    })
}

pub(crate) fn bar_shows_wordmark(app: &App) -> bool {
    let session = &app.work_surface.bar;
    session
        .drawn
        .as_ref()
        .is_some_and(|drawn| drawn.widget(session.state).layout(drawn.frame).brand.width > 2)
}

pub(crate) fn bar_glows(app: &App) -> bool {
    app.work_surface
        .bar
        .readings
        .iter()
        .any(|(_, since)| since.is_some_and(|since| since.elapsed() < FRESH))
}

pub(crate) fn bar_visible(app: &App) -> bool {
    app.work_surface.bar.drawn.is_some()
}

pub(crate) fn prepare_bar(
    app: &mut App,
    frame: Rect,
    hidden: bool,
    budget: u16,
    theme: Theme,
) -> BarLayout {
    let edge = if hidden {
        WorkbarPlacement::Off
    } else {
        app.work_surface.placement.into()
    };
    let mut state = app.work_surface.bar.state;
    if app
        .work_surface
        .bar
        .drawn
        .as_ref()
        .is_some_and(|d| d.frame != frame)
        || !app.view_stack.is_empty()
        || state.place != edge
    {
        state.cancel();
        state.hovered = None;
        app.work_surface.bar.pressed = None;
    }
    state.place = edge;
    if app
        .work_surface
        .bar
        .pressed
        .as_ref()
        .is_none_or(|press| press.target != BarTarget::Edge)
    {
        state.size = if app.work_surface.explicit_view {
            BarSize::Open
        } else {
            BarSize::Line
        };
        state.side_width = app.work_surface.side_width;
    }
    let open = if state.size == BarSize::Open {
        RailPanel::ORDER
            .iter()
            .position(|p| *p == app.work_surface.panel)
    } else {
        None
    };
    let open_rows = app
        .work_surface
        .top_height
        .min(budget)
        .saturating_sub(2)
        .max(1);
    let compact = app.work_surface.compact;
    let preliminary = Bar::new(&[], &[])
        .state(&state)
        .compact(compact)
        .strip_brand(false)
        .open_rows(open_rows)
        .open_fact(open)
        .layout(frame);
    app.work_surface.effective_placement = preliminary.place.into();
    if preliminary.bar.is_empty() {
        app.work_surface.bar = SessionBar::default();
        render::collapse_strip(app);
        return preliminary;
    }
    let mut facts = facts::facts(app);
    if matches!(
        preliminary.place,
        WorkbarPlacement::Left | WorkbarPlacement::Right
    ) {
        for fact in facts.iter_mut().skip(RailPanel::ORDER.len()) {
            let mark = if fact.logo.is_some() { 3 } else { 0 };
            let value = fact.parts.first().map_or("", |part| part.0.as_ref());
            let required = 8 + mark + fact.name.width() + value.width();
            if required > usize::from(preliminary.bar.width) {
                fact.name = "".into();
            }
        }
    }
    let show = crate::tui::graphics::decorate_bar(&mut facts, &theme, open);
    let animates = !app.shore.away && app.motion_policy().should_request_animation_frames();
    app.work_surface.bar.read(&facts, animates);
    let drawn = Drawn {
        frame,
        tabs: tabs(app),
        facts,
        open,
        open_rows,
        words: facts::words(app.ui_locale),
        theme,
        show,
        whale: if matches!(
            preliminary.place,
            WorkbarPlacement::Bottom | WorkbarPlacement::Top
        ) {
            None
        } else {
            crate::tui::graphics::whale(theme)
        },
        compact,
        beyond: if app.cloud_thread.is_some()
            || app.launch.visible
            || app.launch.workspace != app.workspace
        {
            0
        } else {
            app.launch
                .total_workspace_sessions
                .saturating_sub(app.launch.recent.len())
        },
    };
    let layout = drawn.widget(state).layout(frame);
    app.work_surface.bar.state = state;
    app.work_surface.bar.drawn = Some(drawn);
    layout
}

pub(crate) fn paint_bar(f: &mut Frame, app: &mut App, initial: BarLayout) -> BarLayout {
    let session = &mut app.work_surface.bar;
    let Some(drawn) = &mut session.drawn else {
        return initial;
    };
    let bar = drawn.widget(session.state);
    let layout = bar.layout(drawn.frame);
    bar.paint(drawn.frame, f.buffer_mut(), &drawn.theme);
    let hits = bar.hitboxes(drawn.frame, &drawn.theme);
    if drawn.open.is_some() && !layout.body.is_empty() {
        render::render_body(f, layout.body, app);
    } else {
        render::collapse_strip(app);
    }
    app.work_surface.dock_drag.viewport = Some(f.area());
    app.work_surface.dock_tabs.clear();
    for hit in hits {
        if let BarTarget::Fact(index) = hit.target
            && let Some(fresh) = app.work_surface.bar.fresh(index)
            && let Some(theme) = app.work_surface.bar.drawn.as_ref().map(|drawn| drawn.theme)
        {
            let buf = f.buffer_mut();
            let words = (hit.area.left()..hit.area.right())
                .rev()
                .find(|x| buf[(*x, hit.area.y)].symbol().starts_with('\u{10eeee}'))
                .map_or(hit.area.x, |x| x + 1);
            let area = Rect {
                x: words,
                width: hit.area.right() - words,
                ..hit.area
            };
            codewhale_ratatui::freshen(area, fresh, buf, &theme);
        }
        if hit.target == BarTarget::Chevron && app.work_surface.explicit_view {
            app.work_surface.dock_tabs.push(DockTabHitbox {
                target: DockTabTarget::Close,
                area: hit.area,
            });
        }
        let BarTarget::Fact(index) = hit.target else {
            continue;
        };
        if let Some(&panel) = RailPanel::ORDER.get(index) {
            app.work_surface.dock_tabs.push(DockTabHitbox {
                target: DockTabTarget::Panel(panel),
                area: hit.area,
            });
        } else if index == RailPanel::ORDER.len() && app.cloud_thread.is_none() {
            app.viewport
                .interaction_targets
                .register(InteractionTarget {
                    id: InteractionTargetId::HEADER_MODEL,
                    area: hit.area,
                    focus: InteractionFocus::Direct,
                    keyboard_action: Some(InteractionAction::OpenModelPicker),
                    mouse_action: Some(InteractionAction::OpenModelPicker),
                    inspect_detail: InspectDetail::Route,
                });
        }
    }
    render::register_dock_targets(app);
    layout
}

pub(crate) fn frame_light(
    app: &App,
    frame: Rect,
    layout: BarLayout,
    tip: Option<Rect>,
) -> LightField {
    let session = &app.work_surface.bar;
    let mut field = LightField::new(frame, layout.surface())
        .context_percent(crate::tui::phase_strip::context_percent_from_app(app))
        .breath(app.shore.breath());
    if let Some(drawn) = &session.drawn {
        field = field.lights(drawn.widget(session.state).light(frame, &drawn.theme));
        if let Some(preview) = BarPreview::of(&session.state) {
            field = field
                .behind(preview.target(frame), frame, 0.4)
                .light(preview.light(frame));
        }
    }
    let opened = app.shore.opened();
    if let Some(request) = app.viewport.last_prompt_area {
        let mut request = request;
        if app.view_stack.top_kind() == Some(crate::tui::views::ModalKind::UserInput) {
            request.y += 1.min(request.height);
            request.height = request.height.saturating_sub(2);
        }
        let light = Light::request(request);
        field = field.light(light.strength(light.strength * opened));
    } else if let Some(modal) = app.view_stack.top_occupied_region(layout.content) {
        field = field.behind(modal, layout.room(), DUSK * opened).dry(modal);
    }
    for &area in &app.viewport.ocean_semantic_surfaces {
        field = field.dry(area);
    }
    if let Some(area) = tip {
        field = field.dry(area);
    }
    if let Some(pool) = app.shore.pool.filter(|_| app.view_stack.is_empty()) {
        field = field.dry(pool);
    }
    field
}

pub(crate) fn paint_bar_overlay(f: &mut Frame, app: &App) -> Option<Rect> {
    let session = &app.work_surface.bar;
    let drawn = session.drawn.as_ref()?;
    if !app.view_stack.is_empty() {
        return None;
    }
    if let Some(preview) = BarPreview::of(&session.state) {
        preview
            .words(&drawn.words)
            .paint(drawn.frame, f.buffer_mut(), &drawn.theme);
        return None;
    }
    let bar = drawn.widget(session.state);
    if let Some((area, tip)) = bar.tooltip(drawn.frame, &drawn.theme) {
        tip.paint(area, f.buffer_mut(), &drawn.theme);
        return Some(area);
    }
    None
}

fn tab_id(drawn: &Drawn, target: BarTarget) -> Option<String> {
    let BarTarget::Tab(index) = target else {
        return None;
    };
    drawn
        .tabs
        .get(index)
        .filter(|_| index > 0)
        .map(|tab| tab.id.to_string())
}

fn open_tab(app: &mut App, id: String) {
    app.pending_launch_action = Some(LaunchAction::ResumeSession(id));
    app.needs_redraw = true;
}

fn dispatch(app: &mut App, outcome: BarOutcome) {
    match outcome {
        BarOutcome::Moved(place) => super::dock_drag::commit_placement(app, place.into()),
        BarOutcome::Pressed(BarTarget::Fact(index)) => {
            if let Some(&panel) = RailPanel::ORDER.get(index) {
                if app.work_surface.explicit_view && app.work_surface.panel == panel {
                    interaction::dismiss_dock(app);
                } else {
                    interaction::select_dock_panel(app, panel);
                }
            }
        }
        BarOutcome::Pressed(BarTarget::Tab(_) | BarTarget::MoreTabs) => {
            app.pending_launch_action = Some(LaunchAction::BrowseSessions);
        }
        BarOutcome::Pressed(BarTarget::NewTab) => {
            app.pending_launch_action = Some(LaunchAction::NewSession);
        }
        BarOutcome::Resized => {
            let state = app.work_surface.bar.state;
            if state.size == BarSize::Open {
                interaction::select_dock_panel(app, app.work_surface.panel);
            } else {
                interaction::dismiss_dock(app);
            }
            if state.side_width != app.work_surface.side_width {
                let width = state
                    .side_width
                    .clamp(super::model::SIDE_WIDTH_MIN, super::model::SIDE_WIDTH_MAX);
                app.work_surface.side_width = width;
                if let Err(error) = codewhale_runtime::settings::Settings::transact(|settings| {
                    settings.work_surface_side_width = width;
                    Ok(())
                }) {
                    app.show_command_result(
                        error.to_string(),
                        crate::tui::app::StatusToastLevel::Error,
                    );
                }
            }
        }
        BarOutcome::Ignored => return,
        _ => {}
    }
    app.needs_redraw = true;
}

pub(super) fn key(app: &mut App, key: KeyEvent) -> bool {
    if key.kind == KeyEventKind::Release || !bar_visible(app) {
        return false;
    }
    let session = &mut app.work_surface.bar;
    let outcome = if session.state.carrying().is_some() {
        session.state.handle_key(key)
    } else if key.code == KeyCode::Char('b')
        && key.modifiers == (KeyModifiers::CONTROL | KeyModifiers::ALT)
    {
        session.state.pick_up()
    } else {
        return false;
    };
    if matches!(outcome, BarOutcome::Cancelled | BarOutcome::Moved(_)) {
        session.pressed = None;
    }
    dispatch(app, outcome);
    true
}

pub(super) fn mouse(app: &mut App, mouse: MouseEvent) -> bool {
    let session = &mut app.work_surface.bar;
    let Some(drawn) = &session.drawn else {
        return false;
    };
    let at = Position::new(mouse.column, mouse.row);
    let bar = drawn.widget(session.state);
    let layout = bar.layout(drawn.frame);
    let outside = layout.body.contains(at);
    let state = &mut session.state;
    let target = (!outside)
        .then(|| bar.target_at(drawn.frame, at, &drawn.theme))
        .flatten();
    let outcome = match mouse.kind {
        MouseEventKind::Moved => {
            if outside {
                app.needs_redraw |= state.hovered.take().is_some();
            } else {
                app.needs_redraw |=
                    state.hover(&bar, drawn.frame, at, &drawn.theme) != BarOutcome::Ignored;
            }
            return target.is_some();
        }
        MouseEventKind::Down(MouseButton::Left) if target.is_some() => {
            session.pressed = target.map(|target| Press {
                target,
                area: bar
                    .hitboxes(drawn.frame, &drawn.theme)
                    .into_iter()
                    .find(|hit| hit.target == target)
                    .map_or(Rect::new(at.x, at.y, 1, 1), |hit| hit.area),
                tab: tab_id(drawn, target),
            });
            state.press(&bar, drawn.frame, at, &drawn.theme)
        }
        MouseEventKind::Drag(MouseButton::Left)
            if session.pressed.as_ref().is_some_and(|press| {
                !matches!(press.target, BarTarget::Grip | BarTarget::Edge)
            }) =>
        {
            return true;
        }
        MouseEventKind::Drag(MouseButton::Left) if session.pressed.is_some() => {
            let result = state.drag(drawn.frame, at);
            if result == BarOutcome::Resized {
                if state.size == BarSize::Closed {
                    state.size = BarSize::Line;
                }
                app.needs_redraw = true;
                return true;
            }
            result
        }
        MouseEventKind::Up(MouseButton::Left) if session.pressed.is_some() => {
            let press = session.pressed.take();
            match press {
                Some(press)
                    if !matches!(press.target, BarTarget::Grip | BarTarget::Edge)
                        && target != Some(press.target)
                        && !press.area.contains(at) =>
                {
                    state.cancel()
                }
                Some(Press { tab: Some(id), .. }) => {
                    state.cancel();
                    open_tab(app, id);
                    return true;
                }
                _ => state.release(),
            }
        }
        MouseEventKind::ScrollUp | MouseEventKind::ScrollDown
            if matches!(target, Some(BarTarget::Fact(_))) =>
        {
            super::cycle_view(app, mouse.kind == MouseEventKind::ScrollDown);
            return true;
        }
        _ => return false,
    };
    dispatch(app, outcome);
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::{app::OnboardingState, test_support, ui};
    use codewhale_runtime::config::Config;
    use ratatui::{Terminal, backend::TestBackend};
    use std::path::PathBuf;

    fn app() -> App {
        let mut app =
            test_support::test_app_with_options(test_support::test_tui_options(PathBuf::from(".")));
        app.ui_locale = codewhale_localization::Locale::En;
        app.launch.visible = false;
        app.onboarding = OnboardingState::None;
        app.onboarding_needs_api_key = false;
        app.redaction_gate = false;
        app.work_surface.placement = WorkSurfacePlacement::Top;
        app
    }

    fn draw(app: &mut App, width: u16, height: u16) -> (BarLayout, String) {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal
            .draw(|frame| {
                ui::frame::render(frame, app, &Config::default());
            })
            .unwrap();
        let buf = terminal.backend().buffer();
        let text = (0..height)
            .map(|y| (0..width).map(|x| buf[(x, y)].symbol()).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n");
        let session = &app.work_surface.bar;
        let drawn = session.drawn.as_ref().unwrap();
        (drawn.widget(session.state).layout(drawn.frame), text)
    }

    fn pointer(at: Position, kind: MouseEventKind) -> MouseEvent {
        MouseEvent {
            kind,
            column: at.x,
            row: at.y,
            modifiers: KeyModifiers::NONE,
        }
    }

    #[test]
    fn bar_owns_the_edge_and_the_body_is_explicit() {
        for (width, height) in [(80, 24), (120, 36), (160, 44)] {
            for placement in [
                WorkSurfacePlacement::Top,
                WorkSurfacePlacement::Left,
                WorkSurfacePlacement::Right,
                WorkSurfacePlacement::Bottom,
            ] {
                let mut app = app();
                app.work_surface.placement = placement;
                let (layout, text) = draw(&mut app, width, height);
                assert_eq!(layout.place, WorkbarPlacement::from(placement));
                assert!(layout.body.is_empty());
                assert_eq!(app.work_surface.last_area, None);
                assert!(app.work_surface.dock_tabs.iter().all(|tab| !matches!(
                    tab.target,
                    DockTabTarget::Panel(RailPanel::Background | RailPanel::Notepad)
                )));
                let composer = app.viewport.last_composer_area.unwrap();
                if placement == WorkSurfacePlacement::Bottom {
                    assert!(composer.bottom() <= layout.bar.y);
                    assert!(layout.brand.is_empty());
                } else {
                    assert_eq!(layout.content.intersection(composer), composer);
                }
                if !placement.is_strip() {
                    assert!(text.contains("Tasks") && text.contains("Fleet"), "{text}");
                }
                let cell = app
                    .work_surface
                    .dock_tabs
                    .iter()
                    .find(|t| t.target == DockTabTarget::Panel(RailPanel::Context))
                    .unwrap_or_else(|| panic!("{text}"))
                    .area;
                let at = Position::new(cell.x, cell.y);
                assert!(mouse(&mut app, pointer(at, MouseEventKind::Moved)));
                let (_, tip) = draw(&mut app, width, height);
                assert!(tip.contains("Context"), "{tip}");
                for kind in [
                    MouseEventKind::Down(MouseButton::Left),
                    MouseEventKind::Up(MouseButton::Left),
                ] {
                    assert!(mouse(&mut app, pointer(at, kind)));
                }
                let (open, screen) = draw(&mut app, width, height);
                assert!(!open.body.is_empty(), "{screen}");
                assert_eq!(app.work_surface.last_area, Some(open.body));
                assert_eq!(app.work_surface.panel, RailPanel::Context);
                super::super::handle_key(&mut app, KeyEvent::from(KeyCode::Esc));
                assert!(!app.work_surface.explicit_view);
            }
        }
    }

    #[test]
    fn narrow_fallback_preserves_side_and_keyboard_cancel_preserves_settings() {
        let mut app = app();
        app.work_surface.placement = WorkSurfacePlacement::Right;
        assert_eq!(draw(&mut app, 60, 16).0.place, WorkbarPlacement::Top);
        assert_eq!(draw(&mut app, 120, 36).0.place, WorkbarPlacement::Right);
        assert!(key(
            &mut app,
            KeyEvent::new(
                KeyCode::Char('b'),
                KeyModifiers::ALT | KeyModifiers::CONTROL
            )
        ));
        assert!(key(&mut app, KeyCode::Left.into()));
        assert_eq!(
            app.work_surface.bar.state.carrying().unwrap().0,
            WorkbarPlacement::Left
        );
        assert!(key(&mut app, KeyCode::Esc.into()));
        assert_eq!(app.work_surface.placement, WorkSurfacePlacement::Right);
        assert!(app.work_surface.bar.state.carrying().is_none());
    }

    #[test]
    fn cycling_exposes_and_closes_rare_tools_without_activity() {
        let mut app = app();
        for panel in RailPanel::ORDER {
            interaction::select_dock_panel(&mut app, panel);
            let (layout, screen) = draw(&mut app, 160, 44);
            assert!(!layout.body.is_empty(), "{screen}");
            let cell = app
                .work_surface
                .dock_tabs
                .iter()
                .find(|t| t.target == DockTabTarget::Panel(panel))
                .unwrap_or_else(|| panic!("{screen}"))
                .area;
            for kind in [
                MouseEventKind::Down(MouseButton::Left),
                MouseEventKind::Up(MouseButton::Left),
            ] {
                assert!(mouse(
                    &mut app,
                    pointer(Position::new(cell.x, cell.y), kind)
                ));
            }
            assert!(!app.work_surface.explicit_view);
        }
    }

    #[test]
    fn a_keyless_session_keeps_the_disconnected_route_visible_when_space_is_tight() {
        let mut app = app();
        app.onboarding_needs_api_key = true;
        for (width, height) in [(40, 12), (60, 16), (80, 24), (120, 36)] {
            let (_, screen) = draw(&mut app, width, height);
            let label = app.tr(MessageId::InfoLineNotConnected);
            assert!(
                screen.lines().next().unwrap().contains(label.as_ref()),
                "{screen}"
            );
            assert_eq!(screen.matches(label.as_ref()).count(), 1);
            assert!(!screen.contains(app.model.as_str()));
            if width >= 80 {
                for &panel in &RailPanel::ORDER[..7] {
                    assert!(
                        app.work_surface.dock_tabs.iter().any(|tab| {
                            tab.target == DockTabTarget::Panel(panel) && !tab.area.is_empty()
                        }),
                        "{panel:?} has no click target at {width} columns\n{screen}"
                    );
                }
            }
        }
    }

    #[test]
    fn tiny_top_bar_keeps_the_offline_queue_count_with_the_composer() {
        let mut app = app();
        app.sandbox_backend = Some(codewhale_sandbox::SandboxType::None);
        app.offline_mode = true;
        app.queue_message(crate::tui::app::QueuedMessage::new(
            "fix the failing test".into(),
            None,
        ));
        let (_, screen) = draw(&mut app, 40, 12);
        assert!(
            screen.contains("Queued #1: fix the failing test"),
            "{screen}"
        );
        let (mode, _) = crate::tui::underwater::dial_chip(&app);
        assert_eq!(screen.matches(mode.as_ref()).count(), 1, "{screen}");
    }

    fn conversations(app: &mut App) {
        app.current_session_id = Some("mine".into());
        app.session_title =
            Some("Please look at the authentication refresh code and tell me why".into());
        app.launch.workspace = app.workspace.clone();
        app.launch.recent = ["Investigate Windows startup", "Review Fleet scheduling"]
            .into_iter()
            .enumerate()
            .map(|(index, title)| crate::tui::app::LaunchRecentSession {
                id: format!("other-{index}"),
                title: title.into(),
                updated_at: chrono::Utc::now(),
                message_count: 2,
                interrupted: false,
            })
            .collect();
        app.launch.total_workspace_sessions = 9;
        app.active_route_limits = Some(codewhale_config::route::RouteLimits {
            context_tokens: Some(200_000),
            ..Default::default()
        });
        app.last_billed_input_tokens = Some(84_000);
    }

    fn has_hit(app: &App, target: BarTarget) -> bool {
        let session = &app.work_surface.bar;
        let drawn = session.drawn.as_ref().unwrap();
        drawn
            .widget(session.state)
            .hitboxes(drawn.frame, &drawn.theme)
            .into_iter()
            .any(|hit| hit.target == target)
    }

    fn hit(app: &App, target: BarTarget) -> Rect {
        let session = &app.work_surface.bar;
        let drawn = session.drawn.as_ref().unwrap();
        drawn
            .widget(session.state)
            .hitboxes(drawn.frame, &drawn.theme)
            .into_iter()
            .find(|hit| hit.target == target)
            .unwrap_or_else(|| panic!("{target:?} has no target"))
            .area
    }

    #[test]
    fn the_compact_bar_is_one_row_that_names_the_conversation_and_its_context() {
        for (width, meter) in [
            (40, "42%"),
            (60, "42%"),
            (80, "42%"),
            (120, "Context 42%"),
            (160, "Context 42% · 84k / 200k"),
        ] {
            let mut app = app();
            conversations(&mut app);
            let (layout, screen) = draw(&mut app, width, 24);
            let bar = screen.lines().next().unwrap();
            assert_eq!(layout.bar.height, 1);
            assert_eq!(layout.content.y, 1, "{screen}");
            assert!(bar.contains(meter), "{width}: {bar}");
            assert_eq!(screen.matches("42%").count(), 1, "{width}: {screen}");
            assert!(bar.contains("Pleas"), "{width}: {bar}");
            assert!(bar.contains('…'), "{width}: {bar}");
            assert!(hit(&app, BarTarget::Tab(0)).width <= 32, "{width}: {bar}");
            assert!(!hit(&app, BarTarget::NewTab).is_empty());
            assert!(!has_hit(&app, BarTarget::MoreTabs), "{width}: {bar}");
            if width >= 120 {
                assert!(bar.contains("+ New"), "{width}: {bar}");
            }

            app.work_surface.compact = false;
            assert_eq!(draw(&mut app, width, 24).0.content.y, 2);
        }
    }

    #[test]
    fn the_title_uses_the_top_left_in_both_bar_sizes() {
        use codewhale_localization::Locale;
        for (locale, title) in [
            (Locale::En, "Repair the index"),
            (Locale::ZhHans, "修复索引"),
        ] {
            for (width, height) in [(40, 24), (80, 24), (116, 48), (120, 24), (160, 24)] {
                for compact in [true, false] {
                    let mut app = app();
                    conversations(&mut app);
                    app.ui_locale = locale;
                    app.session_title = Some(title.into());
                    app.work_surface.compact = compact;
                    let (layout, screen) = draw(&mut app, width, height);
                    let bar = screen.lines().next().unwrap();
                    assert!(layout.brand.is_empty(), "{width}: {bar}");
                    assert!(!bar.contains("codewhale"), "{width}: {bar}");
                    let tab = hit(&app, BarTarget::Tab(0));
                    assert!(tab.x <= 3, "{width}: {bar}");
                    if compact {
                        assert!(
                            bar.contains(title.chars().next().unwrap()),
                            "{width}: {bar}"
                        );
                        assert!(bar.contains("42%"), "{width}: {bar}");
                        let new = hit(&app, BarTarget::NewTab);
                        assert!(!has_hit(&app, BarTarget::MoreTabs), "{width}: {bar}");
                        assert!(tab.intersection(new).is_empty());
                    }
                }
            }
        }
    }

    #[test]
    fn the_new_and_switch_controls_answer_a_shaky_click_across_redraws() {
        for loading in [false, true] {
            for width in [40, 60, 80, 120, 160] {
                for (target, action) in [
                    (BarTarget::NewTab, LaunchAction::NewSession),
                    (BarTarget::Tab(0), LaunchAction::BrowseSessions),
                ] {
                    let mut app = app();
                    conversations(&mut app);
                    app.is_loading = loading;
                    draw(&mut app, width, 24);
                    let area = hit(&app, target);
                    let start = Position::new(area.x, area.y);
                    let end = Position::new(area.right() - 1, area.y);
                    assert!(mouse(&mut app, pointer(start, MouseEventKind::Moved)));
                    let (_, tip) = draw(&mut app, width, 24);
                    let name = if target == BarTarget::NewTab {
                        "New conversation"
                    } else {
                        "Switch conversation"
                    };
                    assert!(tip.contains(name), "{width}: {tip}");
                    mouse(
                        &mut app,
                        pointer(start, MouseEventKind::Down(MouseButton::Left)),
                    );
                    app.last_billed_input_tokens = Some(190_000);
                    app.is_loading = !loading;
                    draw(&mut app, width, 24);
                    mouse(
                        &mut app,
                        pointer(end, MouseEventKind::Drag(MouseButton::Left)),
                    );
                    mouse(
                        &mut app,
                        pointer(end, MouseEventKind::Up(MouseButton::Left)),
                    );
                    assert_eq!(app.pending_launch_action, Some(action), "{width}");
                }
            }
        }
        let mut side = app();
        conversations(&mut side);
        side.work_surface.placement = WorkSurfacePlacement::Left;
        draw(&mut side, 120, 24);
        let area = hit(&side, BarTarget::MoreTabs);
        let start = Position::new(area.x, area.y);
        assert!(mouse(&mut side, pointer(start, MouseEventKind::Moved)));
        let (_, tip) = draw(&mut side, 120, 24);
        assert!(tip.contains("Sessions"), "{tip}");
        mouse(
            &mut side,
            pointer(start, MouseEventKind::Down(MouseButton::Left)),
        );
        mouse(
            &mut side,
            pointer(start, MouseEventKind::Up(MouseButton::Left)),
        );
        assert_eq!(
            side.pending_launch_action,
            Some(LaunchAction::BrowseSessions)
        );
    }

    #[test]
    fn a_press_opens_the_conversation_it_started_on_even_if_the_list_changes() {
        let mut app = app();
        conversations(&mut app);
        draw(&mut app, 200, 24);
        let area = hit(&app, BarTarget::Tab(1));
        let at = Position::new(area.x + 1, area.y);
        mouse(
            &mut app,
            pointer(at, MouseEventKind::Down(MouseButton::Left)),
        );
        app.launch.recent.reverse();
        draw(&mut app, 200, 24);
        mouse(&mut app, pointer(at, MouseEventKind::Up(MouseButton::Left)));
        assert_eq!(
            app.pending_launch_action,
            Some(LaunchAction::ResumeSession("other-0".into()))
        );

        app.pending_launch_action = None;
        mouse(
            &mut app,
            pointer(at, MouseEventKind::Down(MouseButton::Left)),
        );
        let away = Position::new(at.x, 12);
        mouse(
            &mut app,
            pointer(away, MouseEventKind::Up(MouseButton::Left)),
        );
        assert_eq!(app.pending_launch_action, None);
    }

    #[test]
    fn dragging_the_painted_grip_previews_then_commits_each_edge() {
        let mut app = app();
        for (at, edge) in [
            (Position::new(119, 18), WorkSurfacePlacement::Right),
            (Position::new(60, 35), WorkSurfacePlacement::Bottom),
            (Position::new(0, 18), WorkSurfacePlacement::Left),
            (Position::new(60, 0), WorkSurfacePlacement::Top),
        ] {
            let (layout, _) = draw(&mut app, 120, 36);
            let session = &app.work_surface.bar;
            let drawn = session.drawn.as_ref().unwrap();
            let bar = drawn.widget(session.state);
            let grip = (layout.bar.y..layout.bar.bottom())
                .flat_map(|y| (layout.bar.x..layout.bar.right()).map(move |x| Position::new(x, y)))
                .find(|p| bar.target_at(drawn.frame, *p, &drawn.theme) == Some(BarTarget::Grip))
                .unwrap();
            let before = app.work_surface.placement;
            for event in [
                pointer(grip, MouseEventKind::Down(MouseButton::Left)),
                pointer(at, MouseEventKind::Drag(MouseButton::Left)),
            ] {
                assert!(super::super::handle_mouse(&mut app, event).consumed);
            }
            draw(&mut app, 120, 36);
            assert_eq!(app.work_surface.placement, before);
            assert_eq!(
                app.work_surface.bar.state.carrying().unwrap().0,
                edge.into()
            );
            assert!(
                super::super::handle_mouse(
                    &mut app,
                    pointer(at, MouseEventKind::Up(MouseButton::Left))
                )
                .consumed
            );
            assert_eq!(app.work_surface.placement, edge);
            assert_eq!(draw(&mut app, 120, 36).0.place, edge.into());
        }
    }

    #[test]
    fn terminal_focus_yields_hotbar_and_panel_shortcuts_but_keeps_ordinary_input() {
        let mut app = app();
        interaction::select_dock_panel(&mut app, RailPanel::Terminal);
        draw(&mut app, 80, 24);
        assert_eq!(
            app.focus(),
            crate::tui::shell_key_routing::Focus::TerminalPanel
        );
        for digit in '1'..='8' {
            let key = KeyEvent::new(KeyCode::Char(digit), KeyModifiers::ALT);
            assert!(super::super::handle_key(&mut app, key).is_none());
            assert_eq!(
                ui::hotbar_slot_from_key(&app, &key),
                Some(digit as u8 - b'0')
            );
        }
        for (symbol, panel) in [
            ('!', RailPanel::Tasks),
            ('@', RailPanel::Agents),
            ('#', RailPanel::Context),
            ('$', RailPanel::Files),
            ('%', RailPanel::Files),
        ] {
            let key = KeyEvent::new(
                KeyCode::Char(symbol),
                KeyModifiers::ALT | KeyModifiers::SHIFT,
            );
            assert!(super::super::handle_key(&mut app, key).is_none());
            assert_eq!(RailPanel::from_alt_shortcut(&key), Some(panel));
        }
        for key in [
            KeyEvent::from(KeyCode::Char('1')),
            KeyEvent::from(KeyCode::Tab),
            KeyEvent::new(KeyCode::Char('9'), KeyModifiers::ALT),
            KeyEvent::new(
                KeyCode::Char('@'),
                KeyModifiers::ALT | KeyModifiers::CONTROL,
            ),
        ] {
            assert!(super::super::handle_key(&mut app, key).is_some(), "{key:?}");
        }
    }

    #[test]
    fn every_panel_opens_from_the_bar_by_mouse_and_keyboard_on_every_edge() {
        fn close_panel(app: &mut App) {
            use crate::tui::shell_key_routing::Focus;

            let panel = app.work_surface.panel;
            let escape = KeyEvent::from(KeyCode::Esc);
            if panel == RailPanel::Terminal {
                assert_eq!(app.focus(), Focus::TerminalPanel);
                assert!(super::super::handle_key(app, escape).is_some());
                assert_eq!(app.focus(), Focus::Composer);
                assert!(app.work_surface.explicit_view);
            }
            assert!(super::super::handle_key(app, escape).is_some(), "{panel:?}");
            assert!(!app.work_surface.explicit_view, "{panel:?}");
        }

        for (width, height) in [(80, 24), (120, 36), (160, 44)] {
            for placement in [
                WorkSurfacePlacement::Top,
                WorkSurfacePlacement::Left,
                WorkSurfacePlacement::Right,
                WorkSurfacePlacement::Bottom,
            ] {
                let mut app = app();
                app.work_surface.placement = placement;
                app.task_panel.push(crate::tui::app::TaskPanelEntry {
                    exit_code: None,
                    id: "shell_1".into(),
                    status: "running".into(),
                    prompt_summary: "shell: build".into(),
                    duration_ms: Some(500),
                    kind: crate::tui::app::TaskPanelEntryKind::Shell,
                    stale: false,
                    elapsed_since_output_ms: None,
                    owner_agent_id: None,
                    owner_agent_name: None,
                    current_tool: None,
                    role: None,
                    files_touched: 0,
                });
                app.workspace_notes.push("Remember the tide".into());
                let route = "deepseek/deepseek-v4.1-flash";
                app.pending_turn_route = Some((
                    codewhale_config::ProviderKind::Openrouter,
                    route.into(),
                    false,
                ));
                for panel in RailPanel::ORDER {
                    let (layout, screen) = draw(&mut app, width, height);
                    assert!(
                        app.viewport
                            .interaction_targets
                            .iter()
                            .any(|target| target.id == InteractionTargetId::HEADER_MODEL
                                && target.mouse_action == Some(InteractionAction::OpenModelPicker)
                                && layout.bar.intersects(target.area)),
                        "{placement:?} at {width}x{height}\n{screen}"
                    );
                    if placement.is_strip() && width >= 120 {
                        assert!(screen.contains(route), "{screen}");
                    }
                    let cell = app
                        .work_surface
                        .dock_tabs
                        .iter()
                        .find(|tab| tab.target == DockTabTarget::Panel(panel))
                        .unwrap_or_else(|| {
                            panic!("{panel:?} has no bar target at {width}x{height} {placement:?}\n{screen}")
                        })
                        .area;
                    for kind in [
                        MouseEventKind::Down(MouseButton::Left),
                        MouseEventKind::Up(MouseButton::Left),
                    ] {
                        assert!(
                            crate::tui::mouse_ui::handle_mouse_event(
                                &mut app,
                                pointer(Position::new(cell.x, cell.y), kind),
                                Instant::now(),
                            )
                            .is_empty(),
                            "{panel:?} at {width}x{height} {placement:?}"
                        );
                    }
                    let (open, screen) = draw(&mut app, width, height);
                    assert_eq!(app.work_surface.panel, panel);
                    assert!(
                        !open.body.is_empty(),
                        "{panel:?} did not open at {width}x{height} {placement:?}\n{screen}"
                    );
                    close_panel(&mut app);
                }

                let mut reached = Vec::new();
                let cycle = KeyEvent::new(KeyCode::Char(']'), KeyModifiers::CONTROL);
                for _ in 0..RailPanel::ORDER.len() {
                    assert!(super::super::handle_key(&mut app, cycle).is_none());
                    assert_eq!(
                        ui::shell_binding_for_key(&app, &cycle),
                        Some(crate::tui::shell_key_routing::ShellBindingId::ViewCycle)
                    );
                    super::super::cycle_view(&mut app, true);
                    let (open, screen) = draw(&mut app, width, height);
                    assert!(
                        !open.body.is_empty(),
                        "{:?} did not open by keyboard at {width}x{height} {placement:?}\n{screen}",
                        app.work_surface.panel
                    );
                    reached.push(app.work_surface.panel);
                }
                close_panel(&mut app);
                for panel in RailPanel::ORDER {
                    assert!(reached.contains(&panel), "{panel:?} unreachable");
                }
            }
        }
    }
}
