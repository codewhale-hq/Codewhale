#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ModelMaker {
    pub id: &'static str,
    pub name: &'static str,
}

const MAKERS: &[(&str, &str, &str)] = &[
    ("deepseek", "deepseek", "DeepSeek"),
    ("glm", "zai", "Z.ai"),
    ("qwen", "qwen", "Qwen"),
    ("gpt", "openai", "OpenAI"),
    ("gemini", "google", "Google"),
    ("gemma", "google", "Google"),
    ("claude", "anthropic", "Anthropic"),
    ("minimax", "minimax", "MiniMax"),
    ("muse", "meta", "Meta"),
    ("kimi", "moonshot", "Moonshot"),
    ("grok", "xai", "xAI"),
    ("step", "stepfun", "StepFun"),
    ("hy", "tencent", "Tencent"),
    ("mimo", "xiaomi", "Xiaomi"),
    ("trinity", "arcee", "Arcee AI"),
];

#[must_use]
pub fn model_maker(family: Option<&str>) -> Option<ModelMaker> {
    let word = family?.split('-').next()?;
    let &(_, id, name) = MAKERS
        .iter()
        .find(|(key, _, _)| key.eq_ignore_ascii_case(word))?;
    Some(ModelMaker { id, name })
}

#[cfg(test)]
mod tests {
    use super::{ModelMaker, model_maker};
    use crate::catalog::{bundled_models_dev_catalog, seed_catalog_offerings};

    #[test]
    fn bundled_provider_rows_have_a_maker_except_the_router() {
        let mut missing = Vec::new();
        for (provider, catalog) in &bundled_models_dev_catalog().providers {
            for (id, row) in &catalog.models {
                if model_maker(row.family.as_deref()).is_none() {
                    missing.push((provider.as_str(), id.as_str(), row.family.as_deref()));
                }
            }
        }
        assert_eq!(missing, [("orcarouter", "orcarouter/free", Some("auto"))]);
    }

    #[test]
    fn every_seeded_offering_has_a_maker_or_is_a_named_exception() {
        const NO_ONE_MAKER: &[(&str, &str)] = &[("orcarouter", "orcarouter/free")];
        let missing: std::collections::BTreeSet<_> = seed_catalog_offerings()
            .iter()
            .filter(|row| model_maker(row.family.as_deref()).is_none())
            .map(|row| (row.provider.as_str(), row.wire_model_id.as_str()))
            .collect();
        assert_eq!(missing.into_iter().collect::<Vec<_>>(), NO_ONE_MAKER);
    }

    #[test]
    fn different_providers_and_series_for_one_model_share_a_maker() {
        for (provider, wire_id) in [
            ("deepseek", "deepseek-v4-pro"),
            ("fireworks", "accounts/fireworks/models/deepseek-v4-pro"),
        ] {
            let row = seed_catalog_offerings()
                .iter()
                .find(|row| row.provider == provider && row.wire_model_id == wire_id)
                .expect("bundled DeepSeek V4 Pro offering");
            assert_eq!(
                model_maker(row.family.as_deref()),
                Some(ModelMaker {
                    id: "deepseek",
                    name: "DeepSeek",
                })
            );
        }
    }

    #[test]
    fn matches_the_whole_first_word_case_insensitively() {
        assert_eq!(model_maker(Some("HY-chat")).unwrap().id, "tencent");
        assert_eq!(model_maker(Some("GLM-5.3-Flash")).unwrap().name, "Z.ai");
        assert_eq!(model_maker(Some("Step")).unwrap().name, "StepFun");
        for family in ["Gemma", "gemini-pro"] {
            assert_eq!(model_maker(Some(family)).unwrap().name, "Google");
        }
        for family in [
            None,
            Some(""),
            Some("auto"),
            Some("hyper"),
            Some("stepwise"),
            Some("unknown-gpt"),
        ] {
            assert_eq!(model_maker(family), None, "{family:?}");
        }
    }
}
