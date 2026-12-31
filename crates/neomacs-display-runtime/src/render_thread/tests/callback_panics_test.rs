use super::super::tests::make_test_app;
use super::*;

fn seconds(seconds: u64) -> Duration {
    Duration::from_secs(seconds)
}

#[test]
fn a_loop_that_keeps_panicking_gives_up_and_one_that_recovers_does_not() {
    let start = observe_platform_now();
    let mut panics = CallbackPanics::default();
    assert_eq!(panics.in_callback(start), AfterCallbackPanic::RebuildGpu);
    for _ in 1..LIMIT {
        assert_eq!(panics.in_callback(start), AfterCallbackPanic::Continue);
    }
    assert_eq!(
        panics.in_callback(start.plus(seconds(1))),
        AfterCallbackPanic::GiveUp
    );
    assert_eq!(
        panics.in_callback(start.plus(PERIOD)),
        AfterCallbackPanic::RebuildGpu
    );
}

#[test]
fn a_frame_that_cannot_be_drawn_never_ends_the_loop() {
    let start = observe_platform_now();
    let mut panics = CallbackPanics::default();
    assert_eq!(panics.in_drawing(start), AfterCallbackPanic::RebuildGpu);
    for _ in 0..100 {
        assert_eq!(panics.in_drawing(start), AfterCallbackPanic::Continue);
    }
    assert_eq!(
        panics.in_drawing(start.plus(PERIOD)),
        AfterCallbackPanic::RebuildGpu
    );
}

#[test]
fn a_frame_that_panics_is_left_out_and_the_gpu_state_built_again() {
    let mut app = make_test_app();
    let result = app.draw_or_leave_out(|_| panic!("odd glyph"));
    assert_eq!(result, SubmissionResult::AwaitingContent);
    assert!(app.device_lost.take());
    let result = app.draw_or_leave_out(|_| SubmissionResult::Submitted);
    assert_eq!(result, SubmissionResult::Submitted);
    assert!(!app.device_lost.is_latched());
}

#[test]
fn a_panic_before_there_is_a_gpu_ends_the_loop_with_its_message() {
    let mut app = make_test_app();
    assert_eq!(app.run_callback(|_| ()), Ok(()));
    assert_eq!(
        app.run_callback(|_| panic!("no window {}", 3)),
        Err("no window 3".to_owned())
    );
}
