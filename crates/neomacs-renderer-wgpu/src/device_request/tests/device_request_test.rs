use super::{
    LOGGED_ERRORS, UncapturedError, UncapturedErrorLog, requested_limits, requested_memory_hints,
};

/// Representative downlevel OpenGL limits. The zero compute fields model
/// #648; the uniform count exercises another below-WebGPU limit without
/// claiming it was measured on the reporter's adapter.
fn downlevel_gl_limits() -> wgpu::Limits {
    wgpu::Limits {
        max_compute_workgroup_storage_size: 0,
        max_compute_invocations_per_workgroup: 0,
        max_compute_workgroup_size_x: 0,
        max_compute_workgroup_size_y: 0,
        max_compute_workgroup_size_z: 0,
        max_compute_workgroups_per_dimension: 0,
        max_uniform_buffers_per_shader_stage: 11,
        ..wgpu::Limits::default()
    }
}

#[test]
fn webgpu_defaults_do_not_fit_a_downlevel_adapter() {
    let allowed = downlevel_gl_limits();
    // The pre-clamp request rejected the device before it could start.
    assert!(
        !wgpu::Limits::default()
            .using_resolution(allowed.clone())
            .check_limits(&allowed)
    );
}

#[test]
fn requested_limits_fit_a_downlevel_adapter() {
    let allowed = downlevel_gl_limits();
    let requested = requested_limits(&allowed);

    assert!(requested.check_limits(&allowed));
    assert_eq!(requested.max_compute_workgroups_per_dimension, 0);
    assert_eq!(requested.max_uniform_buffers_per_shader_stage, 11);
}

#[test]
fn requested_limits_keep_adapter_resolution_and_stricter_alignment() {
    let allowed = wgpu::Limits {
        max_texture_dimension_2d: 16384,
        min_uniform_buffer_offset_alignment: 512,
        ..wgpu::Limits::default()
    };
    let requested = requested_limits(&allowed);

    assert_eq!(requested.max_texture_dimension_2d, 16384);
    assert_eq!(requested.min_uniform_buffer_offset_alignment, 512);
    assert!(requested.check_limits(&allowed));
}

#[test]
fn requested_limits_are_the_defaults_on_a_capable_adapter() {
    let allowed = wgpu::Limits::default();
    assert_eq!(requested_limits(&allowed), wgpu::Limits::default());
}

#[test]
fn the_device_reserves_small_blocks_of_memory() {
    assert!(matches!(
        requested_memory_hints(),
        wgpu::MemoryHints::MemoryUsage
    ));
}

#[test]
fn only_a_wrong_call_is_a_bug() {
    let validation = |description: &str| wgpu::Error::Validation {
        source: "source".into(),
        description: description.to_owned(),
    };
    assert_eq!(
        UncapturedError::of(&wgpu::Error::OutOfMemory {
            source: "source".into()
        }),
        UncapturedError::OutOfMemory
    );
    assert_eq!(
        UncapturedError::of(&validation("In Surface::configure: gone")),
        UncapturedError::Surface
    );
    assert_eq!(
        UncapturedError::of(&validation("In Device::create_buffer: too large")),
        UncapturedError::Bug
    );
}

#[test]
fn an_error_of_every_frame_is_logged_once() {
    let log = UncapturedErrorLog::default();
    assert!(log.is_new("0"));
    assert!(!log.is_new("0"));
    for error in 1..LOGGED_ERRORS {
        assert!(log.is_new(&error.to_string()));
    }
    assert!(!log.is_new("one more"));
}
