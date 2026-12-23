use fluent_bundle::{FluentBundle, FluentResource};
use std::collections::BTreeMap;

pub fn messages(lang: &str) -> BTreeMap<&'static str, String> {
    let mut result = BTreeMap::new();
    for (id, source) in [
        ("en", include_str!("../../locales/en/main.ftl")),
        ("ko", include_str!("../../locales/ko/main.ftl")),
    ] {
        if id != "en" && !lang.starts_with(id) {
            continue;
        }
        let mut bundle = FluentBundle::new(vec![id.parse().unwrap()]);
        bundle
            .add_resource(FluentResource::try_new(source.into()).unwrap())
            .unwrap();
        for key in [
            "new",
            "show",
            "quit",
            "pin",
            "fold",
            "expand",
            "hide",
            "empty",
            "placeholder",
            "editor",
            "error",
            "unsupported",
            "color",
            "yellow",
            "blue",
            "green",
            "pink",
            "purple",
            "gray",
            "folder",
            "invalid",
            "readonly",
            "storage-error",
            "conflict",
            "first",
            "second",
            "both",
        ] {
            if let Some(pattern) = bundle.get_message(key).and_then(|msg| msg.value()) {
                result.insert(
                    key,
                    bundle
                        .format_pattern(pattern, None, &mut vec![])
                        .into_owned(),
                );
            }
        }
    }
    result
}

#[test]
fn language_fallback() {
    assert_eq!(messages("ko-KR")["fold"], "접기");
    assert_eq!(messages("ja-JP")["fold"], "Fold");
}
