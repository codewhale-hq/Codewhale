use super::*;

#[test]
fn docs_index_answers_topics_with_site_links() {
    let hits = search_docs("providers");
    assert_eq!(hits[0].url, "https://codewhale.net/en/models");
    let hits = search_docs("mcp server");
    assert!(
        hits.iter().any(|hit| hit.url.ends_with("/docs/mcp")),
        "{hits:?}"
    );
    for page in DOC_PAGES.iter() {
        assert!(page.url.starts_with("https://codewhale.net/"), "{page:?}");
    }
    assert!(search_docs("zzzznotatopic").is_empty());
    assert!(search_docs("  ").is_empty());
}
