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
    ("mistral", "mistral", "Mistral"),
    ("llama", "meta", "Meta"),
    ("hunyuan", "tencent", "Tencent"),
];

#[must_use]
pub fn model_maker(family: Option<&str>) -> Option<ModelMaker> {
    let word = family?.split('-').next()?;
    let &(_, id, name) = MAKERS
        .iter()
        .find(|(key, _, _)| key.eq_ignore_ascii_case(word))?;
    Some(ModelMaker { id, name })
}

const OWNERS: &[(&str, &str)] = &[
    ("moonshotai", "moonshot"),
    ("x-ai", "xai"),
    ("z-ai", "zai"),
    ("zai-org", "zai"),
    ("zhipuai", "zai"),
    ("meta-llama", "meta"),
    ("arcee-ai", "arcee"),
    ("xiaomimimo", "xiaomi"),
    ("deepseek-ai", "deepseek"),
    ("minimaxai", "minimax"),
    ("mistralai", "mistral"),
    ("alibaba", "qwen"),
    ("zhipu", "zai"),
];

fn reviewed_maker(family: super::reviewed::ModelFamily) -> Option<ModelMaker> {
    use super::reviewed::ModelFamily as Family;
    let id = match family {
        Family::DeepSeek => "deepseek",
        Family::Anthropic => "anthropic",
        Family::OpenAi | Family::OpenAiCodex => "openai",
        Family::Google => "google",
        Family::Xai => "xai",
        Family::Zai => "zai",
        Family::Minimax => "minimax",
        Family::Qwen => "qwen",
        Family::Moonshot => "moonshot",
        Family::XiaomiMimo => "xiaomi",
        Family::Stepfun => "stepfun",
        Family::Meta => "meta",
        Family::Arcee => "arcee",
        Family::Mistral => "mistral",
        Family::Together | Family::Other => return None,
    };
    maker_by_id(id)
}

fn maker_by_id(owner: &str) -> Option<ModelMaker> {
    let &(_, id, name) = MAKERS
        .iter()
        .find(|(_, id, _)| id.eq_ignore_ascii_case(owner))?;
    Some(ModelMaker { id, name })
}

#[must_use]
pub fn offering_maker(offering: &super::CatalogOffering) -> Option<ModelMaker> {
    if let Some(maker) = model_maker(offering.family.as_deref()) {
        return Some(maker);
    }
    let canonical = offering.canonical_model.as_deref()?.trim();
    if let Some((owner, _)) = canonical.split_once('/') {
        let owner = OWNERS
            .iter()
            .find(|(alias, _)| alias.eq_ignore_ascii_case(owner))
            .map_or(owner, |&(_, id)| id);
        if let Some(maker) = maker_by_id(owner) {
            return Some(maker);
        }
    }
    let intrinsic = &super::reviewed::bundled_reviewed().intrinsic;
    let row = intrinsic.get(&canonical.to_ascii_lowercase())?;
    let family = row.family.or_else(|| {
        let base = row.canonical_id.as_deref()?;
        intrinsic.get(&base.to_ascii_lowercase())?.family
    })?;
    reviewed_maker(family)
}

#[cfg(test)]
mod tests {
    use super::{ModelMaker, model_maker, offering_maker};
    use crate::catalog::CatalogOffering;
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
    fn every_bundled_model_has_a_maker_or_is_named_as_an_exception() {
        const NO_ONE_MAKER: &[(&str, &str)] = &[("orcarouter", "orcarouter/free")];
        let missing: std::collections::BTreeSet<_> = seed_catalog_offerings()
            .iter()
            .filter(|row| offering_maker(row).is_none())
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
    fn serving_a_known_wire_id_alone_does_not_identify_the_maker() {
        let offering = CatalogOffering {
            provider: "openai".to_owned(),
            wire_model_id: "deepseek-v4-pro".to_owned(),
            ..CatalogOffering::default()
        };
        assert_eq!(offering_maker(&offering), None);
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

    #[test]
    fn a_missing_family_uses_the_canonical_owner_and_never_the_provider() {
        let maker = |provider: &str, family: Option<&str>, canonical: Option<&str>| {
            offering_maker(&CatalogOffering {
                provider: provider.to_owned(),
                wire_model_id: "gpt-lookalike".to_owned(),
                family: family.map(str::to_owned),
                canonical_model: canonical.map(str::to_owned),
                ..CatalogOffering::default()
            })
            .map(|maker| maker.id)
        };
        assert_eq!(
            maker("fireworks", None, Some("moonshotai/kimi-k3")),
            Some("moonshot")
        );
        assert_eq!(maker("fireworks", None, Some("OpenAI/new")), Some("openai"));
        assert_eq!(
            maker("fireworks", Some("glm"), Some("openai/new")),
            Some("zai")
        );
        assert_eq!(
            maker("other", None, Some("mistralai/small")),
            Some("mistral")
        );
        assert_eq!(
            maker("other", None, Some("mistral-large-latest")),
            Some("mistral")
        );
        assert_eq!(
            maker("other", None, Some("DEEPSEEK-V4-PRO")),
            Some("deepseek")
        );
        assert_eq!(maker("other", None, Some("deepseek-v4-pro-private")), None);
        assert_eq!(maker("other", None, Some("mistral-proxy/small")), None);
        assert_eq!(maker("openai", None, None), None);
        assert_eq!(maker("openai", None, Some("gpt-lookalike")), None);
        assert_eq!(maker("openai", None, Some("someone/gpt-5")), None);
    }
}
