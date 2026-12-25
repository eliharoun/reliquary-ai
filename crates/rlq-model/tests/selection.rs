#![forbid(unsafe_code)]
use rlq_model::*;
fn file(path: &str, split: Option<(u64, u64)>) -> Candidate<'_> {
    Candidate {
        path,
        facts: Facts {
            architecture: Some("llama".into()),
            split,
            tensors: 1,
            ..Facts::default()
        },
    }
}
#[test]
fn f05_f16_shards_and_ambiguity() {
    let first = "a/model-Q4_K_M-00001-of-00002.gguf";
    let second = "a/model-Q4_K_M-00002-of-00002.gguf";
    let one = || file(first, Some((0, 2)));
    let two = || file(second, Some((1, 2)));
    assert!(variants(&[one()]).is_err());
    assert!(variants(&[one(), one()]).is_err());
    assert!(variants(&[one(), file(second, Some((0, 2)))]).is_err());
    assert!(
        variants(&[
            one(),
            file("b/model-Q4_K_M-00002-of-00002.gguf", Some((1, 2)))
        ])
        .is_err()
    );
    let input = [
        two(),
        file("Q8_0.gguf", None),
        one(),
        file("mmproj-f16.gguf", None),
        file("dflash-Q4_K_M.gguf", None),
    ];
    let Ok(v) = variants(&input) else {
        panic!("valid shards")
    };
    assert_eq!(v.len(), 2);
    assert_eq!(
        v.first().map(|x| x.paths.clone()),
        Some(vec![first, second])
    );
    assert!(preferred(&v).is_ok());
    let ambiguous = [file("a-Q4_K_M.gguf", None), file("b-Q4_K_M.gguf", None)];
    assert!(
        variants(&ambiguous)
            .and_then(|v| preferred(&v).map(|_| ()))
            .is_err()
    );
}
#[test]
fn f16_inert_roles() {
    for (path, kind) in [
        ("LICENSE", Role::Licence),
        ("adapter_model.safetensors", Role::Adapter),
        ("foo-mtp.gguf", Role::Helper),
        ("mmproj.gguf", Role::Projector),
        ("chat_template.jinja", Role::Template),
        ("README.md", Role::Card),
        ("tokenizer.model", Role::Tokenizer),
        ("script.py", Role::Optional),
        ("evil.pkl", Role::Optional),
    ] {
        assert_eq!(role(path, None), kind);
    }
}
#[test]
fn f16_index() {
    let bytes = br#"{"weight_map":{"a":"s.safetensors","b":"s.safetensors"}}"#;
    let shards =
        std::collections::BTreeMap::from([("s.safetensors", vec!["a".to_owned(), "b".to_owned()])]);
    assert!(validate_index(bytes, &shards).is_ok());
    for bad in [
        br#"{"weight_map":{"a":"../s.safetensors"}}"#.as_slice(),
        br#"{"weight_map":{"a":"s.safetensors"}}"#,
        br#"{"weight_map":{"a":"s.safetensors","a":"s.safetensors"}}"#,
    ] {
        assert!(validate_index(bad, &shards).is_err());
    }
}

#[test]
fn f16_complete_chat_and_vision() {
    let facts = Facts {
        architecture: Some("llama".into()),
        tensors: 1,
        tokenizer: true,
        template: true,
        ..Facts::default()
    };
    let present = [Role::Card, Role::Licence];
    assert!(assess(&facts, &present, false).is_empty());
    assert_eq!(assess(&facts, &present, true), [Role::Projector]);
    assert_eq!(assess(&facts, &[], false), [Role::Licence, Role::Card]);
    assert_eq!(
        projector(&["mmproj-q8_0.gguf", "mmproj-f16.gguf"]),
        Ok("mmproj-f16.gguf")
    );
    assert!(projector(&["a-mmproj-q8.gguf", "b-mmproj-q8.gguf"]).is_err());
    assert!(projector(&["unrelated.gguf"]).is_err());
}

#[test]
fn f05_originals() {
    assert_eq!(original("model.bin", true, false), Selection::Redundant);
    assert_eq!(original("metal/weights", true, true), Selection::Keep);
    assert_eq!(original("config.json", true, false), Selection::Keep);
    assert_eq!(original("LICENSE", true, false), Selection::Keep);
    assert_eq!(original("weights.pt", false, false), Selection::ArchiveOnly);
    assert_eq!(original("train.py", true, false), Selection::ArchiveOnly);
}

#[test]
fn f05_conflicting_evidence() {
    let a = file("model-00001-of-00002.gguf", Some((0, 2)));
    let mut b = file("model-00002-of-00002.gguf", Some((1, 2)));
    b.facts.architecture = Some("other".into());
    assert!(variants(&[a, b]).is_err());
    assert_eq!(role("adapter-mmproj.gguf", None), Role::Ambiguous);
    assert_eq!(role("mmproj2.GGUF", None), Role::Projector);
    assert_eq!(role("test-MTPv2.gguf", None), Role::Helper);
    assert_eq!(role("README.gguf", None), Role::Weights);
    assert!(variants(&[file("group-of-models/x.GGUF", None)]).is_ok_and(|v| v.len() == 1));
}

#[test]
fn f05_provisional_families_do_not_mix_or_substitute() {
    let a = "weights/m-Q4_K_M-00001-of-00002.gguf";
    let b = "weights/m-Q4_K_M-00002-of-00002.gguf";
    let q8 = "m-Q8_0.gguf";
    let paths = [b, q8, "mmproj-Q4_K_M.gguf", "draft-Q4_K_M.gguf", a];
    for label in ["gguf", "q4_k_m", a] {
        assert_eq!(choose_gguf(paths, label), Ok(vec![a, b]));
    }
    assert_eq!(choose_gguf(paths, "Q8_0"), Ok(vec![q8]));
    for label in ["Q4", "missing", "draft-Q4_K_M.gguf", "mmproj-Q4_K_M.gguf"] {
        assert!(choose_gguf(paths, label).is_err());
    }
    assert!(choose_gguf([a, q8], "gguf").is_err());
    assert!(choose_gguf([a, b, a], "gguf").is_err());
    assert!(choose_gguf([a, b, "other-Q4_K_M.gguf"], "gguf").is_err());
    assert!(choose_gguf([a, "other/m-Q4_K_M-00002-of-00002.gguf"], "q4_k_m").is_err());
    assert!(choose_gguf(["a-Q4_K_More.gguf"], "q4_k_m").is_err());
    assert_eq!(choose_gguf(["a-Q4_K_More.gguf", q8], "gguf"), Ok(vec![q8]));
}
