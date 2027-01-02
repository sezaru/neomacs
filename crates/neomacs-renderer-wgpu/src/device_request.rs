//! One renderer-device policy for every Neomacs GPU entry point.

#[cfg(target_os = "linux")]
pub(crate) const LINUX_DMA_BUF_EXTENSIONS: [&std::ffi::CStr; 4] = [
    ash::khr::external_memory_fd::NAME,
    ash::ext::external_memory_dma_buf::NAME,
    ash::ext::image_drm_format_modifier::NAME,
    ash::ext::queue_family_foreign::NAME,
];

/// Opportunistic Vulkan external-handle extensions enabled whenever the
/// selected Linux Vulkan physical device supports them (for example NVIDIA
/// CUDA-to-Vulkan `OPAQUE_FD` video interop and external semaphore handoff).
#[cfg(target_os = "linux")]
pub(crate) const LINUX_OPTIONAL_EXTERNAL_EXTENSIONS: [&std::ffi::CStr; 2] = [
    ash::khr::external_memory_fd::NAME,
    ash::khr::external_semaphore_fd::NAME,
];

fn requested_features(adapter: &wgpu::Adapter) -> wgpu::Features {
    let requested = wgpu::Features::TEXTURE_FORMAT_16BIT_NORM
        | wgpu::Features::TEXTURE_FORMAT_NV12
        | wgpu::Features::TEXTURE_FORMAT_P010;
    // Shadowed rather than `mut`: only the `video` build adds a feature, and a
    // `mut` binding is an unused-mut warning in every other build.
    #[cfg(feature = "video")]
    let requested = if std::env::var_os("NEOMACS_GPU_FRAME_TIMING").as_deref()
        == Some(std::ffi::OsStr::new("1"))
    {
        requested | wgpu::Features::TIMESTAMP_QUERY
    } else {
        requested
    };
    adapter.features() & requested
}

/// What an error that no scope caught means for the editor.
#[derive(Debug, PartialEq, Eq)]
enum UncapturedError {
    /// The compositor can exit, a monitor can be unplugged, or a window can be
    /// destroyed while its final resize is still queued. winit reports the dead
    /// display.
    Surface,
    OutOfMemory,
    Bug,
}

impl UncapturedError {
    fn of(error: &wgpu::Error) -> Self {
        if matches!(error, wgpu::Error::OutOfMemory { .. }) {
            return Self::OutOfMemory;
        }
        let text = error.to_string();
        let surface = [
            "Surface::configure",
            "Surface::get_current_texture",
            "surface lost",
            "SURFACE_LOST",
        ];
        if surface.iter().any(|part| text.contains(part)) {
            Self::Surface
        } else {
            Self::Bug
        }
    }
}

/// The distinct errors that are logged. A frame that fails is drawn again and
/// again.
const LOGGED_ERRORS: usize = 50;

#[derive(Default)]
struct UncapturedErrorLog(std::sync::Mutex<std::collections::HashSet<String>>);

impl UncapturedErrorLog {
    fn is_new(&self, text: &str) -> bool {
        let mut seen = self.0.lock().unwrap_or_else(|seen| seen.into_inner());
        seen.len() < LOGGED_ERRORS && seen.insert(text.to_owned())
    }
}

/// Install the uncaptured-error handler for a freshly created device.
///
/// wgpu's default handler panics, which would end the editor. Whatever the
/// failed call was about is missing on the screen instead. Development builds
/// still stop at a bug.
fn install_error_handler(device: &wgpu::Device) {
    let log = UncapturedErrorLog::default();
    device.on_uncaptured_error(std::sync::Arc::new(move |error| {
        let kind = UncapturedError::of(&error);
        if cfg!(debug_assertions) && kind == UncapturedError::Bug {
            panic!("wgpu error: {error}");
        }
        if log.is_new(&error.to_string()) {
            tracing::error!(%error, ?kind, "wgpu error (logged, not fatal)");
        }
    }));
}

fn with_error_handler((device, queue): (wgpu::Device, wgpu::Queue)) -> (wgpu::Device, wgpu::Queue) {
    install_error_handler(&device);
    (device, queue)
}

/// The limits requested from an adapter's device.
///
/// Texture dimensions follow the adapter because window surfaces can exceed
/// wgpu's default 8192 cap (e.g. a 5K HiDPI display). Every other limit starts
/// from the WebGPU defaults and is clamped to what the adapter supports.
/// Without the clamp, an adapter reporting zero compute limits rejects the
/// entire device request even though the renderer never creates a compute
/// pipeline.
fn requested_limits(adapter_limits: &wgpu::Limits) -> wgpu::Limits {
    wgpu::Limits::default()
        .using_resolution(adapter_limits.clone())
        .or_worse_values_from(adapter_limits)
}

/// How the device reserves memory.
///
/// The default reserves blocks of 128 MB for textures and 64 MB for buffers,
/// each on first use. An editor needs a fraction of that, and on a GPU that
/// shares the main memory the rest is taken from everything else.
fn requested_memory_hints() -> wgpu::MemoryHints {
    wgpu::MemoryHints::MemoryUsage
}

/// Create the renderer's device and queue with platform interop enabled when
/// the selected adapter can support it.
///
/// Keeping this policy here prevents standalone and windowed renderer entry
/// points from silently creating devices with different native-video
/// capabilities.
pub async fn request_renderer_device(
    adapter: &wgpu::Adapter,
    label: &'static str,
) -> Result<(wgpu::Device, wgpu::Queue), String> {
    let descriptor = wgpu::DeviceDescriptor {
        label: Some(label),
        required_features: requested_features(adapter),
        // Window surfaces are sized by the display, not by wgpu's default
        // 8192 cap, so texture dimensions come from the adapter; everything
        // else is the WebGPU defaults clamped to the adapter.
        required_limits: requested_limits(&adapter.limits()),
        memory_hints: requested_memory_hints(),
        experimental_features: wgpu::ExperimentalFeatures::disabled(),
        trace: wgpu::Trace::Off,
        default_queue: Default::default(),
    };

    std::cfg_select! {
        target_os = "linux" => {
            if linux::supports_dma_buf_extensions(adapter)
                || linux::supports_any_optional_external_extension(adapter)
                || crate::native_presentation::requested()
            {
                match linux::request_interop_device(adapter, &descriptor) {
                    Ok(device) => return Ok(with_error_handler(device)),
                    Err(error) => tracing::warn!(
                        %error,
                        "failed to enable Vulkan interop device extensions; falling back to a standard renderer device"
                    ),
                }
            } else {
                tracing::info!(
                    "Vulkan adapter does not expose the complete Linux DMA-BUF extension set"
                );
            }
        }
        _ => {}
    }

    let adapter_info = adapter.get_info();
    adapter
        .request_device(&descriptor)
        .await
        .map(with_error_handler)
        .map_err(|error| {
            format!(
                "failed to create renderer device on adapter {:?} (backend={:?}, type={:?}): {error}",
                adapter_info.name, adapter_info.backend, adapter_info.device_type
            )
        })
}

#[cfg(test)]
#[path = "device_request/tests/device_request_test.rs"]
mod tests;

#[cfg(target_os = "linux")]
mod linux {
    use super::{LINUX_DMA_BUF_EXTENSIONS, LINUX_OPTIONAL_EXTERNAL_EXTENSIONS};
    use wgpu::hal::api::Vulkan;

    pub(super) fn supports_dma_buf_extensions(adapter: &wgpu::Adapter) -> bool {
        if !cfg!(any(feature = "video", feature = "webview")) {
            return false;
        }
        // SAFETY: the guard is used only for immutable capability inspection
        // and is dropped before this function returns.
        unsafe { adapter.as_hal::<Vulkan>() }.is_some_and(|hal| {
            LINUX_DMA_BUF_EXTENSIONS.iter().all(|extension| {
                hal.physical_device_capabilities()
                    .supports_extension(extension)
            })
        })
    }

    pub(super) fn supports_any_optional_external_extension(adapter: &wgpu::Adapter) -> bool {
        if !cfg!(any(feature = "video", feature = "webview")) {
            return false;
        }
        // SAFETY: the guard is used only for immutable capability inspection
        // and is dropped before this function returns.
        unsafe { adapter.as_hal::<Vulkan>() }.is_some_and(|hal| {
            LINUX_OPTIONAL_EXTERNAL_EXTENSIONS.iter().any(|extension| {
                hal.physical_device_capabilities()
                    .supports_extension(extension)
            })
        })
    }

    pub(super) fn request_interop_device(
        adapter: &wgpu::Adapter,
        descriptor: &wgpu::DeviceDescriptor<'_>,
    ) -> Result<(wgpu::Device, wgpu::Queue), String> {
        // SAFETY: `hal_adapter` is obtained from this exact wgpu adapter. The
        // callback only adds extensions proven supported above, preserves all
        // wgpu-required features/extensions, and the resulting HAL device is
        // immediately returned to the same adapter for wgpu-core ownership.
        unsafe {
            let hal_adapter = adapter
                .as_hal::<Vulkan>()
                .ok_or_else(|| "selected renderer adapter is not Vulkan".to_owned())?;
            let dma_buf = supports_dma_buf_extensions(adapter);
            let optional_external: Vec<&'static std::ffi::CStr> =
                if cfg!(any(feature = "video", feature = "webview")) {
                    LINUX_OPTIONAL_EXTERNAL_EXTENSIONS
                        .into_iter()
                        .filter(|extension| {
                            hal_adapter
                                .physical_device_capabilities()
                                .supports_extension(extension)
                        })
                        .collect()
                } else {
                    Vec::new()
                };
            let mut timing = crate::native_presentation::DeviceFeatures::query(&hal_adapter);
            let hal_device = hal_adapter
                .open_with_callback(
                    descriptor.required_features,
                    &descriptor.required_limits,
                    &descriptor.memory_hints,
                    Some(Box::new(|mut args| {
                        if let Some(timing) = &mut timing {
                            timing.enable(&mut args);
                        }
                        for extension in LINUX_DMA_BUF_EXTENSIONS.into_iter().filter(|_| dma_buf) {
                            if !args.extensions.contains(&extension) {
                                args.extensions.push(extension);
                            }
                        }
                        for &extension in &optional_external {
                            if !args.extensions.contains(&extension) {
                                args.extensions.push(extension);
                            }
                        }
                    })),
                )
                .map_err(|error| format!("failed to open Vulkan interop device: {error:?}"))?;
            adapter
                .create_device_from_hal(hal_device, descriptor)
                .map_err(|error| format!("failed to adopt Vulkan interop device: {error}"))
        }
    }
}
