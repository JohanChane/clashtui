pub const FULL_VERSION: &str = env!("CLASHTUI_VERSION");
pub const PKG_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const PKG_NAME: &str = env!("CARGO_PKG_NAME");

pub fn gen_complete(shell: Option<clap_complete::Shell>) -> anyhow::Result<()> {
    use clap::CommandFactory;
    let shell = match shell {
        Some(target) => {
            let _ = errln!("Target Shell is {target}");
            target
        }
        None => match clap_complete::Shell::from_env() {
            Some(detected) => {
                let _ = errln!("Detected Shell is {detected}");
                detected
            }
            None => anyhow::bail!(
                "Unable to determine which shell you are running.\n\
                 Try using --generate-shell-completion=<your shell> to specify.\n\
                 Run '{PKG_NAME} --help' to see possible values."
            ),
        },
    };
    let mut buf = Vec::new();
    clap_complete::generate(shell, &mut super::Cmds::command(), PKG_NAME, &mut buf);
    crate::stdio::write_stdout(&buf)?;
    Ok(())
}
