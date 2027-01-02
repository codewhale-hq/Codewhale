use std::borrow::Cow;

use codewhale_localization::MessageId;

use super::app::App;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ContextReading {
    pub used: u64,
    pub window: u64,
    pub percent: u8,
    pub reported: bool,
}

impl ContextReading {
    pub(crate) fn from_app(app: &App) -> Option<Self> {
        let (used, window, percent) = super::ui::context_usage_snapshot(app)?;
        let used = u64::try_from(used).unwrap_or(0);
        Some(Self {
            used,
            window: u64::from(window),
            percent: percent.round().clamp(0., 100.) as u8,
            reported: used == 0 || app.last_billed_input_tokens.map(u64::from) == Some(used),
        })
    }

    fn mark(self) -> &'static str {
        if self.reported { "" } else { "~" }
    }

    pub(crate) fn short(self) -> String {
        if self.percent == 0 && self.used > 0 {
            format!("{}<1%", self.mark())
        } else {
            format!("{}{}%", self.mark(), self.percent)
        }
    }

    pub(crate) fn with_tokens(self) -> String {
        format!(
            "{} · {} / {}",
            self.short(),
            tokens(self.used),
            tokens(self.window)
        )
    }

    pub(crate) fn longer(self, label: &str) -> Vec<Cow<'static, str>> {
        if self.used == 0 {
            return Vec::new();
        }
        vec![
            Cow::Owned(format!("{label} {}", self.with_tokens())),
            Cow::Owned(self.with_tokens()),
            Cow::Owned(format!("{label} {}", self.short())),
        ]
    }

    pub(crate) fn summary(self, app: &App) -> String {
        app.tr(MessageId::StatusContextUsage)
            .replace(
                "{percent}",
                self.short().trim_start_matches('~').trim_end_matches('%'),
            )
            .replace("{used}", &format!("{}{}", self.mark(), tokens(self.used)))
            .replace("{max}", &tokens(self.window))
    }

    pub(crate) fn source(self, app: &App) -> Cow<'static, str> {
        app.tr(if self.reported {
            MessageId::OneSeaContextReported
        } else {
            MessageId::OneSeaContextEstimated
        })
    }
}

fn tokens(count: u64) -> String {
    let (scaled, unit) = match count {
        0..1_000 => return count.to_string(),
        1_000..999_500 => (count as f64 / 1_000., "k"),
        _ => (count as f64 / 1_000_000., "M"),
    };
    if scaled < 10. {
        let short = format!("{scaled:.1}");
        format!("{}{unit}", short.trim_end_matches(".0"))
    } else {
        format!("{scaled:.0}{unit}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::test_support::{test_app_with_options, test_tui_options};
    use codewhale_models::{ContentBlock, Message, Role};

    fn app() -> App {
        let mut app = test_app_with_options(test_tui_options("."));
        app.active_route_limits = Some(codewhale_config::route::RouteLimits {
            context_tokens: Some(200_000),
            ..Default::default()
        });
        app.api_messages =
            codewhale_runtime::prompt_zones::AppendLog::from_messages(vec![Message {
                role: Role::User,
                content: vec![ContentBlock::Text {
                    text: "context ".repeat(4_000),
                    cache_control: None,
                }],
            }]);
        app
    }

    #[test]
    fn a_provider_count_and_an_estimate_read_differently() {
        let mut app = app();
        let estimate = ContextReading::from_app(&app).unwrap();
        assert!(!estimate.reported);
        assert!(estimate.short().starts_with('~'), "{}", estimate.short());
        app.last_billed_input_tokens = Some(84_000);
        let billed = ContextReading::from_app(&app).unwrap();
        assert_eq!(billed.short(), "42%");
        assert_eq!(billed.longer("Context")[0], "Context 42% · 84k / 200k");
        app.active_route_limits = Some(codewhale_config::route::RouteLimits {
            context_tokens: Some(1_000_000),
            ..Default::default()
        });
        assert_eq!(
            ContextReading::from_app(&app).unwrap().with_tokens(),
            "8% · 84k / 1M"
        );
        app.last_billed_input_tokens = None;
        assert!(!ContextReading::from_app(&app).unwrap().reported);
    }

    #[test]
    fn cumulative_session_tokens_never_reach_the_meter() {
        let mut app = app();
        app.last_billed_input_tokens = Some(84_000);
        app.session.total_tokens = 9_000_000;
        assert_eq!(ContextReading::from_app(&app).unwrap().used, 84_000);
    }

    #[test]
    fn small_estimates_keep_the_source_and_do_not_read_as_empty() {
        let reading = ContextReading {
            used: 2,
            window: 200_000,
            percent: 0,
            reported: false,
        };
        assert_eq!(reading.short(), "~<1%");
        assert_eq!(reading.summary(&app()), "<1% used (~2 / 200k tokens)");
    }

    #[test]
    fn token_counts_stay_short_at_every_scale() {
        for (count, shown) in [
            (0, "0"),
            (999, "999"),
            (1_500, "1.5k"),
            (84_321, "84k"),
            (999_900, "1M"),
            (1_048_576, "1M"),
            (2_500_000, "2.5M"),
        ] {
            assert_eq!(tokens(count), shown);
        }
    }
}
