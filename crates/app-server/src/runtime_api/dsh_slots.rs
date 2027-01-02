use std::fmt;
use std::sync::OnceLock;

use serde::Deserialize;
use serde::de::{Deserializer, MapAccess, Visitor};

use super::plugins::PLUGIN_UI_SEATS;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DshSeat {
    Seat(&'static str),
    Unsupported(&'static str),
}

#[derive(Deserialize)]
struct Table<'a> {
    #[serde(borrow, deserialize_with = "in_order")]
    slots: Vec<(&'a str, Slot<'a>)>,
}

/// The order decides which key a seat offers first, so it is the file's.
fn in_order<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<(&'de str, Slot<'de>)>, D::Error> {
    struct Slots;
    impl<'de> Visitor<'de> for Slots {
        type Value = Vec<(&'de str, Slot<'de>)>;

        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter.write_str("a map of slot keys")
        }

        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
            let mut slots = Vec::new();
            while let Some(slot) = map.next_entry()? {
                slots.push(slot);
            }
            Ok(slots)
        }
    }
    deserializer.deserialize_map(Slots)
}

#[derive(Deserialize)]
struct Slot<'a> {
    decision: &'a str,
    seat: Option<&'a str>,
    reason: Option<&'a str>,
}

fn read(table: &'static str) -> Result<Vec<(&'static str, DshSeat)>, String> {
    let table: Table<'static> = serde_json::from_str(table).map_err(|error| error.to_string())?;
    table
        .slots
        .into_iter()
        .map(|(key, slot)| {
            let seat = match (slot.decision, slot.seat, slot.reason) {
                ("seat", Some(name), _) => PLUGIN_UI_SEATS
                    .into_iter()
                    .find(|seat| *seat == name)
                    .map(DshSeat::Seat),
                ("planned" | "none", _, Some(reason)) => Some(DshSeat::Unsupported(reason)),
                _ => None,
            };
            seat.map(|seat| (key, seat))
                .ok_or_else(|| format!("DSH slot `{key}` has no usable decision"))
        })
        .collect()
}

/// Every DSH slot key and the Codewhale seat that takes it, or why none does.
pub(super) fn dsh_seat_table() -> &'static [(&'static str, DshSeat)] {
    static TABLE: OnceLock<Vec<(&'static str, DshSeat)>> = OnceLock::new();
    TABLE.get_or_init(|| {
        read(codewhale_plugins::activation::DSH_SLOTS).unwrap_or_else(|error| {
            tracing::error!(%error, "the DSH slot table is unreadable; no DSH view is served");
            Vec::new()
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_slot_has_a_seat_or_a_reason() {
        let table = read(codewhale_plugins::activation::DSH_SLOTS).unwrap();
        assert_eq!(table.len(), 167);
        assert_eq!(table[0].0, "plugins.bundle.config");
        let seated = table
            .iter()
            .filter(|(_, seat)| matches!(seat, DshSeat::Seat(_)))
            .count();
        assert_eq!(seated, 40);
        let of = |key: &str| table.iter().find(|(name, _)| *name == key).unwrap().1;
        assert_eq!(
            of("sidebar.right.pane.tab"),
            DshSeat::Seat("workpane.panel")
        );
        assert!(matches!(of("contextMenu.icon"), DshSeat::Unsupported(_)));
        assert!(matches!(of("sidebar.schedule"), DshSeat::Unsupported(_)));
        assert!(matches!(
            of("conversation.approval.detail"),
            DshSeat::Unsupported(_)
        ));
    }

    #[test]
    fn a_seat_codewhale_does_not_have_is_refused() {
        assert!(read(r#"{"slots":{"main":{"decision":"seat","seat":"nowhere"}}}"#).is_err());
        assert!(read(r#"{"slots":{"main":{"decision":"planned","seat":"later"}}}"#).is_err());
    }
}
