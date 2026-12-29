use super::*;

fn change(cx: &Context, input: Input) -> Result<()> {
    let plan = cx.plan(input)?;
    cx.apply(&plan.input, &plan, Approval::script(&plan), |_| {})?;
    Ok(())
}

fn fixture_guide() -> Result<ratings::Guide> {
    let mut guide = ratings::Guide::load()?;
    guide.models.retain(|entry| entry.reason == "vision");
    let entry = guide.models.first_mut().ok_or(Fault::Missing)?;
    for file in &mut entry.files {
        let bytes: &[u8] = match file.role.as_str() {
            "weights" => b"inert",
            "projector" => b"optics",
            _ => continue,
        };
        file.hash = records::digest(bytes);
        file.size = bytes.len() as u64;
    }
    Ok(guide)
}

#[test]
fn destination_only_coverage_requires_a_complete_pinned_seal() -> Result<()> {
    let tmp = std::env::temp_dir()
        .canonicalize()
        .map_err(|_| Fault::Storage)?;
    let name = Uuid::now_v7().to_string();
    let root = Directory::absolute(&tmp)?.mkdir(&name)?;
    let path = tmp.join(&name);
    let home = path.join("home");
    let source = Context::new(home.clone(), path.join("source"), true)?;
    let target = Context::new(home.clone(), path.join("target"), true)?;
    for cx in [&source, &target] {
        change(
            cx,
            Input::Create {
                name: "test".into(),
            },
        )?;
    }
    let plan = || {
        source.plan_from_guide(
            "1GB",
            "vision",
            false,
            Some(target.vault.to_str().ok_or(Fault::Invalid)?),
            None,
            fixture_guide()?,
        )
    };
    assert_eq!(plan()?.uncovered, ["vision"]);
    let add = |name: &str| -> Result<()> {
        change(
            &target,
            Input::Add {
                source: path.join(name).to_str().ok_or(Fault::Invalid)?.into(),
                name: name.into(),
                kind: "folder".into(),
                item: None,
            },
        )
    };
    let first = root.mkdir("partial")?;
    first.put_new("model.bin", b"inert")?;
    add("partial")?;
    let second = root.mkdir("other")?;
    second.put_new("component.bin", b"optics")?;
    add("other")?;
    // A full inspection would reject the hard link. The seal lacks the
    // projector, so only its signed metadata should be read.
    let (_, _, partial) = target.resolve("partial")?;
    let alias = path.join("alias");
    std::fs::hard_link(
        target
            .vault
            .join("models")
            .join(partial.location)
            .join("files/model.bin"),
        &alias,
    )
    .map_err(|_| Fault::Storage)?;
    assert_eq!(plan()?.uncovered, ["vision"]);
    std::fs::remove_file(alias).map_err(|_| Fault::Storage)?;
    let full = root.mkdir("complete")?;
    full.put_new("model.bin", b"inert")?;
    full.put_new("component.bin", b"optics")?;
    add("complete")?;
    let report = plan()?;
    assert!(report.uncovered.is_empty());
    let choice = report.recommendations.first().ok_or(Fault::Missing)?;
    assert!(choice.present && !choice.additional);
    assert_eq!(choice.covers, ["vision"]);
    assert_eq!(report.new_peak_bytes, 0);
    assert!(report.copies.is_empty() && !report.destination_verified);
    assert_eq!(report.volume.ok_or(Fault::Missing)?.proposed_bytes, 0);
    let source_only =
        target.plan_from_guide("1GB", "vision", false, None, None, fixture_guide()?)?;
    assert!(source_only.uncovered.is_empty());
    assert_eq!(source_only.new_peak_bytes, 0);
    let (vault, _, model) = target.resolve("complete")?;
    let local = target.local(false)?.ok_or(Fault::Missing)?;
    let observe = || -> Result<ratings::Matches> {
        let mut rows = fixture_guide()?.estimates(1)?;
        let evidence = ratings::Matches::scan(&vault, &local, std::iter::once(&model), &mut rows)?;
        assert!(rows.first().is_some_and(|r| r.present));
        Ok(evidence)
    };
    let checked = observe()?;
    let pin = home.join(format!("{}-{}.pin", vault.id, model.id));
    let moved = path.join("moved");
    std::fs::rename(&pin, &moved).map_err(|_| Fault::Storage)?;
    assert_eq!(checked.verify(&vault, &local), Err(Fault::Changed));
    assert_eq!(plan()?.uncovered, ["vision"]);
    std::fs::rename(&moved, &pin).map_err(|_| Fault::Storage)?;
    let checked = observe()?;
    let file = target
        .vault
        .join("models")
        .join(&model.location)
        .join("files/model.bin");
    std::fs::write(file, b"other").map_err(|_| Fault::Storage)?;
    assert_eq!(checked.verify(&vault, &local), Err(Fault::Changed));
    assert_eq!(plan()?.uncovered, ["vision"]);
    std::fs::remove_dir_all(path).map_err(|_| Fault::Storage)
}
