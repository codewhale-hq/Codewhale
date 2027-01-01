use std::borrow::Cow;

use ratatui::layout::Rect;

use super::{Bar, BarFact, BarTarget, BarTooltip, Plan, PlannedFact};
use crate::text;

struct Item {
    index: usize,
    width: usize,
    compact: bool,
    bare: bool,
    open: bool,
    long: Option<usize>,
}

impl Item {
    fn least(&self, fact: &BarFact<'_>) -> usize {
        let mark = if fact.has_mark() && !self.bare { 3 } else { 0 };
        if self.open {
            let value = fact.value_width();
            8 + mark + value + usize::from(value > 0)
        } else {
            mark + 4
        }
    }
}

impl Bar<'_> {
    const TITLE: u16 = 32;

    pub(super) fn hidden_tabs(&self) -> usize {
        self.beyond
    }

    pub(super) fn more_words(&self, count: usize) -> String {
        self.words.more.replace("{count}", &count.to_string())
    }

    fn tab_width(&self, index: usize) -> u16 {
        let tab = &self.tabs[index];
        let mark = if tab.state.is_some() { 6 } else { 4 };
        let close = if tab.page { 2 } else { 0 };
        let width = text::width(&text::display_safe(&tab.label)).saturating_add(mark + close);
        u16::try_from(width).unwrap_or(u16::MAX).max(Self::TAB_MIN)
    }

    pub(super) fn plan_compact(&self, line: Rect, start: u16, end: u16) -> Plan {
        let at = |x: u16, width: u16| Rect {
            x,
            width: width.min(line.right().saturating_sub(x)),
            ..line
        };
        let room = usize::from(end.saturating_sub(start));
        let gap = if line.width < 140 { 1 } else { 2 };
        let current = self.selected.filter(|i| *i < self.tabs.len());
        let others: Vec<usize> = (0..self.tabs.len())
            .filter(|i| Some(*i) != current)
            .collect();
        let want = current.map_or(0, |i| usize::from(self.tab_width(i).min(Self::TITLE)));
        let floor = match line.width {
            0..60 => 10,
            60..100 => 16,
            _ => 20,
        };
        let hidden = others.len().saturating_add(self.hidden_tabs());
        let mut fresh = 3;
        let more = (hidden > 0)
            .then(|| format!("+{hidden}"))
            .filter(|label| label.len() + 1 + fresh <= room);
        let title_room =
            room.saturating_sub(fresh + more.as_ref().map_or(0, |label| label.len() + 1) + 1);
        let mut mine = if title_room >= usize::from(Self::TAB_MIN) {
            want.min(floor).min(title_room)
        } else {
            0
        };
        let controls = |mine: usize, more: &Option<String>, fresh: usize| {
            mine + usize::from(mine > 0)
                + more.as_ref().map_or(0, |label| text::width(label) + 1)
                + fresh
        };
        let limit = room.saturating_sub(controls(mine, &more, fresh) + gap);
        let mut items = self.compact_facts(line.width, limit, gap);
        let total = |items: &[Item]| {
            items.iter().map(|item| item.width).sum::<usize>() + gap * items.len().saturating_sub(1)
        };
        let mut spare = limit.saturating_sub(total(&items));

        let wide = text::width(&text::display_safe(&self.words.new_short)) + 4;
        if !self.words.new_short.is_empty() && spare >= wide - fresh {
            spare -= wide - fresh;
            fresh = wide;
        }
        for item in items
            .iter_mut()
            .filter(|item| !item.compact && !item.bare && !item.open)
        {
            let fact = &self.facts[item.index];
            let mark = if fact.has_mark() { 3 } else { 0 };
            if let Some((form, width)) = fact
                .longer
                .iter()
                .enumerate()
                .map(|(form, value)| (form, mark + text::width(&text::display_safe(value))))
                .find(|(_, width)| *width > item.width && width - item.width <= spare)
            {
                spare -= width - item.width;
                item.width = width;
                item.long = Some(form);
            }
        }
        let grown = if mine > 0 {
            (want - mine).min(spare)
        } else {
            0
        };
        mine += grown;
        spare -= grown;
        let shown = (spare / 17).min(others.len());
        let each = spare.checked_div(shown).unwrap_or(0).min(24);
        let left = hidden - shown;
        let more = more.filter(|_| left > 0).map(|_| {
            let short = format!("+{left}");
            let long = self.words.more.replace("{count}", &short);
            if shown == 0
                && self.words.more.contains("{count}")
                && text::width(&long) <= short.len() + spare
            {
                long
            } else {
                short
            }
        });

        let mut plan = Plan::default();
        let mut x = start;
        for (i, _) in self.tabs.iter().enumerate() {
            let width = if Some(i) == current {
                mine as u16
            } else if others
                .iter()
                .position(|o| *o == i)
                .is_some_and(|n| n < shown)
            {
                self.tab_width(i).min(each as u16 - 1)
            } else {
                continue;
            };
            if width == 0 {
                continue;
            }
            plan.tabs.push((i, at(x, width)));
            x += width + 1;
        }
        if let Some(label) = more {
            let width = text::width(&label) as u16;
            plan.more = Some((left, at(x, width)));
            plan.more_label = Some(label);
            x += width + 1;
        }
        plan.new_tab = Some(at(x, fresh as u16));
        let mut x = end.saturating_sub(total(&items) as u16);
        for item in items {
            plan.facts.push(PlannedFact {
                index: item.index,
                area: at(x, item.width as u16),
                compact: item.compact,
                open: item.open,
                bare: item.bare,
                long: item.long,
            });
            x += (item.width + gap) as u16;
        }
        plan
    }

    fn compact_facts(&self, line: u16, room: usize, gap: usize) -> Vec<Item> {
        let mut items: Vec<_> = (0..self.facts.len())
            .filter(|&index| self.fact_visible(index))
            .map(|index| {
                let open = self.open_fact == Some(index);
                Item {
                    index,
                    width: self.facts[index].strip_width(open),
                    compact: false,
                    bare: false,
                    open,
                    long: None,
                }
            })
            .collect();
        let over = |items: &[Item]| {
            (items.iter().map(|item| item.width).sum::<usize>()
                + gap * items.len().saturating_sub(1))
            .saturating_sub(room)
        };
        let shrink = |items: &mut [Item]| {
            for open in [false, true] {
                let excess = over(items);
                if let Some(item) = items
                    .iter_mut()
                    .find(|item| item.open == open && (item.open || self.facts[item.index].strong))
                {
                    let least = item.least(&self.facts[item.index]);
                    item.width -= excess.min(item.width.saturating_sub(least));
                }
            }
        };
        let drop = |items: &mut Vec<Item>, all: bool| {
            let least = items
                .iter()
                .enumerate()
                .filter(|(_, item)| {
                    let fact = &self.facts[item.index];
                    all || !(item.open || fact.strong || fact.steady && !fact.is_empty_value())
                })
                .min_by_key(|(_, item)| {
                    let fact = &self.facts[item.index];
                    (item.open, fact.strong, fact.steady, fact.keep)
                });
            let Some((at, _)) = least else { return false };
            items.remove(at);
            true
        };

        while over(&items) > 0 {
            let least = items
                .iter()
                .enumerate()
                .filter(|(_, item)| {
                    let fact = &self.facts[item.index];
                    !fact.has_mark() && !fact.strong && !fact.steady && !item.open
                })
                .min_by_key(|(_, item)| self.facts[item.index].keep)
                .map(|(at, _)| at);
            let Some(least) = least else { break };
            items.remove(least);
        }
        while over(&items) > 0 {
            let least = items
                .iter_mut()
                .filter(|item| {
                    let fact = &self.facts[item.index];
                    item.width > 2 && fact.has_mark() && !fact.strong && !fact.steady && !item.open
                })
                .min_by_key(|item| self.facts[item.index].keep);
            let Some(item) = least else { break };
            item.compact = true;
            item.width = 2;
        }
        if line >= 80 {
            shrink(&mut items);
        }
        while over(&items) > 0 && drop(&mut items, false) {}
        if over(&items) > 0 {
            for item in &mut items {
                let fact = &self.facts[item.index];
                if fact.steady && !item.open && fact.has_mark() && !fact.is_empty_value() {
                    item.bare = true;
                    item.width = fact.value_width();
                }
            }
        }
        shrink(&mut items);
        while over(&items) > 0 && drop(&mut items, true) {}
        items
    }

    pub(super) fn control_tip(
        &self,
        target: BarTarget,
        plan: &Plan,
        bounds: Rect,
    ) -> Option<(Rect, BarTooltip<'static>)> {
        let owned = |text: &Cow<'static, str>| Cow::Owned(text.to_string());
        let place = |index: usize| {
            plan.tabs
                .iter()
                .find(|(i, _)| *i == index)
                .map(|(_, area)| *area)
        };
        let (area, name, shortcut, summary) = match target {
            BarTarget::NewTab => (
                plan.new_tab?,
                owned(&self.words.new_tab),
                owned(&self.words.new_key),
                owned(&self.words.new_hint),
            ),
            BarTarget::MoreTabs => {
                let (count, area) = plan.more?;
                (
                    area,
                    owned(&self.words.list),
                    owned(&self.words.list_key),
                    Cow::Owned(self.more_words(count)),
                )
            }
            BarTarget::Tab(index) => {
                let current = self.selected == Some(index);
                (
                    place(index)?,
                    Cow::Owned(self.tabs.get(index)?.label.to_string()),
                    if current {
                        owned(&self.words.list_key)
                    } else {
                        Cow::Borrowed("")
                    },
                    if current {
                        owned(&self.words.switch_hint)
                    } else {
                        owned(&self.words.open_hint)
                    },
                )
            }
            _ => return None,
        };
        if summary.is_empty() {
            return None;
        }
        Some((
            area,
            BarTooltip {
                name,
                shortcut,
                summary,
                bounds,
            },
        ))
    }
}
