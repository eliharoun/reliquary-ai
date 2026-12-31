//! Private, line-framed stdio worker. No listener, command interpreter or file API.
#[cfg(unix)]
mod worker;
#[cfg(unix)]
fn main() -> std::io::Result<std::process::ExitCode> {
    if std::env::args_os()
        .skip(1)
        .any(|arg| arg == "--chat-location")
    {
        return Ok(
            if std::env::args_os()
                .skip(1)
                .eq([std::ffi::OsString::from("--chat-location")])
                && worker::chat_location().is_ok()
            {
                std::process::ExitCode::SUCCESS
            } else {
                std::process::ExitCode::FAILURE
            },
        );
    }
    if std::env::args_os()
        .skip(1)
        .any(|arg| arg == "--report-location")
    {
        return Ok(
            if std::env::args_os()
                .skip(1)
                .eq([std::ffi::OsString::from("--report-location")])
                && worker::report_location().is_ok()
            {
                std::process::ExitCode::SUCCESS
            } else {
                std::process::ExitCode::FAILURE
            },
        );
    }
    #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "https"))]
    if std::env::args_os()
        .skip(1)
        .eq([std::ffi::OsString::from("--import-channel-probe")])
    {
        return Ok(std::process::ExitCode::from(
            rlq_actions::import_probe_exit(),
        ));
    }
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    if std::env::args_os()
        .skip(1)
        .eq([std::ffi::OsString::from("--runtime-network-probe")])
    {
        return Ok(std::process::ExitCode::from(
            rlq_actions::network_probe_exit(),
        ));
    }
    #[cfg(target_os = "macos")]
    if std::env::args_os()
        .skip(1)
        .eq([std::ffi::OsString::from("--quantizer-isolation-probe")])
    {
        return Ok(std::process::ExitCode::from(
            rlq_actions::quantizer_probe_exit(),
        ));
    }
    #[cfg(all(feature = "https", target_os = "macos", target_arch = "aarch64"))]
    if std::env::args_os()
        .skip(1)
        .eq([std::ffi::OsString::from("--quantize-worker")])
    {
        return Ok(std::process::ExitCode::from(rlq_actions::quantize_worker(
            true,
        )));
    }
    #[cfg(all(feature = "https", target_os = "macos", target_arch = "aarch64"))]
    if std::env::args_os()
        .skip(1)
        .eq([std::ffi::OsString::from("--runtime-chat-worker")])
    {
        return Ok(std::process::ExitCode::from(
            rlq_actions::desktop_vault_chat_worker(),
        ));
    }
    #[cfg(all(feature = "https", target_os = "macos", target_arch = "aarch64"))]
    if std::env::args_os()
        .skip(1)
        .eq([std::ffi::OsString::from("--runtime-comparison-worker")])
    {
        return Ok(std::process::ExitCode::from(
            rlq_actions::desktop_comparison_worker(),
        ));
    }
    #[cfg(all(feature = "https", any(target_os = "macos", target_os = "linux")))]
    if std::env::args_os()
        .skip(1)
        .eq([std::ffi::OsString::from("--runtime-diagnostic-worker")])
    {
        return Ok(std::process::ExitCode::from(
            rlq_actions::diagnostic_worker(true),
        ));
    }
    #[cfg(all(feature = "https", any(target_os = "macos", target_os = "linux")))]
    if std::env::args_os()
        .skip(1)
        .eq([std::ffi::OsString::from("--runtime-serving-worker")])
    {
        return Ok(std::process::ExitCode::from(rlq_actions::serving_worker(
            true,
        )));
    }
    #[cfg(all(feature = "https", any(target_os = "macos", target_os = "linux")))]
    if std::env::args_os()
        .skip(1)
        .eq([std::ffi::OsString::from("--runtime-relay-worker")])
    {
        return Ok(std::process::ExitCode::from(rlq_actions::relay_worker(
            true,
        )));
    }
    #[cfg(all(feature = "https", target_os = "macos", target_arch = "aarch64"))]
    if std::env::args_os()
        .skip(1)
        .eq([std::ffi::OsString::from("--verify-diagnostic-consent")])
    {
        return Ok(if rlq_actions::verify_consent_helper().is_ok() {
            std::process::ExitCode::SUCCESS
        } else {
            std::process::ExitCode::FAILURE
        });
    }
    worker::run()?;
    Ok(std::process::ExitCode::SUCCESS)
}
#[cfg(not(unix))]
fn main() {}
