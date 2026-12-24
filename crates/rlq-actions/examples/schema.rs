#![forbid(unsafe_code)]
fn main() -> std::io::Result<()> {
    serde_json::to_writer_pretty(std::io::stdout().lock(), &rlq_actions::schemas())?;
    Ok(())
}
