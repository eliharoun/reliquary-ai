#![forbid(unsafe_code)]
use rlq_vault::paths::*;
#[test]
fn hostile_names() {
    let mut cases = vec![
        "",
        ".",
        "..",
        "/a",
        "x/",
        "x//b",
        "./x",
        "../x",
        "x/../a",
        "x/./a",
        "a\\b",
        "a:b",
        "C:/x",
        "\\\\host",
        "<",
        ">",
        "|",
        "?",
        "*",
        "\"",
        "x.",
        "x ",
        "\0",
        "\n",
        "\r",
        "\t",
        "\u{202e}",
        "\u{2067}",
        "NUL.txt",
        "con",
        "CONIN$",
        "conout$.exe",
        "aux.bin",
        "PRN",
        "con .x",
        "COM¹",
        "LPT².dat",
    ]
    .into_iter()
    .map(str::to_string)
    .collect::<Vec<_>>();
    for i in 1..=9 {
        cases.push(format!("x/CoM{i}.bin"));
        cases.push(format!("lpt{i}"));
    }
    assert!(cases.len() > 40);
    for path in cases {
        assert!(!valid(&path), "{path:?}")
    }
    assert!(valid("files/LoRA model/Café 01.gguf"));
}
#[test]
fn alias_conflicts() {
    for paths in [
        ["a", "A"],
        ["a/x", "A/y"],
        ["x", "x/y"],
        ["x/y", "x"],
        ["café", "cafe\u{301}"],
        ["ß", "SS"],
        ["x", "x"],
    ] {
        assert!(!distinct(paths));
    }
    assert!(distinct(["a/x", "a/y", "b/x"]));
    assert_eq!(slug("Qwen-GGUF"), "qwen");
    for raw in [
        "..",
        "CON",
        "NUL.bin",
        "/",
        "",
        ".",
        "Qwen GGUF",
        &"a".repeat(120),
    ] {
        let s = slug(raw);
        assert!(s.len() <= 64 && valid(&s));
    }
}

#[test]
fn strict_manifest_and_sums() {
    use rlq_vault::records::*;
    let raw = include_bytes!("../../../fuzz/seeds/record");
    let sums = include_bytes!("../../../fuzz/seeds/sums");
    let Ok(manifest) = Manifest::read(raw) else {
        panic!("fixture")
    };
    assert_eq!(manifest.sums.as_bytes(), sums);
    assert_eq!(validate_sums(sums), Ok(2));
    assert!(validate_sums(&[sums.as_slice(), sums].concat()).is_err());
    for name in [
        "../bad",
        "/escape",
        "CON",
        "foo\nbar",
        "C:evil",
        "x\r",
        "bad\\name",
    ] {
        assert!(validate_sums(format!("{}  files/{name}\n", "0".repeat(64)).as_bytes()).is_err());
    }
    let Ok(mut future) = parse(raw) else {
        panic!("json")
    };
    if let Some(map) = future.as_object_mut() {
        map.insert("min_reader".into(), 2.into());
    }
    assert!(matches!(
        Manifest::read(future.to_string().as_bytes()),
        Err(Fault::Incompatible)
    ));
}

#[test]
fn collision_names() {
    let Some(names) = locations(
        "Model-GGUF",
        Some("Pub/1"),
        &"a".repeat(40),
        "Q4_K_M",
        &"b".repeat(64),
    ) else {
        panic!("names")
    };
    assert_eq!(
        names.first().map(String::as_str),
        Some("models/model-pub-1/aaaaaaaaaaaa-q4_k_m")
    );
    assert!(names.last().is_some_and(|s| s.ends_with(&"b".repeat(64))));
    assert!(locations("m", None, "../path", "v", &"0".repeat(64)).is_none());
}

#[test]
fn deep_paths_and_order_independent_prefix_collisions() {
    let deep = "x/".repeat(2047);
    let path = format!("{deep}ab");
    assert_eq!(path.len(), 4096);
    assert!(distinct([path.as_str()]));
    let sibling = format!("{deep}cd");
    let alias = format!("{deep}AB");
    assert!(distinct([path.as_str(), &sibling]));
    assert!(!distinct([path.as_str(), &sibling, &alias]));
    for names in [
        ["x", "x-", "x/y"],
        ["X/1", "X-", "x/2"],
        ["a/b/c", "a/B/d", "a/c"],
    ] {
        assert!(!distinct(names));
        assert!(!distinct(names.into_iter().rev()));
    }
}

#[test]
fn payload_limits_include_the_archive_prefix() {
    let path = format!("{}z", "x/".repeat(63));
    assert!(payload_set([path.as_str()]));
    assert!(!payload_set([format!("d/{path}").as_str()]));
    let base = format!("{}/", "a".repeat(255)).repeat(15);
    let exact = format!("{base}{}", "b".repeat(250));
    assert_eq!(format!("files/{exact}").len(), 4096);
    assert!(payload_set([exact.as_str()]));
    assert!(!payload_set([format!("{exact}x").as_str()]));
    assert!(!payload_set(["a/b", "A/c"]));
    assert!(!payload_set([]));
}
