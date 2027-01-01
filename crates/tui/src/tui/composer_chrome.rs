use super::app::App;
use ratatui::layout::Rect;
use unicode_width::UnicodeWidthStr;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Water {
    pub(super) shore: Rect,
    pub(super) pool: Rect,
    pub(super) text: Rect,
    pub(super) foot: Option<Rect>,
}

fn bare(app: &App) -> bool {
    !super::widgets::composer_enclosure_enabled(app)
}

fn inset_rows(app: &App) -> u16 {
    if bare(app)
        || app.shore.cramped
        || app.composer_density == super::app::ComposerDensity::Compact
    {
        return 0;
    }
    app.shore.inset_rows()
}

pub(super) fn water(app: &App, area: Rect) -> Water {
    let foot = u16::from(area.height > 1 && area.width > 0);
    let shore = if bare(app) || app.shore.cramped || area.height < foot + 2 {
        0
    } else {
        1 + app.shore.rows().min(area.height - foot - 2)
    };
    let pool = Rect {
        y: area.y + shore,
        height: area.height - shore,
        ..area
    };
    let rest = pool.height - foot;
    let air = inset_rows(app).min(rest.saturating_sub(1));
    let inset = if area.width > 16 { 2 } else { 0 };
    let inside = |y, height| Rect::new(area.x + inset, y, area.width - 2 * inset, height);
    Water {
        shore: Rect {
            height: shore,
            ..area
        },
        pool,
        text: inside(pool.y + air / 2, rest - air),
        foot: (foot > 0).then(|| inside(pool.bottom() - 1, 1)),
    }
}

pub(super) fn shore_over(shore: Rect, request: Rect, page: Rect) -> Rect {
    let room = request.y.saturating_sub(page.y);
    let height = if room >= shore.height + 4 {
        shore.height
    } else {
        shore.height.min(2)
    };
    let height = if room >= height { height } else { 0 };
    Rect {
        y: request.y - height,
        height,
        ..shore
    }
}

pub(super) fn foot_rest(app: &App, area: Rect) -> Option<Rect> {
    let foot = foot(app, area)?;
    let said = super::widgets::composer_permission_room(app, area).map_or(0, |room| {
        (permission_words(app).width() as u16).min(room.width) + 2
    });
    let taken = said.min(foot.width);
    let submit = super::widgets::active_composer_submit_rect(app, area);
    let right = submit.map_or(foot.right() + 1, |rect| rect.x.saturating_sub(1));
    let left = foot.x + taken;
    (right > left + 8).then(|| Rect::new(left, foot.y, right - left, 1))
}

pub(super) fn paints_water(app: &App) -> bool {
    !bare(app)
}

pub(super) fn minimum_height(app: &App, height: u16) -> u16 {
    let lines = if app.composer_density == super::app::ComposerDensity::Spacious {
        2
    } else {
        1
    };
    let shore = if app.composer_border {
        1 + app.shore.rows()
    } else {
        0
    };
    height.min(shore + lines + inset_rows(app) + 1)
}

pub(super) fn foot(app: &App, area: Rect) -> Option<Rect> {
    water(app, area).foot
}

pub(super) fn permission_words(app: &App) -> std::borrow::Cow<'static, str> {
    match &app.cloud_thread {
        Some(thread) => thread.header(app).1.into(),
        None => super::underwater::dial_chip(app).0,
    }
}

/// Keep the permission label intact at the exact boundary. Retain an
/// ellipsis whenever the user needs to open the chip to see the scope.
pub(super) fn fit_permission_words(mode: &str, max_width: usize) -> String {
    if let Some((label, _)) = mode.split_once(" · ")
        && label.width() + 1 == max_width
    {
        return format!("{label}…");
    }
    codewhale_tui_kit::ui_text::semantic_truncate(mode, max_width)
}

pub(super) fn permission_rect(app: &App, area: Rect) -> Option<Rect> {
    let mut rect = super::widgets::composer_permission_room(app, area)?;
    if app.cloud_thread.is_some() {
        return None;
    }
    let words = fit_permission_words(&permission_words(app), rect.width.into());
    rect.width = rect.width.min(words.width() as u16);
    Some(rect)
}

pub(super) fn permission_visible(app: &App) -> bool {
    app.viewport
        .last_composer_area
        .is_some_and(|area| foot(app, area).is_some())
}

pub(super) fn register_permission(app: &mut App, area: Rect) {
    use super::tideline::{
        InspectDetail, InteractionAction, InteractionFocus, InteractionTarget, InteractionTargetId,
    };
    app.viewport
        .interaction_targets
        .register(InteractionTarget {
            id: InteractionTargetId::PERMISSIONS,
            area,
            focus: InteractionFocus::Direct,
            keyboard_action: Some(InteractionAction::OpenPermissions),
            mouse_action: Some(InteractionAction::OpenPermissions),
            inspect_detail: InspectDetail::Permissions,
        });
}
