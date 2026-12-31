//! A lost GPU device is replaced after the first frame was closed. Any window
//! can stay open longer than the first one, and it would never be drawn again.
#![cfg(target_os = "linux")]

use neomacs_gui_tests::{
    DisplayHarness, GuiBackend, GuiRunOptions, GuiScenario, GuiTestPlan, ProcessGuiCommandRunner,
};
use std::{fs, time::Duration};

#[test]
fn a_later_frame_is_drawn_again_after_the_device_was_lost() {
    let root = neomacs_infra::crate_root!().join("../..");
    let backend = GuiBackend::LinuxX11;
    let artifacts = neomacs_test_env::TestScratchDir::new("gui-device-loss-later-frame")
        .expect("create owned GUI scratch");
    let session = DisplayHarness::for_backend(backend)
        .start_session(&artifacts)
        .expect("display session should start");
    let mut plan = GuiTestPlan::new(
        backend,
        &root,
        &artifacts,
        GuiScenario::new(
            "device-loss-later-frame",
            root.join("crates/neomacs-gui-tests/fixtures/device-loss-later-frame.el"),
        ),
    )
    .with_program(neomacs_test_env::neomacs_binary_path(&root))
    .with_env(
        "NEOMACS_GUI_PRESENTATION_RECEIPT",
        artifacts.path().join("receipt").to_string_lossy(),
    )
    .with_env("RUST_LOG", "warn")
    .without_paint_proof();
    for (key, value) in session.env() {
        plan = plan.with_env(key, value);
    }
    let result = plan
        .run_with(
            &mut ProcessGuiCommandRunner,
            GuiRunOptions::with_timeout(Duration::from_secs(40)),
        )
        .expect("GUI run should produce artifacts");
    let stderr = fs::read_to_string(&result.artifacts.stderr).unwrap_or_default();
    assert!(stderr.contains("LATER-FRAME-PASS"), "{result:#?}\n{stderr}");
}
