use super::{ExitEscalation, ExitEscalationAction, ExitEscalationEvent, ExitEscalationPhase};

#[test]
fn windows_acp_grace_period_only_applies_to_normal_shutdown() {
    use super::followup_delay;
    use std::time::Duration;
    assert_eq!(
        followup_delay(ExitEscalationEvent::ShutdownRequested, true),
        Duration::from_secs(15)
    );
    assert_eq!(
        followup_delay(ExitEscalationEvent::ShutdownRequested, false),
        Duration::from_secs(1)
    );
    assert_eq!(
        followup_delay(ExitEscalationEvent::ScannerDetected, true),
        Duration::from_secs(1)
    );
}

fn actions_for(events: &[ExitEscalationEvent]) -> (ExitEscalation, Vec<ExitEscalationAction>) {
    let mut escalation = ExitEscalation::new();
    let actions = events
        .iter()
        .copied()
        .map(|event| escalation.on_event(event))
        .collect();
    (escalation, actions)
}

#[test]
fn clean_exit_finishes_before_followup() {
    let (escalation, actions) = actions_for(&[
        ExitEscalationEvent::ShutdownRequested,
        ExitEscalationEvent::CommandExited,
    ]);

    assert_eq!(
        actions,
        vec![ExitEscalationAction::SendExit, ExitEscalationAction::Finish]
    );
    assert_eq!(escalation.phase(), ExitEscalationPhase::Done);
}

#[test]
fn unresponsive_harness_gets_followup_then_bounded_timeout_without_force_kill() {
    let (escalation, actions) = actions_for(&[
        ExitEscalationEvent::ShutdownRequested,
        ExitEscalationEvent::FollowupDeadlineElapsed,
        ExitEscalationEvent::TimeoutElapsed,
    ]);

    assert_eq!(
        actions,
        vec![
            ExitEscalationAction::SendExit,
            ExitEscalationAction::SendFollowup,
            ExitEscalationAction::FinishTimedOut,
        ]
    );
    assert_eq!(escalation.phase(), ExitEscalationPhase::Done);
}

#[test]
fn scanner_detection_uses_the_same_shutdown_ladder() {
    let (_, scanner_actions) = actions_for(&[
        ExitEscalationEvent::ScannerDetected,
        ExitEscalationEvent::FollowupDeadlineElapsed,
        ExitEscalationEvent::TimeoutElapsed,
    ]);
    let (_, shutdown_actions) = actions_for(&[
        ExitEscalationEvent::ShutdownRequested,
        ExitEscalationEvent::FollowupDeadlineElapsed,
        ExitEscalationEvent::TimeoutElapsed,
    ]);

    assert_eq!(scanner_actions, shutdown_actions);
}

#[test]
fn needs_input_shutdown_finishes_without_typing_into_the_open_prompt() {
    let (escalation, actions) = actions_for(&[
        ExitEscalationEvent::ShutdownAwaitingInput,
        ExitEscalationEvent::FollowupDeadlineElapsed,
        ExitEscalationEvent::TimeoutElapsed,
    ]);
    assert_eq!(
        actions,
        vec![
            ExitEscalationAction::FinishBlocked,
            ExitEscalationAction::Ignore,
            ExitEscalationAction::Ignore
        ]
    );
    assert_eq!(escalation.phase(), ExitEscalationPhase::Done);
}

#[test]
fn needs_input_shutdown_does_not_restart_a_graceful_exit() {
    let (escalation, actions) = actions_for(&[
        ExitEscalationEvent::ShutdownRequested,
        ExitEscalationEvent::ShutdownAwaitingInput,
    ]);
    assert_eq!(
        actions,
        vec![ExitEscalationAction::SendExit, ExitEscalationAction::Ignore]
    );
    assert_eq!(
        escalation.phase(),
        ExitEscalationPhase::AwaitingGracefulExit
    );
}
