use ratatui::{buffer::Buffer, layout::Rect};

use crate::{
    DataTrend, Depth, MeterSegment, MicroBadge, Paint, Panel, Role, SegmentedMeter, Theme,
};

use super::Entry;

pub(crate) fn entries() -> Vec<Entry> {
    vec![Entry {
        name: "craft",
        width: 60,
        height: 12,
        draw: draw_craft,
    }]
}

fn draw_craft(area: Rect, buf: &mut Buffer, theme: &Theme) {
    let area = area.intersection(buf.area);
    if area.is_empty() {
        return;
    }

    let badge_h = 1.min(area.height);
    if badge_h > 0 {
        let mut x = area.x;
        for (label, role, dot) in [
            ("OKLab", Role::Accent, true),
            ("Live", Role::Live, false),
            ("80% Cap", Role::Attention, false),
        ] {
            let badge = MicroBadge::new(label)
                .role(role)
                .dot(dot)
                .on_ground(Role::Background);
            let w = badge.width(theme);
            if x >= area.right() {
                break;
            }
            let avail = area.right().saturating_sub(x);
            badge.paint(Rect::new(x, area.y, w.min(avail), 1), buf, theme);
            x = x.saturating_add(w.saturating_add(1));
        }
    }

    let meter_y = area.y.saturating_add(2);
    if meter_y < area.bottom() {
        let segments = [
            MeterSegment::new("System", 20.0, Role::Accent),
            MeterSegment::new("History", 44.0, Role::Live),
            MeterSegment::new("Tools", 14.0, Role::Attention),
        ];
        let meter_h = 2.min(area.bottom().saturating_sub(meter_y));
        SegmentedMeter::new(&segments, 100.0)
            .label("Context")
            .threshold(0.80)
            .pressure_gradient(true)
            .show_legend(true)
            .paint(Rect::new(area.x, meter_y, area.width, meter_h), buf, theme);
    }

    let panel_y = area.y.saturating_add(5);
    if panel_y < area.bottom() {
        let panel_h = area.bottom().saturating_sub(panel_y);
        let panel_rect = Rect::new(area.x, panel_y, area.width, panel_h);
        let body = Panel::new(Depth::Overlay)
            .title("Throughput")
            .aside("area-fill")
            .focused(true)
            .specular(true)
            .draw(panel_rect, buf, theme);
        if !body.is_empty() {
            let values = [18.0, 26.0, 42.0, 58.0, 51.0, 64.0, 72.0, 66.0, 79.0, 84.0];
            DataTrend::new("Tokens/s", &values)
                .unit("tok/s")
                .rows(body.height)
                .area_fill(true)
                .paint(body, buf, theme);
        }
    }
}
