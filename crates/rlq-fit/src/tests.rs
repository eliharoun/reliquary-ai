use super::*;
#[test]
fn live_system_budget_matches_fit_without_graphics_or_unknown_headroom() -> Result<(), Error> {
    let mut host = Hardware::parse("32GB Mac")?;
    host.total_bytes = 16 * GIB;
    host.available_bytes = None;
    assert_eq!(host.live_system_budget(), None);
    for available in [0, GIB, 14 * GIB, 16 * GIB] {
        host.available_bytes = Some(available);
        let fit = estimate(GIB, 0, Some(&example()), None, &host)?;
        assert_eq!(host.live_system_budget(), Some(available.min(14 * GIB)));
        assert_eq!(host.live_system_budget(), Some(fit.usable_system_bytes));
    }
    host.total_bytes = 40 * GIB;
    host.available_bytes = Some(40 * GIB);
    assert_eq!(host.live_system_budget(), Some(36 * GIB));
    Ok(())
}
fn example() -> Facts {
    let mut f = Facts {
        architecture: Some("llama".into()),
        layers: Some(2),
        context: Some(4096),
        ..Default::default()
    };
    f.dimensions.insert("embedding_length".into(), vec![4096]);
    f.dimensions.insert("attention.head_count".into(), vec![32]);
    f.dimensions
        .insert("attention.head_count_kv".into(), vec![8, 4]);
    f
}
#[test]
fn f21_cache_and_context() -> Result<(), Error> {
    let mut f = example();
    let host = Hardware::parse("32GB Mac")?;
    let e = estimate(GIB, 0, Some(&f), None, &host)?;
    assert_eq!(e.context, 4096);
    assert_eq!(e.kv_bytes, Some(12 * 128 * 4 * 4096));
    assert_eq!(e.minimum_bytes, 2 * GIB + 12 * 128 * 4 * 4096);
    assert_eq!(e.rating, Rating::Graphics);
    assert!(estimate(GIB, 0, Some(&f), Some(4097), &host).is_err());
    f.dimensions
        .insert("attention.value_length".into(), vec![96]);
    assert!(estimate(GIB, 0, Some(&f), None, &host)?.qualified);
    f.dimensions.remove("attention.value_length");
    f.dimensions.insert("embedding_length".into(), vec![4095]);
    assert!(estimate(GIB, 0, Some(&f), None, &host).is_err());
    Ok(())
}
#[test]
fn f21_single_budget() -> Result<(), Error> {
    let mac = Hardware::parse("16GB Mac")?;
    let e = estimate(20 * GIB, 0, None, None, &mac)?;
    assert_eq!(e.minimum_bytes, 24 * GIB);
    assert_eq!(e.rating, Rating::TooLarge);
    assert!(e.qualified);
    assert_eq!(estimate(1, 2, None, None, &mac)?.minimum_bytes, 4);
    assert!(estimate(u64::MAX, 1, None, None, &mac).is_err());
    let pc = Hardware::parse("RTX 4090 + 64GB")?;
    assert_eq!(pc.graphics_bytes, 24 * GIB);
    assert_eq!(
        estimate(26 * GIB, 0, None, None, &pc)?.rating,
        Rating::System
    );
    assert!(Hardware::parse("RTX 4090 + 16GB Mac").is_err());
    assert!(Hardware::parse("unknown").is_err());
    Ok(())
}
#[test]
fn device_rows_are_bounded() -> Result<(), Error> {
    assert_eq!(
        device_memory("Vulkan0: AMD Radeon (16368 MiB, 15900 MiB free)")?,
        (16368 << 20, 15900 << 20)
    );
    assert!(device_memory("CUDA0: fake (1 MiB, 2 MiB free)").is_err());
    assert!(device_memory("Vulkan2: bad (18446744073709551615 MiB, 0 MiB free)").is_err());
    Ok(())
}
#[test]
fn f26_largest_proven_then_largest_fit() -> Result<(), Error> {
    let host = Hardware::parse("32GB Mac")?;
    let option = |n, measured_well| -> Result<ShrinkCandidate, Error> {
        Ok(ShrinkCandidate {
            estimate: estimate(n, 0, Some(&example()), None, &host)?,
            measured_well,
            workspace_bytes: GIB,
            repair_bytes: GIB,
        })
    };
    let mut rows = [
        option(5 * GIB, false)?,
        option(2 * GIB, true)?,
        option(3 * GIB, true)?,
    ];
    assert_eq!(
        choose_shrink(&rows, 6 * GIB, 10 * GIB).map(|x| x.estimate.weights_bytes),
        Some(3 * GIB)
    );
    assert!(choose_shrink(&rows, 6 * GIB, 5 * GIB).is_none());
    for r in &mut rows {
        r.measured_well = false;
    }
    assert_eq!(
        choose_shrink(&rows, 6 * GIB, 10 * GIB).map(|x| x.estimate.weights_bytes),
        Some(5 * GIB)
    );
    Ok(())
}

#[test]
fn shorter_context_is_tight_under_current_pressure() -> Result<(), Error> {
    let f = example();
    let mut host = Hardware::parse("16GB Mac")?;
    let available = 2 * GIB + 2048 * 12 * 128 * 4;
    host.available_bytes = Some(available);
    let full = estimate(GIB, 0, Some(&f), None, &host)?;
    assert_eq!(full.rating, Rating::TooLarge);
    assert_eq!(full.usable_graphics_bytes, available);
    assert_eq!(full.shorter_context, Some(2048));
    assert_eq!(full.shortfall_bytes, 2048 * 12 * 128 * 4);
    let exact = estimate(GIB, 0, Some(&f), full.shorter_context, &host)?;
    assert_eq!(exact.minimum_bytes, available);
    assert_eq!(exact.shortfall_bytes, 0);
    assert_eq!(
        estimate(GIB, 0, Some(&f), Some(2049), &host)?.rating,
        Rating::TooLarge
    );
    assert_eq!(
        estimate(GIB, GIB, Some(&f), None, &host)?.shorter_context,
        None
    );
    Ok(())
}

#[test]
fn f21_portable_graphics_is_a_separate_profile() -> Result<(), Error> {
    let laptop = Hardware::parse("RTX 4090 + 64GB laptop")?;
    assert_eq!(laptop.graphics_bytes, 16 * GIB);
    let desktop = Hardware::parse("RTX 4090 + 64GB")?;
    assert_eq!(desktop.graphics_bytes, 24 * GIB);
    assert_eq!(
        estimate(13 * GIB, 0, None, None, &laptop)?.rating,
        Rating::System
    );
    assert_eq!(
        estimate(13 * GIB, 0, None, None, &desktop)?.rating,
        Rating::Graphics
    );
    assert_eq!(
        Hardware::parse("GeForce RTX 4090 Laptop GPU + 64 GB")?.graphics_bytes,
        16 * GIB
    );
    assert_eq!(
        Hardware::parse("RTX 5070 Ti+32GB laptop")?.graphics_bytes,
        12 * GIB
    );
    assert_eq!(
        Hardware::parse("RTX 5090 + 32GB PC")?.graphics_bytes,
        32 * GIB
    );
    assert_eq!(
        Hardware::parse("RTX 4060 Ti 8GB + 32GB")?.graphics_bytes,
        8 * GIB
    );
    assert_eq!(
        Hardware::parse("RTX 4060 Ti 16GB + 32GB")?.graphics_bytes,
        16 * GIB
    );
    assert_eq!(
        Hardware::parse("RTX 5070 8GB + 16GB laptop")?.graphics_bytes,
        8 * GIB
    );
    for bad in [
        "RTX 5070 + 32GB laptop",
        "RTX 4060 Ti + 32GB",
        "RTX 5060 Ti + 32GB",
        "RTX 4090 24GB + 64GB laptop",
        "RTX 4090 Laptop GPU + 64GB PC",
        "RTX 4080 + 32GB Mac",
        "RTX 4090 + RTX 4090 + 64GB",
        "RTX 4090 + 8GB\nlaptop",
        "12GB VRAM + 0GB",
        "16GB VRAM + 16GB Mac",
    ] {
        assert!(Hardware::parse(bad).is_err(), "{bad}");
    }
    Ok(())
}

#[test]
fn f21_explicit_free_memory_never_pools_devices() -> Result<(), Error> {
    let host = Hardware::parse("24GB VRAM (8GB free) + 16GB laptop")?;
    let e = estimate(15 * GIB, 0, None, None, &host)?;
    assert_eq!(e.usable_graphics_bytes, 7 * GIB);
    assert_eq!(e.shortfall_bytes, 4 * GIB);
    assert_eq!(e.rating, Rating::TooLarge);
    let shared = Hardware::parse("Integrated + 16GiB PC")?;
    assert_eq!(
        estimate(GIB, 0, None, None, &shared)?.rating,
        Rating::System
    );
    for invalid in [
        "16GB VRAM (17GB free) + 32GB",
        "-3GB VRAM + 64GB",
        "integrated (4GB free) + 32GB",
        "12GB VRAM + 64GB + 128GB",
        "RTX 4090 (32GB free) + 64GB",
    ] {
        assert!(Hardware::parse(invalid).is_err());
    }
    Ok(())
}

#[test]
fn shrink_ceiling_is_the_last_fitting_byte() -> Result<(), Error> {
    let f = example();
    for spec in ["4GB", "32GB Mac", "RTX 4090 + 16GB"] {
        let host = Hardware::parse(spec)?;
        for aux in [0, 1024 * 1024, 3 * GIB] {
            let parent = estimate(64 * GIB, aux, Some(&f), Some(1024), &host)?;
            let ceiling = parent.shrink_ceiling().ok_or(Error::Unknown)?;
            if ceiling > 0 {
                assert_ne!(
                    estimate(ceiling, aux, Some(&f), Some(1024), &host)?.rating,
                    Rating::TooLarge
                );
            }
            assert_eq!(
                estimate(ceiling + 1, aux, Some(&f), Some(1024), &host)?.rating,
                Rating::TooLarge
            );
        }
    }
    let host = Hardware::parse("16GB Mac")?;
    assert_eq!(
        estimate(100, 0, Some(&f), None, &host)?.shrink_ceiling(),
        Some(99)
    );
    assert_eq!(estimate(100, 0, None, None, &host)?.shrink_ceiling(), None);
    Ok(())
}

#[test]
fn hybrid_profile_requires_exact_pin_and_reserves_recurrent_state() -> Result<(), Error> {
    let mut f = Facts {
        architecture: Some("qwen35".into()),
        nonstandard_attention: true,
        layers: Some(24),
        context: Some(262144),
        ..Default::default()
    };
    for (key, value) in [
        ("embedding_length", 2048),
        ("attention.head_count", 8),
        ("attention.head_count_kv", 2),
        ("attention.key_length", 256),
        ("attention.value_length", 256),
    ] {
        f.dimensions.insert(key.into(), vec![value]);
    }
    let mut host = Hardware::parse("16GB Mac")?;
    let bytes = 1_280_835_840;
    let pin = "aaf42c8b7c3cab2bf3d69c355048d4a0ee9973d48f16c731c0520ee914699223";
    let check = |facts: &Facts, n, digest, ctx, machine: &Hardware| {
        estimate_entry(n, 0, facts, Some(ctx), machine, digest)
    };
    assert!(estimate(bytes, 0, Some(&f), None, &host)?.qualified);
    assert!(check(&f, bytes, "unknown", 512, &host)?.qualified);
    assert!(check(&f, bytes - 1, pin, 512, &host)?.qualified);
    let small = check(&f, bytes, pin, 512, &host)?;
    assert_eq!(small.kv_bytes, Some(26_492_928));
    assert_eq!(small.minimum_bytes, bytes + GIB + 26_492_928);
    assert_eq!(
        check(&f, bytes, pin, 513, &host)?.kv_bytes,
        Some(29_638_656)
    );
    assert_eq!(
        check(&f, bytes, pin, 8192, &host)?.kv_bytes,
        Some(120_864_768)
    );
    host.available_bytes = Some(small.minimum_bytes);
    let over = check(&f, bytes, pin, 513, &host)?;
    assert_eq!(over.rating, Rating::TooLarge);
    assert_eq!(over.shorter_context, Some(512));
    host.available_bytes = Some(bytes + GIB + 20_201_472);
    assert_eq!(check(&f, bytes, pin, 512, &host)?.shorter_context, None);
    f.split = Some((0, 2));
    assert!(check(&f, bytes, pin, 512, &host)?.qualified);
    f.split = None;
    f.dimensions.remove("attention.value_length");
    assert!(check(&f, bytes, pin, 512, &host)?.qualified);
    Ok(())
}
