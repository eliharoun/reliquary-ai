use super::*;
const MAC: &str = "aarch64-apple-darwin";
const WIN: &str = "x86_64-pc-windows-msvc";
fn check(entries: &[(&str, &str, &str)], target: &str) -> Result<(), Error> {
    let mut pins = Pins::default();
    for (name, version, meta) in entries {
        pins.add(name, version, meta)?;
    }
    pins.check("3.12.1", target, &[]).map(|_| ())
}
#[test]
fn reject_missing_incompatible_and_remote_dependencies() {
    for bad in [
        "Requires-Dist: absent",
        "Requires-Dist: child ; platform_machine > 'arm64'",
        "Requires-Dist: child>=2",
        "Requires-Dist: child[missing]",
        "Requires-Dist: child @ https://example.invalid/file",
        "Requires-Dist: child @ file:///tmp/pkg ; sys_platform == 'win32'",
        "Requires-Dist: child ; platform_release == '14'",
        "Requires-Dist: child ; platform_version == 'unknown'",
        "Requires-Dist: child ; invalid_key == 'false'",
        "Requires-Python: <3.11",
        "Requires-Python: >=3.12\nRequires-Python: >=3",
        "Requires-Dist: child\n >=2",
        "Requires-Dist: ((((((((((((((((((child))))))))))))))))))",
    ] {
        assert!(
            check(&[("pkg", "1", bad), ("child", "1", "")], MAC).is_err(),
            "{bad}"
        );
    }
    assert!(check(&[("pkg", "invalid", "")], MAC).is_err());
    assert!(check(&[("a_b", "1", ""), ("a-b", "2", "")], MAC).is_err());
}
#[test]
fn use_requested_target_and_resolve_transitive_extras() -> Result<(), Error> {
    let mut entries = vec![
        (
            "pkg",
            "1.0",
            "Requires-Python: >=3.10,<3.13\nRequires-Dist: child-pkg[fast] ~= 1.2 ; platform_machine == 'arm64'\nRequires-Dist: winonly ; sys_platform == 'win32'",
        ),
        (
            "child_pkg",
            "1.4",
            "Provides-Extra: fast\nRequires-Dist: util>=1 ; extra == 'fast'\nRequires-Dist: pkg==1.*",
        ),
    ];
    assert!(check(&entries, MAC).is_err());
    entries.push(("util", "1", "Requires-Dist: pkg"));
    check(&entries, MAC)?;
    assert!(check(&entries, WIN).is_err());
    entries.push((
        "winonly",
        "2",
        "Requires-Dist: absent ; python_version < '3.12'",
    ));
    check(&entries, WIN)?;
    Ok(())
}

#[test]
fn local_requirement_files_are_bounded_and_closed() -> Result<(), Error> {
    let mut pins = Pins::default();
    pins.add(
        "parent",
        "1.0",
        "Provides-Extra: fast\nRequires-Dist: accelerator ; extra == 'fast'",
    )?;
    let verify = |entry: &str, shared: &str| {
        let files = BTreeMap::from([
            (ENTRY.to_owned(), entry.as_bytes().to_vec()),
            ("shared.txt".to_owned(), shared.as_bytes().to_vec()),
        ]);
        pins.converter("3.12.1", MAC, &files)
    };
    assert_eq!(
        verify(
            "-r ./shared.txt\n--extra-index-url https://download.pytorch.org/whl/cpu\n",
            "parent==1.0 # reviewed\nabsent ; sys_platform == 'win32'"
        )?,
        1
    );
    for bad in [
        "parent==2",
        "parent[fast]",
        "absent",
        "-r ../shared.txt",
        "-r ./missing.txt",
        "-r ./shared.txt",
        "--extra-index-url https://example.invalid",
        "--editable .",
        "https://example.invalid",
        "parent ; sys_platform == 'win32'",
        "parent\\\n",
        "",
    ] {
        assert!(verify("-r ./shared.txt", bad).is_err(), "{bad}");
    }
    assert!(pins.converter("3.12.1", MAC, &BTreeMap::new()).is_err());
    Ok(())
}
