mod handler;
mod utils;

pub use handler::handle_cli;

#[derive(clap::Parser)]
#[cfg_attr(debug_assertions, derive(Debug))]
#[command(
    version = utils::VERSION,
    about,
    after_help=concat!("If you have any question or suggestion, please visit ", env!("CARGO_PKG_REPOSITORY"))
)]
/// TUI & CLI client for Mihomo and sing-box.
pub struct Cmds {
    #[command(subcommand)]
    pub(crate) command: Option<ArgCommand>,
    #[arg(long, require_equals=true, num_args=0..=1, default_missing_value=None)]
    // `clashtui --generate-shell-completion` in fact get `Some(None)`
    // while `clashtui` get `None`
    /// generate shell completion
    generate_shell_completion: Option<Option<clap_complete::Shell>>,
    #[arg(long)]
    /// specify the ClashTUI config directory
    pub config_dir: Option<std::path::PathBuf>,
    #[arg(long, short, action=clap::ArgAction::Count)]
    /// increase log level, default is Warning
    pub verbose: u8,
}

/// Parse args, also handle envs(like `CLASHTUI_CONFIG_DIR`)
pub fn from_env() -> Cmds {
    use clap::Parser;
    let instance = Cmds::parse();

    Cmds {
        config_dir: instance
            .config_dir
            .or(std::env::var_os("CLASHTUI_CONFIG_DIR").map(std::path::PathBuf::from)),
        ..instance
    }
}

impl Cmds {
    /// Handle `--generate-shell-completion` and internal early-exit subcommands.
    pub fn handle_early_exit(self) -> anyhow::Result<Option<Self>> {
        if let Some(generate_shell_completion) = self.generate_shell_completion {
            utils::gen_complete(generate_shell_completion)?;
            let _ = errln!("generate completion success");
            return Ok(None);
        }

        #[cfg(target_os = "macos")]
        if let Some(ArgCommand::SingboxDarwinRun { config, args }) = self.command {
            let code = crate::darwin_dns::run(&config, &args);
            std::process::exit(code);
        }

        Ok(Some(self))
    }
}

#[derive(clap::Subcommand)]
#[cfg_attr(debug_assertions, derive(Debug))]
pub(crate) enum ArgCommand {
    /// profile related
    Profile {
        #[command(subcommand)]
        command: ProfileCommand,
    },
    #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
    /// service related
    Service {
        #[command(subcommand)]
        command: ServiceCommand,
    },
    /// get or set proxy mode (supports mihomo and custom sing-box clash_mode)
    Mode {
        /// target mode name; omit to query current mode
        mode: Option<String>,
    },
    #[cfg(target_os = "macos")]
    #[command(name = "singbox-darwin-run", hide = true)]
    SingboxDarwinRun {
        #[arg(long)]
        config: std::path::PathBuf,
        #[arg(required = true, trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
}

#[derive(Clone, clap::ValueEnum)]
#[cfg_attr(debug_assertions, derive(Debug))]
pub(crate) enum ProfileTypeFilter {
    /// file-based profiles
    File,
    /// URL-based profiles
    Url,
    /// template-based profiles
    Template,
}

impl ProfileTypeFilter {
    fn matches(&self, kind: &crate::config::database::ProfileType) -> bool {
        matches!(
            (self, kind),
            (
                ProfileTypeFilter::File,
                crate::config::database::ProfileType::File
            ) | (
                ProfileTypeFilter::Url,
                crate::config::database::ProfileType::Url(_)
            ) | (
                ProfileTypeFilter::Template,
                crate::config::database::ProfileType::Template { .. },
            )
        )
    }
}

#[derive(clap::Subcommand)]
#[cfg_attr(debug_assertions, derive(Debug))]
pub(crate) enum ProfileCommand {
    /// update the selected profile or all
    #[command(group(
        clap::ArgGroup::new("target")
            .required(true)
            .args(["all", "name"])
    ))]
    Update {
        /// update all profiles
        #[arg(short, long)]
        all: bool,
        /// the profile name
        #[arg(short, long)]
        name: Option<String>,
        /// update profile with proxy
        #[arg(long)]
        with_proxy: bool,
        /// render active profile with proxy-providers inlined (mihomo only; does not modify DB)
        #[arg(long)]
        without_proxyprovider: bool,
        /// filter by profile type
        #[arg(long, value_enum)]
        r#type: Option<ProfileTypeFilter>,
    },
    /// select profile
    Select {
        /// the profile name
        #[arg(short, long)]
        name: Option<String>,
    },
    /// list all profiles
    List {
        /// without domain hint
        #[arg(long)]
        name_only: bool,
        /// filter by profile type
        #[arg(long, value_enum)]
        r#type: Option<ProfileTypeFilter>,
    },
}

#[derive(clap::Subcommand)]
#[cfg_attr(debug_assertions, derive(Debug))]
pub(crate) enum ServiceCommand {
    /// start core service
    Start,
    /// stop core service
    Stop,
    /// restart core service (use --soft for mihomo HTTP API restart)
    Restart {
        /// restart by sending POST /restart to mihomo
        #[arg(short, long)]
        soft: bool,
    },
    /// reload core service
    Reload,
    /// query core service status
    Status,
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    #[test]
    fn short_and_long_version_flags_output_unified_build_version() {
        use clap::CommandFactory;
        let cmd = Cmds::command();
        let short = cmd.render_version();
        let long = cmd.render_long_version();
        let expected = format!("{} {}\n", utils::PKG_NAME, utils::VERSION);
        assert_eq!(short, expected);
        assert_eq!(long, expected);
    }

    #[test]
    fn config_dir_accepts_space_and_equals_without_breaking_completion_flag() {
        let space = Cmds::try_parse_from(["clashtui", "--config-dir", "/tmp/x"]).unwrap();
        assert_eq!(space.config_dir, Some(std::path::PathBuf::from("/tmp/x")));

        let eq = Cmds::try_parse_from(["clashtui", "--config-dir=/tmp/x", "mode"]).unwrap();
        assert_eq!(eq.config_dir, Some(std::path::PathBuf::from("/tmp/x")));
        assert!(matches!(eq.command, Some(ArgCommand::Mode { mode: None })));

        let comp =
            Cmds::try_parse_from(["clashtui", "--generate-shell-completion", "mode"]).unwrap();
        assert_eq!(comp.generate_shell_completion, Some(None));
        assert!(matches!(
            comp.command,
            Some(ArgCommand::Mode { mode: None })
        ));
    }

    #[test]
    fn profile_update_requires_all_xor_name() {
        assert!(Cmds::try_parse_from(["clashtui", "profile", "update"]).is_err());
        assert!(
            Cmds::try_parse_from(["clashtui", "profile", "update", "--all", "--name", "foo"])
                .is_err()
        );
        assert!(Cmds::try_parse_from(["clashtui", "profile", "update", "--all"]).is_ok());
        assert!(Cmds::try_parse_from(["clashtui", "profile", "update", "--name", "foo"]).is_ok());
    }

    #[test]
    fn mode_accepts_empty_and_custom_clash_modes() {
        let query = Cmds::try_parse_from(["clashtui", "mode"]).unwrap();
        assert!(matches!(
            query.command,
            Some(ArgCommand::Mode { mode: None })
        ));

        let set = Cmds::try_parse_from(["clashtui", "mode", "Proxy"]).unwrap();
        assert!(matches!(
            set.command,
            Some(ArgCommand::Mode { mode: Some(ref m) }) if m == "Proxy"
        ));
    }

    #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
    #[test]
    fn service_subcommands_parse() {
        for argv in [
            vec!["clashtui", "service", "start"],
            vec!["clashtui", "service", "stop"],
            vec!["clashtui", "service", "restart"],
            vec!["clashtui", "service", "restart", "--soft"],
            vec!["clashtui", "service", "reload"],
            vec!["clashtui", "service", "status"],
        ] {
            assert!(Cmds::try_parse_from(argv).is_ok());
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn singbox_darwin_run_parses_plist_argv() {
        let cmd = Cmds::try_parse_from([
            "clashtui",
            "singbox-darwin-run",
            "--config",
            "/usr/local/opt/clashtui/sing-box/config/config.json",
            "--",
            "/usr/local/opt/clashtui/sing-box/sing-box",
            "-D",
            "/usr/local/opt/clashtui/sing-box/config",
            "-c",
            "/usr/local/opt/clashtui/sing-box/config/config.json",
            "run",
        ])
        .unwrap();

        match cmd.command {
            Some(ArgCommand::SingboxDarwinRun { config, args }) => {
                assert_eq!(
                    config,
                    std::path::PathBuf::from("/usr/local/opt/clashtui/sing-box/config/config.json")
                );
                assert_eq!(
                    args,
                    vec![
                        "/usr/local/opt/clashtui/sing-box/sing-box",
                        "-D",
                        "/usr/local/opt/clashtui/sing-box/config",
                        "-c",
                        "/usr/local/opt/clashtui/sing-box/config/config.json",
                        "run",
                    ]
                );
            }
            _ => panic!("expected SingboxDarwinRun subcommand"),
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn singbox_darwin_run_is_hidden_from_help() {
        use clap::CommandFactory;
        let help = Cmds::command().render_help().to_string();
        assert!(!help.contains("singbox-darwin-run"));
    }
}
