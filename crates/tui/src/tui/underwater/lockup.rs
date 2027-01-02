use codewhale_ratatui::{Paint, PierView, Role, Wordmark};
use ratatui::{
    buffer::Buffer,
    layout::Rect,
    text::{Line, Span},
};

use crate::tui::app::App;

pub(super) fn rows(
    app: &App,
    area: Rect,
    height: usize,
    identity: &[Line<'static>],
) -> Option<Vec<Line<'static>>> {
    let theme = crate::tui::ocean::frame_theme(app);
    let view = app.shore.view.unwrap_or_else(|| PierView::new(area, 0));
    let sky = view.sky().intersection(area);
    let inset = usize::from(sky.x.saturating_sub(area.x));
    let top = usize::from(sky.y.saturating_sub(area.y));
    if sky.width < 10 || top + identity.len() > height {
        return None;
    }
    let available = (height - top - identity.len()) as u16;
    let mut lines = vec![Line::default(); top];
    if !theme.ascii()
        && let Some((width, height)) =
            Wordmark::fits(sky.width, available.min(sky.height.saturating_sub(1)))
    {
        let rect = Rect::new(0, 0, width, height);
        let mut buf = Buffer::empty(rect);
        Wordmark::new().paint(rect, &mut buf, &theme);
        for row in rect.rows() {
            let dots: String = row.positions().map(|p| buf[p].symbol()).collect();
            lines.push(Line::from(vec![
                Span::raw(" ".repeat(inset)),
                Span::styled(dots.trim_end().to_owned(), theme.fg(Role::Foreground)),
            ]));
        }
    }
    let painted_brand = lines.len() > top;
    for part in identity {
        let mut spans = vec![Span::raw(" ".repeat(inset))];
        spans.extend(
            part.spans
                .iter()
                .filter(|span| span.content != "codewhale" || !painted_brand)
                .cloned(),
        );
        let line = Line::from(spans);
        if line.width() > usize::from(area.width) {
            return None;
        }
        lines.push(line);
    }
    Some(lines)
}
