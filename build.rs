fn main() -> anyhow::Result<()> {
    // The native workspace's interface (only with --features native-workspace).
    #[cfg(feature = "native-workspace")]
    slint_build::compile("src/bin/present/native/workspace.slint")?;
    Ok(())
}
