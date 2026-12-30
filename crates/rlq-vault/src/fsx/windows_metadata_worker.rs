// Only a controller-created disposable fixture can supply the complete
// pre-publication binding. The child never creates or repairs a missing file.
#[test]
#[ignore = "invoked by the disposable metadata controller only"]
fn metadata_exit_worker() -> Result {
    use windows_sys::Win32::Storage::FileSystem::FILE_GENERIC_READ;

    let Some(name) = std::env::var_os(ROOT_NAME) else {
        return Ok(());
    };
    let name = name.to_str().ok_or(BAD)?;
    let token = name
        .strip_prefix("rlq-")
        .and_then(|s| s.strip_suffix("-metadata"))
        .ok_or(BAD)?;
    let parsed = uuid::Uuid::parse_str(token).map_err(|_| BAD)?;
    if parsed.get_version_num() != 7
        || parsed.get_variant() != uuid::Variant::RFC4122
        || parsed.to_string() != token
    {
        return Err(BAD);
    }
    let root = open_root(&std::env::temp_dir().join(name))?;
    exact_members(&root, &["stage", "models"])?;
    let parent = fs_at::OpenOptions::default()
        .desired_access(CREATE | READ_CONTROL)
        .create_options(DIRECTORY_NO_FOLLOW)
        .follow(false)
        .open_dir_at(&root, "models")?;
    if observed(&root, "models")? != Some(id(&parent)?) {
        return Err(BAD);
    }
    let key = lock_id(&parent)?;
    let expected = metadata_fingerprint(&root, &parent)?;
    let prior = inspect(&parent, FINAL)?;
    if prior.is_some() {
        exact_members(&parent, &[TEMP, FINAL, LOCK])?;
    } else {
        exact_members(&parent, &[TEMP, LOCK])?;
    }

    let mut command = String::new();
    io::stdin().lock().take(513).read_to_string(&mut command)?;
    if command.len() > 512 {
        return Err(BAD);
    }
    let before = match command.split_once(' ') {
        Some(("before", binding)) if binding == expected => true,
        Some(("after", binding)) if binding == expected => false,
        _ => return Err(BAD),
    };

    let writer = Guard::reacquire(&parent, key)?;
    // FILE_NON_DIRECTORY_FILE | FILE_OPEN_REPARSE_POINT.
    let file = fs_at::OpenOptions::default()
        .desired_access(FILE_GENERIC_READ | DELETE)
        .create_options(0x40 | 0x0020_0000)
        .follow(false)
        .open_at(&parent, TEMP)?;
    let key = identity(&file)?;
    let mut data = Vec::new();
    (&file).take(DATA.len() as u64 + 1).read_to_end(&mut data)?;
    if data != DATA
        || inspect(&parent, TEMP)? != Some((key, data))
        || inspect(&parent, FINAL)? != prior
        || metadata_fingerprint(&root, &parent)? != expected
        || observed(&root, "models")? != Some(id(&parent)?)
        || identity(&file)? != key
    {
        return Err(BAD);
    }
    writer.verify(&parent)?;
    if before {
        std::process::exit(BEFORE);
    }
    if prior.is_some() {
        arcforge_platform_fs::replace_open_file(&file, &parent, FINAL)?;
    } else {
        arcforge_platform_fs::publish_open_file(&file, &parent, OsStr::new(FINAL))?;
    }
    std::process::exit(AFTER);
}
