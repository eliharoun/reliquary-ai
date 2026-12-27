//! Conservative CPython tag subset. The host running the audit is irrelevant.
fn number(raw: &str) -> Option<u8> {
    raw.parse::<u8>().ok().filter(|n| n.to_string() == raw)
}

fn platform(raw: &str, target: &str) -> bool {
    if target == "x86_64-pc-windows-msvc" {
        return raw == "win_amd64";
    }
    let mut fields = raw.splitn(4, '_');
    let os = fields.next();
    let Some(major) = fields.next().and_then(number) else {
        return false;
    };
    let Some(minor) = fields.next().and_then(number) else {
        return false;
    };
    let arch = fields.next();
    match (os, target) {
        (Some("macosx"), "aarch64-apple-darwin" | "x86_64-apple-darwin") => {
            let arm = target.starts_with("aarch64");
            let version = (major == 10 && (4..=16).contains(&minor)) || (major >= 11 && minor == 0);
            version
                && match arch {
                    Some("universal2") => true,
                    Some("arm64") => arm && major >= 11,
                    Some("x86_64") => !arm,
                    _ => false,
                }
        }
        (Some("musllinux"), "x86_64-unknown-linux-musl" | "aarch64-unknown-linux-musl") => {
            major > 0 && arch == target.split('-').next()
        }
        _ => false,
    }
}

pub(super) fn compatible(tags: &str, python: &str, target: &str) -> bool {
    let Some(minor) = python.split('.').nth(1).and_then(number) else {
        return false;
    };
    let mut fields = tags.split('-');
    let (Some(interpreters), Some(abis), Some(platforms)) =
        (fields.next(), fields.next(), fields.next())
    else {
        return false;
    };
    let native = platforms.split('.').any(|p| platform(p, target));
    let portable = platforms.split('.').any(|p| p == "any");
    let has = |abi| abis.split('.').any(|a| a == abi);
    interpreters.split('.').any(|tag| {
        let exact = tag == format!("cp3{minor}");
        let generic = tag == "py3"
            || tag
                .strip_prefix("py3")
                .and_then(number)
                .is_some_and(|n| n <= minor);
        let stable = tag
            .strip_prefix("cp3")
            .and_then(number)
            .is_some_and(|n| n >= 2 && n <= minor);
        (native || portable) && has("none") && (generic || exact)
            || native && (exact && has(tag) || stable && has("abi3"))
    })
}

#[test]
fn targets_and_abis() {
    use super::TARGETS;
    let platforms = [
        "macosx_11_0_arm64",
        "macosx_10_9_x86_64",
        "win_amd64",
        "musllinux_1_2_aarch64",
        "musllinux_1_2_x86_64",
    ];
    for (i, target) in TARGETS.iter().enumerate() {
        let accepts = |s: &str| compatible(s, "3.12.4", target);
        for (j, platform) in platforms.iter().enumerate() {
            for pair in ["cp312-cp312", "cp38-abi3", "py3-none", "cp311.cp312-cp312"] {
                assert_eq!(
                    accepts(&format!("{pair}-{platform}")),
                    i == j,
                    "{pair} {platform} {target}"
                );
            }
            for pair in [
                "cp313-abi3",
                "cp31-abi3",
                "cp311-cp311",
                "cp312-cp311",
                "py3-abi3",
                "cp312-cp312t",
            ] {
                assert!(!accepts(&format!("{pair}-{platform}")));
            }
        }
        assert_eq!(accepts("cp312-cp312-macosx_10_9_universal2"), i < 2);
        for good in ["py2.py3-none-any", "cp312-none-any", "py310-none-any"] {
            assert!(accepts(good));
        }
        for bad in [
            "py2-none-any",
            "cp38-abi3-any",
            "py313-none-any",
            "py3-none-macosx_10_9_arm64",
            "py3-none-linux_x86_64",
            "py3-none-manylinux_2_17_aarch64",
            "py3-none-musllinux_1_02_aarch64",
        ] {
            assert!(!accepts(bad));
        }
    }
}
