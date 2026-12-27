use super::*;

#[test]
fn docs_links_answer_topics_and_point_to_the_published_index() {
    assert_eq!(DOCS_INDEX_URL, "https://codewhale.net/llms.txt");
    let hits = search_docs("providers");
    assert_eq!(hits[0].url, "https://codewhale.net/en/models");
    let hits = search_docs("mcp server");
    assert!(
        hits.iter().any(|hit| hit.url.ends_with("/docs/mcp")),
        "{hits:?}"
    );
    for topic in DOC_TOPICS {
        assert!(
            topic.url.starts_with("https://codewhale.net/"),
            "{}: {}",
            topic.slug,
            topic.url
        );
    }
    for link in search_docs("configuration") {
        assert!(link.url.starts_with("https://codewhale.net/"), "{link:?}");
    }
    assert!(search_docs("zzzznotatopic").is_empty());
    assert!(search_docs("  ").is_empty());
}
