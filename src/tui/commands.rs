//! One command task, including cleanup and result consumption, at a time.
use crate::{
    command::{self, CommandResult, CommandSpec, ProcessOutput},
    config::{CoreSection, CoreType, database::Profile},
    scripts::{self, ActionRequest, ActionResult, ExecPhase, OutputMode, ScriptConfig},
    service,
};
use anyhow::{Result, ensure};
use std::{path::Path, sync::Arc, thread};

use super::event::{CommandEvent, ScriptTarget, UiMsg, UiRx, UiTx};
use super::term::{CancelToken, TerminalClient};

enum Job {
    Script(CoreType, ActionRequest),
    Check(Profile),
    SwitchCore(CoreType, CoreType),
    ApplyProfile {
        profile: Profile,
        require_check: bool,
    },
}

impl Job {
    fn is_query(&self) -> bool {
        matches!(self, Self::Script(_, ActionRequest::Status))
    }

    fn is_copy(&self) -> bool {
        matches!(self, Self::Script(_, ActionRequest::Copy(_)))
    }

    fn execute(
        self,
        scripts_config: &ScriptConfig,
        sections: &[CoreSection; 2],
        term: &TerminalClient,
        cancel: &CancelToken,
    ) -> CommandEvent {
        let cancel_flag = cancel.flag();
        match self {
            Self::SwitchCore(src, dst) => {
                let section = &sections[src.index()];
                let result = service::switch_core(
                    src,
                    &cancel_flag,
                    |request| {
                        let action_id = request.id().to_owned();
                        service::execute_script_in(
                            scripts_config,
                            src,
                            section,
                            request,
                            &cancel_flag,
                            |mode, spec| run(term, src, &action_id, mode, spec, cancel),
                        )
                    },
                    || crate::config::CONFIG.switch_next_core(dst),
                );
                CommandEvent::CoreSwitched { src, dst, result }
            }
            Self::Script(core, request) => {
                let section = &sections[core.index()];
                let query = matches!(request, ActionRequest::Status);
                let changes_service = matches!(request, ActionRequest::Run(_))
                    && scripts_config.refreshes_core(core, request.id());
                let target = ScriptTarget {
                    core,
                    id: request.id().to_owned(),
                    path: request.path().map(Path::to_owned),
                    copy: matches!(request, ActionRequest::Copy(_)),
                    changes_service,
                };
                let result = service::execute_script_in(
                    scripts_config,
                    core,
                    section,
                    request,
                    &cancel_flag,
                    |mode, spec| run(term, core, &target.id, mode, spec, cancel),
                );
                if query {
                    CommandEvent::Status {
                        core,
                        result: result.and_then(ActionResult::into_status),
                    }
                } else {
                    CommandEvent::Script { target, result }
                }
            }
            Self::Check(profile) => {
                let name = profile.name.clone();
                let result = crate::profile::check_profile(&profile, &cancel_flag);
                CommandEvent::Checked { name, result }
            }
            Self::ApplyProfile {
                profile,
                require_check,
            } => {
                let fallback_core = profile.core;
                let (core, out_path) = match save_profile_with_on_demand_repair(
                    profile,
                    require_check,
                    &sections[fallback_core.index()],
                    term,
                    cancel,
                ) {
                    Ok(saved) => saved,
                    Err(error) => {
                        return CommandEvent::ProfileApplied {
                            core: fallback_core,
                            saved: false,
                            result: Err(error),
                        };
                    }
                };
                let section = &sections[core.index()];
                let result = service::reload_core_if_running(
                    core,
                    scripts_config,
                    &out_path,
                    &cancel_flag,
                    |config, request| {
                        let action_id = request.id().to_owned();
                        service::execute_script_in(
                            config,
                            core,
                            section,
                            request,
                            &cancel_flag,
                            |mode, spec| run(term, core, &action_id, mode, spec, cancel),
                        )
                    },
                );
                CommandEvent::ProfileApplied {
                    core,
                    saved: true,
                    result,
                }
            }
        }
    }
}

struct Active {
    query: bool,
    copy: bool,
    discard: bool,
    worker: thread::JoinHandle<()>,
}

pub(in crate::tui) struct Commands {
    scripts: Arc<ScriptConfig>,
    sections: Arc<[CoreSection; 2]>,
    tx: UiTx,
    term: TerminalClient,
    active: Option<Active>,
    pending_user: Option<Job>,
    cancel: CancelToken,
    closing: bool,
    #[cfg(test)]
    status_fn: Option<Arc<dyn Fn(CoreType) -> Result<crate::scripts::StatusReport> + Send + Sync>>,
}

impl Commands {
    pub fn new(
        scripts: Arc<ScriptConfig>,
        sections: [CoreSection; 2],
        tx: UiTx,
        term: TerminalClient,
        cancel: CancelToken,
    ) -> Self {
        Self {
            scripts,
            sections: Arc::new(sections),
            tx,
            term,
            active: None,
            pending_user: None,
            cancel,
            closing: false,
            #[cfg(test)]
            status_fn: None,
        }
    }

    #[cfg(test)]
    pub fn with_status_fn(
        mut self,
        f: impl Fn(CoreType) -> Result<crate::scripts::StatusReport> + Send + Sync + 'static,
    ) -> Self {
        self.status_fn = Some(Arc::new(f));
        self
    }

    #[cfg(test)]
    pub fn new_for_test(scripts: Arc<ScriptConfig>, tx: UiTx, term: TerminalClient) -> Self {
        Self::new(
            scripts,
            [CoreSection::default(), CoreSection::default()],
            tx,
            term,
            CancelToken::new(),
        )
    }

    pub fn is_busy(&self) -> bool {
        self.active.is_some()
    }

    pub fn submit(&mut self, core: CoreType, request: ActionRequest) -> Result<()> {
        self.enqueue(Job::Script(core, request), false)
    }

    pub fn switch_core(&mut self, src: CoreType, dst: CoreType) -> Result<()> {
        ensure!(src != dst, "Already using {dst}");
        self.enqueue(Job::SwitchCore(src, dst), false)
    }

    pub fn check_profile(&mut self, profile: Profile) -> Result<()> {
        self.enqueue(Job::Check(profile), false)
    }

    pub fn apply_profile(&mut self, profile: Profile, require_check: bool) -> Result<()> {
        self.enqueue(
            Job::ApplyProfile {
                profile,
                require_check,
            },
            false,
        )
    }

    /// Re-apply an updated active profile: preempts a background `status_core` query immediately
    /// or queues in `pending_user` if another user command is active.
    pub fn apply_profile_background(&mut self, profile: Profile) -> Result<()> {
        self.enqueue(
            Job::ApplyProfile {
                profile,
                require_check: false,
            },
            true,
        )
    }

    fn enqueue(&mut self, job: Job, queue_if_busy: bool) -> Result<()> {
        ensure!(!self.closing, "Commands are shutting down");
        if let Some(active) = &mut self.active {
            if job.is_copy()
                && (active.copy || self.pending_user.as_ref().is_some_and(Job::is_copy))
            {
                return Ok(());
            }
            if active.query && !job.is_query() && (queue_if_busy || self.pending_user.is_none()) {
                active.discard = true;
                self.cancel.cancel();
                self.pending_user = Some(job);
                return Ok(());
            }
            if queue_if_busy {
                self.pending_user = Some(job);
                return Ok(());
            }
            anyhow::bail!("Another command is running");
        }
        self.start(job);
        Ok(())
    }

    fn start(&mut self, job: Job) {
        self.cancel.reset();
        let cancel = self.cancel.clone();
        let scripts = Arc::clone(&self.scripts);
        let sections = Arc::clone(&self.sections);
        let tx = self.tx.clone();
        let term = self.term.clone();
        let query = job.is_query();
        let copy = job.is_copy();
        #[cfg(test)]
        let status_fn = self.status_fn.clone();
        self.active = Some(Active {
            query,
            copy,
            discard: false,
            worker: thread::spawn(move || {
                let event = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
                    #[cfg(test)]
                    if let (Some(f), Job::Script(core, ActionRequest::Status)) = (&status_fn, &job)
                    {
                        return CommandEvent::Status {
                            core: *core,
                            result: f(*core),
                        };
                    }
                    job.execute(&scripts, &sections, &term, &cancel)
                }))
                .unwrap_or_else(|_| CommandEvent::Failed {
                    error: "Command worker panicked".into(),
                });
                tx.command_done(event);
            }),
        });
    }

    /// Reap the finished worker when `UiMsg::CommandDone` arrives.
    /// Returns `None` if the worker was a preempted query whose result must be discarded.
    pub fn finish(&mut self, event: CommandEvent) -> Option<CommandEvent> {
        let active = self.active.take()?;
        let _ = active.worker.join();
        if active.discard {
            self.start_pending();
            None
        } else {
            Some(event)
        }
    }

    /// Launch any queued `pending_user` job after `App` has processed the prior `CommandEvent`.
    pub fn start_pending(&mut self) {
        if !self.closing
            && self.active.is_none()
            && let Some(job) = self.pending_user.take()
        {
            self.start(job);
        }
    }

    pub fn cancel(&mut self) {
        self.pending_user = None;
        self.cancel.cancel();
    }

    /// Cancel an active or queued user-initiated command (ignoring automatic
    /// background `status_core` polls). Returns `true` if a user command was cancelled.
    pub fn cancel_user_command(&mut self) -> bool {
        let has_active_user = self
            .active
            .as_ref()
            .is_some_and(|active| !active.query && !active.discard);
        let had_pending = self.pending_user.take().is_some();
        if has_active_user || had_pending {
            self.cancel.cancel();
            true
        } else {
            false
        }
    }

    pub fn begin_shutdown(&mut self) {
        self.closing = true;
        self.cancel();
    }

    /// Event-driven shutdown: cancels any in-flight command and waits on `UiRx` for completion.
    pub async fn shutdown(&mut self, rx: &mut UiRx) {
        self.begin_shutdown();
        while self.is_busy() {
            match rx.recv().await {
                Some(UiMsg::CommandDone(event)) => {
                    let _ = self.finish(event);
                }
                Some(UiMsg::TerminalLease(req)) => req.cancel(),
                Some(_) => {}
                None => break,
            }
        }
        if let Some(active) = self.active.take() {
            let _ = active.worker.join();
        }
    }
}

impl Drop for Commands {
    fn drop(&mut self) {
        self.begin_shutdown();
        if let Some(active) = self.active.take() {
            let _ = active.worker.join();
        }
    }
}

fn save_profile_with_on_demand_repair(
    profile: Profile,
    require_check: bool,
    section: &CoreSection,
    term: &TerminalClient,
    cancel: &CancelToken,
) -> Result<(CoreType, std::path::PathBuf)> {
    let cancel_flag = cancel.flag();
    match crate::profile::save_profile_selection(profile.clone(), require_check, &cancel_flag) {
        Ok(saved) => Ok(saved),
        Err(err) if crate::perms::is_permission_denied(&err) => {
            let targets =
                crate::profile::core_write_targets_for_profile(&crate::config::CONFIG, &profile);
            let Some(plan) =
                crate::perms::plan_targeted_repair(&section.core.config_dir, &targets)?
            else {
                return Err(err);
            };
            let output = term.with_terminal(
                cancel,
                |out: &ProcessOutput| !out.status.success(),
                || {
                    let _ = outln!(
                        "File permissions in '{}' blocked writing; repairing group permissions...",
                        plan.config_dir.display()
                    );
                    crate::perms::execute_repair_plan(&plan, &cancel_flag)
                },
            )?;
            ensure!(
                output.status.success(),
                "Permission repair failed ({})",
                output.status
            );
            crate::profile::save_profile_selection(profile, require_check, &cancel_flag)
        }
        Err(err) => Err(err),
    }
}

fn run(
    term: &TerminalClient,
    core: CoreType,
    id: &str,
    phase: ExecPhase,
    spec: CommandSpec,
    cancel: &CancelToken,
) -> CommandResult<ProcessOutput> {
    let cancel_flag = cancel.flag();
    match phase {
        ExecPhase::Background => command::run(spec, &cancel_flag),
        ExecPhase::Interactive { escalated } => term.with_terminal(
            cancel,
            |output: &ProcessOutput| !escalated || !output.status.success(),
            || service::run_with_banners(core, id, phase, spec, &cancel_flag),
        ),
    }
}

/// Present a finished script action on the UI thread.
pub(in crate::tui) fn present(
    tx: &UiTx,
    target: &ScriptTarget,
    result: Result<ActionResult>,
) -> Result<Option<&'static str>> {
    let ActionResult::Completed { display, process } = result? else {
        return Ok(None);
    };
    let presented = scripts::forward_completed_output(display, process)?;
    if matches!(display, OutputMode::Silent | OutputMode::ErrorOnly) {
        return Ok(None);
    }
    let diagnostic = if display == OutputMode::Show && presented.diagnostic.is_empty() {
        format!("Command exited: {}", presented.status)
    } else {
        presented.diagnostic
    };
    if !diagnostic.is_empty() {
        let title = match &target.path {
            Some(path) => format!("{}: {} ({})", target.core, target.id, path.display()),
            None => format!("{}: {}", target.core, target.id),
        };
        super::popup::Confirm::title(title)
            .with_prompt(diagnostic)
            .send(tx);
    }
    Ok(
        (target.copy && display == OutputMode::RawStdout).then_some(
            if presented.stdout_forwarded {
                "Copy output sent to terminal"
            } else {
                "Copy command completed"
            },
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scripts::StatusReport;
    use crate::tui::event::UiBus;
    use crate::tui::term::Coordinator;
    use std::sync::mpsc;

    fn test_commands() -> (Commands, UiRx, Coordinator) {
        let (tx, rx) = UiBus::channel();
        let (coordinator, client) = Coordinator::new(tx.clone());
        let commands = Commands::new_for_test(ScriptConfig::test_config(), tx, client);
        (commands, rx, coordinator)
    }

    fn fake_query(commands: &mut Commands) -> mpsc::Sender<()> {
        let (send, receive) = mpsc::channel();
        let tx = commands.tx.clone();
        commands.active = Some(Active {
            query: true,
            copy: false,
            discard: false,
            worker: thread::spawn(move || {
                receive.recv().unwrap();
                tx.command_done(CommandEvent::Status {
                    core: CoreType::Mihomo,
                    result: Ok(StatusReport {
                        state: scripts::ServiceState::Active,
                        diagnostic: None,
                    }),
                });
            }),
        });
        send
    }

    #[test]
    fn user_request_preempts_query_and_runs_after_discard() {
        crate::test_support::block_on(async {
            let (mut commands, mut rx, _coord) = test_commands();
            let release = fake_query(&mut commands);
            commands
                .submit(CoreType::Mihomo, ActionRequest::Run("custom".into()))
                .unwrap();
            assert!(commands.cancel.is_cancelled());
            assert!(commands.is_busy());
            release.send(()).unwrap();

            let Some(UiMsg::CommandDone(event)) = rx.recv().await else {
                panic!("expected CommandDone");
            };
            assert!(
                commands.finish(event).is_none(),
                "preempted report must not reach App"
            );
            assert!(commands.is_busy());
            commands.shutdown(&mut rx).await;
            assert!(!commands.is_busy());
            assert!(commands.pending_user.is_none());
        });
    }

    #[test]
    fn shutdown_drops_pending_work_before_reaping_query() {
        crate::test_support::block_on(async {
            let (mut commands, mut rx, _coord) = test_commands();
            let release = fake_query(&mut commands);
            commands
                .submit(CoreType::Mihomo, ActionRequest::Copy("text".into()))
                .unwrap();
            commands.begin_shutdown();
            release.send(()).unwrap();
            commands.shutdown(&mut rx).await;
            assert!(!commands.is_busy());
            assert!(commands.pending_user.is_none());
            assert!(
                commands
                    .submit(CoreType::Mihomo, ActionRequest::Status)
                    .is_err()
            );
        });
    }

    #[test]
    fn failed_terminal_output_never_reaches_terminal_and_silent_hides_it() {
        let tx = UiTx::noop();
        let target = ScriptTarget {
            core: CoreType::Mihomo,
            id: "copy".into(),
            path: None,
            copy: true,
            changes_service: false,
        };
        for display in [
            OutputMode::Show,
            OutputMode::Silent,
            OutputMode::ErrorOnly,
            OutputMode::RawStdout,
        ] {
            let result = Ok(ActionResult::Completed {
                display,
                process: Ok(ProcessOutput {
                    status: crate::test_support::exit_status(7),
                    captured: command::CapturedOutput {
                        stdout: b"\x1b]52;c;private\x07".to_vec(),
                        stderr: b"diagnostic".to_vec(),
                        ..Default::default()
                    },
                }),
            });
            let text = present(&tx, &target, result).unwrap_err().to_string();
            assert!(!text.contains('\x1b'));
            assert_eq!(text.contains("diagnostic"), display != OutputMode::Silent);
            assert_eq!(text.contains("private"), display != OutputMode::Silent);
        }
    }

    #[test]
    fn error_only_success_is_silent_in_tui() {
        let tx = UiTx::noop();
        let target = ScriptTarget {
            core: CoreType::Singbox,
            id: "reload_core".into(),
            path: None,
            copy: false,
            changes_service: true,
        };
        let result = Ok(ActionResult::Completed {
            display: OutputMode::ErrorOnly,
            process: Ok(ProcessOutput {
                status: crate::test_support::exit_status(0),
                captured: command::CapturedOutput {
                    stdout: b"reloaded".to_vec(),
                    stderr: b"info".to_vec(),
                    ..Default::default()
                },
            }),
        });
        assert_eq!(present(&tx, &target, result).unwrap(), None);
    }
}
