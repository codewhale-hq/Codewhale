//! Whole screens in the new look, and each of its parts on its own.
//!
//! [`SeaDemo`] is the worked example of how a frame goes together: the bar
//! takes its edge, the screen is drawn in what is left, and the pier finishes
//! it. `examples/sea.rs` runs it, with a mouse. `examples/pier.rs` is one whole
//! conversation.

use std::{borrow::Cow, collections::BTreeMap, time::Duration};

use ratatui::{
    buffer::Buffer,
    layout::{Alignment, Rect},
    style::Modifier,
    text::{Line, Span},
    widgets::Widget,
};

use super::Entry;
use crate::{
    ApprovalCard, ApprovalChoice, ApprovalEffect, ApprovalKind, ApprovalScope, ApprovalState,
    ApprovalSubject, Bar, BarFact, BarLayout, BarPreview, BarSize, BarState, BarTab, BarTarget,
    BarTooltip, Beam, ChoiceId, Crumbs, DockIcon, DockIconKind, Glass, Hue, KeyHint, KeyHints,
    Light, LightField, LiveLine, LivingWhale, Lockup, Logo, LogoArt, LogoRow, LogoShow, Look,
    MessageBox, MotionMode, Paint, Picture, Pier, PierFacts, PierState, PierView, Plane, Role,
    ScrollBack, SeaLife, Shelf, ShelfCard, ShelfGroup, ShelfState, State, Step, Table, TableCell,
    TableColumn, TableItem, TableOrder, TableOutcome, TableRow, TableState, Theme, Tide, WhaleMark,
    WhalePose, Wordmark, WorkKind, WorkLine, WorkShape, WorkTarget, WorkbarPanel, WorkbarPlacement,
    YourMessage, glyphs, paint_dusk,
};

/// The screens of the demonstration.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SeaScene {
    #[default]
    Home,
    Conversation,
    Request,
    Models,
    Provider,
    Connect,
    Shapes,
}

impl SeaScene {
    pub const ALL: [Self; 7] = [
        Self::Home,
        Self::Conversation,
        Self::Request,
        Self::Models,
        Self::Provider,
        Self::Connect,
        Self::Shapes,
    ];

    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Home => "home",
            Self::Conversation => "conversation",
            Self::Request => "request",
            Self::Models => "models",
            Self::Provider => "provider",
            Self::Connect => "connect",
            Self::Shapes => "shapes",
        }
    }
}

/// A model someone can use: its id, who made it, who runs it, how much it can hold, and
/// what a million tokens in and out cost.
struct Model {
    id: &'static str,
    by: &'static str,
    from: &'static str,
    context: &'static str,
    price: Option<(f32, f32)>,
}

const fn model(
    id: &'static str,
    by: &'static str,
    from: &'static str,
    context: &'static str,
    price: Option<(f32, f32)>,
) -> Model {
    Model {
        id,
        by,
        from,
        context,
        price,
    }
}

const YOURS: [Model; 9] = [
    model("step-5", "stepfun", "stepfun", "1M", Some((1.05, 3.0))),
    model(
        "deepseek-v4-pro",
        "deepseek",
        "deepseek",
        "1M",
        Some((0.66, 1.98)),
    ),
    model("kimi-k3", "moonshot", "opencode-go", "1M", None),
    model(
        "claude-opus-5-5",
        "anthropic",
        "anthropic",
        "1M",
        Some((4.0, 20.0)),
    ),
    model("glm-5.3", "zai", "opencode-go", "1M", None),
    model(
        "deepseek-flash",
        "deepseek",
        "deepseek",
        "1M",
        Some((0.15, 0.6)),
    ),
    model("GLM-5.4", "zai", "zai", "1M", Some((1.4, 4.4))),
    model(
        "qwen3.8-flash",
        "qwen",
        "openrouter",
        "1M",
        Some((0.15, 0.47)),
    ),
    model(
        "minimax-m3",
        "minimax",
        "openrouter",
        "1M",
        Some((0.3, 1.2)),
    ),
];

/// OpenCode Go's own list, as Codewhale ships it.
const GO: [Model; 14] = [
    model("deepseek-v4-flash", "deepseek", "opencode-go", "1M", None),
    model("glm-5.3-flash", "zai", "opencode-go", "1M", None),
    model("qwen3.8-flash", "qwen", "opencode-go", "1M", None),
    model("glm-5.3", "zai", "opencode-go", "1M", None),
    model("deepseek-v4-pro", "deepseek", "opencode-go", "1M", None),
    model("grok-4.6", "xai", "opencode-go", "500k", None),
    model("qwen3.8-max", "qwen", "opencode-go", "1M", None),
    model("kimi-k3", "moonshot", "opencode-go", "1M", None),
    model("gpt-5.6-luna", "openai-codex", "opencode-go", "1M", None),
    model("hy3", "tencent", "opencode-go", "256k", None),
    model("kimi-k2.7-code", "moonshot", "opencode-go", "262k", None),
    model("minimax-m3", "minimax", "opencode-go", "1M", None),
    model("mimo-v2.5-pro", "xiaomi-mimo", "opencode-go", "", None),
    model("longcat-2.0", "longcat", "opencode-go", "", None),
];

/// A conversation: its id, name, and how long ago.
struct Talk {
    id: &'static str,
    name: &'static str,
    when: &'static str,
    state: State,
}

const TALKS: [Talk; 6] = [
    Talk {
        id: "parser",
        name: "Fix the flaky parser test",
        when: "2m",
        state: State::NeedsYou,
    },
    Talk {
        id: "windows",
        name: "Package for Windows",
        when: "6m",
        state: State::Working,
    },
    Talk {
        id: "clock",
        name: "Tide clock drifts after sleep",
        when: "18m",
        state: State::Ready,
    },
    Talk {
        id: "lexer",
        name: "Explain the lexer to a new hire",
        when: "1h",
        state: State::Done,
    },
    Talk {
        id: "settings",
        name: "Move settings to one file",
        when: "3h",
        state: State::Resting,
    },
    Talk {
        id: "notes",
        name: "Release notes for 2.4",
        when: "Yesterday",
        state: State::Ready,
    },
];

const PLAN: [&str; 3] = [
    "Find the race",
    "Give each thread its own cache",
    "Prove it with 200 runs",
];

fn provider(id: &str) -> &'static str {
    match id {
        "stepfun" => "StepFun",
        "deepseek" => "DeepSeek",
        "opencode-go" => "OpenCode Go",
        "anthropic" => "Anthropic",
        "zai" => "Z.ai",
        "openrouter" => "OpenRouter",
        "qwen" => "Qwen",
        "minimax" => "MiniMax",
        "moonshot" => "Moonshot",
        "xai" => "xAI",
        "openai-codex" => "OpenAI",
        "tencent" => "Tencent",
        "xiaomi-mimo" => "Xiaomi MiMo",
        "longcat" => "Meituan LongCat",
        "huggingface" => "Hugging Face",
        "google" => "Google Gemini",
        "together" => "Together AI",
        "fireworks" => "Fireworks AI",
        "novita" => "Novita AI",
        "ollama" => "Ollama",
        _ => "Another provider",
    }
}

/// "500k" and "1M" as numbers, to put them in order.
fn context_size(words: &str) -> u32 {
    let digits: String = words.chars().filter(char::is_ascii_digit).collect();
    let thousands = if words.ends_with('M') { 1_000 } else { 1 };
    digits.parse::<u32>().unwrap_or(0) * thousands
}

/// Everything the demonstration keeps between frames.
#[derive(Debug, Default)]
pub struct SeaDemo {
    pub scene: SeaScene,
    pub bar: BarState,
    pub table: TableState,
    pub shelf: ShelfState,
    pub percent: u8,
    /// Whose page [`SeaScene::Provider`] is: an id, and whether it is the
    /// company that makes models or the one that runs them.
    pub whose: Option<(&'static str, bool)>,
    pub elapsed: Duration,
    pub still: bool,
    pub show: LogoShow,
    /// Pixels of logos the person running this has, by provider id. The kit
    /// comes with none.
    pub art: BTreeMap<String, LogoArt>,
    /// Pictures already handed to the terminal, by id and size.
    pub pictures: BTreeMap<(String, u16, u16), u32>,
    /// Index of the dock panel currently open in place, if any.
    pub open_panel: Option<usize>,
    pub draft: String,
    /// The whale and the water, as they move.
    pub pier: PierState,
}

impl SeaDemo {
    #[must_use]
    pub fn new(scene: SeaScene) -> Self {
        Self {
            scene,
            percent: 18,
            ..Self::default()
        }
    }

    fn motion(&self) -> MotionMode {
        if self.still {
            MotionMode::Still
        } else {
            MotionMode::Full
        }
    }

    fn logo(&self, id: &'static str, cols: u16, rows: u16) -> Logo<'_> {
        let mut logo = Logo::new(id, provider(id));
        if let Some(art) = self.art.get(id) {
            logo = logo.art(art);
        }
        if let Some(picture) = self.pictures.get(&(id.to_owned(), cols, rows)) {
            logo = logo.picture(Picture::Kitty(*picture));
        }
        logo.show(self.show)
    }

    fn dock_icon(&self, kind: DockIconKind, fill: Option<f32>, quiet: bool) -> DockIcon<'_> {
        let mut icon = DockIcon::new(kind).quiet(quiet).show(self.show);
        if let Some(fill) = fill {
            icon = icon.fill(fill);
        }
        let key = format!("@dock:{}", kind.design_name());
        if let Some(picture) = self.pictures.get(&(key, 2, 1)) {
            icon = icon.picture(Picture::Kitty(*picture));
        }
        icon
    }

    /// Open a dock panel in place, or close it if it is already open.
    pub fn toggle_panel(&mut self, index: usize) {
        if self.open_panel == Some(index) {
            self.open_panel = None;
            self.bar.size = BarSize::Line;
        } else {
            self.open_panel = Some(index);
            self.bar.size = BarSize::Open;
        }
    }

    /// Whether fact `index` is the model fact (opens the model picker).
    #[must_use]
    pub fn is_model_fact(&self, index: usize) -> bool {
        if self.scene == SeaScene::Home {
            index == 0
        } else {
            index == DockIconKind::PANEL_ORDER.len()
        }
    }

    fn tabs(&self) -> Vec<BarTab<'static>> {
        let now = match self.scene {
            SeaScene::Home | SeaScene::Request => State::NeedsYou,
            SeaScene::Conversation => State::Working,
            _ => State::Ready,
        };
        let mut tabs: Vec<BarTab<'static>> = TALKS
            .iter()
            .map(|talk| {
                BarTab::new(talk.id, talk.name)
                    .state(talk.state)
                    .hue(Hue::of(talk.id))
                    .when(talk.when)
            })
            .collect();
        tabs[0].state = Some(now);
        if self.scene == SeaScene::Home {
            tabs.insert(0, BarTab::new("new", "New"));
        } else {
            tabs[0].when = "".into();
        }
        tabs
    }

    fn facts(&self, ascii: bool) -> Vec<BarFact<'_>> {
        let sep = glyphs::pick("·", ascii);
        let minus = glyphs::pick(glyphs::MINUS, ascii);
        if self.scene == SeaScene::Home {
            return vec![
                BarFact::new("model", "Model", "step-5")
                    .logo(self.logo("stepfun", 2, 1))
                    .strong()
                    .keep(9)
                    .summary("step-5 from StepFun")
                    .shortcut("Alt+M"),
                BarFact::new("effort", "Effort", "High").keep(2),
                BarFact::new("folder", "Folder", "tidepool")
                    .role(Role::Accent)
                    .keep(4),
                BarFact::new("branch", "Branch", "main").keep(3),
            ];
        }
        let ctx_fill = f32::from(self.percent) / 100.0;
        vec![
            BarFact::panel(WorkbarPanel::Tasks, "2/3")
                .icon(self.dock_icon(DockIconKind::Tasks, None, false))
                .summary("2 of 3 steps done")
                .shortcut("Alt+1"),
            BarFact::panel(WorkbarPanel::Fleet, "2")
                .icon(self.dock_icon(DockIconKind::Fleet, None, false))
                .summary("2 helpers running")
                .shortcut("Alt+2"),
            BarFact::panel(WorkbarPanel::Terminal, "")
                .icon(self.dock_icon(DockIconKind::Terminal, None, true))
                .summary("No shell open")
                .shortcut("Alt+3"),
            BarFact::panel(WorkbarPanel::Files, "3")
                .icon(self.dock_icon(DockIconKind::Files, None, false))
                .summary("3 files changed")
                .shortcut("Alt+4"),
            BarFact::panel(WorkbarPanel::Context, format!("{}%", self.percent))
                .icon(self.dock_icon(DockIconKind::Context, Some(ctx_fill), false))
                .summary(format!("Context {0}% used", self.percent))
                .shortcut("Alt+5"),
            BarFact::panel(WorkbarPanel::Git, "+5")
                .role(Role::Live)
                .and(format!("{minus}6"), Role::Danger)
                .icon(self.dock_icon(DockIconKind::Git, None, false))
                .summary(format!("main {sep} +5 {minus}6"))
                .shortcut("Alt+6"),
            BarFact::panel(WorkbarPanel::Cost, "$0.08")
                .icon(self.dock_icon(DockIconKind::Cost, None, false))
                .summary("Session spend $0.08")
                .shortcut("Alt+7"),
            BarFact::panel(WorkbarPanel::Jobs, "")
                .icon(self.dock_icon(DockIconKind::Jobs, None, true))
                .summary("No background jobs")
                .shortcut("Alt+8"),
            BarFact::panel(WorkbarPanel::Notes, "")
                .icon(self.dock_icon(DockIconKind::Notes, None, true))
                .summary("No session notes")
                .shortcut("Alt+9"),
            BarFact::new("model", "Model", "step-5")
                .logo(self.logo("stepfun", 2, 1))
                .strong()
                .keep(9)
                .summary("step-5 from StepFun")
                .shortcut("Alt+M"),
        ]
    }

    /// Where the bar is on this frame: ask before handling a pointer.
    pub fn with_bar<R>(&self, look: &Look, then: impl FnOnce(&Bar<'_>) -> R) -> R {
        let (tabs, facts) = (self.tabs(), self.facts(look.theme.ascii()));
        let keys = self.keys();
        let mut bar = Bar::new(&tabs, &facts)
            .about("tidepool on main")
            .state(&self.bar)
            .selected(Some(0))
            .open_fact(self.open_panel)
            .show(self.show)
            .open_rows(4);
        if let Some(whale) = self.pictures.get(&("@whale".to_owned(), 2, 1)) {
            bar = bar.whale(Picture::Kitty(*whale));
        }
        if self.scene == SeaScene::Connect {
            bar = bar.keys(&keys);
        }
        then(&bar)
    }

    fn keys(&self) -> KeyHints {
        KeyHints::new(vec![
            KeyHint::new("Enter", "connect"),
            KeyHint::new("Esc", "close"),
        ])
    }

    /// Draw one whole frame.
    pub fn paint(&mut self, frame: Rect, buf: &mut Buffer, look: &Look) {
        let frame = frame.intersection(buf.area);
        if frame.is_empty() {
            return;
        }
        let theme = &look.theme;
        look.begin(frame, buf);
        let (layout, lit) = self.with_bar(look, |bar| {
            bar.paint(frame, buf, theme);
            (bar.layout(frame), bar.light(frame, theme))
        });
        if self.scene != SeaScene::Home {
            if let Some(panel) = self.open_panel {
                panel_body(panel, &layout, self.percent, buf, theme);
            } else {
                overview(&layout, buf, theme);
            }
        }
        let mut light = LightField::new(frame, layout.surface()).lights(lit);
        let work = match self.scene {
            SeaScene::Conversation => Some(WorkKind::Testing),
            SeaScene::Request => Some(WorkKind::Approving),
            _ => None,
        };
        let facts = PierFacts {
            open: self.scene != SeaScene::Home,
            context: Some(f32::from(self.percent) / 100.0),
            work,
            ..PierFacts::default()
        };
        self.pier.tick(self.elapsed, facts, self.motion());
        let mut view = PierView::new(layout.room(), self.typing().height(frame.width, theme) + 1);
        if self.scene == SeaScene::Conversation {
            // The message, its line of work and the answer, with air between.
            view = view.said(8);
        }
        light = match self.scene {
            SeaScene::Home => self.home(&view, light, buf, look),
            SeaScene::Conversation => self.conversation(&view, light, buf, look),
            SeaScene::Request => self.request(&view, light, buf, look),
            SeaScene::Models => self.models(frame, &layout, &view, light, buf, look),
            SeaScene::Provider => self.provider_page(frame, &layout, &view, light, buf, look),
            SeaScene::Connect => self.connect(&layout, light, buf, look),
            SeaScene::Shapes => self.shapes(&layout, light, buf, look),
        };
        if let Some(tip_area) = self.with_bar(look, |bar| {
            let (tip_area, tip): (Rect, BarTooltip<'_>) = bar.tooltip(frame, theme)?;
            tip.paint(tip_area, buf, theme);
            Some(tip_area)
        }) {
            light = light.dry(tip_area);
        }
        if let Some(preview) = BarPreview::of(&self.bar) {
            preview.paint(frame, buf, theme);
            light = light
                .behind(preview.target(frame), frame, 0.4)
                .light(preview.light(frame));
        }
        if matches!(self.scene, SeaScene::Connect | SeaScene::Shapes) {
            look.finish(&light.context_percent(self.percent), buf);
        } else {
            Pier::new(look, &self.pier, view).finish(light, buf);
        }
    }

    /// What you type in, for this screen.
    fn typing(&self) -> MessageBox<'_> {
        let hint = match self.scene {
            SeaScene::Home => "Describe a task",
            SeaScene::Conversation => "Guide it while it works",
            SeaScene::Request => "Or say what to do instead",
            _ => "Reply",
        };
        MessageBox::new(self.draft.as_str())
            .hint(hint)
            .focused(self.scene != SeaScene::Request)
            .mode("Accept Edits")
    }

    fn home(
        &self,
        view: &PierView,
        light: LightField,
        buf: &mut Buffer,
        look: &Look,
    ) -> LightField {
        let theme = &look.theme;
        let keys = KeyHints::new(vec![
            KeyHint::new("Shift+Tab", "permissions"),
            KeyHint::new("/", "commands"),
        ]);
        self.typing().keys(&keys).paint(view.foot, buf, theme);
        let sky = view.sky();
        if let Some((width, height)) = Wordmark::fits(sky.width, sky.height.saturating_sub(2)) {
            let word = Rect {
                width,
                height,
                ..sky
            };
            Wordmark::new().paint(word, buf, theme);
            let y = word.bottom() + 1;
            let room = usize::from(sky.width);
            let (x, _) = buf.set_stringn(
                sky.x,
                y,
                "~/work/tidepool",
                room,
                theme.fg(Role::Foreground),
            );
            let left = usize::from(sky.right().saturating_sub(x + 2));
            buf.set_stringn(x + 2, y, "main", left, theme.fg(Role::Live));
        }
        // What was left open, a plank each.
        let deck = view.deck();
        for (talk, y) in TALKS.iter().zip(deck.top()..deck.bottom()) {
            let waits = talk.state == State::NeedsYou;
            let mark = if waits { talk.state.glyph() } else { "›" };
            let role = if waits { Role::Attention } else { Role::Hint };
            let mark = glyphs::pick(mark, theme.ascii());
            buf.set_stringn(deck.x, y, mark, usize::from(deck.width), theme.fg(role));
            let room = usize::from(deck.width.saturating_sub(12));
            let name = crate::text::truncate(talk.name, room, theme.ascii());
            buf.set_stringn(deck.x + 2, y, name, room, theme.fg(Role::Foreground));
            Line::from(Span::styled(talk.when, theme.fg(Role::Hint)))
                .right_aligned()
                .render(
                    Rect {
                        y,
                        height: 1,
                        ..deck
                    },
                    buf,
                );
        }
        light
    }

    fn conversation(
        &self,
        view: &PierView,
        light: LightField,
        buf: &mut Buffer,
        look: &Look,
    ) -> LightField {
        let theme = &look.theme;
        let keys = KeyHints::new(vec![KeyHint::new("Esc", "stop")]);
        self.typing().keys(&keys).paint(view.foot, buf, theme);
        LiveLine::new("Running the parser tests")
            .took("9s")
            .clock(self.elapsed, self.motion())
            .paint(view.live(), buf, theme);
        said(view.talk(), "4 steps", buf, theme);
        light
    }

    fn request(
        &self,
        view: &PierView,
        light: LightField,
        buf: &mut Buffer,
        look: &Look,
    ) -> LightField {
        let theme = &look.theme;
        self.typing().paint(view.foot, buf, theme);
        LiveLine::new("Waiting for your approval")
            .waits(true)
            .paint(view.live(), buf, theme);
        let room = column(view.talk());
        let y = said(view.talk(), "4 steps", buf, theme);
        let subject = ApprovalSubject::new(
            ApprovalKind::Command,
            "for i in {1..200}; do cargo test -q -p parser || break; done",
        )
        .cwd("~/tidepool")
        .scope(ApprovalScope::Inside);
        let state = ApprovalState::new(vec![
            ApprovalChoice::new(ChoiceId(1), "Allow once", ApprovalEffect::Grants).char_key('1'),
            ApprovalChoice::allow_session(ChoiceId(2), "Allow for this session").char_key('2'),
            ApprovalChoice::new(ChoiceId(3), "Don't allow", ApprovalEffect::Refuses).char_key('3'),
        ]);
        let card = ApprovalCard::new(&subject, &state).glass(true);
        let area = Rect {
            y,
            height: card
                .height(room.width, theme)
                .min(room.bottom().saturating_sub(y)),
            ..room
        };
        card.paint(area, buf, theme);
        light.light(Light::request(area))
    }

    /// Dim what is behind a pane, draw the pane, and say what room is in it.
    /// Where the open sheet is: as tall as what is in it, and no taller.
    fn sheet_area(&self, layout: &BarLayout) -> Rect {
        let rows = if self.scene == SeaScene::Models {
            self.with_models(|table| table.rows_tall()) + 6
        } else {
            self.with_provider(false, |table| table.rows_tall()) + 11
        };
        layout.sheet(100, rows, Alignment::Right)
    }

    /// The table's own cells in the open sheet, to ask what a pointer is on.
    #[must_use]
    pub fn table_area(&self, layout: &BarLayout) -> Rect {
        let inner = Glass::opened().inner(self.sheet_area(layout));
        let above = if self.scene == SeaScene::Models { 2 } else { 7 };
        let y = inner.y.saturating_add(above).min(inner.bottom());
        Rect {
            y,
            height: inner.bottom().saturating_sub(y + 2),
            ..inner
        }
    }

    fn sheet(
        &self,
        frame: Rect,
        layout: &BarLayout,
        view: &PierView,
        light: LightField,
        buf: &mut Buffer,
        look: &Look,
    ) -> (Rect, LightField) {
        let theme = &look.theme;
        self.typing().paint(view.foot, buf, theme);
        said(view.talk(), "Worked for 24s", buf, theme);
        paint_dusk(layout.content, buf, theme, 0.5);
        let area = self.sheet_area(layout);
        let inner = Glass::opened()
            .shadow(false)
            .bounds(frame)
            .draw(area, buf, theme);
        (inner, light.behind(area, layout.room(), 0.5))
    }

    fn models(
        &mut self,
        frame: Rect,
        layout: &BarLayout,
        view: &PierView,
        light: LightField,
        buf: &mut Buffer,
        look: &Look,
    ) -> LightField {
        let theme = &look.theme;
        let (inner, light) = self.sheet(frame, layout, view, light, buf, look);
        let steps = [Cow::Borrowed("Models")];
        if !inner.is_empty() {
            Crumbs::new(&steps).paint(Rect { height: 1, ..inner }, buf, theme);
        }
        let mut state = self.table;
        let area = self.table_area(layout);
        self.with_models(|table| {
            table.render(area, buf, &mut state, theme);
            foot(
                inner,
                table.hints(&state, area.width, "use", theme),
                buf,
                theme,
            );
        });
        self.table = state;
        light
    }

    /// The table of models, for painting and for handling keys and clicks.
    pub fn with_models<R>(&self, then: impl FnOnce(&Table<'_>) -> R) -> R {
        let columns = [
            TableColumn::new("Made by", 16)
                .needs(84)
                .sorts(TableOrder::Rising),
            TableColumn::new("Provider", 16)
                .needs(60)
                .sorts(TableOrder::Rising),
            TableColumn::new("Context", 8)
                .right()
                .sorts(TableOrder::Falling),
            TableColumn::new("In / out", 16)
                .right()
                .needs(54)
                .sorts(TableOrder::Rising),
        ];
        let models = self.yours();
        let row = |m: &Model| {
            let price = m.price.map_or_else(
                || "In plan".to_owned(),
                |(input, output)| format!("${input:.2} / ${output:.2}"),
            );
            let item = TableItem::new(
                m.id,
                vec![
                    self.company(m.by),
                    self.company(m.from),
                    TableCell::new(m.context),
                    TableCell::new(price),
                ],
            );
            TableRow::Item(if m.id == "step-5" {
                item.mark(glyphs::CURRENT, Role::Accent)
            } else {
                item
            })
        };
        let group = |label: &'static str, count| TableRow::Group {
            label: label.into(),
            count,
        };
        let mut rows = Vec::new();
        if self.table.sorted.is_some() {
            rows.extend(models.into_iter().map(row));
        } else {
            rows.push(group("In use", None));
            rows.push(row(models[0]));
            rows.push(group("Pinned", Some(3)));
            rows.extend(models[1..4].iter().map(|m| row(m)));
            rows.push(group("Used lately", None));
            rows.extend(models[4..].iter().map(|m| row(m)));
        }
        let mut table = Table::new("Model", &columns, &rows).show(self.show);
        if matches!(self.table.sorted, Some((0, _))) {
            table = table.by(0);
        }
        then(&table)
    }

    /// A company's name and logo, and the way to its page.
    fn company(&self, id: &'static str) -> TableCell<'_> {
        TableCell::new(provider(id))
            .logo(self.logo(id, 2, 1))
            .leads(format!("see {}", provider(id)))
    }

    /// Your models, in the order the table shows them.
    fn yours(&self) -> Vec<&'static Model> {
        let mut models: Vec<&Model> = YOURS.iter().collect();
        if let Some((column, order)) = self.table.sorted {
            models.sort_by(|a, b| {
                let price = |m: &Model| m.price.map_or(f32::MAX, |p| p.1);
                let order_of = match column {
                    0 => provider(a.by).cmp(provider(b.by)),
                    1 => provider(a.from).cmp(provider(b.from)),
                    3 => price(a).total_cmp(&price(b)),
                    _ => a.context.cmp(b.context),
                };
                if order == TableOrder::Falling {
                    order_of.reverse()
                } else {
                    order_of
                }
            });
        }
        models
    }

    fn page_of(&self) -> (&'static str, bool) {
        self.whose.unwrap_or(("opencode-go", false))
    }

    /// The models on a company's page. A provider's are gathered by who made
    /// them, a maker's by who runs them.
    fn theirs(&self) -> Vec<&'static Model> {
        let (id, makes) = self.page_of();
        let mut models: Vec<&Model> = GO
            .iter()
            .chain(&YOURS)
            .filter(|m| if makes { m.by == id } else { m.from == id })
            .collect();
        models.sort_by_key(|m| {
            let other = if makes { m.from } else { m.by };
            (provider(other).to_lowercase(), m.id)
        });
        models.dedup_by_key(|m| (m.id, m.from));
        if let Some((1, order)) = self.table.sorted {
            models.sort_by_key(|m| context_size(m.context));
            if order == TableOrder::Falling {
                models.reverse();
            }
        }
        models
    }

    /// Go where a table led. A name is a door to that company's page.
    pub fn follow(&mut self, outcome: TableOutcome) {
        let to = match (self.scene, outcome) {
            (SeaScene::Models, TableOutcome::Followed { item, column }) => {
                self.yours().get(item).map(|m| {
                    if column == 0 {
                        (m.by, true)
                    } else {
                        (m.from, false)
                    }
                })
            }
            (SeaScene::Provider, TableOutcome::Followed { item, .. }) => {
                let makes = self.page_of().1;
                self.theirs()
                    .get(item)
                    .map(|m| if makes { (m.from, false) } else { (m.by, true) })
            }
            (SeaScene::Provider, TableOutcome::Back) => {
                self.scene = SeaScene::Models;
                self.table = TableState::default();
                return;
            }
            (_, TableOutcome::Back | TableOutcome::Chose(_)) => {
                self.scene = SeaScene::Conversation;
                self.table = TableState::default();
                return;
            }
            _ => None,
        };
        if to.is_some() {
            self.whose = to;
            self.scene = SeaScene::Provider;
            self.table = TableState::default();
        }
    }

    fn provider_page(
        &mut self,
        frame: Rect,
        layout: &BarLayout,
        view: &PierView,
        light: LightField,
        buf: &mut Buffer,
        look: &Look,
    ) -> LightField {
        let theme = &look.theme;
        let (inner, light) = self.sheet(frame, layout, view, light, buf, look);
        let steps = [
            Cow::Borrowed("Models"),
            Cow::Borrowed(provider(self.page_of().0)),
        ];
        if !inner.is_empty() {
            Crumbs::new(&steps).paint(Rect { height: 1, ..inner }, buf, theme);
        }
        let head = Rect {
            y: inner.y.saturating_add(2).min(inner.bottom()),
            height: 4.min(inner.height.saturating_sub(2)),
            ..inner
        };
        let logo = Rect {
            width: 8.min(head.width),
            ..head
        };
        let (id, makes) = self.page_of();
        self.logo(id, 8, 4).paint(logo, buf, theme);
        let live = theme.fg(Role::Live);
        let muted = theme.fg(Role::Muted);
        let mark = glyphs::pick(glyphs::CURRENT, theme.ascii());
        let bold = theme.fg(Role::Foreground).add_modifier(Modifier::BOLD);
        let count = self.theirs().len();
        let plural = if count == 1 { "" } else { "s" };
        let mut lines = vec![Line::styled(provider(id), bold)];
        if makes {
            lines.push(Line::styled(
                format!("Makes {count} model{plural} you can use"),
                muted,
            ));
        } else {
            lines.push(Line::from(vec![
                Span::styled(mark, live),
                Span::styled(" Connected", theme.fg(Role::Foreground)),
            ]));
            lines.push(Line::styled(
                format!("Runs {count} model{plural} you can use"),
                muted,
            ));
        }
        for (i, line) in lines.into_iter().enumerate() {
            let row = Rect {
                x: head.x.saturating_add(10),
                y: head.y.saturating_add(i as u16),
                width: head.width.saturating_sub(10),
                height: 1,
            };
            if row.y < head.bottom() && !row.is_empty() {
                line.render(row, buf);
            }
        }
        let mut state = self.table;
        let area = self.table_area(layout);
        self.with_provider(theme.ascii(), |table| {
            table.render(area, buf, &mut state, theme);
            foot(
                inner,
                table.hints(&state, area.width, "use", theme),
                buf,
                theme,
            );
        });
        self.table = state;
        light
    }

    /// One provider's models.
    pub fn with_provider<R>(&self, ascii: bool, then: impl FnOnce(&Table<'_>) -> R) -> R {
        let makes = self.page_of().1;
        let columns = [
            TableColumn::new(if makes { "Provider" } else { "Made by" }, 20).needs(44),
            TableColumn::new("Context", 9)
                .right()
                .sorts(TableOrder::Falling),
        ];
        let dash = glyphs::pick("–", ascii);
        let rows: Vec<TableRow<'_>> = self
            .theirs()
            .into_iter()
            .map(|m| {
                let context = if m.context.is_empty() {
                    dash
                } else {
                    m.context
                };
                TableRow::Item(TableItem::new(
                    m.id,
                    vec![
                        self.company(if makes { m.from } else { m.by }),
                        TableCell::new(context),
                    ],
                ))
            })
            .collect();
        let mut table = Table::new("Model", &columns, &rows).show(self.show);
        if self.table.sorted.is_none() {
            table = table.by(0);
        }
        then(&table)
    }

    fn connect(
        &mut self,
        layout: &BarLayout,
        light: LightField,
        buf: &mut Buffer,
        look: &Look,
    ) -> LightField {
        let theme = &look.theme;
        let area = connect_area(layout.content);
        let steps = [Cow::Borrowed("Connect a provider")];
        if layout.content.height > 1 {
            let title = Rect {
                y: layout.content.y + 1,
                height: 1,
                ..area
            };
            Crumbs::new(&steps).paint(title, buf, theme);
        }
        let mut state = self.shelf;
        self.with_shelf(|shelf| shelf.render(area, buf, &mut state, theme));
        self.shelf = state;
        light
    }

    /// Everyone you could connect.
    pub fn with_shelf<R>(&self, then: impl FnOnce(&Shelf<'_>) -> R) -> R {
        let card = |id: &'static str, note: &'static str, action: &'static str| ShelfCard {
            logo: self.logo(id, 6, 3),
            name: provider(id).into(),
            note: note.into(),
            action: action.into(),
        };
        let groups = [
            ShelfGroup {
                label: "Sign in, no key needed".into(),
                cards: vec![
                    card("openai-codex", "ChatGPT", "Sign in"),
                    card("xai", "4 models", "Sign in"),
                ],
            },
            ShelfGroup {
                label: "With a key".into(),
                cards: vec![
                    card("fireworks", "1 model", "Add a key"),
                    card("google", "15 models", "Add a key"),
                    card("huggingface", "Many makers", "Add a key"),
                    card("novita", "1 model", "Add a key"),
                    card("together", "2 models", "Add a key"),
                    card("minimax", "4 models", "Add a key"),
                    card("moonshot", "6 models", "Add a key"),
                    card("xiaomi-mimo", "2 models", "Add a key"),
                ],
            },
            ShelfGroup {
                label: "On this computer".into(),
                cards: vec![card("ollama", "Free", "Check for it")],
            },
        ];
        then(&Shelf::new(&groups).show(self.show))
    }

    fn shapes(
        &self,
        layout: &BarLayout,
        light: LightField,
        buf: &mut Buffer,
        look: &Look,
    ) -> LightField {
        shapes(layout.content, buf, look, self.elapsed, self.motion());
        light
    }
}

/// The area the shelf of the demonstration is drawn in.
#[must_use]
pub fn connect_area(content: Rect) -> Rect {
    let column = column(content);
    Rect {
        y: content.y + 3,
        height: content.height.saturating_sub(4),
        ..column
    }
}

/// The reading column: never wider than people read comfortably.
fn column(content: Rect) -> Rect {
    let edge = 2.min(content.width / 8);
    Rect {
        x: content.x + edge,
        width: content.width.saturating_sub(2 * edge).min(112),
        ..content
    }
}

/// The bar's open room: in a strip, lined up with the words under it.
fn bar_room(layout: &BarLayout) -> Rect {
    let body = layout.body;
    if layout.upright() || body.is_empty() {
        return body;
    }
    let words = column(layout.content);
    Rect {
        x: words.x + 2,
        width: words.width.saturating_sub(4),
        ..body
    }
}

/// The start of a conversation, and the first free row under it.
fn said(talk: Rect, work: &str, buf: &mut Buffer, theme: &Theme) -> u16 {
    let room = column(talk).intersection(buf.area);
    if room.is_empty() {
        return room.y;
    }
    let mut y = room.y;
    let mut put = |part: &dyn Paint, indent: u16, buf: &mut Buffer| {
        let area = Rect {
            x: room.x + indent.min(room.width),
            width: room.width.saturating_sub(indent),
            y,
            height: part
                .height(room.width.saturating_sub(indent), theme)
                .min(room.bottom().saturating_sub(y)),
        };
        if !area.is_empty() {
            part.paint(area, buf, theme);
        }
        y = (area.bottom() + 1).min(room.bottom());
    };
    let asked =
        "The parser test is flaky. It fails about one run in five. Find out why and fix it.";
    put(&YourMessage::new(asked), 0, buf);
    let minus = glyphs::pick(glyphs::MINUS, theme.ascii());
    let line = WorkLine::new(work.to_owned())
        .fact("1 file changed", Role::Muted)
        .and("+5", Role::Live)
        .and(format!("{minus}11"), Role::Danger);
    put(&line, YourMessage::INDENT, buf);
    let answer = [
        "It's a race. The tokenizer cache is one static for the whole process, so parallel",
        "tests overwrite each other. I'll give each thread its own cache.",
    ];
    for line in answer {
        if y < room.bottom() && room.width > 4 {
            let width = usize::from(room.width - 2);
            buf.set_stringn(room.x + 2, y, line, width, theme.fg(Role::Foreground));
            y += 1;
        }
    }
    (y + 1).min(room.bottom())
}

fn foot(inner: Rect, mut hints: Vec<KeyHint>, buf: &mut Buffer, theme: &Theme) {
    if inner.is_empty() {
        return;
    }
    hints.push(KeyHint::new("Esc", "close"));
    let row = Rect {
        y: inner.bottom().saturating_sub(1),
        height: 1,
        ..inner
    };
    KeyHints::new(hints).paint(row, buf, theme);
}

/// What an open bar has room for: the host draws whatever it likes here. In a
/// column it is the plan; across the screen there is room for more.
fn overview(layout: &BarLayout, buf: &mut Buffer, theme: &Theme) {
    let area = bar_room(layout).intersection(buf.area);
    if area.height < 4 || area.width < 4 {
        return;
    }
    if matches!(
        layout.place,
        WorkbarPlacement::Left | WorkbarPlacement::Right
    ) {
        let area = Rect {
            y: area.bottom() - 4,
            ..area
        };
        let bold = theme.fg(Role::Foreground).add_modifier(Modifier::BOLD);
        buf.set_string(area.x, area.y, "Plan", bold);
        for (i, step) in PLAN.into_iter().enumerate() {
            let y = area.y + 1 + i as u16;
            let (mark, role, ink) = if i < 2 {
                (glyphs::DONE, Role::Live, theme.fg(Role::Muted))
            } else {
                (glyphs::CURRENT, Role::Accent, bold)
            };
            buf.set_string(area.x, y, glyphs::pick(mark, theme.ascii()), theme.fg(role));
            let room = usize::from(area.width.saturating_sub(2));
            buf.set_string(
                area.x + 2,
                y,
                crate::text::truncate(step, room, theme.ascii()),
                ink,
            );
        }
        return;
    }
    let wide = area.width / 3;
    let bold = theme.fg(Role::Foreground).add_modifier(Modifier::BOLD);
    let done = theme.fg(Role::Live);
    let muted = theme.fg(Role::Muted);
    let tick = glyphs::pick(glyphs::DONE, theme.ascii());
    let now = glyphs::pick(glyphs::CURRENT, theme.ascii());
    let current = theme.fg(Role::Accent);
    let columns: [(&str, [(&str, &str); 3]); 3] = [
        ("Plan", [(tick, PLAN[0]), (tick, PLAN[1]), (now, PLAN[2])]),
        ("Changed", [("", "cache.rs"), ("", "Cargo.toml"), ("", "")]),
        (
            "Also open",
            [
                ("", "Package for Windows"),
                ("", "Tide clock drifts"),
                ("", ""),
            ],
        ),
    ];
    for (i, (head, rows)) in columns.into_iter().enumerate() {
        let x = area.x + i as u16 * wide;
        let room = usize::from(wide.saturating_sub(2));
        buf.set_stringn(x, area.y, head, room, bold);
        for (j, (mark, words)) in rows.into_iter().enumerate() {
            let y = area.y + 1 + j as u16;
            if y >= area.bottom() || words.is_empty() {
                break;
            }
            let shift = if mark.is_empty() { 0 } else { 2 };
            let ink = if mark == now { current } else { done };
            buf.set_string(x, y, mark, ink);
            buf.set_stringn(x + shift, y, words, room - usize::from(shift), muted);
        }
    }
}

fn panel_body(panel: usize, layout: &BarLayout, percent: u8, buf: &mut Buffer, theme: &Theme) {
    let area = bar_room(layout).intersection(buf.area);
    if area.width < 12 || area.height < 2 {
        return;
    }
    let kind = DockIconKind::PANEL_ORDER
        .get(panel)
        .copied()
        .unwrap_or(DockIconKind::Tasks);
    let bold = theme.fg(Role::Foreground).add_modifier(Modifier::BOLD);
    let muted = theme.fg(Role::Muted);
    let done = theme.fg(Role::Live);
    let tick = glyphs::pick(glyphs::DONE, theme.ascii());
    let now = glyphs::pick(glyphs::CURRENT, theme.ascii());
    let current = theme.fg(Role::Accent);
    let minus = glyphs::pick(glyphs::MINUS, theme.ascii());
    let room = usize::from(area.width);
    // A strip has the lit tab right above it, and says the name there.
    let strip = !layout.upright();
    if !strip {
        buf.set_stringn(area.x, area.y, kind.label(), room, bold);
    }
    let lines: Vec<(&str, String)> = match kind {
        DockIconKind::Tasks => vec![
            (tick, PLAN[0].to_owned()),
            (tick, PLAN[1].to_owned()),
            (now, PLAN[2].to_owned()),
        ],
        DockIconKind::Fleet => vec![
            (tick, "researcher: scanning cache.rs".to_owned()),
            (now, "verifier: running cargo test".to_owned()),
        ],
        DockIconKind::Files => vec![
            (" ", "src/cache.rs".to_owned()),
            (" ", "Cargo.toml".to_owned()),
            (" ", "tests/cache.rs".to_owned()),
        ],
        DockIconKind::Context => vec![(
            " ",
            format!("{percent}% of 200k tokens used in this conversation"),
        )],
        DockIconKind::Git => vec![
            (" ", format!("main: +5 {minus}6 across 2 files")),
            (" ", "clean index, no untracked files".to_owned()),
        ],
        DockIconKind::Cost => vec![(" ", "$0.08 across 4 turns (step-5)".to_owned())],
        _ => vec![(
            " ",
            kind.panel()
                .map_or("", WorkbarPanel::empty_label)
                .to_owned(),
        )],
    };
    for (j, (mark, text_line)) in lines.into_iter().enumerate() {
        let y = area.y.saturating_add(u16::from(!strip) + j as u16);
        if y >= area.bottom() {
            break;
        }
        let shift = if mark.trim().is_empty() { 0 } else { 2 };
        if shift > 0 {
            let ink = if mark == now { current } else { done };
            buf.set_string(area.x, y, mark, ink);
        }
        buf.set_stringn(
            area.x.saturating_add(shift),
            y,
            text_line,
            room.saturating_sub(usize::from(shift)),
            muted,
        );
    }
}

fn dock_icons(area: Rect, buf: &mut Buffer, theme: &Theme) {
    let area = area.intersection(buf.area);
    if area.is_empty() {
        return;
    }
    let label_ink = theme.fg(Role::Muted);
    for (i, kind) in DockIconKind::ALL.into_iter().enumerate() {
        let col = i as u16 % 5;
        let row = i as u16 / 5;
        let x = area
            .x
            .saturating_add(2)
            .saturating_add(col.saturating_mul(15));
        let y = area
            .y
            .saturating_add(1)
            .saturating_add(row.saturating_mul(5));
        if x >= area.right() || y >= area.bottom() {
            continue;
        }
        let fill = (kind == DockIconKind::Context).then_some(0.62);
        let mut text_icon = DockIcon::new(kind).show(LogoShow::Letters);
        let mut dots_icon = DockIcon::new(kind).show(LogoShow::Dots);
        if let Some(fill) = fill {
            text_icon = text_icon.fill(fill);
            dots_icon = dots_icon.fill(fill);
        }
        text_icon.paint(Rect::new(x, y, 2, 1).intersection(area), buf, theme);
        let label_x = x.saturating_add(3);
        if label_x < area.right() {
            let room = usize::from(area.right() - label_x).min(11);
            buf.set_stringn(label_x, y, kind.label(), room, label_ink);
        }
        let dot_y = y.saturating_add(1);
        if dot_y < area.bottom() {
            dots_icon.paint(Rect::new(x, dot_y, 4, 2).intersection(area), buf, theme);
        }
    }
    let ctx_y = area.y.saturating_add(11);
    if ctx_y < area.bottom() {
        for (i, fill) in [0.0_f32, 0.5, 1.0].into_iter().enumerate() {
            let x = area
                .x
                .saturating_add(2)
                .saturating_add((i as u16).saturating_mul(6));
            if x >= area.right() {
                break;
            }
            DockIcon::new(DockIconKind::Context)
                .fill(fill)
                .show(LogoShow::Letters)
                .paint(Rect::new(x, ctx_y, 2, 1).intersection(area), buf, theme);
        }
        let qx = area.x.saturating_add(22);
        if qx < area.right() {
            DockIcon::new(DockIconKind::Terminal)
                .quiet(true)
                .show(LogoShow::Letters)
                .paint(Rect::new(qx, ctx_y, 2, 1).intersection(area), buf, theme);
        }
    }
}

fn shapes(area: Rect, buf: &mut Buffer, look: &Look, elapsed: Duration, motion: MotionMode) {
    let area = area.intersection(buf.area);
    if area.is_empty() {
        return;
    }
    let theme = &look.theme;
    let across = (area.width / 21).max(1);
    for (i, kind) in WorkKind::ALL.into_iter().enumerate() {
        let (col, row) = (i as u16 % across, i as u16 / across);
        let x = area
            .x
            .saturating_add(2)
            .saturating_add(col.saturating_mul(21));
        let y = area
            .y
            .saturating_add(1)
            .saturating_add(row.saturating_mul(7));
        if x >= area.right() || y.saturating_add(6) > area.bottom() {
            break;
        }
        let spot = Rect {
            x,
            y,
            width: 12.min(area.right().saturating_sub(x)),
            height: 5,
        };
        WorkShape::new(&look.coat, kind)
            .count(if kind == WorkKind::Delegating { 3 } else { 1 })
            .clock(elapsed, motion)
            .paint(spot, buf, theme);
        let label_room = usize::from(area.right().saturating_sub(spot.x)).min(19);
        if label_room > 0 && spot.bottom() < area.bottom() {
            buf.set_stringn(
                spot.x,
                spot.bottom(),
                kind.words(),
                label_room,
                theme.fg(Role::Muted),
            );
        }
    }
}

/// A demonstration frame at rest, for the catalogue.
fn still(scene: SeaScene, bar: BarState, area: Rect, buf: &mut Buffer, theme: &Theme) {
    let look = Look::new(*theme);
    let mut demo = SeaDemo::new(scene);
    demo.bar = bar;
    demo.still = true;
    demo.elapsed = Duration::from_millis(3_200);
    demo.paint(area, buf, &look);
}

fn at(place: WorkbarPlacement, size: BarSize) -> BarState {
    BarState::new(place, size)
}

fn home(area: Rect, buf: &mut Buffer, theme: &Theme) {
    let bar = at(WorkbarPlacement::Top, BarSize::Line);
    still(SeaScene::Home, bar, area, buf, theme);
}

fn home_bottom(area: Rect, buf: &mut Buffer, theme: &Theme) {
    let bar = at(WorkbarPlacement::Bottom, BarSize::Line);
    still(SeaScene::Home, bar, area, buf, theme);
}

fn bar_top(area: Rect, buf: &mut Buffer, theme: &Theme) {
    let bar = at(WorkbarPlacement::Top, BarSize::Line);
    still(SeaScene::Conversation, bar, area, buf, theme);
}

fn bar_left(area: Rect, buf: &mut Buffer, theme: &Theme) {
    let bar = at(WorkbarPlacement::Left, BarSize::Open);
    still(SeaScene::Conversation, bar, area, buf, theme);
}

fn bar_right(area: Rect, buf: &mut Buffer, theme: &Theme) {
    let bar = at(WorkbarPlacement::Right, BarSize::Open);
    still(SeaScene::Conversation, bar, area, buf, theme);
}

fn bar_bottom(area: Rect, buf: &mut Buffer, theme: &Theme) {
    let bar = at(WorkbarPlacement::Bottom, BarSize::Line);
    still(SeaScene::Conversation, bar, area, buf, theme);
}

fn bar_open(area: Rect, buf: &mut Buffer, theme: &Theme) {
    let bar = at(WorkbarPlacement::Top, BarSize::Open);
    still(SeaScene::Conversation, bar, area, buf, theme);
}

fn bar_marks(area: Rect, buf: &mut Buffer, theme: &Theme) {
    let bar = at(WorkbarPlacement::Left, BarSize::Line);
    still(SeaScene::Conversation, bar, area, buf, theme);
}

fn bar_closed(area: Rect, buf: &mut Buffer, theme: &Theme) {
    let bar = at(WorkbarPlacement::Top, BarSize::Closed);
    still(SeaScene::Conversation, bar, area, buf, theme);
}

fn request(area: Rect, buf: &mut Buffer, theme: &Theme) {
    let bar = at(WorkbarPlacement::Top, BarSize::Line);
    still(SeaScene::Request, bar, area, buf, theme);
}

fn models(area: Rect, buf: &mut Buffer, theme: &Theme) {
    let bar = at(WorkbarPlacement::Top, BarSize::Line);
    still(SeaScene::Models, bar, area, buf, theme);
}

fn models_left(area: Rect, buf: &mut Buffer, theme: &Theme) {
    let bar = at(WorkbarPlacement::Left, BarSize::Line);
    still(SeaScene::Models, bar, area, buf, theme);
}

fn provider_page(area: Rect, buf: &mut Buffer, theme: &Theme) {
    let bar = at(WorkbarPlacement::Top, BarSize::Line);
    still(SeaScene::Provider, bar, area, buf, theme);
}

fn connect(area: Rect, buf: &mut Buffer, theme: &Theme) {
    let bar = at(WorkbarPlacement::Top, BarSize::Line);
    still(SeaScene::Connect, bar, area, buf, theme);
}

fn screen(name: &'static str, draw: fn(Rect, &mut Buffer, &Theme)) -> Entry {
    Entry {
        name,
        width: 120,
        height: 32,
        draw,
    }
}

pub(crate) fn entries() -> Vec<Entry> {
    vec![
        screen("sea-home", home),
        screen("sea-home-bottom", home_bottom),
        screen("sea-bar-top", bar_top),
        screen("sea-bar-left", bar_left),
        screen("sea-bar-right", bar_right),
        screen("sea-bar-bottom", bar_bottom),
        screen("sea-bar-open", bar_open),
        screen("sea-bar-marks", bar_marks),
        screen("sea-bar-closed", bar_closed),
        Entry {
            name: "sea-bar-dock",
            width: 120,
            height: 32,
            draw: |area, buf, theme| {
                let look = Look::new(*theme);
                let mut demo = SeaDemo::new(SeaScene::Conversation);
                demo.bar = at(WorkbarPlacement::Top, BarSize::Open);
                demo.bar.hovered = Some(BarTarget::Fact(4));
                demo.open_panel = Some(0);
                demo.still = true;
                demo.elapsed = Duration::from_millis(3_200);
                demo.paint(area, buf, &look);
            },
        },
        Entry {
            name: "dock-icons",
            width: 80,
            height: 14,
            draw: dock_icons,
        },
        Entry {
            name: "sea-bar-moving",
            width: 120,
            height: 32,
            draw: |area, buf, theme| {
                let mut bar = at(WorkbarPlacement::Top, BarSize::Line);
                bar.pick_up();
                bar.handle_key(crossterm::event::KeyCode::Right.into());
                still(SeaScene::Conversation, bar, area, buf, theme);
            },
        },
        screen("sea-request", request),
        screen("sea-models", models),
        screen("sea-models-left", models_left),
        screen("sea-provider", provider_page),
        screen("sea-connect", connect),
        Entry {
            name: "work-shapes",
            width: 110,
            height: 29,
            draw: |area, buf, theme| {
                let motion = MotionMode::Still;
                shapes(area, buf, &Look::new(*theme), Duration::ZERO, motion);
            },
        },
        Entry {
            name: "glass",
            width: 64,
            height: 15,
            draw: glass,
        },
        Entry {
            name: "beam",
            width: 48,
            height: 4,
            draw: beam,
        },
        Entry {
            name: "tide",
            width: 48,
            height: 4,
            draw: tide,
        },
        Entry {
            name: "living-whale",
            width: 116,
            height: 13,
            draw: whales,
        },
        Entry {
            name: "sea-life",
            width: 120,
            height: 24,
            draw: |area, buf, theme| {
                let look = Look::new(*theme);
                look.begin(area, buf);
                let bar = crate::Surface::Open;
                look.finish(&LightField::new(area, bar).context_percent(36), buf);
                SeaLife::new(0.36).paint(area, buf, theme);
            },
        },
        Entry {
            name: "work-line",
            width: 84,
            height: 14,
            draw: work_lines,
        },
        Entry {
            name: "live-line",
            width: 60,
            height: 3,
            draw: |area, buf, theme| {
                let row = |y| {
                    Rect {
                        y: area.y + y,
                        height: 1,
                        ..area
                    }
                    .intersection(area)
                };
                LiveLine::new("Running the parser tests")
                    .took("9s")
                    .clock(Duration::from_millis(700), MotionMode::Full)
                    .paint(row(0), buf, theme);
                LiveLine::new("Waiting for your answer")
                    .waits(true)
                    .paint(row(2), buf, theme);
            },
        },
        Entry {
            name: "whale-lockup",
            width: 80,
            height: 11,
            draw: |area, buf, theme| {
                Lockup::new(&Look::new(*theme).coat).paint(area, buf, theme);
            },
        },
        Entry {
            name: "whale-marks",
            width: 72,
            height: 15,
            draw: marks,
        },
        Entry {
            name: "wordmark",
            width: 82,
            height: 7,
            draw: |area, buf, theme| Wordmark::new().paint(area, buf, theme),
        },
        Entry {
            name: "logo-letters",
            width: 60,
            height: 5,
            draw: letters,
        },
        Entry {
            name: "logo-dots",
            width: 40,
            height: 7,
            draw: dotted,
        },
        Entry {
            name: "crumbs",
            width: 48,
            height: 1,
            draw: |area, buf, theme| {
                let steps = ["Models", "DeepSeek", "deepseek-v4-pro"].map(Cow::Borrowed);
                Crumbs::new(&steps).hovered(Some(1)).paint(area, buf, theme);
            },
        },
        Entry {
            name: "table",
            width: 72,
            height: 14,
            draw: |area, buf, theme| table(None, area, buf, theme),
        },
        Entry {
            name: "table-door",
            width: 72,
            height: 14,
            draw: |area, buf, theme| table(Some(0), area, buf, theme),
        },
        Entry {
            name: "table-narrow",
            width: 34,
            height: 14,
            draw: |area, buf, theme| table(Some(0), area, buf, theme),
        },
        Entry {
            name: "shelf",
            width: 80,
            height: 16,
            draw: |area, buf, theme| {
                let demo = SeaDemo::new(SeaScene::Connect);
                demo.with_shelf(|shelf| shelf.paint(area, buf, theme));
            },
        },
        Entry {
            name: "hues",
            width: 60,
            height: 2,
            draw: |area, buf, theme| {
                let area = area.intersection(buf.area);
                if area.is_empty() {
                    return;
                }
                for (i, hue) in Hue::ALL.into_iter().enumerate() {
                    let x = area.x.saturating_add(i as u16 * 9);
                    if x >= area.right() {
                        break;
                    }
                    let name = format!("{hue:?}");
                    let room = usize::from(area.right().saturating_sub(x));
                    if room > 0 {
                        buf.set_stringn(x, area.y, name, room, theme.hue(hue));
                    }
                }
            },
        },
    ]
}

fn table(column: Option<usize>, area: Rect, buf: &mut Buffer, theme: &Theme) {
    let mut demo = SeaDemo::new(SeaScene::Models);
    demo.table.selected = 2;
    demo.table.column = column;
    let mut state = demo.table;
    demo.with_models(|table| table.render(area, buf, &mut state, theme));
}

fn beam(area: Rect, buf: &mut Buffer, theme: &Theme) {
    let area = area.intersection(buf.area);
    if area.is_empty() {
        return;
    }
    let row = Rect { height: 1, ..area };
    Beam::new().paint(row, buf, theme);
    if area.width > 2 {
        buf.set_stringn(
            area.x + 2,
            area.y,
            "Selected row",
            usize::from(area.width - 2),
            theme.fg(Role::Foreground).add_modifier(Modifier::BOLD),
        );
    }
    if area.height >= 3 {
        let even = Rect {
            y: area.y + 2,
            height: 1,
            ..area
        };
        Beam::new().even().paint(even, buf, theme);
    }
}

fn glass(area: Rect, buf: &mut Buffer, theme: &Theme) {
    let area = area.intersection(buf.area);
    if area.is_empty() {
        return;
    }
    let width = 30.min(area.width);
    for (i, plane) in [Plane::Quiet, Plane::Yours, Plane::Raised, Plane::Picked]
        .into_iter()
        .enumerate()
    {
        let x = area
            .x
            .saturating_add((i as u16 % 2).saturating_mul(width.saturating_add(2)));
        let y = area.y.saturating_add((i as u16 / 2).saturating_mul(7));
        if x >= area.right() || y >= area.bottom() {
            continue;
        }
        let pane = Rect {
            x,
            y,
            width,
            height: 6,
        }
        .intersection(area);
        let inner = Glass::new(plane)
            .title(plane.name())
            .aside("8s")
            .draw(pane, buf, theme);
        if !inner.is_empty() {
            buf.set_stringn(
                inner.x,
                inner.y,
                "One step off the water",
                usize::from(inner.width),
                theme.fg(Role::Muted),
            );
        }
    }
}

fn tide(area: Rect, buf: &mut Buffer, theme: &Theme) {
    let area = area.intersection(buf.area);
    if area.is_empty() {
        return;
    }
    for (i, percent) in [0_u8, 18, 64, 97].into_iter().enumerate() {
        let y = area.y.saturating_add(i as u16);
        if y >= area.bottom() || area.width < 12 {
            break;
        }
        let words = format!("{percent}%");
        buf.set_string(area.x, y, words, theme.fg(Role::Muted));
        let line = Rect::new(area.x + 6, y, area.width - 6, 1);
        Tide::new(f32::from(percent) / 100.0).paint(line, buf, theme);
    }
}

/// The whale letting go: the logo, a breath, a stretch, and a full stroke.
fn whales(area: Rect, buf: &mut Buffer, theme: &Theme) {
    let area = area.intersection(buf.area);
    let look = Look::new(*theme);
    let poses = [
        WhalePose::rest(),
        WhalePose::rest().loose(0.2).tail(24.0),
        WhalePose::rest().loose(0.4).tail(-30.0),
        WhalePose::rest().loose(WhalePose::LOOSEST).tail(40.0),
    ];
    let wide = area.width / poses.len() as u16;
    for (i, pose) in poses.into_iter().enumerate() {
        let spot = Rect {
            x: area.x + i as u16 * wide,
            width: wide.saturating_sub(2),
            ..area
        };
        LivingWhale::new(&look.coat)
            .pose(pose)
            .paint(spot, buf, theme);
    }
}

/// One line for a turn: closed, open, and the one that says room was made.
fn work_lines(area: Rect, buf: &mut Buffer, theme: &Theme) {
    let area = area.intersection(buf.area);
    let minus = glyphs::pick(glyphs::MINUS, theme.ascii());
    let steps = [
        Step::new("Thought for 4s", ""),
        Step::new("Read", "crates/parser/src/cache.rs").result("13 lines", Role::Hint),
        Step::new("Changed", "crates/parser/src/cache.rs")
            .result("+5", Role::Live)
            .result(format!("{minus}11"), Role::Danger),
        Step::new("Ran the parser tests", "")
            .result("1 failed", Role::Danger)
            .state(State::Failed),
    ];
    let done = |words: &'static str| {
        WorkLine::new(words)
            .fact("1 file changed", Role::Muted)
            .and("+5", Role::Live)
            .and(format!("{minus}11"), Role::Danger)
    };
    let lines = [
        WorkLine::new("3 steps"),
        done("Worked for 24s"),
        done("Worked for 24s")
            .fact("1 failed", Role::Danger)
            .open(&steps)
            .hovered(Some(WorkTarget::Step(2))),
        WorkLine::new("Made room"),
    ];
    let mut y = area.y;
    for line in &lines {
        let height = line.height(area.width, theme);
        if y + height > area.bottom() {
            break;
        }
        line.paint(Rect { y, height, ..area }, buf, theme);
        y += height + 1;
    }
    ScrollBack::new(40, 12).thumb(1.0).paint(area, buf, theme);
}

fn marks(area: Rect, buf: &mut Buffer, theme: &Theme) {
    let area = area.intersection(buf.area);
    if area.is_empty() {
        return;
    }
    let look = Look::new(*theme);
    let mut x = area.x;
    for cols in [8, 12, 17, 24] {
        let Some(mark) = WhaleMark::for_area(&look.coat, cols, area.height) else {
            continue;
        };
        let (width, height) = mark.size();
        if x.saturating_add(width) > area.right() {
            break;
        }
        mark.paint(Rect::new(x, area.y, width, height), buf, theme);
        x = x.saturating_add(width).saturating_add(3);
    }
}

const NAMES: [(&str, &str); 7] = [
    ("opencode-go", "OpenCode Go"),
    ("moonshot", "Moonshot/Kimi"),
    ("qwen", "Qwen"),
    ("minimax", "MiniMax"),
    ("mistral", "Mistral AI"),
    ("nvidia-nim", "NVIDIA NIM"),
    ("ollama", "Ollama"),
];

fn letters(area: Rect, buf: &mut Buffer, theme: &Theme) {
    let area = area.intersection(buf.area);
    if area.is_empty() {
        return;
    }
    let logos: Vec<Logo<'_>> = NAMES
        .iter()
        .map(|(id, name)| Logo::new(*id, name))
        .collect();
    let row = Rect { height: 1, ..area };
    LogoRow::new(&logos).paint(row, buf, theme);
    if area.height < 5 {
        return;
    }
    let mut x = area.x;
    for (logo, (cols, rows)) in logos.iter().zip([(8, 4), (8, 4), (6, 3), (6, 3), (6, 3)]) {
        if x.saturating_add(cols) > area.right() {
            break;
        }
        logo.paint(Rect::new(x, area.y + 1, cols, rows), buf, theme);
        x = x.saturating_add(cols).saturating_add(2);
    }
}

/// Stand-in artwork, since this kit carries nobody's logo: a ring in open
/// water, and a bar on a plate.
fn dotted(area: Rect, buf: &mut Buffer, theme: &Theme) {
    let area = area.intersection(buf.area);
    if area.is_empty() {
        return;
    }
    let draw = |pixel: &dyn Fn(f32, f32) -> [u8; 4]| {
        let rgba = (0..64 * 64)
            .flat_map(|i| pixel((i % 64) as f32 / 63.0 - 0.5, (i / 64) as f32 / 63.0 - 0.5))
            .collect();
        LogoArt::new(64, 64, rgba)
    };
    let ring = draw(&|x, y| {
        let r = x.hypot(y);
        if (0.28..0.48).contains(&r) {
            [120, 210, 255, 255]
        } else {
            [0; 4]
        }
    });
    let plate = draw(&|x, y| {
        if (x + y).abs() < 0.14 && x.abs() < 0.34 {
            [255, 240, 230, 255]
        } else {
            [178, 72, 40, 255]
        }
    });
    let mut x = area.x;
    for art in [&ring, &plate].into_iter().flatten() {
        for (cols, rows) in [(6, 3), (8, 4)] {
            if x.saturating_add(cols) > area.right() || rows > area.height {
                return;
            }
            Logo::new("sample", "Sample Logo")
                .art(art)
                .show(LogoShow::Dots)
                .paint(Rect::new(x, area.y, cols, rows), buf, theme);
            x = x.saturating_add(cols).saturating_add(2);
        }
    }
}
